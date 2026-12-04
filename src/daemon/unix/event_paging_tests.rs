use super::*;

/// Issue #259: a client that cannot read some event types pages
/// past them. Events A, two `context_added`, B; a version 6 client
/// asking two at a time reaches B instead of stopping at a page the
/// reply emptied.
#[test]
fn a_client_pages_past_events_it_cannot_read() {
    let directory =
        std::env::temp_dir().join(format!("langspan-event-paging-{}", std::process::id()));
    let _ = fs::remove_dir_all(&directory);
    fs::create_dir(&directory).unwrap();
    let mut store = Store::open(&directory.join("store.sqlite")).unwrap();
    let register = |session: &str| Command::SessionRegister {
        session_id: session.into(),
        workspace_id: "work".into(),
        parent: None,
        headless: false,
    };
    let context = Command::RecordContext {
        session_id: "one".into(),
        bytes: 10,
        turn: false,
    };
    let commands = [
        Command::WorkspaceRegister {
            workspace_id: "work".into(),
            root: "/work".into(),
        },
        register("one"),
        context.clone(),
        context,
        register("two"),
    ];
    for (index, command) in commands.iter().enumerate() {
        let execution = store
            .execute(&format!("fixture-{index}"), command, command, 1)
            .unwrap();
        assert!(!matches!(execution.outcome, Outcome::Error { .. }));
    }
    // A frozen version 6 client, and a current one without
    // `briefing_memory` that is told how many were left out.
    let named: Vec<String> = protocol::Capabilities::ALL
        .names()
        .into_iter()
        .filter(|name| name != "briefing_memory" && name != "opaque_events")
        .collect();
    for (version, named) in [
        (protocol::PROTOCOL_VERSION_6, None),
        (protocol::PROTOCOL_VERSION, Some(named)),
    ] {
        let granted = protocol::Capabilities::negotiate(version, named.as_deref());
        let (mut after, mut read, mut withheld, mut pages) = (0, Vec::new(), 0, 0);
        loop {
            let mut request =
                Request::new(format!("page-{pages}"), Command::Events { after, limit: 2 })
                    .with_version(version);
            request.capabilities = named.clone();
            let response = answer(&mut store, None, &directory, request, Inputs::None);
            let wire = protocol::encode_with(granted, named.as_deref(), &response).unwrap();
            let page: serde_json::Value = serde_json::from_slice(&wire).unwrap();
            withheld += page["withheld"].as_u64().unwrap_or(0);
            let events = page["outcome"]["events"].as_array().unwrap().clone();
            pages += 1;
            let Some(last) = events.last() else { break };
            after = last["seq"].as_u64().unwrap();
            read.extend(events.iter().map(|event| event["event"]["type"].clone()));
            assert!(pages < 10, "{read:?}");
        }
        let registered = read.iter().filter(|t| *t == "session_registered").count();
        assert_eq!(registered, 2, "version {version} reached B: {read:?}");
        assert!(!read.iter().any(|t| t == "context_added"), "{read:?}");
        let told = if granted.has("withheld_events") { 2 } else { 0 };
        assert_eq!(withheld, told, "version {version} told of each once");
    }
    drop(store);
    fs::remove_dir_all(directory).unwrap();
}
