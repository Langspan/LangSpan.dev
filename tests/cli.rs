mod support;

use std::process::Command;

#[cfg(unix)]
#[test]
fn plain_setup_escapes_terminal_controls_in_the_file_preview() {
    let root = support::scratch_dir("ls-preview");
    let home = root.join("check\x1b[2J\u{202e}out");
    std::fs::create_dir_all(home.join(".claude")).unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_langspan"));
    let output = support::in_home(&mut cmd, &home)
        .args(["setup", "--home"])
        .arg(&home)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let shown = String::from_utf8(output.stdout).unwrap();
    assert!(!shown.contains(['\x1b', '\u{202e}']), "{shown:?}");
    assert!(shown.contains(r"check\u{1b}[2J\u{202e}out/.claude/settings.json"));
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn retired_setup_interactive_points_to_tui_onboarding_and_exits_zero() {
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_langspan"))
            .env("LANGSPAN_AUTOSTART", "off")
            .args(["setup", "--interactive"])
            .args(args)
            .output()
            .unwrap()
    };
    let home = support::scratch_dir("ls-setup-interactive");
    let home_str = home.to_string_lossy().into_owned();
    for args in [&[][..], &["--home", &home_str][..]] {
        let output = run(args);
        assert!(output.status.success(), "{output:?}");
        assert!(output.stderr.is_empty(), "{output:?}");
        let notice = String::from_utf8(output.stdout).unwrap();
        assert_eq!(notice.lines().count(), 1, "{notice}");
        assert!(notice.contains("run `langspan`"), "{notice}");
        assert!(
            notice.to_ascii_lowercase().contains("onboarding"),
            "{notice}"
        );
    }
    let json_output = run(&["--json"]);
    assert_eq!(json_output.status.code(), Some(1), "{json_output:?}");
    let bad_flag = run(&["--yes"]);
    assert_eq!(bad_flag.status.code(), Some(1), "{bad_flag:?}");
    assert!(
        String::from_utf8_lossy(&bad_flag.stderr).contains("--yes"),
        "{bad_flag:?}"
    );
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn retired_dashboard_points_to_the_terminal_and_refuses_listener_options() {
    let dashboard = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_langspan"))
            .env("LANGSPAN_AUTOSTART", "off")
            .arg("dashboard")
            .args(args)
            .output()
            .unwrap()
    };
    for args in [&[][..], &["--open"][..]] {
        let output = dashboard(args);
        assert!(output.status.success(), "{output:?}");
        let notice = String::from_utf8(output.stdout).unwrap();
        assert_eq!(notice.lines().count(), 1);
        assert!(notice.contains("run `langspan`"), "{notice}");
    }
    let output = dashboard(&["--listen", "127.0.0.1:0"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("--listen"));
}

#[test]
fn help_explains_the_usable_coordination_commands() {
    let output = Command::new(env!("CARGO_BIN_EXE_langspan"))
        .env("LANGSPAN_AUTOSTART", "off")
        .arg("--help")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let text = String::from_utf8(output.stdout).unwrap();
    for command in [
        "workspace",
        "session",
        "intent",
        "admit",
        "complete",
        "events",
        "mcp",
        "dashboard",
        "install",
        "uninstall",
        "--request-id",
    ] {
        assert!(text.contains(command), "help missing {command}");
    }
}

/// Every `langspan` command line the skill names is in the help: its
/// command words begin a usage line, and each option it gives is the
/// command's own, from that usage entry.
#[test]
fn every_command_the_skill_names_is_in_the_help() {
    let output = Command::new(env!("CARGO_BIN_EXE_langspan"))
        .env("LANGSPAN_AUTOSTART", "off")
        .arg("--help")
        .output()
        .unwrap();
    let help = String::from_utf8(output.stdout).unwrap();
    let mut commands = langspan::cli::skill::commands();
    commands.extend(langspan::cli::task_skills::commands());
    assert!(commands.len() >= 4, "{commands:?}");
    for command in commands {
        assert!(
            help_has_command(&help, command),
            "no help entry documents the skill command `{command}` with all its options"
        );
    }
}

/// A lead that read only `--help` ran one land at a time for a day, waiting
/// a full gate for each, because nothing there said that lands waiting
/// during a gate are gated together (field report, 21 Dec 2026).
#[test]
fn help_says_that_concurrent_lands_share_a_gate() {
    let output = Command::new(env!("CARGO_BIN_EXE_langspan"))
        .env("LANGSPAN_AUTOSTART", "off")
        .arg("--help")
        .output()
        .unwrap();
    let help = String::from_utf8(output.stdout)
        .unwrap()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    assert!(
        help.contains(
            "Landings that wait while a gate runs are gated together, up to 8 in one run"
        ),
        "{help}"
    );
}

fn help_has_command(help: &str, command: &str) -> bool {
    let words = command.split_whitespace().skip(1);
    let name: Vec<&str> = words
        .clone()
        .take_while(|word| !word.starts_with('-'))
        .take_while(|word| word.chars().all(|c| c.is_ascii_lowercase() || c == '-'))
        .collect();
    if name.is_empty() {
        return help
            .lines()
            .any(|line| line.strip_prefix("Usage: ") == Some(command));
    }
    let usage = format!("  {}", name.join(" "));
    let options = words.filter(|word| word.starts_with('-') && *word != "--");
    let lines: Vec<_> = help.lines().collect();
    lines
        .chunk_by(|_, line| line.starts_with("    "))
        .any(|entry| {
            let matches_command = entry[0]
                .strip_prefix(&usage)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with(' '));
            let tokens = entry.iter().flat_map(|line| {
                line.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_'))
            });
            matches_command
                && options
                    .clone()
                    .all(|option| tokens.clone().any(|token| token == option))
        })
}

