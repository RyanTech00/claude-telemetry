//! Installing a given version of this program.
//!
//! Two ways, chosen by where the running binary lives:
//!
//! - **pip** (a PyPI wheel install): the binary sits in a Python scripts
//!   folder (`Scripts\` / `bin/`) whose `site-packages` holds a
//!   `cc_telemetry-*.dist-info`, or the `claude_telemetry` shim told us its
//!   Python with `CC_TELEMETRY_PIP_PYTHON`. Then that Python runs
//!   `-m pip install --upgrade cc-telemetry==X` (with `--user` when the wheel
//!   is in the user site-packages), as the Python agent did.
//! - **release** (everything else, e.g. `~/.claude-telemetry/bin/`): download
//!   `cc-telemetry-<target>[.exe]` (and on Windows `cc-telemetryw-<target>.exe`)
//!   from the GitHub release `vX`, check that its `SHA256SUMS` is signed with
//!   the release key (`signing`), check the files against it, check that the
//!   new binary reports version X, then swap them in.
//!
//! Swapping a running binary: the old file is renamed to `<name>.old` (Windows
//! allows renaming a running exe, not overwriting it), the new one moved to
//! the old name. Leftover `.old` files are deleted on the next start
//! (`cleanup_old_binaries`).

use super::{is_version, Net, PACKAGE, REPO};
use crate::util::no_window;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime};

pub const PIP_TIMEOUT: Duration = Duration::from_secs(600);
const PROBE_TIMEOUT: Duration = Duration::from_secs(60);
const EXE: &str = std::env::consts::EXE_SUFFIX;

/// The outcome of one install attempt.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Attempt {
    /// The installer itself succeeded (pip exited 0; files swapped).
    pub ok: bool,
    /// What went wrong, or pip's output (the last lines are kept).
    pub detail: String,
    /// The version installed now, as a new process would see it.
    pub installed: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    Pip,
    Release,
}

impl Method {
    /// Who did the work, for "<tool> finished, but ...".
    pub fn tool(self) -> &'static str {
        match self {
            Method::Pip => "pip",
            Method::Release => "the download",
        }
    }

    /// What to tell the user to run by hand after a failure.
    pub fn manual_hint(self) -> &'static str {
        match self {
            Method::Pip => "Run `pip install --upgrade cc-telemetry` on that PC.",
            Method::Release => "Run `cc-telemetry update` on that PC.",
        }
    }
}

pub trait Installer {
    fn method(&self) -> Method;
    /// One line for `cc-telemetry update`.
    fn describe(&self) -> String;
    /// Install exactly `version` (already checked by the caller to be one).
    fn install(&self, version: &str) -> Attempt;
}

/// The folder of the running binary.
pub fn exe_dir() -> PathBuf {
    let exe = running_exe();
    exe.parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."))
}

/// `current_exe()`, without the " (deleted)" Linux appends once the file
/// has been replaced.
fn running_exe() -> PathBuf {
    let exe = crate::util::current_exe();
    let s = exe.to_string_lossy();
    match s.strip_suffix(" (deleted)") {
        Some(p) => PathBuf::from(p),
        None => exe,
    }
}

/// The installed program in `dir`: `cc-telemetryw.exe` when `windowless` is
/// asked for and present (Windows), else `cc-telemetry[.exe]`.
pub fn installed_exe(dir: &Path, windowless: bool) -> PathBuf {
    if windowless && cfg!(windows) {
        let w = dir.join("cc-telemetryw.exe");
        if w.exists() {
            return w;
        }
    }
    let main = dir.join(format!("cc-telemetry{EXE}"));
    if main.exists() {
        main
    } else {
        running_exe()
    }
}

/// The installer for this binary, from where it lives.
pub fn for_this_binary() -> Box<dyn Installer> {
    let exe = running_exe();
    let env_python = std::env::var_os("CC_TELEMETRY_PIP_PYTHON")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);
    if let Some(p) = detect_pip(&exe, env_python, &probe_python) {
        return Box::new(p);
    }
    Box::new(ReleaseInstaller::new(
        exe.parent().map(Path::to_path_buf).unwrap_or_default(),
        Box::new(super::Web),
    ))
}

// ---------------------------------------------------------------------------
// Running programs
// ---------------------------------------------------------------------------

