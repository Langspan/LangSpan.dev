//! Issues #1316, #1336 and #1472: which commands run a push and which only
//! hold the words. Loaded by `hosts_hooks.rs` into the library's tests, as the
//! reader is private to the crate.

use crate::hook::hosts_support;
use crate::shell::{git_pushes, may_hide_a_push};
use proptest::prelude::*;

fn config() -> ProptestConfig {
    hosts_support::config(
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/proptest-regressions/properties/hosts_push.txt"
        ),
        256,
    )
}

/// Prose that holds each of `named` as a word, among words and shell
/// punctuation that mean nothing inside single quotes.
fn prose(named: &'static [&'static str]) -> impl Strategy<Value = String> {
    let other = prop::sample::select(
        &[
            "then", "refused", "origin", "main", "sh", "run", "`x`", "$HOME", "$(x)", "&&", ";",
            "|", "#", "-c", "*", "(or", "not)",
        ][..],
    );
    prop::collection::vec(other, 1..6)
        .prop_flat_map(move |others| {
            let words: Vec<&str> = others.into_iter().chain(named.iter().copied()).collect();
            Just(words).prop_shuffle()
        })
        .prop_map(|words| words.join(" "))
}

/// A push among other text, as a shell would run it.
fn push_text() -> impl Strategy<Value = String> {
    (
        prop::sample::select(&["", "true; ", "cd x && "][..]),
        "[a-z]{1,6}",
        prop::sample::select(&["", " --tags", " | cat"][..]),
    )
        .prop_map(|(before, remote, after)| format!("{before}git push {remote}{after}"))
}

/// A file path whose name holds both words, joined by any separator.
fn named_file() -> impl Strategy<Value = String> {
    (
        prop::sample::select(&["", "src/", "docs/a/", "./"][..]),
        prop::sample::select(&["git", "names_git", "a-git"][..]),
        prop::sample::select(&["_", "-", ".", "/", "_x_"][..]),
        prop::sample::select(&[".rs", ".md", "", "_notes.txt"][..]),
    )
        .prop_map(|(dir, git, join, end)| format!("{dir}{git}{join}push{end}"))
}

fn line_range() -> impl Strategy<Value = String> {
    (
        1_u32..900,
        prop::option::of(prop_oneof!["[1-9][0-9]{0,2}", Just("$".to_owned())]),
    )
        .prop_map(|(from, to)| match to {
            Some(to) => format!("{from},{to}p"),
            None => format!("{from}p"),
        })
}

