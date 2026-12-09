//! The Live view's model, `src/dashboard/dashboard-live.js`, and its renderer's pure
//! part, `src/dashboard/dashboard-live-view.js` (issue #491), are tested by
//! `tests/live-view-model.test.mjs` and `tests/live-view-render.test.mjs`
//! under `node --test`. This spawns a process only because node is the one
//! runner for the page's scripts; what they test is pure, with no DOM,
//! clock or network.

use std::collections::BTreeSet;
use std::path::Path;
use std::process::Command;

/// The model draws a step as an edit only if its tool is in `EDIT_TOOLS`;
/// a host tool missing there draws as a command and never saves a hold.
#[test]
fn the_live_view_names_every_adapters_edit_tools() {
    let source = include_str!("../src/dashboard/dashboard-live.js");
    let start = source.find("const EDIT_TOOLS_BY_HOST = {").unwrap();
    let table = &source[start..start + source[start..].find("};").unwrap()];
    let row = |host: &str| {
        let key = if host.contains('-') {
            format!("\"{host}\": [")
        } else {
            format!("{host}: [")
        };
        let at = table
            .find(&key)
            .unwrap_or_else(|| panic!("EDIT_TOOLS_BY_HOST has no {host} row"));
        &table[at + key.len()..at + table[at..].find(']').unwrap()]
    };
    let cursor: Vec<&str> = langspan::hook::cursor::ADMITTED_TOOLS
        .into_iter()
        .filter(|t| *t != langspan::hook::cursor::SHELL_TOOL)
        .collect();
    let hosts: [(&str, &[&str]); 4] = [
        ("claude-code", &langspan::hook::claude_code::SUPPORTED_TOOLS),
        ("codex", &["apply_patch"]),
        ("cursor", &cursor),
        ("antigravity", &langspan::hook::antigravity::EDIT_TOOLS),
    ];
    assert_eq!(
        table.matches(": [").count(),
        hosts.len(),
        "src/dashboard/dashboard-live.js EDIT_TOOLS_BY_HOST has a row for a host this test does not know; add the host's adapter list here"
    );
    for (host, tools) in hosts {
        let listed: BTreeSet<&str> = row(host).split('"').skip(1).step_by(2).collect();
        let adapter: BTreeSet<&str> = tools.iter().copied().collect();
        assert_eq!(
            listed, adapter,
            "src/dashboard/dashboard-live.js EDIT_TOOLS_BY_HOST[{host}] must list exactly that adapter's edit tools, so its edits draw as edits"
        );
    }
}

#[test]
fn the_live_view_model_passes_its_node_tests() {
    let required = std::env::var_os("LANGSPAN_REQUIRE_TOOLS").is_some_and(|v| v == "1");
    let found = Command::new("node")
        .arg("--version")
        .output()
        .is_ok_and(|out| out.status.success());
    if !found {
        assert!(
            !required,
            "LANGSPAN_REQUIRE_TOOLS=1 needs node to run this test; install it, or unset the variable to skip"
        );
        eprintln!("skipped: node is not available on this machine");
        return;
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let out = Command::new("node")
        .arg("--test")
        .arg(root.join("tests/live-view-model.test.mjs"))
        .arg(root.join("tests/live-view-render.test.mjs"))
        .arg(root.join("tests/value-view.test.mjs"))
        .arg(root.join("tests/replay.test.mjs"))
        .arg(root.join("tests/replay-view.test.mjs"))
        .arg(root.join("tests/moments.test.mjs"))
        .current_dir(root)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "node --test failed:\n{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}