/// Run a program, capture stdout and stderr, kill it after `timeout`.
pub(crate) fn run_captured(
    mut cmd: Command,
    timeout: Duration,
) -> Result<(Option<i32>, String, String), String> {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    no_window(&mut cmd);
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("could not start it ({e})"))?;
    let read = |r: Option<Box<dyn std::io::Read + Send>>| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(mut r) = r {
                let _ = r.read_to_end(&mut buf);
            }
            String::from_utf8_lossy(&buf).into_owned()
        })
    };
    let out = read(child.stdout.take().map(|s| Box::new(s) as _));
    let err = read(child.stderr.take().map(|s| Box::new(s) as _));
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("timed out after {}s", timeout.as_secs()));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(100)),
            Err(e) => return Err(e.to_string()),
        }
    };
    let out = out.join().unwrap_or_default();
    let err = err.join().unwrap_or_default();
    Ok((status.code(), out, err))
}

/// `<exe> --version` -> "X.Y.Z" ("cc-telemetry, version X.Y.Z").
pub fn binary_version(exe: &Path) -> Option<String> {
    let mut c = Command::new(exe);
    c.arg("--version");
    let (code, out, _) = run_captured(c, Duration::from_secs(30)).ok()?;
    if code != Some(0) {
        return None;
    }
    parse_version_output(&out)
}

pub(crate) fn parse_version_output(out: &str) -> Option<String> {
    let v = out.trim().rsplit(' ').next()?.trim();
    is_version(v).then(|| v.to_string())
}

// ---------------------------------------------------------------------------
// pip
// ---------------------------------------------------------------------------

/// What a Python knows about its cc-telemetry wheel: version, and whether it
/// is in the user site-packages (then upgrade with --user, as before).
const PROBE: &str = "\
import pathlib, site
from importlib.metadata import distribution
d = distribution('cc-telemetry')
p = pathlib.Path(d.locate_file('')).resolve()
try:
    u = pathlib.Path(site.getusersitepackages()).resolve()
except Exception:
    u = None
print(d.version, 'user' if u is not None and (p == u or u in p.parents) else 'system')
";

/// Ask `python` for its cc-telemetry wheel: `(version, user_install)`.
/// Run from the private config folder with `-P` (Python 3.11+: the current
/// folder stays off `sys.path`), else without it, still from that folder.
pub fn probe_python(python: &Path) -> Option<(String, bool)> {
    let run = |args: &[&str]| {
        let mut c = Command::new(python);
        c.args(args);
        crate::util::python_private_cwd(&mut c);
        match run_captured(c, PROBE_TIMEOUT) {
            Ok((Some(0), out, _)) => Some(out),
            _ => None,
        }
    };
    let out = run(&["-P", "-c", PROBE]).or_else(|| run(&["-c", PROBE]))?;
    let line = out.lines().rev().find(|l| !l.trim().is_empty())?;
    let mut it = line.split_whitespace();
    let version = it.next()?.to_string();
    let user = it.next()? == "user";
    Some((version, user))
}

/// pythonw.exe gives no reliable exit codes; use python.exe next to it.
fn console_python(p: PathBuf) -> PathBuf {
    let is_w = p
        .file_name()
        .is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case("pythonw.exe"));
    if is_w {
        let c = p.with_file_name("python.exe");
        if c.exists() {
            return c;
        }
    }
    p
}

/// Is there a `cc_telemetry-*.dist-info` in `dir`?
fn has_dist_info(dir: &Path) -> bool {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return false;
    };
    rd.flatten().any(|e| {
        let n = e.file_name().to_string_lossy().to_ascii_lowercase();
        n.starts_with("cc_telemetry-") && n.ends_with(".dist-info")
    })
}

/// The site-packages folders that go with a scripts folder: a venv or a base
/// install (`../Lib/site-packages`, `../lib/python3.*/site-packages`) and the
/// Windows user scheme (`%APPDATA%\Python\Python3XY\Scripts` ->
/// `..\site-packages`).
fn site_packages_for(scripts: &Path) -> Vec<PathBuf> {
    let Some(prefix) = scripts.parent() else {
        return vec![];
    };
    let mut out = vec![
        prefix.join("Lib").join("site-packages"),
        prefix.join("site-packages"),
    ];
    if let Ok(rd) = std::fs::read_dir(prefix.join("lib")) {
        for e in rd.flatten() {
            if e.file_name().to_string_lossy().starts_with("python") {
                out.push(e.path().join("site-packages"));
            }
        }
    }
    out
}

