//! Who sent a message from a shell: the session whose shell tool is running
//! the command, found from the run record the pre-tool hook wrote (issue #64).
//!
//! This names a sender; it does not authenticate one. Any local process that
//! can reach the owner-only socket can still send under any registered
//! session (ADR 0009).

use std::path::Path;

/// Where a message's sender came from, as recorded on the message.
const SHELL_HOOK: &str = "shell_hook";
/// The sender was typed with `--from` outside any session's shell tool.
const GIVEN: &str = "given";

/// The sender of a command run in `root`, and where that came from.
///
/// - One session is running the command through its shell tool: it is the
///   sender (`shell_hook`); `--from` may repeat it, never name another.
/// - Several are: `--from` must pick one of them.
/// - None (a terminal): `--from` as given, or the owner (`None`).
pub fn resolve(
    state_dir: &Path,
    root: &Path,
    from: Option<String>,
) -> Result<(Option<String>, Option<&'static str>), crate::Error> {
    let workspace = crate::shell::workspace_identity(root);
    let running = crate::shell::sending_sessions(state_dir, &workspace);
    decide(from, running.into_iter().collect())
}

fn decide(
    from: Option<String>,
    running: Vec<String>,
) -> Result<(Option<String>, Option<&'static str>), crate::Error> {
    match (from, running.as_slice()) {
        (from, []) => {
            let source = from.is_some().then_some(GIVEN);
            Ok((from, source))
        }
        (None, [only]) => Ok((Some(only.clone()), Some(SHELL_HOOK))),
        (None, several) => Err(format!(
            "sessions {} are running this command through their shell tools at once, so the sender is not clear; pass --from SESSION naming one of them",
            several.join(", ")
        )
        .into()),
        (Some(from), running) if running.contains(&from) => Ok((Some(from), Some(SHELL_HOOK))),
        (Some(from), running) => Err(format!(
            "sender_differs: --from names session {from}, but this command is running through the shell tool of {}; leave out --from to send as that session",
            running.join(", ")
        )
        .into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(ids: &[&str]) -> Vec<String> {
        ids.iter().map(|id| (*id).into()).collect()
    }

    #[test]
    fn the_running_session_is_the_sender_and_a_terminal_keeps_what_was_given() {
        assert_eq!(
            decide(None, ids(&["bob"])).unwrap(),
            (Some("bob".into()), Some(SHELL_HOOK))
        );
        assert_eq!(
            decide(Some("bob".into()), ids(&["bob"])).unwrap(),
            (Some("bob".into()), Some(SHELL_HOOK))
        );
        assert_eq!(decide(None, ids(&[])).unwrap(), (None, None));
        assert_eq!(
            decide(Some("amy".into()), ids(&[])).unwrap(),
            (Some("amy".into()), Some(GIVEN))
        );
    }

    #[test]
    fn another_session_or_an_unclear_one_is_refused_naming_them() {
        let other = decide(Some("amy".into()), ids(&["bob"]))
            .unwrap_err()
            .to_string();
        assert!(other.contains("sender_differs") && other.contains("amy") && other.contains("bob"));
        let several = decide(None, ids(&["amy", "bob"])).unwrap_err().to_string();
        assert!(several.contains("--from") && several.contains("amy, bob"));
        assert_eq!(
            decide(Some("amy".into()), ids(&["amy", "bob"])).unwrap().1,
            Some(SHELL_HOOK)
        );
    }
}
