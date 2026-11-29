//! Git trouble in a finished shell command (issue #83,
//! [ADR 0019](../../docs/adr/0019-person-facing-surfaces-and-usage-accounting.md)).
//!
//! The command's words say which Git commands it ran (`pull`, `merge`,
//! `rebase`, `cherry-pick`, `stash pop`, `push`, `revert`); Git's own result
//! lines say what happened. A conflict is a `CONFLICT (` line from a command
//! that did not succeed; a rejected push is a `! [rejected]` or
//! `! [remote rejected]` line from a push that did not succeed; a revert is
//! the summary line of the commit it made (`[main 1a2b3c4] Revert "…"`)
//! from a revert that did not fail. A host that gives no exit status (Codex)
//! leaves only Git's lines to go by. Git's lines are English; a translated
//! Git is not read. Only the start of the output is read, in memory, and
//! nothing of it is kept: the answer is a kind and a verb.

use super::git_commands::{Lexer, MAX_GIT_COMMAND_BYTES, Word, command_words, subcommand};
use langspan_core::{GitTrouble, GitTroubleKind, GitVerb};

/// How much of a command's output is read.
const MAX_TROUBLE_OUTPUT_BYTES: usize = 64 * 1024;

/// The trouble `command` met, from its exit status (`None` when the host
/// does not say) and its output. At most one per command: a conflict before
/// a rejected push before a revert.
pub(crate) fn git_trouble(command: &str, exit: Option<i32>, output: &str) -> Option<GitTrouble> {
    let verbs = trouble_verbs(command);
    if verbs.is_empty() {
        return None;
    }
    let mut end = output.len().min(MAX_TROUBLE_OUTPUT_BYTES);
    while !output.is_char_boundary(end) {
        end -= 1;
    }
    let output = output.get(..end).unwrap_or_default();
    let lines = || output.lines().map(str::trim);
    let succeeded = exit == Some(0);
    let failed = matches!(exit, Some(code) if code != 0);
    let conflicted = lines().any(|line| line.starts_with("CONFLICT ("));
    let pick = |kind, verb| Some(GitTrouble { kind, verb });
    if !succeeded
        && conflicted
        && let Some(verb) = verbs.iter().copied().find(|verb| *verb != GitVerb::Push)
    {
        return pick(GitTroubleKind::Conflict, verb);
    }
    if !succeeded
        && verbs.contains(&GitVerb::Push)
        && lines()
            .any(|line| line.starts_with("! [rejected]") || line.starts_with("! [remote rejected]"))
    {
        return pick(GitTroubleKind::RejectedPush, GitVerb::Push);
    }
    if !failed && !conflicted && verbs.contains(&GitVerb::Revert) && lines().any(reverted) {
        return pick(GitTroubleKind::Revert, GitVerb::Revert);
    }
    None
}

/// The Git commands of `command` that can meet trouble, in order. A command
/// too long or too unusual to read has none.
fn trouble_verbs(command: &str) -> Vec<GitVerb> {
    if command.len() > MAX_GIT_COMMAND_BYTES || !command.contains("git") {
        return Vec::new();
    }
    let Ok(segments) = Lexer::new(command).segments() else {
        return Vec::new();
    };
    segments
        .iter()
        .filter_map(|words| match command_words(words) {
            [first, rest @ ..] if first.text == "git" || first.text.ends_with("/git") => verb(rest),
            _ => None,
        })
        .collect()
}

/// The verb of one `git …` command, after the word `git`.
fn verb(words: &[Word]) -> Option<GitVerb> {
    Some(match subcommand(words)? {
        "pull" => GitVerb::Pull,
        "merge" => GitVerb::Merge,
        "rebase" => GitVerb::Rebase,
        "cherry-pick" => GitVerb::CherryPick,
        "push" => GitVerb::Push,
        "revert" => GitVerb::Revert,
        // `git stash pop`: the first word after `stash` that is no option.
        "stash" => {
            let pop = words
                .iter()
                .skip_while(|word| word.text != "stash")
                .skip(1)
                .find(|word| !word.text.starts_with('-'))
                .is_some_and(|word| word.text == "pop");
            return pop.then_some(GitVerb::StashPop);
        }
        _ => return None,
    })
}

