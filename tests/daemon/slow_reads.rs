use super::support;
use super::*;
use std::thread;

fn admit(session: &str) -> Command {
    Command::Admit {
        session_id: session.into(),
        paths: vec![format!("{session}.rs")],
        ttl_ms: 60_000,
    }
}

fn turn(id: Option<String>) -> Command {
    Command::TakeTurn {
        workspace_id: "w".into(),
        onto: "trunk".into(),
        session_id: Some("alice".into()),
        ttl_ms: 60_000,
        turn_id: id,
        queue: None,
    }
}

fn request_timeout(fixture: &Fixture, millis: u64) {
    support::private_dir(&fixture.state_dir());
    let config = fixture.state_dir().join("config.json");
    fs::write(&config, format!(r#"{{"request_timeout_ms":{millis}}}"#)).unwrap();
    fs::set_permissions(config, fs::Permissions::from_mode(0o600)).unwrap();
}

#[test]
fn a_slow_previous_head_check_after_a_checkout_moves_allows_landing_to_renew() {
    let mut f = Fixture::new();
    let old = f.root.join("workspace");
    let moved = f.root.join("moved");
    support::git(&old, &["init", "--quiet"]);
    support::git(&old, &["commit", "--allow-empty", "-qm", "baseline"]);
    let git = f.root.join("git");
    support::write_executable(
        &git,
        r#"#!/bin/sh
case " $* " in
  *" cat-file -e "*) : > "$3/checking-head"; exec /bin/sleep 60 ;;
esac
PATH=${PATH#*:} exec git "$@"
"#,
    );
    let path = format!("{}:{}", f.root.display(), std::env::var("PATH").unwrap());
    f.start_with(&[("PATH", &path), ("LANGSPAN_TEST_SCAN_EVERY_MS", "50")]);
    f.setup();
    support::event_recorded(
        &f.state_dir(),
        "first scan recorded HEAD",
        |event| matches!(event, langspan_core::Event::BranchObserved { observation } if observation.branch_ref == "HEAD"),
    );
    let Outcome::Turn { turn: held, .. } = f.call("take", turn(None)).outcome else {
        panic!("landing did not take its turn");
    };
    fs::rename(&old, &moved).unwrap();
    std::os::unix::fs::symlink(&moved, &old).unwrap();
    support::wait_until(
        "scan is checking the previous HEAD",
        Duration::from_secs(10),
        || moved.join("checking-head").exists(),
    );
    let renewal = f.call("renew", turn(Some(held.turn_id.clone())));
    assert!(
        matches!(&renewal.outcome, Outcome::Turn { turn, .. } if turn.turn_id == held.turn_id),
        "{:?}",
        renewal.outcome
    );
    let renewed = support::event_recorded(
        &f.state_dir(),
        "landing renewed",
        |event| matches!(event, langspan_core::Event::TurnRenewed { turn_id, .. } if turn_id == &held.turn_id),
    );
    let failed = support::event_recorded(
        &f.state_dir(),
        "previous HEAD check timed out",
        |event| matches!(event, langspan_core::Event::ScanFailed { failure } if failure.detail == langspan::store::IDENTITY_CHANGED),
    );
    assert!(
        renewed.seq < failed.seq,
        "landing renewed at {} after the blocked scan finished at {}",
        renewed.seq,
        failed.seq
    );
}

#[test]
fn doctor_names_the_state_owner_when_a_write_cannot_drain() {
    let mut f = Fixture::new();
    request_timeout(&f, 200);
    f.start();
    let writer = rusqlite::Connection::open(f.state_dir().join("state.sqlite3")).unwrap();
    writer.execute_batch("BEGIN IMMEDIATE").unwrap();
    let home = f.root.join("home");
    fs::create_dir(&home).unwrap();
    let doctor = thread::scope(|scope| {
        for n in 0..12 {
            let fixture = &f;
            scope.spawn(move || fixture.call(&format!("writer-{n}"), admit("bob")));
        }
        let waiting = f.call("waiting", admit("bob"));
        assert!(
            matches!(waiting.outcome, Outcome::Error { code, .. } if code == "coordination_unavailable")
        );
        let result = support::in_home(&mut Process::new(env!("CARGO_BIN_EXE_langspan")), &home)
            .arg("--state-dir")
            .arg(f.state_dir())
            .args(["doctor", "--home"])
            .arg(&home)
            .env("LANGSPAN_AUTOSTART", "off")
            .output()
            .unwrap();
        writer.execute_batch("ROLLBACK").unwrap();
        result
    });
    let findings = String::from_utf8(doctor.stdout).unwrap();
    assert!(findings.contains("state owner"), "{findings}");
}

#[test]
fn admission_and_land_renew_while_git_reads_exceed_their_deadlines() {
    let mut f = Fixture::new();
    let slow: Vec<_> = (0..10).map(|n| f.root.join(format!("slow-{n}"))).collect();
    for root in &slow {
        fs::create_dir(root).unwrap();
        fs::write(root.join("hold"), []).unwrap();
    }
    let git = f.root.join("git");
    support::write_executable(
        &git,
        "#!/bin/sh\nif [ \"${1:-}\" = \"--prewarm\" ]; then exit 0; fi\n[ -e \"$3/hold\" ] || exit 1\n: > \"$3/reading\"\nexec /bin/sleep 60\n",
    );
    let warmed = Process::new(&git)
        .arg("--prewarm")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .expect("pre-warm fake git stub");
    assert!(warmed.success(), "pre-warm fake git stub failed: {warmed}");
    request_timeout(&f, 2000);
    let bin = f.root.clone();
    f.start_with(&[
        ("PATH", bin.to_str().unwrap()),
        ("LANGSPAN_TEST_SCAN_EVERY_MS", "50"),
    ]);
    f.setup();
    let lease = f.call("prior", admit("alice"));
    assert_eq!(lease.lease_valid, Some(true));
    let Outcome::Turn { turn: held, .. } = f.call("turn", turn(None)).outcome else {
        panic!("landing did not take its turn");
    };
    let workspace = f.root.join("workspace");
    fs::write(workspace.join("hold"), []).unwrap();
    let state = f.state_dir();
    support::wait_until("Git scan entered its read", Duration::from_secs(10), || {
        workspace.join("reading").exists()
    });
    thread::scope(|scope| {
        let registrations: Vec<_> = slow
            .iter()
            .enumerate()
            .map(|(n, root)| {
                let fixture = &f;
                scope.spawn(move || {
                    let id = format!("slow-{n}");
                    fixture.call(
                        &id,
                        Command::WorkspaceRegister {
                            workspace_id: id.clone(),
                            root: root.to_str().unwrap().into(),
                        },
                    )
                })
            })
            .collect();
        support::wait_until(
            "registration entered its Git read",
            Duration::from_secs(10),
            || slow.iter().any(|root| root.join("reading").exists()),
        );
        let admission = scope.spawn(|| f.call("independent", admit("bob")));
        let renewal = f.call("renew", turn(Some(held.turn_id.clone())));
        let granted = admission.join().unwrap();
        assert_eq!(granted.lease_valid, Some(true), "{:?}", granted.outcome);
        assert!(
            matches!(renewal.outcome, Outcome::Turn { turn, .. } if turn.turn_id == held.turn_id)
        );
        for registration in registrations {
            let registered = registration.join().unwrap();
            assert!(
                matches!(registered.outcome, Outcome::Workspace { .. })
                    || matches!(&registered.outcome, Outcome::Error { code, .. } if code == "coordination_unavailable"),
                "{:?}",
                registered.outcome
            );
        }
    });
    support::event_recorded(&state, "scan reached its Git deadline", |event| {
        matches!(event, langspan_core::Event::ScanFailed { failure }
            if failure.workspace_id == "w" && failure.detail.contains("Git operation deadline elapsed"))
    });
    let replay = f.call("prior", admit("alice"));
    assert!(replay.replayed);
    assert_eq!(
        (replay.generation, replay.lease_valid),
        (lease.generation, Some(true))
    );
}
