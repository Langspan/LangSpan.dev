//! The Claude Code plugin in `packaging/claude-code-plugin/` (issue #85): it
//! holds the start skill alone, and its version is the crate's, which
//! release-please bumps in both. These read committed files.

use serde_json::{Value, json};
use std::path::{Path, PathBuf};

#[cfg(unix)]
#[path = "claude_plugin/issue_close.rs"]
mod issue_close;

#[cfg(unix)]
use crate::support;

const PLUGIN: &str = "packaging/claude-code-plugin";

fn read_json(relative: &str) -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(relative);
    let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    serde_json::from_slice(&bytes).unwrap_or_else(|e| panic!("parse {}: {e}", path.display()))
}

/// Setup writes the hooks, the MCP server and the steps of the start: a second
/// copy here would run them twice.
#[test]
fn the_plugin_holds_only_a_skill_that_leads_to_the_one_setup_writes() {
    fn walk(dir: &Path, found: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            match path.is_dir() {
                true => walk(&path, found),
                false => found.push(path),
            }
        }
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join(PLUGIN);
    let mut found = Vec::new();
    walk(&root, &mut found);
    found.sort();
    let skill = root.join("skills/start/SKILL.md");
    assert_eq!(
        found,
        [root.join(".claude-plugin/plugin.json"), skill.clone()]
    );
    let plugin = read_json(&format!("{PLUGIN}/.claude-plugin/plugin.json"));
    for key in ["hooks", "mcpServers"] {
        assert!(plugin.get(key).is_none(), "{key}: {plugin}");
    }
    let skill = std::fs::read_to_string(skill).unwrap();
    let written =
        (langspan::cli::task_skills::SKILLS.iter()).any(|skill| skill.name == "langspan-start");
    assert!(written && skill.contains("/skills/langspan-start/SKILL.md"));
    assert!(skill.contains("/install.sh | sh -s -- --yes\n"), "{skill}");
}

#[test]
fn the_start_skill_pre_approves_only_commands_that_read() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(PLUGIN);
    let skill = std::fs::read_to_string(path.join("skills/start/SKILL.md")).unwrap();
    let allowed: Vec<_> = skill
        .lines()
        .filter_map(|line| line.strip_prefix("allowed-tools: "))
        .collect();
    assert_eq!(
        allowed,
        ["Bash(langspan swarm check *), Bash(langspan swarm view *)"]
    );
}

#[test]
fn the_plugin_and_its_marketplace_name_this_version() {
    let plugin = read_json(&format!("{PLUGIN}/.claude-plugin/plugin.json"));
    assert_eq!(plugin["name"], "langspan");
    assert_eq!(plugin["version"], env!("CARGO_PKG_VERSION"));

    let marketplace = read_json(".claude-plugin/marketplace.json");
    let entries = marketplace["plugins"].as_array().expect("plugins");
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0]["name"], "langspan");
    assert_eq!(entries[0]["source"], format!("./{PLUGIN}"));
    assert!(entries[0].get("version").is_none());

    let config = read_json("release-please-config.json");
    let extra = config["packages"]["."]["extra-files"]
        .as_array()
        .expect("extra-files");
    assert!(
        extra.contains(&json!({
            "type": "json",
            "path": format!("{PLUGIN}/.claude-plugin/plugin.json"),
            "jsonpath": "$.version"
        })),
        "release-please-config.json must bump the plugin's version"
    );
}

/// Claude Code sessions in this repository may not force-push, skip Git
/// hooks or read secret files (CLAUDE.md). Each entry stays denied.
#[test]
fn the_repository_settings_deny_force_pushes_skipped_hooks_and_secret_reads() {
    let settings = read_json(".claude/settings.json");
    let deny: Vec<&str> = settings["permissions"]["deny"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let missing: Vec<&str> = [
        "Bash(git push --force)",
        "Bash(git push --force *)",
        "Bash(git push * --force)",
        "Bash(git push * --force *)",
        "Bash(git push -f)",
        "Bash(git push -f *)",
        "Bash(git push * -f)",
        "Bash(git push * -f *)",
        "Bash(git push --force-with-lease*)",
        "Bash(git push * --force-with-lease*)",
        "Bash(git push * +*)",
        "Bash(* --no-verify)",
        "Bash(* --no-verify *)",
        "Read(.env)",
        "Read(.env.*)",
        "Read(**/*.pem)",
        "Read(**/*.key)",
        "Read(**/id_rsa*)",
        "Read(**/id_ed25519*)",
        "Read(secrets/**)",
        "Edit(.env)",
        "Edit(.env.*)",
    ]
    .into_iter()
    .filter(|rule| !deny.contains(rule))
    .collect();
    assert!(
        missing.is_empty(),
        "Claude Code must stay denied force pushes, skipped hooks and secret reads; \
         add these entries back to permissions.deny in .claude/settings.json: {missing:?}"
    );
}