/// Git's summary of the commit a revert made: `[BRANCH ABBREV] Revert …`.
fn reverted(line: &str) -> bool {
    line.strip_prefix('[')
        .and_then(|rest| rest.split_once("] "))
        .is_some_and(|(head, subject)| {
            subject.starts_with("Revert ")
                && head.rsplit(' ').next().is_some_and(|abbrev| {
                    abbrev.len() >= 4 && abbrev.bytes().all(|byte| byte.is_ascii_hexdigit())
                })
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    const MERGE_CONFLICT: &str = "Auto-merging f.txt\nCONFLICT (content): Merge conflict in f.txt\nAutomatic merge failed; fix conflicts and then commit the result.";
    const REJECTED: &str = "To ../remote.git\n ! [rejected]        main -> main (fetch first)\nerror: failed to push some refs to '../remote.git'\n";
    const REVERTED: &str =
        "[main 1a2b3c4] Revert \"mine\"\n 1 file changed, 1 insertion(+), 1 deletion(-)\n";

    fn kind(command: &str, exit: Option<i32>, output: &str) -> Option<(GitTroubleKind, GitVerb)> {
        git_trouble(command, exit, output).map(|trouble| (trouble.kind, trouble.verb))
    }

    #[test]
    fn a_conflict_needs_a_failed_command_and_a_conflict_line() {
        use GitTroubleKind::Conflict;
        let merge = Some((Conflict, GitVerb::Merge));
        assert_eq!(kind("git merge other", Some(1), MERGE_CONFLICT), merge);
        // Codex gives no status: Git's line is enough.
        assert_eq!(kind("git merge other", None, MERGE_CONFLICT), merge);
        assert_eq!(kind("git merge other", Some(0), MERGE_CONFLICT), None);
        assert_eq!(
            kind(
                "git merge other",
                Some(1),
                "fatal: not something we can merge"
            ),
            None
        );
        for (command, verb) in [
            ("git pull --rebase origin main", GitVerb::Pull),
            ("cd sub && git rebase main", GitVerb::Rebase),
            ("git -C repo cherry-pick abc123", GitVerb::CherryPick),
            ("git stash pop", GitVerb::StashPop),
            ("git stash --quiet pop", GitVerb::StashPop),
            ("git revert HEAD~1", GitVerb::Revert),
            (
                "git fetch && git push && git merge origin/main",
                GitVerb::Merge,
            ),
        ] {
            assert_eq!(
                kind(command, Some(1), MERGE_CONFLICT),
                Some((Conflict, verb)),
                "{command}"
            );
        }
        // Not a command that merges, whatever its output says.
        for command in [
            "git status",
            "git stash list",
            "git log",
            "cat CONFLICT.txt",
            "git stash",
        ] {
            assert_eq!(kind(command, Some(1), MERGE_CONFLICT), None, "{command}");
        }
    }

    #[test]
    fn a_rejected_push_needs_a_failed_push_and_a_rejection_line() {
        let rejected = Some((GitTroubleKind::RejectedPush, GitVerb::Push));
        assert_eq!(kind("git push origin main", Some(1), REJECTED), rejected);
        assert_eq!(kind("git push origin main", None, REJECTED), rejected);
        let declined = " ! [remote rejected] main -> main (pre-receive hook declined)\n";
        assert_eq!(kind("git push", Some(1), declined), rejected);
        assert_eq!(kind("git push origin main", Some(0), REJECTED), None);
        assert_eq!(
            kind(
                "git push origin main",
                Some(128),
                "fatal: could not read from remote repository"
            ),
            None
        );
        assert_eq!(kind("git pull", Some(1), REJECTED), None);
    }

    #[test]
    fn a_revert_needs_the_commit_it_made() {
        let revert = Some((GitTroubleKind::Revert, GitVerb::Revert));
        assert_eq!(
            kind("git revert --no-edit HEAD~1", Some(0), REVERTED),
            revert
        );
        assert_eq!(kind("git revert --no-edit HEAD~1", None, REVERTED), revert);
        let detached = "[detached HEAD 0f9e8d7] Revert \"x\"\n";
        assert_eq!(kind("git revert HEAD", Some(0), detached), revert);
        assert_eq!(kind("git revert --no-edit HEAD~1", Some(1), REVERTED), None);
        // `--no-commit` makes no commit, so there is no revert yet.
        assert_eq!(kind("git revert --no-commit HEAD", Some(0), ""), None);
        // A commit whose subject starts with Revert, made by another command.
        assert_eq!(kind("git commit -m 'Revert x'", Some(0), REVERTED), None);
    }

    #[test]
    fn a_successful_git_status_and_an_unreadable_command_meet_nothing() {
        assert_eq!(kind("git status", Some(0), "On branch main\n"), None);
        assert_eq!(
            kind("git merge 'unterminated", Some(1), MERGE_CONFLICT),
            None
        );
        let long = format!("git merge {}", "x".repeat(MAX_GIT_COMMAND_BYTES));
        assert_eq!(kind(&long, Some(1), MERGE_CONFLICT), None);
    }

    #[test]
    fn only_the_start_of_the_output_is_read() {
        let late = format!("{}\n{MERGE_CONFLICT}", "é".repeat(MAX_TROUBLE_OUTPUT_BYTES));
        assert_eq!(kind("git merge other", Some(1), &late), None);
        let early = format!("{MERGE_CONFLICT}\n{}", "é".repeat(MAX_TROUBLE_OUTPUT_BYTES));
        assert_eq!(
            kind("git merge other", Some(1), &early),
            Some((GitTroubleKind::Conflict, GitVerb::Merge))
        );
    }
}
