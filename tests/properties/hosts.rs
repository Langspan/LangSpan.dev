//! Properties of host hook adapters (issues #187 and #534).
//!
//! - Issue #187: Antigravity treats `{}` on `PreToolUse` as a refusal with an
//!   empty reason, so `antigravity::run` must never answer `{}` on
//!   `PreToolUse` for any input.
//! - Issue #534: Claude Code runs an `asyncRewake` hook in the foreground in
//!   non-interactive sessions (`CLAUDE_CODE_ENTRYPOINT != "cli"`), so
//!   `between_steps::watch_within` must return at once with exit 0 outside
//!   `"cli"`.

use crate::generators as g;
use langspan::hook::Config;
use langspan::hook::antigravity::{
    NO_DECISION, run as antigravity_run, run_until as antigravity_run_until,
};
use langspan::hook::between_steps::{POLL, WATCH_LIMIT, watch_within};
use langspan::install::Vendor;
use proptest::prelude::*;
use serde_json::{Value, json};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

fn config() -> ProptestConfig {
    g::config(
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/proptest-regressions/properties/hosts.txt"
        ),
        128,
    )
}

static NEXT_SCRATCH: AtomicU64 = AtomicU64::new(0);

/// A temporary directory whose `state_dir` is a regular file, so no hook
/// test can spawn a daemon or touch the machine's home directory, removed on
/// drop.
pub(crate) struct Scratch {
    pub(crate) root: PathBuf,
    not_a_dir: PathBuf,
}