/// A program on PATH.
fn which(name: &str) -> Vec<PathBuf> {
    let Some(path) = std::env::var_os("PATH") else {
        return vec![];
    };
    std::env::split_paths(&path)
        .map(|d| d.join(name))
        .filter(|p| p.is_file())
        .collect()
}

/// Pythons that may own a wheel whose scripts folder is `scripts`, nearest
/// first. Only called when a cc-telemetry dist-info is next to it.
pub fn python_candidates(scripts: &Path, site_packages: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let prefix = scripts.parent().map(Path::to_path_buf).unwrap_or_default();
    if cfg!(windows) {
        out.push(scripts.join("python.exe")); // venv
        out.push(prefix.join("python.exe")); // base install
                                             // User scheme: %APPDATA%\Python\Python311 belongs to a Python 3.11
                                             // usually installed per user or for everyone under that name.
        if let Some(name) = prefix.file_name().map(|n| n.to_string_lossy().into_owned()) {
            if name.to_ascii_lowercase().starts_with("python") {
                if let Some(la) = std::env::var_os("LOCALAPPDATA") {
                    out.push(
                        PathBuf::from(la)
                            .join("Programs")
                            .join("Python")
                            .join(&name)
                            .join("python.exe"),
                    );
                }
                if let Some(pf) = std::env::var_os("ProgramFiles") {
                    out.push(PathBuf::from(pf).join(&name).join("python.exe"));
                }
            }
        }
        out.extend(which("python.exe"));
    } else {
        out.push(scripts.join("python3"));
        out.push(scripts.join("python"));
        // User scheme: ~/.local/lib/python3.12/site-packages -> python3.12.
        if let Some(ver) = site_packages
            .parent()
            .and_then(Path::file_name)
            .map(|n| n.to_string_lossy().into_owned())
            .filter(|n| n.starts_with("python3"))
        {
            out.extend(which(&ver));
        }
        out.extend(which("python3"));
    }
    let mut seen = Vec::new();
    out.retain(|p| {
        let keep = p.is_file() && !seen.contains(p);
        seen.push(p.clone());
        keep
    });
    out
}

/// A pip installer when this binary came from a wheel.
pub fn detect_pip(
    exe: &Path,
    env_python: Option<PathBuf>,
    probe: &dyn Fn(&Path) -> Option<(String, bool)>,
) -> Option<PipInstaller> {
    let scripts = exe.parent()?.to_path_buf();
    if let Some(p) = env_python.map(console_python) {
        if let Some((_, user)) = probe(&p) {
            return Some(PipInstaller {
                python: p,
                user,
                scripts: Some(scripts),
            });
        }
    }
    let site = site_packages_for(&scripts)
        .into_iter()
        .find(|d| has_dist_info(d))?;
    python_candidates(&scripts, &site)
        .into_iter()
        .find_map(|p| {
            probe(&p).map(|(_, user)| PipInstaller {
                python: p,
                user,
                scripts: Some(scripts.clone()),
            })
        })
}

/// The exact pip command; refuses anything that is not a version number.
pub fn pip_command(python: &Path, version: &str, user: bool) -> Result<Vec<String>, String> {
    if !is_version(version) {
        return Err(format!("not a version: {}", super::py_repr(version)));
    }
    let mut cmd: Vec<String> = vec![
        python.to_string_lossy().into_owned(),
        "-m".into(),
        "pip".into(),
        "install".into(),
        "--upgrade".into(),
        "--disable-pip-version-check".into(),
        "--no-input".into(),
        format!("{PACKAGE}=={version}"),
    ];
    if user {
        cmd.push("--user".into());
    }
    Ok(cmd)
}

pub struct PipInstaller {
    pub python: PathBuf,
    pub user: bool,
    /// The scripts folder pip will write the new binary into.
    pub scripts: Option<PathBuf>,
}

impl Installer for PipInstaller {
    fn method(&self) -> Method {
        Method::Pip
    }

    fn describe(&self) -> String {
        format!(
            "installed with pip for {}{}",
            self.python.display(),
            if self.user { ", --user" } else { "" }
        )
    }