proptest! {
    #![proptest_config(config())]

    /// Issue #1316: literal text a command prints, stores or sends is data,
    /// whatever it says and whatever else in the command is expanded.
    #[test]
    fn text_a_command_only_carries_runs_no_push(
        text in prose(&["git", "push"]),
        carrier in 0_usize..8,
    ) {
        let command = match carrier {
            0 => format!("echo '{text}'"),
            1 => format!("printf '%s\\n' '{text}' > \"$OUT\""),
            2 => format!("codex exec --cd \"$DIR\" '{text}'"),
            3 => format!("gh issue create --title '{text}' --body-file \"$BODY\""),
            4 => format!("cat > notes.md <<'END'\n{text}\nEND"),
            5 => format!("cat <<'END' | tee \"$OUT\"\n{text}\nEND"),
            6 => format!("git commit -F - <<'END'\n{text}\nEND"),
            _ => format!("notify --to lead '{text}'; echo done"),
        };
        prop_assert!(git_pushes(&command).is_empty() && !may_hide_a_push(&command), "{}", command);
    }

    /// The other half of #1316: the same words are a push where a shell runs
    /// them, as its argument or its heredoc.
    #[test]
    fn literal_text_a_shell_runs_is_seen(text in push_text(), runner in 0_usize..4) {
        let command = match runner {
            0 => format!("builtin eval '{text}'"),
            1 => format!("sh -c '{text}'"),
            2 => format!("eval '{text}'"),
            _ => format!("bash <<'END'\n{text}\nEND"),
        };
        prop_assert!(!git_pushes(&command).is_empty(), "{command} was not seen");
    }

    /// The other half of #1316: a woken session is refused the same words
    /// where a shell runs them, through its input or one of its builtins.
    #[test]
    fn text_a_shell_runs_is_refused_when_woken(text in push_text(), runner in 0_usize..8) {
        let command = match runner {
            0 => format!("(echo '{text}') | sh"),
            1 => format!("source <(echo '{text}')"),
            2 => format!(". <(echo '{text}')"),
            3 => format!("builtin eval '{text}'"),
            4 => format!("echo '{text}' | bash"),
            5 => format!("sh -c '{text}'"),
            6 => format!("eval '{text}'"),
            _ => format!("bash <<'END'\n{text}\nEND"),
        };
        prop_assert!(!git_pushes(&command).is_empty() || may_hide_a_push(&command), "{command} was not refused");
    }

    /// Issue #1336: reading files runs no push, whatever they are called.
    #[test]
    fn reading_a_file_named_for_a_push_runs_none(
        files in prop::collection::vec(named_file(), 1..4),
        range in line_range(),
        reader in prop_oneof![2 => Just(0_usize), 1 => 1_usize..6],
    ) {
        let files = files.join(" ");
        let command = match reader {
            0 => format!("sed -n '{range}' {files}"),
            1 => format!("nl -ba {files} | head -40"),
            2 => format!("rg -n 'git_push' {files}"),
            3 => format!("grep -rn names_a_push {files}"),
            4 => format!("cat {files}"),
            _ => format!("sed -n '{range}' {files} | head -5"),
        };
        prop_assert!(git_pushes(&command).is_empty() && !may_hide_a_push(&command), "{}", command);
    }

    /// The other half of #1336: a woken session is refused a program that may
    /// run what it is given when that is named for a push, however the words
    /// are joined.
    #[test]
    fn a_program_named_for_a_push_is_refused_when_woken(
        file in named_file(),
        range in line_range(),
        runner in 0_usize..7,
    ) {
        let command = match runner {
            0 => format!("sh -c {file}"),
            1 => format!("xargs {file}"),
            2 => format!("find . -exec {file} {{}} ;"),
            3 => format!("sed -n '{range}' {file} | sh"),
            4 => format!("sed -n -f {file} notes"),
            5 => format!("sed -n \"$S\" {file}"),
            _ => format!("sed '1e {file}' notes"),
        };
        prop_assert!(!git_pushes(&command).is_empty() || may_hide_a_push(&command), "{command} was not refused");
    }

    /// Issue #1472: a Python or awk command that can only print runs no
    /// push, whatever it prints or reads.
    #[test]
    fn a_program_that_only_prints_runs_no_push(
        text in prose(&["git", "push"]),
        files in prop::collection::vec(named_file(), 1..3),
        field in prop::option::of(0_u8..20),
        python in prop::sample::select(&["python", "python3", "/usr/bin/python3.12"][..]),
        awk in prop::sample::select(&["awk", "gawk", "/usr/bin/awk"][..]),
        prints_text in any::<bool>(),
    ) {
        let command = if prints_text {
            format!("{python} -c 'print(\"{text}\")'")
        } else {
            let field = field.map(|n| format!(" ${n}")).unwrap_or_default();
            format!("{awk} '{{print{field}}}' {}", files.join(" "))
        };
        prop_assert!(git_pushes(&command).is_empty() && !may_hide_a_push(&command), "{}", command);
        let piped = format!("{command} | sh");
        prop_assert!(may_hide_a_push(&piped), "{piped} was not refused");
    }

    /// Issue #1472: a Python script on standard input is judged by its own
    /// text, not by a Git command after it. A push after it is seen.
    #[test]
    fn a_script_is_not_judged_by_the_git_command_after_it(
        text in prose(&["push"]),
        after in prop::sample::select(&["diff", "status --short", "log -1", "add -A"][..]),
    ) {
        let script = format!("python3 - <<'PY'\nprint('''{}''')\nPY\n", text.replace('$', ""));
        let command = format!("{script}git {after}");
        prop_assert!(git_pushes(&command).is_empty() && !may_hide_a_push(&command), "{}", command);
        let pushes = format!("{script}git push");
        prop_assert!(!git_pushes(&pushes).is_empty(), "{pushes} was not seen");
    }
}
