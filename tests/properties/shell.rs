//! Properties of the shell-line readers in `src/shell/` (issues #126, #139,
//! #610, #625 and #689). Compiled into the library's tests from
//! `src/shell/git_push.rs`, as `git_push` is private to the crate.
//!
//! - No well-formed quoted word hides the command after it, and a reader
//!   that pairs quotes as Bash does reads the commit that follows (#625).
//! - A push placed anywhere the shell runs code first (a substitution, a
//!   process substitution, `eval`, `sh -c`, `xargs`), at any depth, is
//!   refused: never read as no push at all (#610).
//! - A formatter run or a golden update that may rewrite any file of the
//!   workspace says so, whatever surrounds it in the line (#126, #689).
//! - A Git command that moves the checkout is seen whatever surrounds it,
//!   including inside a substitution (#139, #625).

use crate::shell::{GitStep, Reach, formatters, git_push, git_steps, moves_checkout};
use proptest::prelude::*;

// Each property module of the library loads its own copy.
#[allow(dead_code, clippy::duplicate_mod)]
#[path = "generators.rs"]
mod generators;

use generators as g;

fn config() -> ProptestConfig {
    g::config(
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/proptest-regressions/properties/shell.txt"
        ),
        256,
    )
}

/// Text in single quotes: anything but a single quote, including the
/// characters that end or start something outside them. Without `closing`,
/// no `}` or `"`: in a double-quoted `${…}` Bash and zsh read a quoted one
/// differently, and the reader refuses it rather than guess.
fn single_quoted(closing: bool) -> impl Strategy<Value = String> {
    let parts: &[&str] = if closing {
        &[
            "a", "}", "\"", "`", "$(", ")", "#", "%", "/", " ", ";", "\\",
        ]
    } else {
        &["a", "`", "$(", ")", "#", "%", "/", " ", ";", "\\"]
    };
    prop::collection::vec(prop::sample::select(parts), 0..5)
        .prop_map(|parts| format!("'{}'", parts.concat()))
}

/// A word as Bash reads it: plain text, single quotes, double quotes holding
/// escapes and parameter expansions (patterns with single quotes that pair,
/// defaults holding double quotes of their own), and substitutions. With
/// `ambiguous`, a pattern's single quotes may hold `}` or `"`.
fn word(ambiguous: bool) -> impl Strategy<Value = String> {
    let plain = "[a-z]{1,3}";
    let substitution =
        prop::sample::select(&["$(true)", "`true`", "$x"][..]).prop_map(str::to_owned);
    // Inside double quotes.
    let quoted_part = prop_oneof![
        3 => "[a-z ;'#%/{}]{1,3}",
        1 => prop::sample::select(&["\\\"", "\\$", "\\\\", "\\`", "${x}"][..]).prop_map(str::to_owned),
        1 => substitution.clone(),
        2 => (
            prop::sample::select(&["#", "##", "%", "%%", "/", "//"][..]),
            prop::collection::vec(prop_oneof!["[a-z*]{1,2}", single_quoted(ambiguous)], 0..3),
        )
            .prop_map(|(op, pattern)| format!("${{x{op}{}}}", pattern.concat())),
    ];
    let double_quoted = prop::collection::vec(quoted_part, 0..4)
        .prop_map(|parts| format!("\"{}\"", parts.concat()));
    // `${x:-…}` inside double quotes, its default holding double quotes too:
    // a `}` there is quoted, while a bare one would end the expansion.
    let default = prop::collection::vec(prop_oneof!["[a-z]{1,2}", double_quoted.clone()], 0..3)
        .prop_map(|parts| format!("\"${{x:-{}}}\"", parts.concat()));
    let atom = prop_oneof![
        3 => plain.prop_map(String::from),
        2 => single_quoted(true),
        3 => double_quoted,
        2 => default,
        1 => substitution,
    ];
    prop::collection::vec(atom, 1..4).prop_map(|atoms| atoms.concat())
}

/// `inner` where the shell runs it as code before or instead of the line it
/// appears in.
fn wrapped(inner: &str, context: usize) -> String {
    let in_double = |text: &str| {
        let escaped = text
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('$', "\\$")
            .replace('`', "\\`");
        format!("\"{escaped}\"")
    };
    match context {
        0 => format!("echo $({inner})"),
        1 => format!("cat <({inner})"),
        2 => format!("eval {}", in_double(inner)),
        3 => format!("sh -c {}", in_double(inner)),
        4 => format!("bash -c {}", in_double(inner)),
        5 => format!("printf x | xargs {inner}"),
        6 => format!("echo \"$({inner})\""),
        _ => format!("echo \"${{x:-$({inner})}}\""),
    }
}

const PUSH: &str = "git push origin main";

fn commit_step() -> GitStep {
    GitStep::Commit {
        cwd: None,
        all: false,
        include: false,
        pathspecs: Vec::new(),
    }
}