    fn install(&self, version: &str) -> Attempt {
        let cmd = match pip_command(&self.python, version, self.user) {
            Ok(c) => c,
            Err(e) => {
                return Attempt {
                    ok: false,
                    detail: e,
                    installed: None,
                }
            }
        };
        // Windows cannot overwrite a running exe; pip skips files that are
        // gone, so move ours aside first and let pip write fresh ones.
        let aside = if cfg!(windows) {
            self.scripts.as_deref().map(move_running_aside)
        } else {
            None
        };
        let mut c = Command::new(&cmd[0]);
        c.args(&cmd[1..]);
        crate::util::python_private_cwd(&mut c);
        let res = run_captured(c, PIP_TIMEOUT);
        if let Some(moved) = aside {
            restore_if_missing(&moved);
        }
        match res {
            Ok((code, out, err)) => {
                let ok = code == Some(0);
                let detail = if err.trim().is_empty() { out } else { err };
                let installed = if ok {
                    probe_python(&self.python).map(|(v, _)| v)
                } else {
                    None
                };
                Attempt {
                    ok,
                    detail,
                    installed,
                }
            }
            Err(e) => Attempt {
                ok: false,
                detail: format!("pip {e}"),
                installed: None,
            },
        }
    }
}

/// The program names an update replaces.
fn program_names() -> Vec<String> {
    let mut v = vec![format!("cc-telemetry{EXE}")];
    if cfg!(windows) {
        v.push("cc-telemetryw.exe".into());
    }
    v
}

pub(crate) fn old_path(p: &Path) -> PathBuf {
    let mut s = p.as_os_str().to_owned();
    s.push(".old");
    PathBuf::from(s)
}

/// Rename `p` to `<p>.old` (or `<p>.old-<n>` when an older `.old` is still
/// in use). The new name.
fn rename_aside(p: &Path) -> std::io::Result<PathBuf> {
    let mut old = old_path(p);
    if old.exists() && std::fs::remove_file(&old).is_err() {
        let n = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let mut s = old.into_os_string();
        s.push(format!("-{n}"));
        old = PathBuf::from(s);
    }
    std::fs::rename(p, &old)?;
    Ok(old)
}

/// Before pip on Windows: move our programs in `dir` aside.
fn move_running_aside(dir: &Path) -> Vec<(PathBuf, PathBuf)> {
    program_names()
        .into_iter()
        .map(|n| dir.join(n))
        .filter(|p| p.exists())
        .filter_map(|p| rename_aside(&p).ok().map(|old| (p, old)))
        .collect()
}

/// After pip: put back what pip did not replace.
fn restore_if_missing(moved: &[(PathBuf, PathBuf)]) {
    for (orig, old) in moved {
        if !orig.exists() {
            let _ = std::fs::rename(old, orig);
        }
    }
}

// ---------------------------------------------------------------------------
// GitHub release
// ---------------------------------------------------------------------------

/// Target triples whose release asset runs here, preferred first.
pub fn target_triples() -> Vec<String> {
    let arch = std::env::consts::ARCH;
    if cfg!(windows) {
        if cfg!(target_env = "gnu") {
            vec![
                format!("{arch}-pc-windows-gnu"),
                format!("{arch}-pc-windows-msvc"),
            ]
        } else {
            vec![format!("{arch}-pc-windows-msvc")]
        }
    } else if cfg!(target_os = "macos") {
        vec![
            format!("{arch}-apple-darwin"),
            "universal-apple-darwin".into(),
        ]
    } else if cfg!(target_os = "linux") {
        // The static musl build runs on any Linux.
        if cfg!(target_env = "musl") {
            vec![format!("{arch}-unknown-linux-musl")]
        } else {
            vec![
                format!("{arch}-unknown-linux-gnu"),
                format!("{arch}-unknown-linux-musl"),
            ]
        }
    } else {
        vec![format!("{arch}-unknown-{}", std::env::consts::OS)]
    }
}

/// `SHA256SUMS` (`sha256sum` output: `<hex>  <name>` or `<hex> *<name>`)
/// -> (name, lowercase hex).
pub fn parse_sha256sums(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|l| {
            let l = l.trim();
            let (hash, name) = l.split_once(char::is_whitespace)?;
            let name = name.trim_start();
            let name = name.strip_prefix('*').unwrap_or(name);
            let name = name.strip_prefix("./").unwrap_or(name).trim();
            (hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()) && !name.is_empty())
                .then(|| (name.to_string(), hash.to_ascii_lowercase()))
        })
        .collect()
}

