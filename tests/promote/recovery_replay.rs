use super::*;
use std::path::Path;

const PR: &str = "https://github.com/acme/shop/pull/7";
const INTENT: &str = "refs/langspan/queue/6d61696e/enqueue/7/";

fn read(path: &Path) -> Result<Value, String> {
    serde_json::from_slice(&fs::read(path).map_err(|e| e.to_string())?).map_err(|e| e.to_string())
}

struct Replay {
    w: World,
    head: String,
    journal: PathBuf,
}

impl Replay {
    fn new() -> Self {
        let (w, head) = ready();
        let state = w.base.join("state");
        support::private_dir(&state);
        registered_coordinator(&w, &state).stop();
        let parent = state.join("promote-follow");
        support::private_dir(&parent);
        let key: String = w
            .work()
            .to_string_lossy()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect();
        let directory = parent.join(key);
        support::private_dir(&directory);
        let journal = directory.join("state.json");
        Self { w, head, journal }
    }

    fn seed(&self, pr: Option<&str>) {
        let deadline = langspan::time::clock::UnixMs::now().as_millis() + 14_400_000;
        self.restore(&json!({"state":"reconciling","deadline_ms":deadline,
            "recovery":{"root":self.w.work().canonicalize().unwrap(),"attempts":1,"deadline_ms":deadline,
            "destination":["acme/shop","trunk","main"],"candidate":self.head,
            "tree":git(&self.w.work(),&["rev-parse","HEAD^{tree}"]).trim(),"pr":pr,
            "workflow_attempts":[],"remaining_hosted_runs":5,"initial_hosted_runs":5,
            "costs":{"enqueue":1,"edit":0,"open":1,"push":1}}}));
    }

    fn restore(&self, state: &Value) {
        let bytes = serde_json::to_vec(state).unwrap();
        fs::write(&self.journal, &bytes).unwrap();
        fs::set_permissions(&self.journal, fs::Permissions::from_mode(0o600)).unwrap();
        if let Some(id) = state["run_id"].as_str() {
            fs::write(
                self.journal
                    .with_file_name("runs")
                    .join(format!("{id}.json")),
                bytes,
            )
            .unwrap();
        }
    }

    fn interrupt(&self, phase: &str) {
        self.w.github("interrupt", json!(phase));
        self.seed(Some(PR));
        let mut daemon = registered_coordinator(&self.w, &self.w.base.join("state"));
        let cut = self.w.base.join("bin/interrupted.json");
        let snapshot = support::wait_for(phase, Duration::from_secs(120), || read(&cut));
        daemon.stop();
        support::release_fixture(&self.w.base.join("bin/replay.sock"));
        assert_eq!(
            snapshot["recovery"]["remaining_hosted_runs"], 4,
            "{snapshot}"
        );
        fs::remove_file(self.w.base.join("bin/interrupt.json")).unwrap();
        assert_eq!(read(&self.journal).unwrap(), snapshot);
    }

    fn resume(&self) -> Value {
        let attempts = read(&self.journal).unwrap()["recovery"]["attempts"]
            .as_u64()
            .unwrap();
        let _daemon = registered_coordinator(&self.w, &self.w.base.join("state"));
        support::wait_for(
            "persisted replay decision",
            Duration::from_secs(120),
            || {
                let state = read(&self.journal)?;
                if matches!(
                    state["state"].as_str(),
                    Some("holding" | "waiting" | "failed" | "synchronised")
                ) && state["actor"] == "supervisor"
                    && state["recovery"]["attempts"].as_u64().unwrap_or(0) > attempts
                {
                    Ok(state)
                } else {
                    Err(state.to_string())
                }
            },
        )
    }

    fn intents(&self) -> String {
        git(
            &self.w.base.join("hub.git"),
            &["for-each-ref", "--format=%(refname)", INTENT],
        )
    }

    fn accepted(&self) -> u64 {
        let path = self.w.base.join("bin/enqueue-count.json");
        if path.exists() {
            read(&path).unwrap().as_u64().unwrap()
        } else {
            0
        }
    }
}

fn owner_failure(state: &Value) {
    assert_eq!(state["state"], "failed", "{state}");
    assert_eq!(state["terminal"], true, "{state}");
    assert_eq!(state["recovery_owner"], "repository owner", "{state}");
    assert!(
        state["reason"].as_str().is_some_and(|s| !s.is_empty()),
        "{state}"
    );
}

fn assert_replacement_held(replay: &Replay, pushed: &str, reason: &str) {
    replay.seed(Some(PR));
    let mut state = read(&replay.journal).unwrap();
    state["recovery"]["pushed_oid"] = json!(pushed);
    replay.restore(&state);
    let held = replay.resume();
    assert_eq!(held["state"], "holding", "{held}");
    let why = held["reason"].as_str().unwrap();
    assert!(why.contains(&replay.head) && why.contains(reason), "{why}");
    assert_eq!(effects(&replay.w, "enqueuePullRequest(input"), 0);
}

