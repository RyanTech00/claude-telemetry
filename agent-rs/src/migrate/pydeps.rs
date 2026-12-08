//! The Python packages the old agent pulled in, and which of them can go.
//!
//! `pip inspect` (one call per Python) gives every installed distribution
//! with its requirements and whether the user asked for it by name
//! (`requested`). From the old agent's six direct dependencies we follow the
//! requirements to the full set it installed, then keep anything another
//! installed package still needs (pip's Required-by), anything installed on
//! purpose, and pip itself.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// What `cc-telemetry` 0.4 required.
pub const ROOTS: [&str; 6] = [
    "nodejs-wheel-binaries",
    "supabase",
    "mcp",
    "httpx",
    "click",
    "python-dateutil",
];
const NEVER: [&str; 4] = ["pip", "setuptools", "wheel", "cc-telemetry"];

/// PEP 503 name: lower case, runs of `-_.` as one `-`.
pub fn normalize(name: &str) -> String {
    let mut out = String::new();
    let mut sep = false;
    for c in name.trim().chars() {
        if matches!(c, '-' | '_' | '.') {
            sep = true;
        } else {
            if sep && !out.is_empty() {
                out.push('-');
            }
            sep = false;
            out.push(c.to_ascii_lowercase());
        }
    }
    out
}

#[derive(Debug, Clone, PartialEq)]
pub struct Req {
    pub name: String,
    pub extras: Vec<String>,
    /// `extra == "x"` in the marker: only needed with that extra.
    pub only_with_extra: Option<String>,
}

/// `httpx[http2]<0.29,>=0.26; extra == 'dev'` -> name, extras, gate.
pub fn parse_req(s: &str) -> Option<Req> {
    let (spec, marker) = match s.split_once(';') {
        Some((a, b)) => (a, Some(b)),
        None => (s, None),
    };
    let spec = spec.trim();
    let end = spec
        .find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')))
        .unwrap_or(spec.len());
    let name = normalize(&spec[..end]);
    if name.is_empty() {
        return None;
    }
    let rest = spec[end..].trim_start();
    let extras = match rest.strip_prefix('[').and_then(|r| r.split_once(']')) {
        Some((inner, _)) => inner
            .split(',')
            .map(normalize)
            .filter(|e| !e.is_empty())
            .collect(),
        None => Vec::new(),
    };
    let only_with_extra = marker.and_then(|m| {
        let i = m.find("extra")?;
        let after = m[i + 5..].trim_start().strip_prefix("==")?.trim_start();
        let q = after.chars().next()?;
        if q != '"' && q != '\'' {
            return None;
        }
        let v = after[1..].split(q).next()?;
        Some(normalize(v))
    });
    Some(Req {
        name,
        extras,
        only_with_extra,
    })
}

#[derive(Debug, Clone)]
pub struct Dist {
    pub name: String,
    pub version: String,
    pub requires: Vec<Req>,
    pub requested: bool,
    pub location: String,
}

/// One Python environment as `pip inspect` sees it.
#[derive(Debug, Clone)]
pub struct PyEnv {
    pub python: PathBuf,
    pub dists: BTreeMap<String, Dist>,
}

