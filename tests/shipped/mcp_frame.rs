#![cfg(unix)]

use crate::support;

use std::collections::BTreeSet;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Child, Command as Process, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use langspan::mcp::{CUT_NOTE, ENVELOPE_ROOM_BYTES};
use langspan::protocol::{MAX_FRAME_BYTES, Request};
use langspan_core::{Command, Outcome};
use rmcp::ServiceExt;
use rmcp::model::{CallToolRequestParams, CallToolResult, ContentBlock};
use rmcp::service::{RoleClient, RunningService};
use rmcp::transport::TokioChildProcess;
use serde_json::{Value, json};

const START_HANG: Duration = Duration::from_secs(150);

static NEXT: AtomicU64 = AtomicU64::new(0);
const DEADLINE: Duration = Duration::from_secs(20);

fn escaping(bytes: usize) -> String {
    "\"\\".repeat(bytes / 2)
}

struct World {
    base: PathBuf,
    daemon: Option<Child>,
}

impl World {
    fn start() -> Self {
        let base = support::scratch_dir("ls-frame");
        fs::create_dir_all(base.join("work")).unwrap();
        fs::create_dir(base.join("state")).unwrap();
        fs::set_permissions(base.join("state"), fs::Permissions::from_mode(0o700)).unwrap();
        let mut world = Self { base, daemon: None };
        world.daemon = Some(
            Process::new(env!("CARGO_BIN_EXE_langspan"))
                .env("LANGSPAN_AUTOSTART", "off")
                .args(["daemon", "--state-dir"])
                .arg(support::socket_fits(world.state()))
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::inherit())
                .spawn()
                .unwrap(),
        );
        let deadline = Instant::now() + START_HANG;
        while !langspan::ipc::client::accepts(
            &world.state(),
            Instant::now() + Duration::from_secs(1),
        ) {
            assert!(Instant::now() < deadline, "daemon did not become ready");
            std::thread::sleep(Duration::from_millis(10));
        }
        let root = world.base.join("work").to_string_lossy().into_owned();
        world.call(Command::WorkspaceRegister {
            workspace_id: "app".into(),
            root,
        });
        world
    }

    fn state(&self) -> PathBuf {
        self.base.join("state")
    }

    fn call(&self, command: Command) -> Outcome {
        let request = Request::new(
            format!("r{}", NEXT.fetch_add(1, Ordering::Relaxed)),
            command,
        );
        let outcome = langspan::ipc::client::call(&self.state(), &request)
            .unwrap()
            .outcome;
        assert!(!matches!(outcome, Outcome::Error { .. }), "{outcome:?}");
        outcome
    }

    fn cli(&self, args: &[&str]) -> Value {
        let output = Process::new(env!("CARGO_BIN_EXE_langspan"))
            .env("LANGSPAN_AUTOSTART", "off")
            .arg("--state-dir")
            .arg(self.state())
            .args(args)
            .arg("--json")
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        serde_json::from_slice(&output.stdout).unwrap()
    }

    fn intents(&self, count: usize) {
        for index in 0..count {
            let session_id = format!("claude-code.s{index:02}");
            self.call(Command::SessionRegister {
                session_id: session_id.clone(),
                workspace_id: "app".into(),
                parent: None,
                headless: false,
            });
            self.call(Command::IntentSet {
                ttl_ms: None,
                session_id,
                paths: vec![format!("src/{index:02}.rs")],
                summary: escaping(2000),
            });
        }
    }

    async fn mcp(&self) -> RunningService<RoleClient, ()> {
        let mut command = tokio::process::Command::new(env!("CARGO_BIN_EXE_langspan"));
        command.env("LANGSPAN_AUTOSTART", "off");
        command.arg("mcp").arg("--state-dir").arg(self.state());
        tokio::time::timeout(DEADLINE, ().serve(TokioChildProcess::new(command).unwrap()))
            .await
            .unwrap()
            .unwrap()
    }
}

impl Drop for World {
    fn drop(&mut self) {
        if let Some(mut child) = self.daemon.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        let _ = fs::remove_dir_all(&self.base);
    }
}

async fn tool(client: &RunningService<RoleClient, ()>, name: &str, arguments: Value) -> Reply {
    let request = CallToolRequestParams::new(name.to_owned())
        .with_arguments(arguments.as_object().unwrap().clone());
    let result = tokio::time::timeout(DEADLINE, client.call_tool(request))
        .await
        .unwrap()
        .unwrap();
    Reply::checked(result)
}