#[test]
fn a_green_tip_outside_the_followed_history_holds() {
    let replay = Replay::new();
    let work = replay.w.work();
    git(&work, &["checkout", "-q", "--detach", "origin/main"]);
    let pushed = replay.w.commit("displaced.txt", "feat: displaced push");
    git(&work, &["checkout", "-q", "trunk"]);
    assert_replacement_held(&replay, &pushed, &pushed);
}

#[test]
fn a_failing_or_rerun_only_descendant_holds() {
    for run in [json!({"conclusion":"failure"}), json!({"run_attempt":2})] {
        let replay = Replay::new();
        let pushed = git(&replay.w.work(), &["rev-parse", "HEAD^"]);
        replay.w.github("run", run);
        assert_replacement_held(&replay, pushed.trim(), "no completed first-attempt pass");
    }
}

#[test]
fn eviction_after_deleting_the_intent_cannot_repeat_a_confirmed_enqueue() {
    let replay = Replay::new();
    replay.interrupt("after intent delete");
    assert_eq!(replay.accepted(), 1);
    assert!(replay.intents().trim().is_empty());
    replay.w.github("entry", Value::Null);
    owner_failure(&replay.resume());
    assert_eq!(replay.accepted(), 1);
}

#[test]
fn recovery_adopts_a_live_entry_clears_its_intent_and_stops_on_later_eviction() {
    let replay = Replay::new();
    replay.interrupt("after enqueue");
    assert_eq!(replay.accepted(), 1);
    assert!(!replay.intents().trim().is_empty());
    let mut adopted = replay.resume();
    assert_eq!(adopted["state"], "waiting", "{adopted}");
    assert!(replay.intents().trim().is_empty());
    replay.w.github("entry", Value::Null);
    adopted["next_check_at_ms"] = json!(0);
    replay.restore(&adopted);
    owner_failure(&replay.resume());
    assert_eq!(replay.accepted(), 1);
}

#[test]
fn an_orphan_intent_without_membership_fails_on_the_first_replay() {
    let replay = Replay::new();
    replay.seed(Some(PR));
    git(
        &replay.w.base.join("hub.git"),
        &["update-ref", &format!("{INTENT}pending"), &replay.head],
    );
    let end = replay.resume();
    owner_failure(&end);
    assert_eq!(end["recovery"]["attempts"], 2);
    assert!(end["reason"].as_str().unwrap().contains("enqueue"), "{end}");
    assert_eq!(replay.accepted(), 0);
}

#[test]
fn a_lost_create_reply_finds_the_snapshot_beyond_fifty_open_prs() {
    let replay = Replay::new();
    let w = &replay.w;
    let mut others = Vec::new();
    for n in 8..58 {
        others.push(json!({"number":n,"headRefName":format!("feature-{n}"),
            "headRefOid":replay.head,"isCrossRepository":false,"title":"unrelated","url":"https://example.invalid/pr","body":""}));
    }
    w.github("other-open", json!(others));
    let branch = format!("promote/{}", &replay.head[..12]);
    git(
        &w.base.join("hub.git"),
        &["update-ref", &format!("refs/heads/{branch}"), &replay.head],
    );
    replay.seed(None);
    let end = replay.resume();
    assert_eq!(end["state"], "waiting", "{end}");
    assert_eq!(end["recovery"]["pr"], PR);
    let calls = requests(w);
    assert!(
        calls
            .iter()
            .any(|a| a.windows(2).any(|pair| pair == ["--head", &branch]))
    );
    assert!(
        !calls
            .iter()
            .any(|a| a.starts_with(&["pr".into(), "create".into()]))
    );
    assert_eq!(replay.accepted(), 1);
}

