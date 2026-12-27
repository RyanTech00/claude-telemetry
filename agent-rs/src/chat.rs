//! The Insights chat: questions typed in the dashboard, answered by the Claude
//! Code installed on this computer, with the plan signed in here.
//!
//! Only on the machine the dashboard's owner chose for it. The daemon looks for
//! a question (`POST /api/agent-chat`, signed with the machine's own key), hands
//! its text to `claude -p` and sends back what it replied. Claude Code runs with
//! no tools, no MCP servers and none of this computer's settings, in an empty
//! folder: it can only read the text of the question and write an answer.
//!
//! Turn it off with `"features": {"insights_chat": false}` in the agent config.

use crate::config::{self, Config};
use crate::{http, logging, util};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Between looks: while someone has the chat open, while this machine answers,
/// and while it doesn't.
const FAST_S: u64 = 4;
const NORMAL_S: u64 = 60;
const OFF_S: u64 = 120;
/// A dashboard older than the chat.
const NO_CHAT_S: u64 = 3600;

const TIMEOUT: Duration = Duration::from_secs(150);
const MAX_ANSWER: usize = 20_000;

/// Everything the question needs is in its text; nothing else is available.
const CLAUDE_ARGS: &[&str] = &[
    "-p",
    "--safe-mode",
    "--tools",
    "",
    "--strict-mcp-config",
    "--model",
    "opus",
    "--effort",
    "low",
    "--output-format",
    "json",
    "--system-prompt",
    "You answer questions about Claude Code usage figures.",
];

pub fn enabled(config: &Config) -> bool {
    config.feature_on("insights_chat", true)
}

#[derive(Debug, PartialEq, Eq)]
struct Poll {
    wait_s: u64,
    question: Option<(String, String)>,
}

/// What the dashboard answered to "any question?".
fn read_poll(status: u16, body: Option<&Value>) -> Poll {
    let idle = |wait_s| Poll {
        wait_s,
        question: None,
    };
    if status == 404 || status == 405 {
        return idle(NO_CHAT_S);
    }
    let Some(b) = body.filter(|_| status == 200) else {
        return idle(OFF_S);
    };
    // A dashboard without this route may answer with its page or anything else.
    match b.get("enabled").and_then(Value::as_bool) {
        None => return idle(NO_CHAT_S),
        Some(false) => return idle(OFF_S),
        Some(true) => {}
    }
    let q = b.get("question");
    let text = |k: &str| {
        q.and_then(|q| q.get(k))
            .and_then(Value::as_str)
            .map(str::to_string)
    };
    let fast = b.get("fast").and_then(Value::as_bool) == Some(true);
    Poll {
        wait_s: if fast { FAST_S } else { NORMAL_S },
        question: text("id").zip(text("prompt")),
    }
}

/// The loop, on its own thread of the daemon. Never returns.
pub fn run() {
    // The first sync goes first.
    std::thread::sleep(Duration::from_secs(20));
    let mut endpoint: Option<String> = None;
    loop {
        let wait = match config::load() {
            Ok(c) if enabled(&c) => {
                if endpoint.is_none() {
                    endpoint = crate::alerts_check::dashboard_url(&c)
                        .as_deref()
                        .and_then(crate::supabase::dashboard_origin)
                        .map(|o| format!("{o}/api/agent-chat"));
                }
                match endpoint.clone() {
                    Some(url) => step(&c, &url).unwrap_or_else(|e| {
                        logging::debug(&format!("Insights chat: {e}"));
                        endpoint = None; // the dashboard may have moved
                        NORMAL_S
                    }),
                    None => NO_CHAT_S,
                }
            }
            _ => OFF_S,
        };
        std::thread::sleep(Duration::from_secs(wait));
    }
}

/// One look for a question, and its answer. Seconds until the next one.
fn step(c: &Config, url: &str) -> Result<u64, String> {
    let (id, key) = (c.machine_id()?, c.str("api_key").ok_or("no machine key")?);
    let post = |body: &Value| {
        http::request(
            "POST",
            url,
            &[("X-Machine-Id", id), ("X-Api-Key", key)],
            Some(body),
        )
    };
    let r = post(&json!({"action": "poll"}))?;
    let poll = read_poll(r.status, r.json().as_ref());
    if let Some((question, prompt)) = poll.question {
        logging::info("Insights chat: answering a question");
        let answer = match find_claude() {
            Some(exe) => ask(&exe, &prompt, TIMEOUT),
            None => Err("Claude Code isn't installed on this computer.".into()),
        };
        let body = match answer {
            Ok(text) => json!({"action": "answer", "id": question, "text": text}),
            Err(e) => {
                logging::warn(&format!("Insights chat: {e}"));
                json!({"action": "answer", "id": question, "error": e})
            }
        };
        let r = post(&body)?;
        if !r.ok() {
            return Err(format!("the answer was not taken (HTTP {})", r.status));
        }
    }
    Ok(poll.wait_s)
}

/// Claude Code's program: on PATH, or where its installers put it (a service
/// often starts with a short PATH).
fn find_claude() -> Option<PathBuf> {
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    let home = config::home_dir();
    dirs.push(home.join(".local").join("bin"));
    dirs.push(home.join(".claude").join("local"));
    if let Some(d) = std::env::var_os("APPDATA").filter(|_| cfg!(windows)) {
        dirs.push(PathBuf::from(d).join("npm"));
    }
    if !cfg!(windows) {
        dirs.push("/usr/local/bin".into());
        dirs.push("/opt/homebrew/bin".into());
    }
    dirs.iter().find_map(|d| claude_in(d))
}

