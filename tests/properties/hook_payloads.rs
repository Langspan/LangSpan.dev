use crate::generators as g;
use crate::hosts::Scratch;
use langspan::hook::{Config, Reply, claude_code, codex, cursor};
use langspan::install::Vendor;
use proptest::prelude::*;
use serde_json::Value;
use std::time::{Duration, Instant};

const DECISIONS: [&str; 5] = ["allow", "deny", "ask", "block", "approve"];
const DECISION_KEYS: [&str; 3] = ["permissionDecision", "permission", "decision"];

const CLAUDE_CODE: [&str; 5] = [
    include_str!("../../fixtures/claude-code-2.1.331/pre-edit.json"),
    include_str!("../../fixtures/claude-code-2.1.331/post-edit.json"),
    include_str!("../../fixtures/claude-code-2.1.331/pre-write.json"),
    include_str!("../../fixtures/claude-code-2.1.331/post-write.json"),
    include_str!("../../fixtures/claude-code-2.1.331/post-failure-write.json"),
];
const CODEX: [&str; 3] = [
    include_str!("../../fixtures/codex-contract/pre-apply-patch.json"),
    include_str!("../../fixtures/codex-contract/post-apply-patch.json"),
    include_str!("../../fixtures/codex-0.172.0/post-apply-patch-mid-turn.json"),
];
const CURSOR: [&str; 6] = [
    include_str!("../../fixtures/cursor-cli-2026.12.01-2cce722/pre-write.json"),
    include_str!("../../fixtures/cursor-cli-2026.12.01-2cce722/post-write.json"),
    include_str!("../../fixtures/cursor-cli-2026.12.01-2cce722/post-read.json"),
    include_str!("../../fixtures/cursor-cli-2026.12.01-2cce722/post-failure-write.json"),
    include_str!("../../fixtures/cursor-cli-2026.12.01-2cce722/session-start.json"),
    include_str!("../../fixtures/cursor-cli-2026.12.01-2cce722/session-end.json"),
];

#[derive(Debug, Clone, Copy)]
enum Host {
    ClaudeCode,
    Grok,
    Codex,
    Cursor,
}

impl Host {
    fn seeds(self) -> &'static [&'static str] {
        match self {
            Self::ClaudeCode | Self::Grok => &CLAUDE_CODE,
            Self::Codex => &CODEX,
            Self::Cursor => &CURSOR,
        }
    }

    fn run(self, scratch: &Scratch, payload: &[u8]) -> Reply {
        let deadline = Instant::now() + Duration::from_secs(5);
        match self {
            Self::ClaudeCode => {
                claude_code::run_until(payload, &scratch.config(Vendor::ClaudeCode), deadline)
            }
            Self::Grok => {
                let config = Config {
                    native_grok: true,
                    ..scratch.config(Vendor::ClaudeCode)
                };
                claude_code::run_until(payload, &config, deadline)
            }
            Self::Codex => codex::run_until(payload, &scratch.config(Vendor::Codex), deadline),
            Self::Cursor => cursor::run_until(payload, &scratch.config(Vendor::Cursor), deadline),
        }
    }
}

#[derive(Debug, Clone)]
enum Mutation {
    Keep,
    Drop(prop::sample::Index),
    Replace(prop::sample::Index, Value),
    Truncate(prop::sample::Index),
    Splice(prop::sample::Index, Vec<u8>),
}

fn scalar() -> impl Strategy<Value = Value> {
    prop_oneof![
        Just(Value::Null),
        any::<bool>().prop_map(Value::Bool),
        any::<i64>().prop_map(Value::from),
        "\\PC{0,24}".prop_map(Value::String),
        Just(Value::Array(Vec::new())),
        Just(Value::Object(serde_json::Map::new())),
    ]
}

fn mutation() -> impl Strategy<Value = Mutation> {
    prop_oneof![
        1 => Just(Mutation::Keep),
        3 => any::<prop::sample::Index>().prop_map(Mutation::Drop),
        4 => (any::<prop::sample::Index>(), scalar()).prop_map(|(at, value)| Mutation::Replace(at, value)),
        1 => any::<prop::sample::Index>().prop_map(Mutation::Truncate),
        1 => (any::<prop::sample::Index>(), prop::collection::vec(any::<u8>(), 1..16))
            .prop_map(|(at, bytes)| Mutation::Splice(at, bytes)),
    ]
}

fn pointers(value: &Value, at: &str, out: &mut Vec<String>) {
    let children: Vec<(String, &Value)> = match value {
        Value::Object(map) => map
            .iter()
            .map(|(key, child)| (key.replace('~', "~0").replace('/', "~1"), child))
            .collect(),
        Value::Array(items) => items
            .iter()
            .enumerate()
            .map(|(i, c)| (i.to_string(), c))
            .collect(),
        _ => Vec::new(),
    };
    for (key, child) in children {
        let pointer = format!("{at}/{key}");
        out.push(pointer.clone());
        pointers(child, &pointer, out);
    }
}

fn rooted(value: &mut Value, root: &str) {
    match value {
        Value::String(text) => *text = text.replace("/work/demo", root),
        Value::Array(items) => items.iter_mut().for_each(|item| rooted(item, root)),
        Value::Object(map) => map.values_mut().for_each(|child| rooted(child, root)),
        _ => {}
    }
}

