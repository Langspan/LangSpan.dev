//! What a session LangSpan woke may not do: push or land. If wake goes, this
//! file goes with its two callers in `push_route`.

use super::push_route::{PUSH_REFUSED, deny};
use super::{Reply, ShellCall};
use crate::hosts::wake::wake_id;

/// Why Git's hook refuses every push of a woken session.
pub(super) fn reason() -> Option<String> {
    wake_id().map(|wake_id| reason_for(&wake_id))
}

pub(super) fn check(call: &ShellCall) -> Option<Reply> {
    held(&wake_id()?, call)
}

/// A session the coordinator's wake started never pushes or lands (ADR
/// 0049): its work waits on its branch for the owner, whatever the host's
/// own settings allow. Nobody watches it, so its commands are held to a
/// blunter rule than the hook's own refusal of every push it makes.
fn held(wake_id: &str, call: &ShellCall) -> Option<Reply> {
    let mut words = call
        .command
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_'))
        .skip_while(|word| *word != "langspan");
    let lands = words.any(|word| matches!(word, "land" | "ship" | "integrate"));
    (lands || may_hide_a_push(&call.command)).then(|| {
        deny(
            reason_for(wake_id),
            "a woken session's push or landing, refused".into(),
        )
    })
}

fn reason_for(wake_id: &str) -> String {
    format!(
        "{PUSH_REFUSED} LangSpan woke this session (wake {wake_id}): it never pushes or lands, and a line with `git` that also holds `push`, `alias`, `$` or a backquote is refused too. Commit your work on branch langspan/wake/{wake_id}, with the message written out or in a file (`git commit -F FILE`); it waits there for the owner."
    )
}

/// The rule for a session nobody watches: a line that names Git and may push,
/// or holds text LangSpan cannot read, whatever the words are there for.
fn may_hide_a_push(command: &str) -> bool {
    let plain = command.replace("\\\n", "").replace(['"', '\'', '\\'], "");
    let hints = ["push", "send-pack", "alias", "$", "`"];
    plain.contains("git")
        && hints
            .iter()
            .any(|hint| plain.contains(hint) || command.contains(hint))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_woken_session_is_held_to_the_blunt_rule() {
        let held = |command: &str| {
            let call = ShellCall {
                command: command.into(),
                cwd: None,
            };
            held("w-1", &call).is_some()
        };
        for command in ["langspan land w", "langspan ship b", "git push"] {
            assert!(held(command), "{command}");
        }
        assert!(!held("langspan status w"));
    }

    #[test]
    fn nothing_that_may_push_runs_in_a_woken_session() {
        for command in [
            "git push",
            "g\"\"it p''ush",
            "git $p origin main",
            "git `echo x`",
            "git config alias.p x",
            "git send-pack x",
            "echo push | xargs git",
            "python3 -c 'os.system(\"git push\")'",
            "git commit -m \"$(cat m)\"",
        ] {
            assert!(may_hide_a_push(command), "{command}");
        }
        for command in ["git status", "git commit -F m", "cargo test", "echo $HOME"] {
            assert!(!may_hide_a_push(command), "{command}");
        }
    }
}