impl Scratch {
    pub(crate) fn new() -> Self {
        let id = NEXT_SCRATCH.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!("ls-prop-hosts-{}-{id}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let root = fs::canonicalize(&root).unwrap();
        let not_a_dir = root.join("not-a-dir");
        fs::write(&not_a_dir, b"blocked").unwrap();
        fs::write(root.join("a.txt"), b"hello\n").unwrap();
        Self { root, not_a_dir }
    }

    pub(crate) fn config(&self, vendor: Vendor) -> Config {
        Config {
            state_dir: self.not_a_dir.clone(),
            workspace_id: "prop-work".into(),
            root: self.root.clone(),
            ttl_ms: 30_000,
            budget: Duration::from_millis(50),
            share_prompt: false,
            code_briefing: false,
            presence: false,
            presence_window_ms: 0,
            outline_reads: false,
            usage: false,
            vendor,
            user_level: false,
            native_grok: false,
            registered: false,
        }
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[derive(Debug, Clone)]
enum PreToolInput {
    Raw(Vec<u8>),
    Structured {
        conv: Option<String>,
        tool: Option<&'static str>,
        step: Option<u64>,
        valid_args: bool,
        path_kind: u8,
    },
}

impl PreToolInput {
    fn to_bytes(&self, root: &str) -> Vec<u8> {
        match self {
            Self::Raw(bytes) => bytes.clone(),
            Self::Structured {
                conv,
                tool,
                step,
                valid_args,
                path_kind,
            } => {
                let path = match path_kind {
                    0 => format!("{root}/a.txt"),
                    1 => "/elsewhere/a.txt".to_owned(),
                    2 => "relative.txt".to_owned(),
                    _ => String::new(),
                };
                let mut obj = serde_json::Map::new();
                if let Some(conv) = conv {
                    obj.insert("conversationId".into(), json!(conv));
                }
                obj.insert("workspacePaths".into(), json!([root]));
                if let Some(step) = step {
                    obj.insert("stepIdx".into(), json!(step));
                }
                if let Some(tool) = tool {
                    let args = if !valid_args {
                        json!(null)
                    } else if *tool == "run_command" {
                        json!({"CommandLine": "echo hi"})
                    } else {
                        json!({
                            "Path": path,
                            "TargetFile": path,
                            "AbsolutePath": path,
                            "Target": "hello",
                            "Replacement": "world",
                            "Content": "world\n",
                            "CodeContent": "world\n",
                        })
                    };
                    obj.insert("toolCall".into(), json!({"name": tool, "args": args}));
                }
                serde_json::to_vec(&Value::Object(obj)).unwrap()
            }
        }
    }
}

fn arbitrary_pre_tool_payload() -> impl Strategy<Value = PreToolInput> {
    let structured = (
        prop::option::of(prop::sample::select(vec![
            "conv-1".to_owned(),
            "bad id/..".to_owned(),
            String::new(),
        ])),
        prop::option::of(prop::sample::select(vec![
            "edit_file",
            "write_file",
            "write_to_file",
            "replace_file_content",
            "run_command",
            "read_file",
            "view_file",
            "grep_search",
            "",
        ])),
        prop::option::of(0_u64..100),
        any::<bool>(),
        0_u8..4,
    )
        .prop_map(
            |(conv, tool, step, valid_args, path_kind)| PreToolInput::Structured {
                conv,
                tool,
                step,
                valid_args,
                path_kind,
            },
        );
    prop_oneof![
        prop::collection::vec(any::<u8>(), 0..256).prop_map(PreToolInput::Raw),
        structured,
    ]
}

fn non_cli_entrypoint() -> impl Strategy<Value = Option<String>> {
    prop_oneof![
        Just(None),
        prop::sample::select(vec![
            String::new(),
            "sdk-cli".to_owned(),
            "sdk-ts".to_owned(),
            "sdk-py".to_owned(),
            "CLI".to_owned(),
            "cli ".to_owned(),
            " cli".to_owned(),
        ])
        .prop_map(Some),
        "[a-zA-Z0-9_-]{0,24}"
            .prop_filter("must not be interactive cli", |s| s != "cli")
            .prop_map(Some),
    ]
}

proptest! {
    #![proptest_config(config())]

    /// Issue #187: `PreToolUse` must never answer `{}` on any input, including
    /// malformed bytes, unsupported tool calls, failed daemon contact, or an
    /// already-elapsed deadline.
    #[test]
    fn antigravity_pre_tool_use_never_answers_empty_object(
        input in arbitrary_pre_tool_payload(),
        expired in any::<bool>(),
    ) {
        let scratch = Scratch::new();
        let cfg = scratch.config(Vendor::Antigravity);
        let payload = input.to_bytes(&scratch.root.to_string_lossy());
        let reply = if expired {
            antigravity_run_until(payload.as_slice(), &cfg, "PreToolUse", Instant::now())
        } else {
            antigravity_run(payload.as_slice(), &cfg, "PreToolUse")
        };
        prop_assert_ne!(
            reply.stdout.as_str(),
            NO_DECISION,
            "answered empty object: {:?}",
            reply
        );
        let parsed: Value = serde_json::from_str(&reply.stdout)
            .map_err(|e| TestCaseError::fail(format!("invalid JSON {}: {e}", reply.stdout)))?;
        let decision = parsed.get("decision").and_then(Value::as_str);
        prop_assert!(
            matches!(decision, Some("allow" | "deny")),
            "expected explicit decision, got {parsed}"
        );
    }

    /// Issue #534: any `CLAUDE_CODE_ENTRYPOINT` other than `Some("cli")`
    /// returns at once with exit 0 and empty stderr, never waiting on
    /// `WATCH_LIMIT` or polling a coordinator.
    #[test]
    fn between_steps_watcher_returns_at_once_outside_cli_entrypoint(
        entrypoint in non_cli_entrypoint(),
        session in "[a-zA-Z0-9_-]{1,24}",
        prompt_id in prop::option::of("[a-zA-Z0-9_-]{1,24}"),
    ) {
        let scratch = Scratch::new();
        let cfg = scratch.config(Vendor::ClaudeCode);
        let mut payload = json!({
            "hook_event_name": "UserPromptSubmit",
            "session_id": session,
        });
        if let Some(prompt_id) = prompt_id {
            payload["prompt_id"] = json!(prompt_id);
        }
        let bytes = serde_json::to_vec(&payload).unwrap();
        let started = Instant::now();
        let watched = watch_within(&bytes, &cfg, entrypoint.as_deref(), WATCH_LIMIT);
        prop_assert!(
            started.elapsed() < POLL,
            "waited {:?} for entrypoint {entrypoint:?}",
            started.elapsed()
        );
        prop_assert_eq!(watched.exit, 0);
        prop_assert!(watched.stderr.is_empty());
        prop_assert!(
            watched.detail.contains("CLAUDE_CODE_ENTRYPOINT"),
            "unexpected detail for {entrypoint:?}: {watched:?}"
        );
    }
}
