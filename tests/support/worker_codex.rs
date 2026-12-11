use serde_json::{Value, json};
use std::io::{BufRead, Read, Write};
use std::process::{Command, Stdio};

fn uuid() -> String {
    let mut bytes = [0u8; 16];
    std::fs::File::open("/dev/urandom")
        .unwrap()
        .read_exact(&mut bytes)
        .unwrap();
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    )
}

pub fn serve(args: &[String]) -> i32 {
    let (thread, turn) = (uuid(), uuid());
    let root = std::env::current_dir().unwrap();
    let mut out = crate::support::stand_in::output();
    let mut send = |message: Value| {
        writeln!(out, "{message}").unwrap();
        out.flush().unwrap();
    };
    for line in std::io::stdin().lock().lines() {
        let request: Value = serde_json::from_str(&line.unwrap()).unwrap();
        let method = request["method"].as_str().unwrap();
        let result = match method {
            "initialized" => continue,
            "initialize" => json!({}),
            "thread/start" => json!({
                "thread": {"id": thread}, "cwd": root.to_str().unwrap(), "approvalPolicy": "never",
                "sandbox": {"type": "workspaceWrite", "writableRoots": []}
            }),
            "turn/start" => json!({"turn": {"id": turn}}),
            _ => return 1,
        };
        send(json!({"id": request["id"], "result": result}));
        if method != "turn/start" {
            continue;
        }
        if std::env::var("WC_STUB_EDIT").unwrap() == "1" {
            let file = root.join("shared.txt");
            let text = std::fs::read_to_string(&file).unwrap();
            assert!(text.contains("line 18\n"));
            std::fs::write(
                &file,
                text.replace("line 18\n", "line 18 WORKER_OWNED_LINE\n"),
            )
            .unwrap();
            let item = json!({
                "id": "fixture-patch", "type": "fileChange", "status": "completed",
                "changes": [{"path": file.to_str().unwrap(), "kind": {"type": "update"},
                             "diff": "@@ -18 +18 @@\n-line 18\n+line 18 WORKER_OWNED_LINE\n"}]
            });
            send(
                json!({"method": "item/completed", "params": {"threadId": thread, "turnId": turn, "item": item}}),
            );
        }
        let mut worker = Command::new(&args[0])
            .arg("exec")
            .args(&args[1..])
            .stdin(Stdio::piped())
            .stdout(crate::support::stand_in::output())
            .spawn()
            .unwrap();
        worker
            .stdin
            .take()
            .unwrap()
            .write_all(
                request["params"]["input"][0]["text"]
                    .as_str()
                    .unwrap()
                    .as_bytes(),
            )
            .unwrap();
        let outcome = worker.wait().unwrap();
        for item in [
            json!({"type": "commandExecution", "aggregatedOutput": "fixture test passed", "exitCode": 0}),
            json!({"type": "agentMessage", "text": "Review the verified local commit."}),
        ] {
            send(
                json!({"method": "item/completed", "params": {"threadId": thread, "turnId": turn, "item": item}}),
            );
        }
        let status = if outcome.success() {
            "completed"
        } else {
            "failed"
        };
        send(
            json!({"method": "turn/completed", "params": {"threadId": thread, "turn": {
            "id": turn, "status": status}}}),
        );
    }
    0
}