pub fn release_url(version: &str, asset: &str) -> String {
    format!("https://github.com/{REPO}/releases/download/v{version}/{asset}")
}

/// `<exe> --version` as a function, so tests need no real binary.
pub type VersionOf = Box<dyn Fn(&Path) -> Option<String>>;

pub struct ReleaseInstaller {
    /// Where the programs live (`~/.claude-telemetry/bin/` normally).
    pub dir: PathBuf,
    pub targets: Vec<String>,
    pub net: Box<dyn Net>,
    /// `<exe> --version`, replaceable in tests.
    pub version_of: VersionOf,
    /// Keys a release's `SHA256SUMS` must be signed with.
    pub keys: Vec<[u8; 32]>,
}

impl ReleaseInstaller {
    pub fn new(dir: PathBuf, net: Box<dyn Net>) -> ReleaseInstaller {
        ReleaseInstaller {
            dir,
            targets: target_triples(),
            net,
            version_of: Box::new(binary_version),
            keys: super::signing::release_keys(),
        }
    }

    /// Download, verify and swap in. `Err` before anything was replaced.
    fn try_install(&self, version: &str) -> Result<String, String> {
        if !is_version(version) {
            return Err(format!("not a version: {}", super::py_repr(version)));
        }
        let sums_raw = self
            .net
            .get_bytes(&release_url(version, "SHA256SUMS"))
            .map_err(|e| format!("Could not download SHA256SUMS of v{version}: {e}"))?;
        // The list must be ours, not only match the files.
        let sig = self
            .net
            .get_bytes(&release_url(version, super::signing::SIG_ASSET))
            .map_err(|e| format!("Could not download the signature of v{version}: {e}"))?;
        super::signing::verify(&sums_raw, &sig, &self.keys)
            .map_err(|e| format!("{e} Nothing was changed."))?;
        let sums = parse_sha256sums(&String::from_utf8_lossy(&sums_raw));
        let lookup = |name: &str| sums.iter().find(|(n, _)| n == name).map(|(_, h)| h.clone());
        let target = self
            .targets
            .iter()
            .find(|t| lookup(&format!("cc-telemetry-{t}{EXE}")).is_some())
            .ok_or_else(|| {
                format!(
                    "Release v{version} has no binary for {}.",
                    self.targets
                        .first()
                        .map(String::as_str)
                        .unwrap_or("this system")
                )
            })?;

        // (asset, local name, required)
        let mut wanted = vec![(
            format!("cc-telemetry-{target}{EXE}"),
            format!("cc-telemetry{EXE}"),
            true,
        )];
        if cfg!(windows) {
            let local = "cc-telemetryw.exe".to_string();
            let required = self.dir.join(&local).exists();
            wanted.push((format!("cc-telemetryw-{target}.exe"), local, required));
        }

        // Everything downloaded and verified before any file is touched.
        let mut files: Vec<(Vec<u8>, String)> = Vec::new();
        for (asset, local, required) in wanted {
            let Some(expected) = lookup(&asset) else {
                if required {
                    return Err(format!(
                        "SHA256SUMS of v{version} has no entry for {asset}."
                    ));
                }
                continue;
            };
            let bytes = self
                .net
                .get_bytes(&release_url(version, &asset))
                .map_err(|e| format!("Could not download {asset}: {e}"))?;
            let got = crate::util::sha256_hex(&bytes);
            if got != expected {
                return Err(format!(
                    "{asset} does not match SHA256SUMS (got {got}, expected {expected}); nothing was changed."
                ));
            }
            files.push((bytes, local));
        }

        std::fs::create_dir_all(&self.dir)
            .map_err(|e| format!("Could not create {}: {e}", self.dir.display()))?;
        let mut staged: Vec<(PathBuf, PathBuf)> = Vec::new();
        let cleanup = |staged: &[(PathBuf, PathBuf)]| {
            for (n, _) in staged {
                let _ = std::fs::remove_file(n);
            }
        };
        for (bytes, local) in &files {
            let dest = self.dir.join(local);
            let new = new_path(&dest);
            if let Err(e) = write_executable(&new, bytes) {
                cleanup(&staged);
                let _ = std::fs::remove_file(&new);
                return Err(format!("Could not write {}: {e}", new.display()));
            }
            staged.push((new, dest));
        }

        // The new program must run and be the version asked for.
        let reported = (self.version_of)(&staged[0].0);
        if reported.as_deref() != Some(version) {
            cleanup(&staged);
            return Err(format!(
                "The downloaded binary reports version {}, not {version}; nothing was changed.",
                reported.as_deref().unwrap_or("unknown")
            ));
        }

        swap_all(&staged).inspect_err(|_| cleanup(&staged))?;
        Ok(target.clone())
    }
}