proptest! {
    #![proptest_config(config())]

    #[test]
    fn no_quoted_word_hides_the_command_after_it(word in word(true)) {
        // Read, or refused as unreadable: never read as no commit.
        let commit = format!("echo {word}; git commit -m m");
        let steps = git_steps(&commit);
        prop_assert!(
            steps.as_ref().map_or(true, |steps| *steps == [commit_step()]),
            "{commit}: {steps:?}"
        );
        let push = format!("echo {word}; {PUSH}");
        prop_assert!(git_push(&push).is_err(), "{push} was not refused");
    }

    #[test]
    fn a_word_both_shells_read_alike_is_read(word in word(false)) {
        let commit = format!("echo {word}; git commit -m {word}");
        prop_assert_eq!(git_steps(&commit), Ok(vec![commit_step()]), "{}", commit);
    }

    #[test]
    fn a_push_where_the_shell_runs_code_is_refused(
        contexts in prop::collection::vec(0_usize..8, 1..4),
    ) {
        let command = contexts.iter().fold(PUSH.to_owned(), |inner, context| wrapped(&inner, *context));
        prop_assert!(git_push(&command).is_err(), "{command} was not refused");
    }

    #[test]
    fn a_commit_where_the_shell_runs_code_is_a_step(
        contexts in prop::collection::vec(prop::sample::select(&[0_usize, 1, 6, 7][..]), 1..4),
    ) {
        // The substitutions this reader follows: not `eval`, `sh -c` or
        // `xargs`, whose text it does not read as commands.
        let command = contexts
            .iter()
            .fold("git commit -m m".to_owned(), |inner, context| wrapped(&inner, *context));
        prop_assert_eq!(git_steps(&command), Ok(vec![commit_step()]), "{}", command);
        prop_assert!(moves_checkout(&command), "{command}");
    }

    #[test]
    fn a_plain_push_is_read_as_itself(remote in "[a-z]{1,8}", branch in "[a-z][a-z/]{0,8}") {
        let command = format!("git push {remote} {branch}");
        let push = git_push(&command).map_err(|refused| TestCaseError::fail(refused.0))?;
        prop_assert_eq!(push.map(|push| push.args), Some(vec![remote, branch]));
    }

    #[test]
    fn a_tree_wide_rewrite_reaches_the_workspace(
        prefix in prop::sample::select(&["", "cd src && ", "true; ", "env A=1 ", "RUST_LOG=x "][..]),
        run in prop::sample::select(&[
            "cargo fmt",
            "cargo fmt --all",
            "cargo +nightly fmt",
            "cargo fmt -p langspan",
            "cargo fmt -- src/lib.rs",
            "LANGSPAN_UPDATE_GOLDEN=1 cargo test",
            "LANGSPAN_UPDATE_GOLDEN=1 cargo nextest run --workspace",
            "export LANGSPAN_UPDATE_GOLDEN=1 && cargo nextest run",
            "export LANGSPAN_UPDATE_GOLDEN=1; cargo test --locked",
        ][..]),
        suffix in prop::sample::select(&["", " && git status", "; echo done", " | tail -3"][..]),
    ) {
        let command = format!("{prefix}{run}{suffix}");
        let found = formatters(&command);
        prop_assert!(
            found.iter().any(|run| run.reach == Reach::Workspace),
            "{command}: {found:?}"
        );
    }

    #[test]
    fn a_check_or_a_filtered_test_run_rewrites_nothing(
        prefix in prop::sample::select(&["", "cd src && ", "true; ", "env A=1 "][..]),
        run in prop::sample::select(&[
            "cargo fmt --check",
            "cargo fmt --all -- --check",
            "cargo test",
            "cargo nextest run --workspace",
            "LANGSPAN_UPDATE_GOLDEN=1 cargo nextest run -E 'test(a)'",
            "LANGSPAN_UPDATE_GOLDEN=1 cargo test --test protocol",
            "LANGSPAN_UPDATE_GOLDEN=1 cargo test some_test",
        ][..]),
    ) {
        let command = format!("{prefix}{run}");
        prop_assert_eq!(formatters(&command), Vec::new(), "{}", command);
    }

    #[test]
    fn a_command_that_moves_the_checkout_is_seen(
        prefix in prop::sample::select(&["", "cd . && ", "true; ", "env A=1 ", "if "][..]),
        options in prop::sample::select(&["", "-C . ", "-c a.b=c ", "--no-pager "][..]),
        subcommand in prop::sample::select(&[
            "am", "checkout", "cherry-pick", "commit", "merge", "pull", "rebase", "reset",
            "restore", "revert", "stash", "switch",
        ][..]),
        argument in "[a-z]{0,6}",
    ) {
        let fi = if prefix == "if " { "; then true; fi" } else { "" };
        let command = format!("{prefix}git {options}{subcommand} {argument}{fi}");
        prop_assert!(moves_checkout(&command), "{command}");
        let elsewhere = format!("{prefix}git --git-dir=other/.git {subcommand} {argument}{fi}");
        prop_assert!(!moves_checkout(&elsewhere), "{elsewhere}");
    }
}
