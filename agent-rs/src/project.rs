//! Project names, exactly as the Python agent derives them (`collector.py`).
//!
//! Claude Code stores each project's transcripts in a folder named after the
//! working directory with separators replaced by `-`, e.g.
//! `C--Users-TestUser-Documents-my-project`.

/// `_session_id_to_project` from the Python agent.
///
/// Python lower-cases the whole string and slices by code point; only ASCII
/// lower-casing is used here so byte offsets stay valid. The two differ only for
/// non-ASCII letters whose lower case has a different length, which folder
/// names produced by Claude Code do not contain (it replaces them with `-`).
pub fn project_name(id: &str) -> String {
    if id.contains("paperclip-instances") {
        return "Paperclip".to_string();
    }
    let lower = id.to_ascii_lowercase();
    for prefix in ["documents-", "projects-", "repos-", "dev-", "code-"] {
        if let Some(idx) = lower.find(prefix) {
            return id[idx + prefix.len()..].to_string();
        }
    }
    let segments: Vec<&str> = id.split('-').collect();
    if segments.len() > 3 {
        return segments[3..].join("-");
    }
    id.to_string()
}

/// `_detect_subagent` from the Python agent.
pub fn is_subagent(session_id: &str) -> bool {
    session_id.contains("paperclip-instances-default-")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefix_rule() {
        assert_eq!(
            project_name("C--Users-TestUser-Documents-my-project"),
            "my-project"
        );
        assert_eq!(project_name("-home-testuser-projects-my-app"), "my-app");
        assert_eq!(project_name("C--Users-TestUser-repos-a-b"), "a-b");
        // The first matching prefix in list order wins, not the first in the string.
        assert_eq!(project_name("C--Users-TestUser-dev-x-Documents-y"), "y");
    }

    #[test]
    fn fallback_rule() {
        assert_eq!(project_name("C--Users-TestUser"), "TestUser");
        assert_eq!(project_name("C--"), "C--");
        assert_eq!(
            project_name("C--Users-TestUser-my-project"),
            "TestUser-my-project"
        );
        // A bare session UUID (what ccusage 20 reports as sessionId).
        assert_eq!(
            project_name("15b5619c-698e-48bd-84e0-885755716d4e"),
            "84e0-885755716d4e"
        );
    }

    #[test]
    fn paperclip() {
        assert_eq!(project_name("x-paperclip-instances-default-1"), "Paperclip");
        assert!(is_subagent("x-paperclip-instances-default-1"));
        assert!(!is_subagent("C--Users-TestUser-Documents-my-project"));
    }
}