fn mutated(seed: &str, root: &str, mutation: &Mutation) -> Vec<u8> {
    let mut value: Value = serde_json::from_str(seed).expect("a recorded payload is JSON");
    rooted(&mut value, root);
    let mut all = Vec::new();
    pointers(&value, "", &mut all);
    match mutation {
        Mutation::Keep => {}
        Mutation::Drop(at) if !all.is_empty() => {
            let pointer = &all[at.index(all.len())];
            let (parent, key) = pointer.rsplit_once('/').expect("a pointer has a parent");
            let key = key.replace("~1", "/").replace("~0", "~");
            match value.pointer_mut(parent) {
                Some(Value::Object(map)) => {
                    map.remove(&key);
                }
                Some(Value::Array(items)) => {
                    items.remove(key.parse::<usize>().expect("an array index"));
                }
                _ => {}
            }
        }
        Mutation::Replace(at, new) if !all.is_empty() => {
            if let Some(slot) = value.pointer_mut(&all[at.index(all.len())]) {
                *slot = new.clone();
            }
        }
        Mutation::Truncate(at) => {
            let bytes = serde_json::to_vec(&value).unwrap();
            return bytes[..at.index(bytes.len() + 1)].to_vec();
        }
        Mutation::Splice(at, extra) => {
            let mut bytes = serde_json::to_vec(&value).unwrap();
            let at = at.index(bytes.len() + 1);
            bytes.splice(at..at, extra.iter().copied());
            return bytes;
        }
        _ => {}
    }
    serde_json::to_vec(&value).unwrap()
}

fn decisions(value: &Value, out: &mut Vec<Value>) {
    match value {
        Value::Object(map) => {
            for (key, child) in map {
                if DECISION_KEYS.contains(&key.as_str()) {
                    out.push(child.clone());
                }
                decisions(child, out);
            }
        }
        Value::Array(items) => items.iter().for_each(|item| decisions(item, out)),
        _ => {}
    }
}

fn defined(reply: &Reply) -> Result<(), TestCaseError> {
    prop_assert!(!reply.coverage.is_empty(), "no coverage: {reply:?}");
    if reply.stdout.is_empty() {
        return Ok(());
    }
    let parsed: Value = serde_json::from_str(&reply.stdout)
        .map_err(|e| TestCaseError::fail(format!("stdout is not JSON ({e}): {}", reply.stdout)))?;
    prop_assert!(parsed.is_object(), "stdout is not an object: {parsed}");
    let mut found = Vec::new();
    decisions(&parsed, &mut found);
    for decision in found {
        prop_assert!(
            decision.as_str().is_some_and(|d| DECISIONS.contains(&d)),
            "undefined decision {decision} in {parsed}"
        );
    }
    Ok(())
}

#[test]
fn every_recorded_payload_parses_as_a_supported_event() {
    for host in [Host::ClaudeCode, Host::Grok, Host::Codex, Host::Cursor] {
        for seed in host.seeds() {
            let scratch = Scratch::new();
            let root = scratch.root.to_string_lossy().into_owned();
            let reply = host.run(&scratch, &mutated(seed, &root, &Mutation::Keep));
            assert_ne!(reply.coverage, "unsupported", "{host:?}: {reply:?}");
            defined(&reply).unwrap();
        }
    }
}

#[test]
fn a_root_that_needs_escaping_keeps_every_recorded_payload_json() {
    let root = r#"C:\Users\a "quoted" dir"#;
    let escaped = serde_json::to_string(root).unwrap();
    let escaped = &escaped[1..escaped.len() - 1];
    for host in [Host::ClaudeCode, Host::Codex, Host::Cursor] {
        for seed in host.seeds() {
            let text = String::from_utf8(mutated(seed, root, &Mutation::Keep)).unwrap();
            let value: Value = serde_json::from_str(&text).expect("still JSON");
            assert!(!text.contains("/work/demo"), "{host:?}: {value}");
            assert_eq!(
                text.contains(escaped),
                seed.contains("/work/demo"),
                "{host:?}: {text}"
            );
        }
    }
}

fn host() -> impl Strategy<Value = Host> {
    prop::sample::select(vec![
        Host::ClaudeCode,
        Host::Grok,
        Host::Codex,
        Host::Cursor,
    ])
}

proptest! {
    #![proptest_config(g::config(
        concat!(env!("CARGO_MANIFEST_DIR"), "/proptest-regressions/properties/hook_payloads.txt"),
        96,
    ))]

    #[test]
    fn a_mutated_recorded_payload_gets_a_defined_reply_and_the_same_one_again(
        host in host(),
        seed in any::<prop::sample::Index>(),
        mutation in mutation(),
    ) {
        let scratch = Scratch::new();
        let seeds = host.seeds();
        let root = scratch.root.to_string_lossy().into_owned();
        let payload = mutated(seeds[seed.index(seeds.len())], &root, &mutation);
        let first = host.run(&scratch, &payload);
        defined(&first)?;
        let again = host.run(&scratch, &payload);
        prop_assert_eq!(&first.stdout, &again.stdout, "{:?} answered differently", host);
        prop_assert_eq!(first.coverage, again.coverage, "{:?} answered differently", host);
    }

    #[test]
    fn arbitrary_bytes_get_a_defined_reply(
        host in host(),
        payload in prop::collection::vec(any::<u8>(), 0..512),
    ) {
        let scratch = Scratch::new();
        defined(&host.run(&scratch, &payload))?;
    }
}