fn claude_in(dir: &Path) -> Option<PathBuf> {
    if !dir.is_absolute() {
        return None; // never one from the folder we happen to be in
    }
    if !cfg!(windows) {
        return Some(dir.join("claude")).filter(|p| p.is_file());
    }
    // npm puts a script there; the program it starts is next to it.
    let npm = dir.join("node_modules/@anthropic-ai/claude-code/bin/claude.exe");
    [dir.join("claude.exe"), npm]
        .into_iter()
        .find(|p| p.is_file())
}

/// Ask Claude Code, with the prompt on its standard input.
fn ask(exe: &Path, prompt: &str, timeout: Duration) -> Result<String, String> {
    // Its own folder, so this shows as its own project in the usage.
    let cwd = config::config_dir().join("insights-chat");
    util::create_private_dir_all(&cwd).map_err(|e| format!("Could not make its folder: {e}"))?;
    let mut c = Command::new(exe);
    c.args(CLAUDE_ARGS)
        .current_dir(&cwd)
        // The plan signed in here pays, never an API key from the environment.
        .env_remove("ANTHROPIC_API_KEY")
        .env_remove("ANTHROPIC_AUTH_TOKEN")
        .env_remove("CLAUDECODE")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    util::no_window(&mut c);
    let mut child = c
        .spawn()
        .map_err(|e| format!("Claude Code did not start: {e}"))?;
    let mut stdin = child.stdin.take().ok_or("no input")?;
    let mut stdout = child.stdout.take().ok_or("no output")?;
    let prompt = prompt.to_string();
    std::thread::spawn(move || {
        let _ = stdin.write_all(prompt.as_bytes());
    });
    let reader = std::thread::spawn(move || {
        let mut s = Vec::new();
        let _ = stdout.read_to_end(&mut s);
        String::from_utf8_lossy(&s).into_owned()
    });
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if start.elapsed() < timeout => std::thread::sleep(Duration::from_millis(100)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("Claude Code took too long to answer.".into());
            }
        }
    }
    read_result(&reader.join().unwrap_or_default())
}

/// The reply in `claude -p --output-format json`.
fn read_result(stdout: &str) -> Result<String, String> {
    let Ok(v) = serde_json::from_str::<Value>(stdout.trim()) else {
        return Err("Claude Code gave no answer. Update it on this computer (claude update) and check that it is signed in.".into());
    };
    let text = v
        .get("result")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    if v.get("is_error").and_then(Value::as_bool) != Some(false) || text.is_empty() {
        let why: String = text.chars().take(200).collect();
        return Err(if why.is_empty() {
            "Claude Code gave no answer.".into()
        } else {
            format!("Claude Code said: {why}")
        });
    }
    Ok(text.chars().take(MAX_ANSWER).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn polls_fast_only_while_the_chat_is_open() {
        let p = |status, v: Value| read_poll(status, Some(&v));
        assert_eq!(p(200, json!({"enabled": false})).wait_s, OFF_S);
        assert_eq!(
            p(
                200,
                json!({"enabled": true, "fast": false, "question": null})
            ),
            Poll {
                wait_s: NORMAL_S,
                question: None
            }
        );
        assert_eq!(
            p(
                200,
                json!({"enabled": true, "fast": true, "question": {"id": "q", "prompt": "why?"}})
            ),
            Poll {
                wait_s: FAST_S,
                question: Some(("q".into(), "why?".into()))
            }
        );
        // An older dashboard, or one that is down.
        assert_eq!(read_poll(404, None).wait_s, NO_CHAT_S);
        assert_eq!(read_poll(200, None).wait_s, OFF_S);
        assert_eq!(p(200, json!({"other": 1})).wait_s, NO_CHAT_S);
        assert_eq!(read_poll(502, None).wait_s, OFF_S);
    }

    #[test]
    fn claude_runs_without_tools() {
        let i = CLAUDE_ARGS.iter().position(|a| *a == "--tools").unwrap();
        assert_eq!(CLAUDE_ARGS[i + 1], "");
        assert!(CLAUDE_ARGS.contains(&"--safe-mode"));
        assert!(CLAUDE_ARGS.contains(&"--strict-mcp-config"));
        assert!(!CLAUDE_ARGS.iter().any(|a| a.contains("dangerously")));
    }

    #[test]
    fn reads_the_reply_or_says_why_not() {
        assert_eq!(
            read_result(r#"{"is_error":false,"result":" hi "}"#).unwrap(),
            "hi"
        );
        let e = read_result(r#"{"is_error":true,"result":"Not logged in"}"#).unwrap_err();
        assert_eq!(e, "Claude Code said: Not logged in");
        assert!(read_result("error: unknown option '--safe-mode'").is_err());
        assert!(read_result(r#"{"is_error":false,"result":""}"#).is_err());
    }

    #[test]
    fn never_from_a_relative_folder() {
        assert_eq!(claude_in(Path::new(".")), None);
        assert_eq!(claude_in(Path::new("bin")), None);
    }

    /// By hand, against a local dashboard, with the real Claude Code:
    /// `CHAT_URL=http://127.0.0.1:5204/api/agent-chat cargo test chat_for_real -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn chat_for_real() {
        let url = std::env::var("CHAT_URL").unwrap();
        let c = Config::parse(
            r#"{"machine_id":"11111111-2222-4333-8444-555555555550","api_key":"demo-key"}"#,
        )
        .unwrap();
        let end = Instant::now() + Duration::from_secs(240);
        while Instant::now() < end {
            println!("{:?}", step(&c, &url));
            std::thread::sleep(Duration::from_secs(2));
        }
    }

    #[test]
    fn can_be_turned_off() {
        let c = Config::parse(r#"{"machine_id":"m","features":{"insights_chat":false}}"#).unwrap();
        assert!(!enabled(&c));
        assert!(enabled(&Config::parse(r#"{"machine_id":"m"}"#).unwrap()));
    }
}