impl Installer for ReleaseInstaller {
    fn method(&self) -> Method {
        Method::Release
    }

    fn describe(&self) -> String {
        format!("standalone binary in {}", self.dir.display())
    }

    fn install(&self, version: &str) -> Attempt {
        match self.try_install(version) {
            Ok(_) => Attempt {
                ok: true,
                detail: String::new(),
                installed: (self.version_of)(&self.dir.join(format!("cc-telemetry{EXE}"))),
            },
            Err(e) => Attempt {
                ok: false,
                detail: e,
                installed: None,
            },
        }
    }
}

/// `cc-telemetry.exe` -> `cc-telemetry.new.exe` (still runnable on Windows);
/// `cc-telemetry` -> `cc-telemetry.new`.
pub(crate) fn new_path(dest: &Path) -> PathBuf {
    let name = dest.file_name().unwrap_or_default().to_string_lossy();
    let new = match name.strip_suffix(".exe") {
        Some(stem) => format!("{stem}.new.exe"),
        None => format!("{name}.new"),
    };
    dest.with_file_name(new)
}

fn write_executable(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut f = std::fs::File::create(path)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    drop(f);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))?;
    }
    Ok(())
}

/// Move each staged file over its destination; on any failure put the old
/// ones back. The old files are deleted when possible (always on Unix; on
/// Windows only when not running, else at the next start).
pub(crate) fn swap_all(staged: &[(PathBuf, PathBuf)]) -> Result<(), String> {
    let mut done: Vec<(PathBuf, Option<PathBuf>)> = Vec::new();
    let rollback = |done: &[(PathBuf, Option<PathBuf>)]| {
        for (dest, old) in done.iter().rev() {
            if let Some(old) = old {
                let _ = std::fs::remove_file(dest);
                let _ = std::fs::rename(old, dest);
            } else {
                let _ = std::fs::remove_file(dest);
            }
        }
    };
    for (new, dest) in staged {
        let old = if dest.exists() {
            match rename_aside(dest) {
                Ok(o) => Some(o),
                Err(e) => {
                    rollback(&done);
                    return Err(format!("Could not move {} aside: {e}", dest.display()));
                }
            }
        } else {
            None
        };
        if let Err(e) = std::fs::rename(new, dest) {
            if let Some(o) = &old {
                let _ = std::fs::rename(o, dest);
            }
            rollback(&done);
            return Err(format!(
                "Could not put the new {} in place: {e}",
                dest.display()
            ));
        }
        done.push((dest.clone(), old));
    }
    for (_, old) in done {
        if let Some(o) = old {
            let _ = std::fs::remove_file(o);
        }
    }
    Ok(())
}

/// Delete what earlier updates left in `dir`: `cc-telemetry*.old*`, and
/// `cc-telemetry*.new*` older than ten minutes (an update still writing one
/// is younger). True when nothing is left.
pub fn cleanup_old_binaries(dir: &Path) -> bool {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return true;
    };
    let mut clean = true;
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if !name.starts_with("cc-telemetry") {
            continue;
        }
        let stale_new = (name.ends_with(".new") || name.ends_with(".new.exe"))
            && e.metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.elapsed().ok())
                .is_some_and(|age| age > Duration::from_secs(600));
        let old = name.contains(".old");
        if (old || stale_new) && std::fs::remove_file(e.path()).is_err() {
            clean = false;
        }
    }
    clean
}

#[cfg(test)]
pub(crate) mod test_api {
    pub(crate) use super::{detect_pip, parse_version_output, python_candidates, release_url};
    // Only the Windows test swaps a running program.
    #[cfg(windows)]
    pub(crate) use super::{new_path, old_path, swap_all};
}
