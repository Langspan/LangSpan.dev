mod support;

use serde_json::Value;
use std::path::PathBuf;
use std::time::Duration;

struct World {
    state: PathBuf,
    daemon: support::Owned,
}

impl World {
    fn new(prefix: &str) -> Self {
        let base = support::scratch_dir(prefix);
        let state = base.join("state");
        let repo = base.join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        std::fs::write(repo.join("f.py"), "x = 1\n").unwrap();
        let daemon = support::coordinator(&state);
        let world = Self { state, daemon };
        world.ok(&[
            "workspace",
            "add",
            "ws",
            repo.to_str().unwrap(),
            "--request-id",
            "ws",
        ]);
        world
    }

    fn ok(&self, args: &[&str]) -> String {
        let (code, stdout, stderr) = support::cli(&self.state, args);
        assert_eq!(code, 0, "{args:?}: {stdout}{stderr}");
        stdout
    }

    fn start(&self, session: &str, request: &str) {
        self.ok(&["session", "start", session, "ws", "--request-id", request]);
    }

    fn claim(&self, session: &str, ttl_ms: u64, request: &str) -> String {
        let ttl = ttl_ms.to_string();
        let (_, stdout, _) = support::cli(
            &self.state,
            &[
                "claim",
                "f.py",
                "--session",
                session,
                "--request-id",
                request,
                "--ttl-ms",
                &ttl,
                "--json",
            ],
        );
        serde_json::from_str::<Value>(&stdout)
            .ok()
            .and_then(|reply| reply["outcome"]["type"].as_str().map(str::to_owned))
            .unwrap_or(stdout)
    }

    fn restart(&mut self) {
        self.daemon.stop();
        self.daemon = support::coordinator(&self.state);
    }
}

#[test]
fn a_killed_holder_keeps_its_lease_until_the_ttl_ends() {
    let world = World::new("lease-chaos-kill");
    world.start("a", "a-start");
    world.start("b", "b-start");
    let mut holder = support::Owned::spawn(std::process::Command::new("sleep").arg("60"));
    let pid = holder.id().to_string();
    world.ok(&["session", "attach-pid", "a", &pid, "--request-id", "a-pid"]);
    assert_eq!(world.claim("a", 5000, "a-claim"), "admitted");
    holder.stop();
    assert_eq!(world.claim("b", 5000, "b-early"), "conflict");
    let mut attempt = 0;
    support::wait_for(
        "b's claim after a's lease expires",
        Duration::from_secs(30),
        || {
            attempt += 1;
            match world.claim("b", 5000, &format!("b-late-{attempt}")) {
                granted if granted == "admitted" => Ok(()),
                other => Err(other),
            }
        },
    );
}

#[test]
fn after_a_coordinator_restart_no_two_sessions_hold_one_file() {
    let mut world = World::new("lease-chaos-restart");
    world.start("a", "a-start");
    world.start("b", "b-start");
    assert_eq!(world.claim("a", 60_000, "a-claim"), "admitted");
    world.restart();
    assert_eq!(world.claim("a", 60_000, "a-stale"), "error");
    world.start("b", "b-again");
    assert_eq!(world.claim("b", 60_000, "b-claim"), "admitted");
    world.start("a", "a-again");
    assert_eq!(world.claim("a", 60_000, "a-after-b"), "conflict");
    let verified = world.ok(&["events", "verify"]);
    assert!(verified.starts_with("ok"), "{verified}");
}

#[test]
fn ten_sessions_claiming_one_file_at_once_get_one_grant_each_round() {
    let world = World::new("lease-chaos-contention");
    let sessions: Vec<String> = (0..10).map(|i| format!("s{i}")).collect();
    for session in &sessions {
        world.start(session, &format!("{session}-start"));
    }
    for round in 0..10 {
        let granted: Vec<&String> = std::thread::scope(|scope| {
            let claims: Vec<_> = sessions
                .iter()
                .map(|session| {
                    let world = &world;
                    scope.spawn(move || {
                        (
                            session,
                            world.claim(session, 30_000, &format!("r{round}-{session}")),
                        )
                    })
                })
                .collect();
            claims
                .into_iter()
                .map(|claim| claim.join().unwrap())
                .filter(|(_, outcome)| outcome == "admitted")
                .map(|(session, _)| session)
                .collect()
        });
        assert_eq!(granted.len(), 1, "round {round}: granted to {granted:?}");
        world.ok(&["release", "f.py", "--session", granted[0]]);
    }
}
