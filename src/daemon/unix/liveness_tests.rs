use super::*;
#[test]
fn a_bound_process_exit_is_recorded_and_completes_its_sessions_admission() {
    let directory =
        std::env::temp_dir().join(format!("langspan-liveness-owner-{}", std::process::id()));
    let _ = fs::remove_dir_all(&directory);
    fs::create_dir(&directory).unwrap();
    let mut store = Store::open(&directory.join("store.sqlite")).unwrap();
    let mut commands = vec![
        Command::WorkspaceRegister {
            workspace_id: "work".into(),
            root: "/work".into(),
        },
        Command::SessionRegister {
            session_id: "session".into(),
            workspace_id: "work".into(),
            parent: None,
            headless: false,
        },
        Command::Admit {
            session_id: "session".into(),
            paths: vec!["a.rs".into()],
            ttl_ms: 1000,
        },
    ];
    let mut child = std::process::Command::new("sleep")
        .arg("30")
        .spawn()
        .unwrap();
    let identity = crate::process::identify(child.id()).unwrap();
    commands.push(Command::ObserveSessionLiveness {
        session_id: "session".into(),
        process: identity,
        status: langspan_core::LivenessStatus::Alive,
    });
    for (index, command) in commands.iter().enumerate() {
        let execution = store
            .execute(&format!("fixture-{index}"), command, command, 1)
            .unwrap();
        assert!(!matches!(execution.outcome, Outcome::Error { .. }));
    }
    child.kill().unwrap();
    child.wait().unwrap();
    let (owner_tx, _owner_rx) = mpsc::sync_channel(4);
    let mut worker = LivenessWorker::start(
        owner_tx,
        std::sync::Arc::new(crate::process::HostProcessTable),
    )
    .unwrap();
    let mut after = None;
    worker.poll_periodic(store.state(), &mut after);
    assert_eq!(after.as_deref(), Some("session"));
    let recorded = crate::process::bounded::poll_until(
        Instant::now() + Duration::from_secs(10),
        Duration::from_millis(10),
        || {
            worker.drain_periodic(&mut store, 2);
            if store.state().session_liveness()["session"].status
                == langspan_core::LivenessStatus::Exited
            {
                return Ok(Some(()));
            }
            worker.poll_periodic(store.state(), &mut after);
            Ok(None)
        },
    )
    .unwrap();
    assert!(
        recorded.is_some(),
        "periodic liveness worker did not record process exit"
    );
    let actual = store.state().session_liveness()["session"].status;
    let lease = store.state().leases()["fixture-2"].status.clone();
    drop(worker);
    drop(store);
    fs::remove_dir_all(directory).unwrap();
    assert_eq!(actual, langspan_core::LivenessStatus::Exited);
    assert_eq!(
        lease,
        langspan_core::LeaseStatus::Completed,
        "the exit of the bound process ends its session's admission"
    );
}