impl PyEnv {
    pub fn from_inspect(python: PathBuf, json: &serde_json::Value) -> PyEnv {
        let mut dists = BTreeMap::new();
        for item in json["installed"].as_array().into_iter().flatten() {
            let md = &item["metadata"];
            let Some(name) = md["name"].as_str() else {
                continue;
            };
            let requires = md["requires_dist"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|r| r.as_str().and_then(parse_req))
                .collect();
            // The first one on sys.path is the one Python imports.
            dists.entry(normalize(name)).or_insert(Dist {
                name: name.to_string(),
                version: md["version"].as_str().unwrap_or("").to_string(),
                requires,
                requested: item["requested"].as_bool().unwrap_or(false),
                location: item["metadata_location"].as_str().unwrap_or("").to_string(),
            });
        }
        // The probe says which Python really ran (`py.exe` is a launcher).
        let python = json["python"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .unwrap_or(python);
        PyEnv { python, dists }
    }
}

/// What can be removed from one environment.
#[derive(Debug, Clone, Default)]
pub struct Plan {
    pub python: PathBuf,
    /// (name, version), safe to uninstall.
    pub remove: Vec<(String, String)>,
    /// (name, why it stays).
    pub kept: Vec<(String, String)>,
    /// The old Python agent itself is still installed (its version): it needs them.
    pub old_agent: Option<String>,
}

pub fn plan(env: &PyEnv) -> Plan {
    // Everything the old agent pulled in that is installed, with the extras
    // each was asked with (httpx[http2] brings h2).
    let mut extras_of: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut queue: Vec<(String, Vec<String>)> =
        ROOTS.iter().map(|r| (r.to_string(), Vec::new())).collect();
    while let Some((name, extras)) = queue.pop() {
        let Some(d) = env.dists.get(&name) else {
            continue;
        };
        // First visit: the plain requirements; any visit: those of extras
        // not seen before.
        let first = !extras_of.contains_key(&name);
        let set = extras_of.entry(name.clone()).or_default();
        let new_extras: Vec<String> = extras
            .into_iter()
            .filter(|e| set.insert(e.clone()))
            .collect();
        for r in &d.requires {
            let wanted = match &r.only_with_extra {
                None => first,
                Some(e) => new_extras.contains(e),
            };
            if wanted && env.dists.contains_key(&r.name) {
                queue.push((r.name.clone(), r.extras.clone()));
            }
        }
    }
    let closure: BTreeSet<String> = extras_of.into_keys().collect();

    // Who requires whom, counting every requirement (extras too: keeping
    // too much is fine, removing what something needs is not).
    let mut required_by: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for (n, d) in &env.dists {
        for r in &d.requires {
            if &r.name != n {
                required_by
                    .entry(r.name.as_str())
                    .or_default()
                    .insert(n.as_str());
            }
        }
    }

    let mut p = Plan {
        python: env.python.clone(),
        ..Default::default()
    };
    if let Some(agent) = env.dists.get("cc-telemetry") {
        if agent.requires.iter().any(|r| r.name == "supabase") {
            p.old_agent = Some(agent.version.clone());
        }
    }

    let mut set: BTreeSet<&str> = BTreeSet::new();
    let mut why: BTreeMap<&str, String> = BTreeMap::new();
    for n in &closure {
        let d = &env.dists[n];
        if NEVER.contains(&n.as_str()) {
            why.insert(n, "pip's own".into());
        } else if d.requested {
            why.insert(n, "installed on purpose".into());
        } else {
            set.insert(n);
        }
    }
    loop {
        let drop: Vec<(&str, Vec<&str>)> = set
            .iter()
            .filter_map(|n| {
                let outside: Vec<&str> = required_by
                    .get(n)
                    .into_iter()
                    .flatten()
                    .filter(|q| !set.contains(*q))
                    .copied()
                    .collect();
                (!outside.is_empty()).then_some((*n, outside))
            })
            .collect();
        if drop.is_empty() {
            break;
        }
        for (n, outside) in drop {
            set.remove(n);
            let names: Vec<String> = outside
                .iter()
                .map(|q| env.dists.get(*q).map_or(q.to_string(), |d| d.name.clone()))
                .collect();
            let more = match names.len() {
                0..=3 => String::new(),
                k => format!(" and {} more", k - 3),
            };
            why.insert(
                n,
                format!("needed by {}{more}", names[..names.len().min(3)].join(", ")),
            );
        }
    }
    p.remove = set
        .iter()
        .map(|n| {
            let d = &env.dists[*n];
            (d.name.clone(), d.version.clone())
        })
        .collect();
    p.kept = why
        .into_iter()
        .map(|(n, w)| (env.dists[n].name.clone(), w))
        .collect();
    p
}

/// The installed distributions in the shape of `pip inspect`, read with the
/// standard library only: three times faster than importing pip. `-P`
/// keeps the current folder off sys.path.
const PROBE: &str = r#"import json, sys, importlib.metadata as m
out = []
for d in m.distributions():
    try:
        n = d.metadata["Name"]
    except Exception:
        continue
    if n:
        out.append({"metadata": {"name": n, "version": d.version, "requires_dist": d.requires or []},
                    "requested": d.read_text("REQUESTED") is not None,
                    "metadata_location": str(getattr(d, "_path", ""))})
json.dump({"python": sys.executable, "installed": out}, sys.stdout)
"#;

fn run_json(python: &Path, args: &[&str]) -> Result<serde_json::Value, String> {
    let mut c = Command::new(python);
    c.args(args)
        .env("PYTHONIOENCODING", "utf-8")
        .env("PYTHONUTF8", "1")
        .env("PIP_DISABLE_PIP_VERSION_CHECK", "1")
        .stdin(Stdio::null())
        .stderr(Stdio::piped());
    // Not the shared temp folder: another user could plant a module there.
    crate::util::python_private_cwd(&mut c);
    crate::util::no_window(&mut c);
    let o = c
        .output()
        .map_err(|e| format!("{}: {e}", python.display()))?;
    if !o.status.success() {
        let err = String::from_utf8_lossy(&o.stderr);
        return Err(format!(
            "{}: {}",
            python.display(),
            err.trim().lines().last().unwrap_or("failed")
        ));
    }
    serde_json::from_slice(&o.stdout).map_err(|e| format!("{}: {e}", python.display()))
}

/// What is installed for `python`: the probe, else `python -m pip inspect`
/// (Pythons older than 3.11 have no `-P`).
pub fn inspect(python: &Path) -> Result<PyEnv, String> {
    let v = run_json(python, &["-P", "-c", PROBE])
        .or_else(|_| run_json(python, &["-P", "-m", "pip", "inspect"]))
        .or_else(|_| run_json(python, &["-m", "pip", "inspect"]))?;
    Ok(PyEnv::from_inspect(python.to_path_buf(), &v))
}

/// The Python a command runs, if it is one (`pythonw` -> `python`, which has
/// a stdout for pip).
pub fn python_of_command(command: &str) -> Option<PathBuf> {
    let exe = crate::claude_settings::command_exe(command);
    let p = PathBuf::from(&exe);
    let stem = p.file_stem()?.to_string_lossy().to_ascii_lowercase();
    if !stem.starts_with("python") {
        return None;
    }
    if let Some(version) = stem.strip_prefix("pythonw") {
        let ext = p
            .extension()
            .map(|e| format!(".{}", e.to_string_lossy()))
            .unwrap_or_default();
        let name = format!("python{version}{ext}");
        let alt = p.with_file_name(name);
        if alt.exists() || !p.exists() {
            return Some(alt);
        }
    }
    Some(p)
}

/// Pythons that may hold the old agent's packages: those `hints` name (old
/// commands), the one next to this program (wheel install), then PATH.
/// The flag says whether an old command named it.
pub fn python_candidates(hints: &[String]) -> Vec<(PathBuf, bool)> {
    // `C:/Python313/python.exe` (from a hook) is `C:\Python313\python.exe`.
    let key = |p: &Path| {
        let s = p.to_string_lossy().into_owned();
        if cfg!(windows) {
            s.replace('/', "\\").to_lowercase()
        } else {
            s
        }
    };
    let mut out: Vec<(PathBuf, bool)> = Vec::new();
    for h in hints {
        if let Some(p) = python_of_command(h).filter(|p| p.is_file()) {
            if !out.iter().any(|(q, _)| key(q) == key(&p)) {
                out.push((p, true));
            }
        }
    }
    let mut push = |p: PathBuf| {
        if !out.iter().any(|(q, _)| key(q) == key(&p)) {
            out.push((p, false));
        }
    };
    let exe = crate::util::current_exe();
    let py = if cfg!(windows) {
        "python.exe"
    } else {
        "python3"
    };
    if let Some(dir) = exe.parent() {
        // venv: bin/ or Scripts/ holds python; a Windows install: Scripts/..
        for cand in [dir.join(py), dir.join("..").join(py)] {
            if cand.is_file() {
                push(cand);
            }
        }
    }
    for name in if cfg!(windows) {
        &["python.exe"][..]
    } else {
        &["python3", "python"][..]
    } {
        if let Some(p) = which(name) {
            push(p);
        }
    }
    // The launcher only when nothing else turned up (it starts one of those).
    if cfg!(windows) && out.is_empty() {
        if let Some(p) = which("py.exe") {
            out.push((p, false));
        }
    }
    out
}

fn which(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|d| d.join(name))
        // The Microsoft Store stub is not a Python.
        .find(|p| p.is_file() && !p.to_string_lossy().contains("WindowsApps"))
}