struct Reply {
    response: Value,
    notes: Vec<String>,
}

impl Reply {
    fn checked(result: CallToolResult) -> Self {
        let bytes = serde_json::to_vec(&result).unwrap().len();
        assert!(
            bytes + ENVELOPE_ROOM_BYTES <= MAX_FRAME_BYTES,
            "a tool result of {bytes} bytes does not fit one frame"
        );
        assert_eq!(result.is_error, Some(false), "{result:?}");
        let texts: Vec<String> = result
            .content
            .iter()
            .filter_map(|block| match block {
                ContentBlock::Text(text) => Some(text.text.clone()),
                _ => None,
            })
            .collect();
        let response = result.structured_content.unwrap();
        let copy: Value = serde_json::from_str(&texts[0]).unwrap();
        assert_eq!(copy, response, "the text copy is the structured answer");
        Self {
            response,
            notes: texts[1..].to_vec(),
        }
    }

    fn outcome(&self) -> &Value {
        &self.response["outcome"]
    }

    fn cut(&self) -> Option<&str> {
        self.notes
            .iter()
            .find(|note| note.starts_with(CUT_NOTE))
            .map(String::as_str)
    }
}

async fn status_pages(client: &RunningService<RoleClient, ()>) -> (Vec<Value>, usize) {
    let mut after: Option<String> = None;
    let mut records = Vec::new();
    let mut cut = 0;
    for _ in 0..500 {
        let mut arguments = json!({"all": true});
        if let Some(cursor) = &after {
            arguments["after"] = json!(cursor);
        }
        let reply = tool(client, "langspan_status", arguments).await;
        let outcome = reply.outcome();
        assert_eq!(outcome["type"], "status_records", "{outcome}");
        records.extend(outcome["records"].as_array().unwrap().iter().cloned());
        let next = outcome["next"].as_str().map(str::to_owned);
        if let Some(note) = reply.cut() {
            cut += 1;
            let next = next.as_deref().expect("a cut page has a next page");
            assert!(note.contains(next), "{note}");
        }
        match next {
            Some(next) => after = Some(next),
            None => return (records, cut),
        }
    }
    panic!("status pages did not end");
}

fn of_kind(records: &[Value], kind: &str) -> Vec<Value> {
    let mut found = Vec::new();
    let mut part = String::new();
    for record in records {
        let record = if record["kind"] == "part" {
            part.push_str(record["text"].as_str().unwrap());
            if record["last"] != true {
                continue;
            }
            let whole: Value = serde_json::from_str(&part).unwrap();
            part.clear();
            whole
        } else {
            record.clone()
        };
        if record["kind"] == kind {
            found.push(record);
        }
    }
    found
}

fn keys(records: &[Value], kind: &str) -> BTreeSet<String> {
    of_kind(records, kind)
        .iter()
        .map(|record| record["key"].as_str().unwrap().to_owned())
        .collect()
}

#[tokio::test]
async fn the_status_view_and_every_status_page_fit_one_reply() {
    let world = World::start();
    world.intents(40);
    let client = world.mcp().await;

    let view = tool(&client, "langspan_status", json!({})).await;
    let note = view.cut().expect("the bounded view was cut");
    assert!(note.contains("all"), "{note}");
    let mcp_left_out = view.outcome()["summary"]["omitted_sessions"]
        .as_u64()
        .unwrap();
    let cli = world.cli(&["status"]);
    let cli_left_out = cli["outcome"]["summary"]["omitted_sessions"]
        .as_u64()
        .unwrap_or(0);
    assert!(
        mcp_left_out > cli_left_out,
        "MCP left out {mcp_left_out} sessions, the CLI {cli_left_out}"
    );

    let (records, cut) = status_pages(&client).await;
    assert!(cut >= 1, "{cut} pages cut");
    let intents = keys(&records, "intent");
    assert_eq!(intents.len(), 40, "every intent is read: {intents:?}");
    client.cancel().await.unwrap();
}

#[test]
fn the_shared_bound_leaves_room_for_the_envelope() {
    let envelope = json!({"jsonrpc": "2.0", "id": u64::MAX, "result": null});
    assert!(serde_json::to_vec(&envelope).unwrap().len() + 1 < ENVELOPE_ROOM_BYTES);
}