#[test]
fn help_matches_the_top_level_usage() {
    let help = "Usage: langspan --help";
    assert!(help_has_command(help, "langspan --help"));
    assert!(!help_has_command(help, "langspan --help --unknown"));
}

#[test]
fn a_command_with_only_an_option_matches_its_own_help_entry() {
    let help = "  promote [--merge | --dry-run]\n  land --apply";
    assert!(help_has_command(help, "langspan promote --merge"));
    assert!(!help_has_command(help, "langspan promote --apply"));
}

#[test]
fn all_skill_options_must_appear_in_one_help_entry() {
    let help = "  ship BRANCH --first\n  ship BRANCH\n       [--sync]\n  ship-log --verbose";
    assert!(help_has_command(help, "langspan ship BRANCH --sync"));
    assert!(!help_has_command(
        help,
        "langspan ship BRANCH --first --sync"
    ));
    assert!(!help_has_command(help, "langspan ship BRANCH --syn"));
    assert!(!help_has_command(help, "langspan ship BRANCH --verbose"));
}

#[test]
fn mutation_requires_an_explicit_request_identity_before_connecting() {
    let output = Command::new(env!("CARGO_BIN_EXE_langspan"))
        .env("LANGSPAN_AUTOSTART", "off")
        .args(["admit", "alice", "src/api.rs"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("--request-id"));
}

/// The stderr of `langspan ARGS`, with no coordinator to reach: each case
/// below stops on its options before it would connect.
fn refusal(args: &[&str]) -> String {
    let state = std::env::temp_dir().join(format!("lsf-none-{}", std::process::id()));
    let output = Command::new(env!("CARGO_BIN_EXE_langspan"))
        .env("LANGSPAN_AUTOSTART", "off")
        .env("LANGSPAN_STATE_DIR", &state)
        .args(args)
        .output()
        .unwrap();
    assert!(!output.status.success(), "`langspan {args:?}` succeeded");
    assert!(!state.exists(), "`langspan {args:?}` made {state:?}");
    String::from_utf8_lossy(&output.stderr).into_owned()
}

const UNKNOWN: &str = "unknown or incomplete command; run `langspan --help`";

/// Issue #297: which command words take `--apply`, `--symbol` and `--tag`,
/// at the edges of each command's form: an unknown host, words after `--`.
#[test]
fn apply_symbol_and_tag_are_valid_only_for_the_command_forms_that_read_them() {
    let apply = "--apply is valid only for `install`, `uninstall`, `hooks install|remove`, `land`, `compact`, `workspace remove` and `graph import`";
    let symbol = "option --symbol is not valid for this command";
    let tag = "option --tag is not valid for this command";
    let cases: &[(&[&str], &str)] = &[
        (&["status", "--apply"], apply),
        (&["install", "x", "--apply"], apply),
        (&["hooks", "install", "no-such-host", "--apply"], apply),
        (&["land", "--apply", "--", "w"], apply),
        (&["guidance", "--apply", "--", "install"], apply),
        (&["compact", "x", "--apply"], apply),
        (&["workspace", "remove", "w", "x", "--apply"], apply),
        (
            &["workspace", "remove", "--apply", "--", "-w"],
            "mutation requires --request-id ID",
        ),
        (&["compact", "--apply", "--", "x"], UNKNOWN),
        (
            &["graph", "import", "w", "--apply"],
            "--in FILE is required",
        ),
        (&["status", "--symbol", "a"], symbol),
        (&["check-write", "--symbol", "a", "--symbol", "b"], UNKNOWN),
        (
            &["remember", "--symbol", "a", "--symbol", "b"],
            "a note is anchored to one definition: give --symbol once",
        ),
        (&["--symbol", "a", "--", "remember"], UNKNOWN),
        (&["today", "--tag", "a"], tag),
        (&["remember", "--tag", "a", "--tag", "b"], UNKNOWN),
        (
            &["recap", "--tag", "a", "--tag", "b"],
            "recap filters by one tag: give --tag once",
        ),
        (&["recap", "--tag", "a"], UNKNOWN),
    ];
    for (args, expected) in cases {
        let stderr = refusal(args);
        assert!(stderr.contains(expected), "{args:?}: {stderr}");
    }
}

/// Issue #129: Codex trusts project hooks at the exact path it was started
/// in, so a session resumed under another path for the same directory runs
/// none of them. The install names the resolved root to start Codex in.
#[cfg(unix)]
#[test]
fn codex_hook_install_names_the_resolved_root_to_start_codex_in() {
    let base = support::scratch_dir("ls-codex-root");
    std::fs::create_dir_all(base.join("real")).unwrap();
    std::os::unix::fs::symlink(base.join("real"), base.join("link")).unwrap();
    let resolved = std::fs::canonicalize(base.join("real")).unwrap();
    let run = |vendor: &str| {
        let output = Command::new(env!("CARGO_BIN_EXE_langspan"))
            .env("LANGSPAN_AUTOSTART", "off")
            .args(["hooks", "install", vendor, "--workspace", "demo"])
            .args(["--root", base.join("link").to_str().unwrap()])
            .args(["--state-dir", base.join("state").to_str().unwrap()])
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        String::from_utf8(output.stdout).unwrap()
    };
    let text = run("codex");
    let line = text
        .lines()
        .find(|line| line.starts_with("Codex: "))
        .unwrap_or_else(|| panic!("{text}"));
    assert!(
        line.contains(&format!("'{}'", resolved.display())),
        "{line}"
    );
    assert!(line.contains("resume"), "{line}");
    assert!(
        !run("claude-code").contains("Codex: "),
        "only Codex keys trust to the path"
    );
    std::fs::remove_dir_all(base).unwrap();
}

#[test]
fn hook_install_is_a_dry_run_unless_applied_and_remove_restores_settings() {
    let base = support::scratch_dir("ls-install");
    let settings = base.join("root/.claude/settings.local.json");
    std::fs::create_dir_all(settings.parent().unwrap()).unwrap();
    let original = "{\"model\":\"x\",\"hooks\":{\"Notification\":[]}}\n";
    std::fs::write(&settings, original).unwrap();
    let run = |args: &[&str]| {
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_langspan"))
            .env("LANGSPAN_AUTOSTART", "off")
            .args(args)
            .args(["--root", base.join("root").to_str().unwrap()])
            .args(["--state-dir", base.join("state").to_str().unwrap()])
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        String::from_utf8(output.stdout).unwrap()
    };
    let install = ["hooks", "install", "claude-code", "--workspace", "demo"];
    assert!(run(&install).contains("Dry run; nothing was written"));
    assert_eq!(std::fs::read_to_string(&settings).unwrap(), original);
    run(&[&install[..], &["--apply"]].concat());
    let written: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&settings).unwrap()).unwrap();
    assert!(
        written["hooks"]["PreToolUse"][0]["hooks"][0]["command"]
            .as_str()
            .unwrap()
            .contains(" hook claude-code ")
    );
    assert_eq!(written["model"], "x");
    run(&["hooks", "remove", "claude-code", "--apply"]);
    let restored: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&settings).unwrap()).unwrap();
    assert_eq!(
        restored,
        serde_json::from_str::<serde_json::Value>(original).unwrap()
    );
    std::fs::remove_dir_all(base).unwrap();
}
