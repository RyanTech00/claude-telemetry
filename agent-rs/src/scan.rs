//! Finding and reading Claude Code transcripts.
//!
//! Same folders and file order as ccusage 20.1.2 (`rust/crates/ccusage-cli/src/home.rs`,
//! `rust/adapters/claude/src/paths.rs`, `rust/adapters/common/src/walk.rs`).

use crate::dedupe::ResponseChains;
use crate::parse::{classify, Entry, Line};
use rayon::prelude::*;
use std::collections::HashSet;
use std::io::BufRead;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Where a transcript file sits below its `projects` folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileInfo {
    pub path: PathBuf,
    /// The encoded project folder name (`rel[0]`), used by the daily report.
    pub project: String,
    /// Session from the path: the file stem, or the folder above `subagents/`.
    pub path_session: Arc<str>,
    /// Project folder(s) above the session, joined with the OS separator.
    pub project_path: String,
}

fn home() -> PathBuf {
    for var in ["HOME", "USERPROFILE"] {
        if let Some(v) = std::env::var_os(var).filter(|v| !v.is_empty()) {
            return PathBuf::from(v);
        }
    }
    match (std::env::var_os("HOMEDRIVE"), std::env::var_os("HOMEPATH")) {
        (Some(d), Some(p)) => {
            let mut s = d;
            s.push(p);
            PathBuf::from(s)
        }
        _ => PathBuf::from("."),
    }
}

fn expand(dir: &str, home: &Path) -> PathBuf {
    if dir == "~" {
        home.to_path_buf()
    } else if let Some(rest) = dir.strip_prefix("~/").or_else(|| dir.strip_prefix("~\\")) {
        home.join(rest)
    } else {
        PathBuf::from(dir)
    }
}

