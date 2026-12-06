use super::*;
use rmcp::{ServiceExt, model::CallToolRequestParams, transport::TokioChildProcess};

#[tokio::test]
async fn outbox_lists_completed_writes_from_both_registered_worktrees() {
    let w = World::new();
    let main = &w.alice.clone;
    let linked = w.base.join("linked");
    git(
        main,
        &["worktree", "add", "-b", "topic", linked.to_str().unwrap()],
    );
    let cli = |args: &[&str]| {
        let (code, text) = w.alice.cli_said(args);
        assert_eq!(code, 0, "{args:?}: {text}");
        text
    };
    let mut command = tokio::process::Command::new(env!("CARGO_BIN_EXE_langspan"));
    command.args(["mcp", "--state-dir"]).arg(&w.alice.state);
    command.current_dir(main).env("LANGSPAN_AUTOSTART", "off");
    let client = ().serve(TokioChildProcess::new(command).unwrap()).await.unwrap();
    let source = "private file contents\n";
    let digest = "1365de1f0c5f97251d408dbfb7641a6ce382d6574b9973359bffea9b3a3bf19a";
    for (workspace, root, session, path) in [
        ("app", main, "codex.main", "src/main.rs"),
        ("topic", &linked, "codex.linked", "src/topic.rs"),
        ("other", &w.bob.clone, "codex.other", "src/other.rs"),
    ] {
        cli(&[
            "workspace",
            "add",
            workspace,
            root.to_str().unwrap(),
            "--request-id",
            &format!("add-{workspace}"),
        ]);
        cli(&[
            "session",
            "start",
            session,
            workspace,
            "--request-id",
            &format!("start-{workspace}"),
        ]);
        let lease = format!("admit-{workspace}");
        cli(&[
            "admit",
            session,
            path,
            "--ttl-ms",
            "60000",
            "--request-id",
            &lease,
        ]);
        fs::write(root.join(path), source).unwrap();
        let args = json!({"session_id":session, "request_id":format!("done-{workspace}"),
            "lease_id":lease, "written":[{"path":path,"sha256":digest}]});
        let result = client
            .call_tool(
                CallToolRequestParams::new("langspan_complete")
                    .with_arguments(args.as_object().unwrap().clone()),
            )
            .await
            .unwrap();
        assert_eq!(
            result.structured_content.unwrap()["outcome"]["type"],
            "completed"
        );
    }
    w.alice.enable("Alice", &[], "enable");
    let outbox: Value = serde_json::from_str(&cli(&["remote", "outbox", "app", "--json"])).unwrap();
    let work = &outbox["outcome"]["publication"]["work"];
    assert_eq!(work.as_array().unwrap().len(), 2, "{work}");
    assert!(!work.to_string().contains(source.trim()));
    assert!(!work.to_string().contains(digest));
    for (session, branch, path) in [
        ("main", "main", "src/main.rs"),
        ("linked", "topic", "src/topic.rs"),
    ] {
        let row = work
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["session"] == session)
            .unwrap();
        assert_eq!(row["branch_ref"], format!("refs/heads/{branch}"));
        assert_eq!(row["recent"], json!([path]));
        assert_eq!(row["editing"], json!([]));
        assert!(row["summary"].is_null());
    }
    client.cancel().await.unwrap();
}