/// One plan per environment that still has any of the old agent's packages.
/// Only environments with a sign of the old agent count (an old command
/// named that Python, or `cc-telemetry` / `nodejs-wheel-binaries` is
/// installed there), so someone else's httpx is never touched.
pub fn find(hints: &[String]) -> (Vec<Plan>, Vec<String>) {
    let mut plans = Vec::new();
    let mut errors = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for (py, hinted) in python_candidates(hints) {
        match inspect(&py) {
            Ok(env) => {
                let ours = hinted
                    || env.dists.contains_key("cc-telemetry")
                    || env.dists.contains_key("nodejs-wheel-binaries");
                if !ours {
                    continue;
                }
                let Some(loc) = ROOTS
                    .iter()
                    .chain(["cc-telemetry"].iter())
                    .find_map(|r| env.dists.get(*r))
                    .map(|d| d.location.clone())
                else {
                    continue;
                };
                if seen.insert(loc) {
                    let p = plan(&env);
                    if !p.remove.is_empty() || p.old_agent.is_some() {
                        plans.push(p);
                    }
                }
            }
            Err(e) => errors.push(e),
        }
    }
    (plans, errors)
}

/// `python -m pip uninstall -y <names>`.
pub fn uninstall(plan: &Plan) -> Result<(), String> {
    if plan.remove.is_empty() {
        return Ok(());
    }
    let mut c = Command::new(&plan.python);
    c.args(["-m", "pip", "uninstall", "-y"])
        .args(plan.remove.iter().map(|(n, _)| n))
        .env("PYTHONIOENCODING", "utf-8")
        .env("PIP_DISABLE_PIP_VERSION_CHECK", "1")
        .stdin(Stdio::null());
    crate::util::python_private_cwd(&mut c);
    crate::util::no_window(&mut c);
    let o = c.output().map_err(|e| e.to_string())?;
    if o.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&o.stderr).trim().to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_requirements() {
        let r = parse_req("httpx[http2]<0.29,>=0.26").unwrap();
        assert_eq!(r.name, "httpx");
        assert_eq!(r.extras, ["http2"]);
        assert_eq!(r.only_with_extra, None);
        let r = parse_req("h2<5,>=3; extra == 'http2'").unwrap();
        assert_eq!(r.only_with_extra.as_deref(), Some("http2"));
        let r = parse_req(
            "brotli; (platform_python_implementation == 'CPython') and extra == \"brotli\"",
        )
        .unwrap();
        assert_eq!(r.only_with_extra.as_deref(), Some("brotli"));
        let r = parse_req("pywin32>=310; sys_platform == 'win32'").unwrap();
        assert_eq!(r.only_with_extra, None);
        assert_eq!(normalize("Typing_Extensions"), "typing-extensions");
        assert_eq!(normalize("zope.interface"), "zope-interface");
    }

    fn dist(name: &str, requires: &[&str], requested: bool) -> serde_json::Value {
        json!({"metadata": {"name": name, "version": "1.0", "requires_dist": requires},
               "requested": requested, "metadata_location": format!("/site/{name}.dist-info")})
    }

    #[test]
    fn plans_only_what_nothing_else_needs() {
        let inspect = json!({"installed": [
            dist("supabase", &["httpx[http2]>=0.26", "postgrest"], false),
            dist("httpx", &["anyio", "certifi", "h2<5; extra == 'http2'", "rich; extra == 'cli'"], false),
            dist("h2", &[], false),
            dist("rich", &[], false),
            dist("postgrest", &["pydantic"], false),
            dist("pydantic", &["typing-extensions"], false),
            dist("typing_extensions", &[], false),
            dist("anyio", &["idna"], false),
            dist("idna", &[], false),
            dist("certifi", &[], false),
            dist("click", &[], true),
            dist("requests", &["certifi", "idna"], true),
            dist("my-tool", &["pydantic>=2"], false),
        ]});
        let env = PyEnv::from_inspect(PathBuf::from("python"), &inspect);
        let p = plan(&env);
        let names: Vec<&str> = p.remove.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["anyio", "h2", "httpx", "postgrest", "supabase"]);
        let kept: BTreeMap<_, _> = p.kept.iter().cloned().collect();
        assert_eq!(kept["click"], "installed on purpose");
        assert_eq!(kept["certifi"], "needed by requests");
        assert_eq!(kept["idna"], "needed by requests");
        assert_eq!(kept["pydantic"], "needed by my-tool");
        assert_eq!(kept["typing_extensions"], "needed by pydantic");
        // rich came only with httpx[cli], which nobody asked for.
        assert!(!kept.contains_key("rich") && !names.contains(&"rich"));
        assert_eq!(p.old_agent, None);
    }

    #[test]
    fn old_agent_keeps_everything() {
        let inspect = json!({"installed": [
            dist("cc-telemetry", &["httpx>=0.27", "supabase>=2.0", "pytest; extra == \"dev\""], true),
            dist("supabase", &["httpx"], false),
            dist("httpx", &[], false),
        ]});
        let p = plan(&PyEnv::from_inspect(PathBuf::from("python"), &inspect));
        assert!(p.remove.is_empty());
        assert_eq!(p.old_agent.as_deref(), Some("1.0"));
        assert_eq!(p.kept.len(), 2);
    }

    #[test]
    fn python_from_old_commands() {
        assert_eq!(
            python_of_command(
                "C:/NoSuch/Python313/pythonw.exe -m claude_telemetry.hook_sync --detach"
            ),
            Some(PathBuf::from("C:/NoSuch/Python313/python.exe"))
        );
        assert_eq!(
            python_of_command("\"/opt/my py/bin/python3\" -m claude_telemetry.daemon 15"),
            Some(PathBuf::from("/opt/my py/bin/python3"))
        );
        assert_eq!(
            python_of_command("/usr/local/bin/cc-telemetry statusline"),
            None
        );
    }
}
