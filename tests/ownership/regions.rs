#![cfg(unix)]
//! Region admission through the real hook executables and a real daemon:
//! edits of different functions of one file proceed in turn; edits of one
//! function are serialized, and the denial names it.

use crate::support;
use support::{HookRun, World};

use langspan_core::{Event, Region};
use serde_json::{Value, json};
use std::fs;

const ALICE: &str = "00000000-0000-4000-8000-00000000000a";
const BOB: &str = "00000000-0000-4000-8000-00000000000b";
const CODEX: &str = "00000000-0000-4000-8000-00000000000c";

const SOURCE: &str = "pub fn alpha() -> u32 {
    let one = 1;
    one
}

pub fn beta() -> u32 {
    2
}
";
crate::fixture!(Fixture);

impl Fixture {
    fn new() -> Self {
        Fixture(World::files("ls-regions", &[("src/lib.rs", SOURCE)]).started(&[]))
    }

    /// One hook, whose admission lasts 30 s.
    fn sends(&self, adapter: &str, event: &Value) -> HookRun {
        self.hook_with(adapter, &["--ttl-ms", "30000"], event)
    }

    fn claude(&self, session: &str, id: &str, old: &str, new: &str) -> Value {
        json!({
            "hook_event_name": "PreToolUse", "session_id": session,
            "transcript_path": "/dev/null", "permission_mode": "default",
            "tool_use_id": id, "tool_name": "Edit", "cwd": self.work(),
            "tool_input": {
                "file_path": self.work().join("src/lib.rs"),
                "old_string": old, "new_string": new, "replace_all": false
            }
        })
    }

    fn codex(&self, id: &str, patch: &str) -> Value {
        let mut event: Value = serde_json::from_str(include_str!(
            "../../fixtures/codex-contract/pre-apply-patch.json"
        ))
        .unwrap();
        event["session_id"] = json!(CODEX);
        event["cwd"] = json!(self.work());
        event["tool_use_id"] = json!(id);
        event["tool_input"]["command"] = json!(patch);
        event
    }

    fn finish_alice(&self) {
        fs::write(
            self.work().join("src/lib.rs"),
            SOURCE.replace("    one\n", "    one + 1\n"),
        )
        .unwrap();
        let mut event = self.claude(ALICE, "toolu_a", "    one\n", "    one + 1\n");
        event["hook_event_name"] = json!("PostToolUse");
        assert_eq!(self.sends("claude-code", &event).coverage, "observed");
    }

    fn leases(&self) -> Vec<langspan_core::Lease> {
        let granted = |event| match event {
            Event::LeaseGranted { lease } => Some(lease),
            _ => None,
        };
        self.events().into_iter().filter_map(granted).collect()
    }
}

fn keys(lease: &langspan_core::Lease) -> Vec<String> {
    lease
        .regions
        .iter()
        .flat_map(|located| &located.regions)
        .map(|region| match region {
            Region::Symbol { key, .. } => key.join("::"),
            other => panic!("{other:?}"),
        })
        .collect()
}

#[test]
fn an_unobserved_write_holds_the_file_until_its_lease_expires() {
    let f = Fixture::new();
    let alice = f.claude(ALICE, "short", "    one\n", "    one + 1\n");
    let alice = f.hook_with("claude-code", &["--ttl-ms", "800"], &alice);
    assert_eq!(alice.coverage, "admitted");
    let bob = f.sends(
        "claude-code",
        &f.claude(BOB, "after-expiry", "    2\n", "    20\n"),
    );
    assert_eq!(bob.coverage, "admitted", "{bob:?}");
    let leases = f.leases();
    assert_eq!(leases.len(), 2);
    assert!(
        leases[1].expires_at_ms - 30_000 >= leases[0].expires_at_ms,
        "{leases:?}"
    );
}