/// The `projects` folders to read: `CLAUDE_CONFIG_DIR` (comma-separated) if
/// set, else `$XDG_CONFIG_HOME/claude` (or `~/.config/claude`) and `~/.claude`.
pub fn project_roots() -> Vec<PathBuf> {
    let home = home();
    let env = std::env::var("CLAUDE_CONFIG_DIR").unwrap_or_default();
    let listed: Vec<&str> = env
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    let mut dirs: Vec<PathBuf> = if listed.is_empty() {
        let xdg = std::env::var_os("XDG_CONFIG_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".config"));
        vec![xdg.join("claude"), home.join(".claude")]
    } else {
        let mut seen = HashSet::new();
        listed
            .into_iter()
            .map(|d| expand(d, &home))
            .map(|d| {
                if d.file_name().is_some_and(|n| n == "projects") && d.is_dir() {
                    d.parent().map(Path::to_path_buf).unwrap_or(d)
                } else {
                    d
                }
            })
            .filter(|d| seen.insert(std::fs::canonicalize(d).unwrap_or_else(|_| d.clone())))
            .collect()
    };
    dirs.retain(|d| d.join("projects").is_dir());
    dirs.into_iter().map(|d| d.join("projects")).collect()
}

fn walk(root: &Path, out: &mut Vec<PathBuf>) {
    let mut links = Vec::new();
    walk_dir(root, out, &mut links);
    let mut seen = HashSet::new();
    while let Some(link) = links.pop() {
        let Ok(real) = std::fs::canonicalize(&link) else {
            continue;
        };
        if !seen.insert(real) {
            continue;
        }
        if link.is_dir() {
            walk_dir(&link, out, &mut links);
        } else if is_jsonl(&link) {
            out.push(link);
        }
    }
}

fn walk_dir(dir: &Path, out: &mut Vec<PathBuf>, links: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in rd.flatten() {
        let Ok(ft) = entry.file_type() else { continue };
        let path = entry.path();
        if ft.is_symlink() {
            links.push(path);
        } else if ft.is_dir() {
            walk_dir(&path, out, links);
        } else if ft.is_file() && is_jsonl(&path) {
            out.push(path);
        }
    }
}

fn is_jsonl(p: &Path) -> bool {
    p.extension().is_some_and(|e| e == "jsonl")
}

/// Identity of a file below `root` (`paths.rs: file_identity`).
pub fn file_info(root: &Path, path: &Path) -> Option<FileInfo> {
    let rel: Vec<String> = path
        .strip_prefix(root)
        .ok()?
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    if rel.is_empty() {
        return None;
    }
    let project = if rel[0].trim().is_empty() {
        "unknown".to_string()
    } else {
        rel[0].clone()
    };
    let sep = std::path::MAIN_SEPARATOR_STR;
    let n = rel.len();
    let stem = |s: &str| s.strip_suffix(".jsonl").unwrap_or(s).to_string();
    let (session, project_path) =
        if n == 2 && rel[1].ends_with(".jsonl") && !stem(&rel[1]).is_empty() {
            (stem(&rel[1]), rel[0].clone())
        } else if let Some(i) = (2..n.saturating_sub(1)).find(|&i| rel[i] == "subagents") {
            let pp = rel[..i - 1].join(sep);
            (
                rel[i - 1].clone(),
                if pp.is_empty() {
                    "Unknown Project".into()
                } else {
                    pp
                },
            )
        } else {
            let s = if n >= 2 {
                rel[n - 2].clone()
            } else {
                "unknown".into()
            };
            let pp = if n > 2 {
                rel[..n - 2].join(sep)
            } else {
                "Unknown Project".into()
            };
            (if s.is_empty() { "unknown".into() } else { s }, pp)
        };
    Some(FileInfo {
        path: path.to_path_buf(),
        project,
        path_session: Arc::from(session),
        project_path,
    })
}

/// All transcript files, sorted by full path, each attributed to the deepest
/// root containing it.
pub fn discover(roots: &[PathBuf]) -> Vec<FileInfo> {
    let mut paths = Vec::new();
    for root in roots {
        walk(root, &mut paths);
    }
    paths.sort_by(|a, b| a.as_os_str().cmp(b.as_os_str()));
    paths.dedup();
    paths
        .iter()
        .filter_map(|p| {
            let root = roots
                .iter()
                .filter(|r| p.starts_with(r))
                .max_by_key(|r| r.components().count())?;
            file_info(root, p)
        })
        .collect()
}

/// Parse one file's lines in order (`daily/read.rs: read_dedup_records`):
/// usage entries, with a response key for those without a `requestId`.
pub fn read_file(info: &FileInfo, index: u32) -> Vec<Entry> {
    let Ok(f) = std::fs::File::open(&info.path) else {
        return Vec::new();
    };
    let mut reader = std::io::BufReader::with_capacity(1 << 20, f);
    let mut line = Vec::with_capacity(1 << 16);
    let mut out = Vec::new();
    let mut chains = ResponseChains::new(info.path_session.clone());
    loop {
        line.clear();
        match reader.read_until(b'\n', &mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => read_line(&line, info, index, &mut chains, &mut out),
        }
    }
    out
}

fn read_line(
    line: &[u8],
    info: &FileInfo,
    index: u32,
    chains: &mut ResponseChains,
    out: &mut Vec<Entry>,
) {
    match classify(line, &info.path_session, index) {
        Line::NotUsage => chains.link(line, false),
        Line::Malformed => chains.link(line, true),
        Line::Skipped => {}
        Line::Usage(mut entries) => {
            let first = &entries[0];
            if let (None, Some(msg)) = (&first.req, &first.msg) {
                let resp = chains.response_key(line, &first.session, msg, &first.usage);
                for e in &mut entries {
                    e.resp = resp.clone();
                }
            }
            out.extend(entries);
        }
    }
}

/// Every entry of every file, in (file path, line) order. Files are read in parallel.
pub fn read_all(files: &[FileInfo]) -> Vec<Entry> {
    let per_file: Vec<Vec<Entry>> = files
        .par_iter()
        .enumerate()
        .map(|(i, f)| read_file(f, i as u32))
        .collect();
    per_file.into_iter().flatten().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(rel: &str) -> FileInfo {
        let root = PathBuf::from("projects-root");
        let mut p = root.clone();
        for part in rel.split('/') {
            p.push(part);
        }
        file_info(&root, &p).unwrap()
    }

    #[test]
    fn session_file() {
        let i = info("C--Users-TestUser-Documents-my-project/abc.jsonl");
        assert_eq!(i.project, "C--Users-TestUser-Documents-my-project");
        assert_eq!(&*i.path_session, "abc");
        assert_eq!(i.project_path, "C--Users-TestUser-Documents-my-project");
    }

    #[test]
    fn subagent_file_belongs_to_its_session() {
        let i = info("my-project/abc/subagents/agent-1.jsonl");
        assert_eq!(i.project, "my-project");
        assert_eq!(&*i.path_session, "abc");
        assert_eq!(i.project_path, "my-project");
    }

    #[test]
    fn other_nesting() {
        let i = info("my-project/x/y.jsonl");
        assert_eq!(&*i.path_session, "x");
        assert_eq!(i.project_path, "my-project");
    }
}
