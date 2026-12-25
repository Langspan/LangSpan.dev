use crate::support;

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
    let help = "  adopt [--root | --dry-run]\n  land --apply";
    assert!(help_has_command(help, "langspan adopt --root"));
    assert!(!help_has_command(help, "langspan adopt --apply"));
}

#[test]
fn all_skill_options_must_appear_in_one_help_entry() {
    let help = "  sail BRANCH --first\n  sail BRANCH\n       [--sync]\n  sail-log --verbose";
    assert!(help_has_command(help, "langspan sail BRANCH --sync"));
    assert!(!help_has_command(
        help,
        "langspan sail BRANCH --first --sync"
    ));
    assert!(!help_has_command(help, "langspan sail BRANCH --syn"));
    assert!(!help_has_command(help, "langspan sail BRANCH --verbose"));
}