#[test]
fn a_lost_merge_reply_reads_the_recorded_pr_beyond_one_hundred_merges() {
    let replay = Replay::new();
    let w = &replay.w;
    let work = w.work();
    git(&work, &["checkout", "-q", "-B", "main", "origin/main"]);
    git(&work, &["merge", "--squash", "trunk"]);
    git(&work, &["commit", "-qm", "promoted snapshot (#7)"]);
    let merged = git(&work, &["rev-parse", "HEAD"]).trim().to_owned();
    w.github("merged", json!(merged));
    let mut tip = w.commit("unrelated.txt", "a later merge");
    let tree = git(&work, &["rev-parse", "HEAD^{tree}"]);
    let row = |n, branch: String, head: &str, commit: &str| {
        json!({"number":n,"headRefName":branch,"headRefOid":head,
        "isCrossRepository":false,"mergedAt":"2026-12-05T00:00:00Z","mergeCommit":{"oid":commit}})
    };
    let mut history = Vec::new();
    for n in 8..108 {
        tip = git(
            &work,
            &[
                "commit-tree",
                tree.trim(),
                "-p",
                &tip,
                "-m",
                &format!("Later PR #{n}"),
            ],
        )
        .trim()
        .to_owned();
        history.push(row(n, format!("feature-{n}"), &tip, &tip));
    }
    history.reverse();
    history.push(row(
        7,
        format!("promote/{}", &replay.head[..12]),
        &replay.head,
        &merged,
    ));
    git(
        &work,
        &["push", "-q", "origin", &format!("{tip}:refs/heads/main")],
    );
    git(&work, &["checkout", "-q", "trunk"]);
    w.github("merged-list", json!(history));
    replay.seed(Some(PR));
    let mut interrupted = read(&replay.journal).unwrap();
    interrupted["recovery"]["costs"]["push"] = json!(6);
    replay.restore(&interrupted);
    let end = replay.resume();
    assert_eq!(end["state"], "synchronised", "{end}");
    assert_eq!(
        git(&w.base.join("hub.git"), &["rev-parse", "trunk"]).trim(),
        replay.head
    );
    let calls = requests(w);
    assert!(calls.iter().any(|args| args.iter().any(|a| a == "n=7")
        && args.iter().any(|a| a.contains("pullRequest(number:$n)"))));
    assert!(
        !calls
            .iter()
            .any(|a| a.starts_with(&["pr".into(), "create".into()])
                || a.starts_with(&["pr".into(), "merge".into()]))
    );
    assert_eq!(replay.accepted(), 0);
}

#[test]
fn replay_accounts_for_hosted_runs_after_reservation_on_either_side_of_enqueue() {
    for (phase, accepted) in [("before enqueue", 0), ("after enqueue", 1)] {
        let replay = Replay::new();
        replay.interrupt(phase);
        replay.w.github("entry", Value::Null);
        let inventory = if accepted == 1 {
            json!([{"id":43,"run_attempt":1}])
        } else {
            json!([])
        };
        replay.w.github("inventory", inventory);
        let before = requests(&replay.w).len();
        let end = replay.resume();
        owner_failure(&end);
        assert!(requests(&replay.w)[before..].iter().any(|args| {
            args.iter()
                .any(|arg| arg.contains("/actions/runs?created="))
        }));
        assert_eq!(end["recovery"]["remaining_hosted_runs"], 4, "{end}");
        let attempts = end["recovery"]["workflow_attempts"].as_array().unwrap();
        assert_eq!(attempts.contains(&json!([43, 1])), accepted == 1, "{end}");
        assert_eq!(replay.accepted(), accepted);
        assert_eq!(effects(&replay.w, "enqueuePullRequest(input"), 1);
    }
}

#[test]
fn replay_replaces_the_stale_snapshot_after_a_competing_merge() {
    let replay = Replay::new();
    let w = &replay.w;
    let work = w.work();
    let hub = w.base.join("hub.git");
    git(&work, &["config", "user.name", "Dev"]);
    git(&work, &["config", "user.email", "dev@example.invalid"]);
    replay.seed(Some(PR));
    let mut before = read(&replay.journal).unwrap();
    before["recovery"]["costs"]["close"] = json!(0);
    replay.restore(&before);
    git(&work, &["checkout", "-qb", "competitor", "origin/main"]);
    w.commit("other.txt", "feat: competing change");
    git(&work, &["checkout", "-qB", "main", "origin/main"]);
    git(
        &work,
        &[
            "merge",
            "--no-ff",
            "-qm",
            "merge competing PR",
            "competitor",
        ],
    );
    git(&work, &["push", "-q", "origin", "main"]);
    let winner = git(&hub, &["rev-parse", "main"]).trim().to_owned();
    git(&work, &["checkout", "-q", "trunk"]);
    let after = replay.resume();
    assert_eq!(after["state"], "waiting", "{after}");
    assert_eq!(after["deadline_ms"], before["deadline_ms"]);
    let head = git(&hub, &["rev-parse", "trunk"]).trim().to_owned();
    let opened = read(&w.base.join("bin/open.json")).unwrap();
    assert_eq!(opened.as_array().unwrap().len(), 1);
    assert_eq!(opened[0]["number"], 8);
    assert_eq!(opened[0]["headRefOid"], head);
    assert_eq!(after["recovery"]["pr"], opened[0]["url"]);
    for parent in [&winner, &replay.head] {
        git(&hub, &["merge-base", "--is-ancestor", parent, &head]);
    }
    assert_eq!(git(&hub, &["rev-parse", "main"]).trim(), winner);
    assert_eq!(replay.accepted(), 0);
}