#[test]
fn a_stalled_disjoint_edit_names_the_file_and_retry_in_plain_words() {
    let f = Fixture::new();
    assert_eq!(
        f.sends(
            "claude-code",
            &f.claude(ALICE, "held", "    one\n", "    one + 1\n")
        )
        .coverage,
        "admitted"
    );
    let bob = f.sends("claude-code", &f.claude(BOB, "busy", "    2\n", "    20\n"));
    assert_eq!(bob.coverage, "denied", "{bob:?}");
    let text = bob.reason();
    assert!(
        text.contains("src/lib.rs") && text.contains("retry"),
        "{text}"
    );
    assert!(serde_json::from_str::<Value>(&text).is_err(), "{text}");
}

#[test]
fn two_claude_sessions_editing_different_functions_of_one_file_are_both_admitted() {
    let f = Fixture::new();
    let alice = f.sends(
        "claude-code",
        &f.claude(ALICE, "toolu_a", "    one\n", "    one + 1\n"),
    );
    assert_eq!(
        (alice.coverage.as_str(), alice.stdout.as_str()),
        ("admitted", "")
    );
    f.finish_alice();
    let bob = f.sends(
        "claude-code",
        &f.claude(BOB, "toolu_b", "    2\n", "    20\n"),
    );
    assert_eq!(
        (bob.coverage.as_str(), bob.stdout.as_str()),
        ("admitted", ""),
        "{bob:?}"
    );
    let leases = f.leases();
    assert_eq!(leases.len(), 2);
    assert_eq!(keys(&leases[0]), ["alpha"]);
    assert_eq!(keys(&leases[1]), ["beta"]);
}

#[test]
fn a_second_edit_of_the_same_function_is_denied_with_a_reason_naming_it() {
    let f = Fixture::new();
    assert_eq!(
        f.sends(
            "claude-code",
            &f.claude(ALICE, "toolu_a", "    one\n", "    one + 1\n")
        )
        .coverage,
        "admitted"
    );
    let bob = f.sends(
        "claude-code",
        &f.claude(BOB, "toolu_b", "let one = 1;", "let one = 10;"),
    );
    assert_eq!(bob.coverage, "denied");
    let reason = bob.reason();
    assert!(reason.contains("\"alpha\""), "{reason}");
    assert!(reason.contains(&format!("claude-code.{ALICE}")), "{reason}");
    assert!(reason.contains("src/lib.rs"), "{reason}");
    assert_eq!(f.leases().len(), 1);
}

#[test]
fn an_edit_that_cannot_be_placed_is_held_as_the_whole_file() {
    let f = Fixture::new();
    assert_eq!(
        f.sends(
            "claude-code",
            &f.claude(ALICE, "toolu_a", "    one\n", "    one + 1\n")
        )
        .coverage,
        "admitted"
    );
    let bob = f.sends("claude-code", &f.claude(BOB, "toolu_b", "}\n", "};\n"));
    assert_eq!(bob.coverage, "denied");
    let reason = bob.reason();
    assert!(reason.contains("\"alpha\""), "{reason}");
    assert!(reason.contains("whole file"), "{reason}");
}

#[test]
fn a_codex_patch_and_a_claude_edit_in_different_functions_are_both_admitted() {
    let f = Fixture::new();
    assert_eq!(
        f.sends(
            "claude-code",
            &f.claude(ALICE, "toolu_a", "    one\n", "    one + 1\n")
        )
        .coverage,
        "admitted"
    );
    let same = "*** Begin Patch\n*** Update File: src/lib.rs\n@@\n     let one = 1;\n-    one\n+    one * 2\n }\n*** End Patch";
    let codex = f.sends("codex", &f.codex("call_alpha", same));
    assert_eq!(codex.coverage, "denied");
    assert!(codex.reason().contains("\"alpha\""));
    f.finish_alice();
    let patch = "*** Begin Patch\n*** Update File: src/lib.rs\n@@ pub fn beta() -> u32 {\n-    2\n+    20\n*** End Patch";
    let codex = f.sends("codex", &f.codex("call_beta", patch));
    assert_eq!(
        (codex.coverage.as_str(), codex.stdout.as_str()),
        ("admitted", ""),
        "{codex:?}"
    );
    let leases = f.leases();
    assert_eq!(leases.len(), 2);
    assert_eq!(keys(&leases[1]), ["beta"]);
}
