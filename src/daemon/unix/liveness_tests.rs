use super::*;
#[test]
fn process_exit_is_recorded_without_releasing_admission_authority() {
    let directory =
        std::env::temp_dir().join(format!("langspan-liveness-owner-{}", std::process::id()));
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
    observe_processes(&mut store, &mut None, 2);
    let actual = store.state().session_liveness()["session"].status;
    let lease = store.state().leases()["fixture-2"].status.clone();
    drop(store);
    fs::remove_dir_all(directory).unwrap();
    assert_eq!(actual, langspan_core::LivenessStatus::Exited);
    assert_eq!(
        lease,
        langspan_core::LeaseStatus::Active,
        "liveness evidence must not revoke an admission"
    );
}
