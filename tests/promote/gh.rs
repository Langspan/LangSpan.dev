use serde_json::{Value, json};
use std::fs;
use std::io::Write;
use std::os::unix::net::UnixDatagram;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::Duration;

const MERGED_AT: &str = "2026-12-04T23:00:00Z";
const ZERO: &str = "0000000000000000000000000000000000000000";
pub const DIRECTORY: &str = "LANGSPAN_FAKE_GH_DIR";

struct Gh {
    dir: PathBuf,
    remote: PathBuf,
    args: Vec<String>,
}

fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(flag) => *flag,
        Value::Number(number) => number.as_f64() != Some(0.0),
        Value::String(text) => !text.is_empty(),
        Value::Array(items) => !items.is_empty(),
        Value::Object(map) => !map.is_empty(),
    }
}

fn update(target: &mut Value, changes: Value) {
    let target = target.as_object_mut().unwrap();
    for (key, value) in changes.as_object().unwrap() {
        target.insert(key.clone(), value.clone());
    }
}

fn write_request(log: &mut impl Write, args: &[String]) {
    log.write_all(format!("{}\n", json!(args)).as_bytes())
        .unwrap();
}

#[test]
fn each_request_write_contains_the_entire_json_line() {
    #[derive(Default)]
    struct Log(Vec<Vec<u8>>);
    impl Write for Log {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.push(bytes.to_vec());
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut log = Log::default();
    write_request(&mut log, &["pr".into(), "list".into()]);
    assert_eq!(log.0, [b"[\"pr\",\"list\"]\n".as_slice()]);
}

pub fn serve(args: Vec<String>) -> i32 {
    if args == ["--prewarm"] {
        return 0;
    }
    let dir = PathBuf::from(std::env::var(DIRECTORY).unwrap());
    let gh = Gh {
        remote: dir.parent().unwrap().join("hub.git"),
        dir,
        args,
    };
    let mut log = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(gh.dir.join("requests"))
        .unwrap();
    write_request(&mut log, &gh.args);
    drop(log);
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| gh.github())) {
        Ok(Value::Null) => 0,
        Ok(result) => {
            writeln!(crate::support::stand_in::output(), "{result}").unwrap();
            0
        }
        Err(_) => 1,
    }
}

impl Gh {
    fn has(&self, file: &str) -> bool {
        self.dir.join(file).exists()
    }

    fn read(&self, name: &str) -> Value {
        let text = fs::read_to_string(self.dir.join(format!("{name}.json")))
            .unwrap_or_else(|error| panic!("read {name}.json: {error}"));
        serde_json::from_str(&text).unwrap()
    }

    fn write(&self, name: &str, value: &Value) {
        let temporary = self.dir.join(format!("{name}.{}.tmp", std::process::id()));
        fs::write(&temporary, value.to_string()).unwrap();
        fs::rename(temporary, self.dir.join(format!("{name}.json"))).unwrap();
    }

    fn remote_git(&self, args: &[&str]) -> String {
        let out = Command::new("git")
            .arg("-C")
            .arg(&self.remote)
            .args(args)
            .stderr(Stdio::inherit())
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {}", out.status);
        String::from_utf8(out.stdout).unwrap()
    }

    fn rev(&self, name: &str) -> String {
        self.remote_git(&["rev-parse", name]).trim().to_owned()
    }

    fn arg(&self, index: usize) -> &str {
        self.args.get(index).map_or("", String::as_str)
    }

    fn after(&self, flag: &str) -> &str {
        let at = self
            .args
            .iter()
            .position(|arg| arg == flag)
            .unwrap_or_else(|| panic!("{flag} not in {:?}", self.args));
        &self.args[at + 1]
    }

    fn named(&self, prefix: &str) -> String {
        self.args
            .iter()
            .find_map(|arg| arg.strip_prefix(prefix))
            .unwrap()
            .to_owned()
    }

    fn holds(&self, arg: &str) -> bool {
        self.args.iter().any(|given| given == arg)
    }

    fn interrupt_at(&self, phase: &str) {
        if !self.has("interrupt.json") || self.read("interrupt") != json!(phase) {
            return;
        }
        let follow = self.dir.parent().unwrap().join("state/promote-follow");
        let journals: Vec<PathBuf> = fs::read_dir(follow)
            .unwrap()
            .map(|entry| entry.unwrap())
            .filter(|entry| !entry.file_name().to_string_lossy().starts_with('.'))
            .map(|entry| entry.path().join("state.json"))
            .filter(|path| path.exists())
            .collect();
        let [journal] = journals.as_slice() else {
            panic!("one follower journal, saw {journals:?}");
        };
        let release = UnixDatagram::bind(self.dir.join("replay.sock")).unwrap();
        release
            .set_read_timeout(Some(Duration::from_secs(30)))
            .unwrap();
        self.write(
            "request-parent",
            &json!(std::os::unix::process::parent_id()),
        );
        let state: Value = serde_json::from_slice(&fs::read(journal).unwrap()).unwrap();
        self.write("interrupted", &state);
        release.recv(&mut [0; 16]).unwrap();
        std::process::exit(1);
    }

    fn finish(&self) {
        if self.read("entry").is_null() {
            std::process::exit(1);
        }
        let (group, base) = (self.rev("group"), self.rev("group^1"));
        self.remote_git(&["update-ref", "refs/heads/main", &group, &base]);
        self.write("merged", &json!(self.rev("group")));
        if self.has("created.json") {
            let open = self.read("open");
            let [pull] = open.as_array().unwrap().as_slice() else {
                panic!("one open pull request, saw {open}");
            };
            let mut pull = pull.clone();
            update(
                &mut pull,
                json!({"mergedAt": MERGED_AT, "headRepository": {"nameWithOwner": "acme/shop"},
                       "mergeCommit": {"oid": self.rev("group")}}),
            );
            self.write("merged-list", &json!([pull]));
            self.write("open", &json!([]));
        }
        self.write("entry", &Value::Null);
    }

    fn promotion(&self) -> Value {
        let mut rows = self.read("open");
        if !truthy(&rows) && self.has("created.json") && truthy(&self.read("merged")) {
            rows = self.read("merged-list");
        }
        rows.as_array()
            .and_then(|rows| rows.first().cloned())
            .unwrap_or_else(|| json!({}))
    }

    fn create_group(&self, pull: &Value) {
        assert_eq!(pull["baseRefName"], "main");
        let head = pull["headRefOid"].as_str().unwrap();
        assert_eq!(
            self.rev(&format!(
                "refs/heads/{}",
                pull["headRefName"].as_str().unwrap()
            )),
            head
        );
        let checks = pull["statusCheckRollup"].as_array().unwrap();
        assert!(checks.iter().all(|check| check["conclusion"] == "SUCCESS"));
        let mut names: Vec<&str> = checks
            .iter()
            .map(|check| check["name"].as_str().unwrap())
            .collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names, ["Content", "Linux", "Workflows"]);
        let base = self.rev("main");
        let tree = self.remote_git(&["merge-tree", "--write-tree", &base, head]);
        let group = self.remote_git(&[
            "-c",
            "user.name=Queue",
            "-c",
            "user.email=queue@example.invalid",
            "commit-tree",
            tree.trim(),
            "-p",
            &base,
            "-p",
            head,
            "-m",
            "queue candidate",
        ]);
        self.remote_git(&["update-ref", "refs/heads/group", group.trim(), ZERO]);
        self.write(
            "event",
            &json!({"merge_group": {"base_ref": "refs/heads/main", "base_sha": base,
                                    "head_sha": group.trim()}}),
        );
    }

    fn row(&self, pr: &Value) -> Value {
        json!({"id": "ENTRY", "baseCommit": {"oid": self.rev("group^1")},
               "headCommit": {"oid": self.rev("group")}, "pullRequest": pr})
    }

    fn graphql(&self) -> Value {
        let query = self.named("query=");
        let open_pr = self.promotion();
        let number = open_pr.get("number").cloned().unwrap_or(json!(7));
        let pr = json!({"id": format!("PR{number}"), "number": number, "isCrossRepository": false,
                        "headRefOid": open_pr.get("headRefOid"), "headRefName": open_pr.get("headRefName")});
        let entry = self.read("entry");
        let mut state = pr.clone();
        let main = self.rev("main");
        let merged = truthy(&self.read("merged"));
        let merged_at = truthy(&self.read("merged")).then_some(MERGED_AT);
        let merge_commit =
            truthy(&self.read("merged")).then(|| json!({"oid": self.read("merged")}));
        update(
            &mut state,
            json!({"baseRefOid": main, "baseRefName": "main", "mergeQueueEntry": entry,
                   "state": if merged { "MERGED" } else { "OPEN" },
                   "mergedAt": merged_at, "mergeCommit": merge_commit}),
        );
        if query.contains("pullRequest(number:$n)") {
            assert!(
                self.holds(&format!("n={number}"))
                    && self.holds("repo=shop")
                    && self.holds("owner=acme")
            );
            if !truthy(&open_pr) {
                return json!({"repository": {"pullRequest": null}});
            }
            let checks = open_pr
                .get("statusCheckRollup")
                .cloned()
                .unwrap_or(json!([]));
            let checks = checks.as_array().unwrap();
            let green = !checks.is_empty()
                && checks
                    .iter()
                    .all(|check| check.get("conclusion") == Some(&json!("SUCCESS")));
            let rollup = json!({"state": if green { "SUCCESS" } else { "PENDING" }});
            update(
                &mut state,
                json!({"commits": {"nodes": [{"commit": {"oid": pr["headRefOid"], "statusCheckRollup": rollup}}]}}),
            );
            return json!({"repository": {"pullRequest": state}});
        }
        if query.contains("enqueuePullRequest(input") {
            let head = pr["headRefOid"].as_str().unwrap();
            assert!(
                !truthy(&entry)
                    && self.holds(&format!("pr=PR{number}"))
                    && self.holds(&format!("head={head}"))
            );
            assert!(query.contains("expectedHeadOid:$head") && !truthy(&self.read("merged")));
            self.interrupt_at("before enqueue");
            if self.has("created.json") {
                self.create_group(&open_pr);
            }
            self.write("entry", &json!({"id": "ENTRY"}));
            let count = if self.has("enqueue-count.json") {
                self.read("enqueue-count").as_i64().unwrap()
            } else {
                0
            };
            self.write("enqueue-count", &json!(count + 1));
            self.interrupt_at("after enqueue");
            if self.has("lose-enqueue-reply") {
                std::process::exit(1);
            }
            return json!({"enqueuePullRequest": {"mergeQueueEntry": self.row(&pr)}});
        }
        if query.contains("entries(first:") {
            assert!(self.holds("branch=main"));
            let nodes = if truthy(&entry) {
                json!([self.row(&pr)])
            } else {
                json!([])
            };
            return json!({"repository": {"mergeQueue": {"entries": {"nodes": nodes,
                "pageInfo": {"hasNextPage": false, "endCursor": null}}}}});
        }
        if query.contains("dequeuePullRequest(input") {
            assert!(query.contains("id:$pr") && self.holds(&format!("pr=PR{number}")));
            if truthy(&self.read("race")) {
                self.finish();
                std::process::exit(1);
            }
            self.write("entry", &Value::Null);
            if self.has("readback-offline") {
                std::process::exit(1);
            }
            return json!({"dequeuePullRequest": {"mergeQueueEntry": self.row(&pr)}});
        }
        if query.contains("node(id:$pr)") {
            if self.has("readback-offline") {
                std::process::exit(1);
            }
            return json!({"node": state});
        }
        panic!("{:?}", self.args)
    }

    fn pr_list(&self) -> Value {
        if self.after("--json") == "number,headRefName,isCrossRepository,autoMergeRequest" {
            return self.read("armed");
        }
        let state = self.after("--state");
        let listed = self.has("merged-list.json");
        let mut rows: Vec<Value> = if state == "merged" {
            if listed {
                self.read("merged-list").as_array().unwrap().clone()
            } else {
                Vec::new()
            }
        } else {
            let mut rows = if listed && truthy(&self.read("merged")) {
                Vec::new()
            } else {
                self.read("open").as_array().unwrap().clone()
            };
            if state == "all" && listed {
                rows.extend(self.read("merged-list").as_array().unwrap().clone());
            }
            if self.has("other-open.json") {
                let mut other = self.read("other-open").as_array().unwrap().clone();
                other.extend(rows);
                rows = other;
            }
            rows
        };
        if self.holds("--head") && (self.has("other-open.json") || self.has("created.json")) {
            let head = self.after("--head");
            rows.retain(|pr| {
                !pr.get("isCrossRepository").is_some_and(truthy)
                    && pr.get("headRefName") == Some(&json!(head))
            });
        }
        if self.holds("-L") {
            rows.truncate(self.after("-L").parse().unwrap());
        }
        Value::Array(rows)
    }

    fn pr_create(&self) -> Value {
        assert!(!truthy(&self.read("open")));
        let branch = self.after("--head");
        let closed = if self.has("closed.json") {
            self.read("closed")
        } else {
            json!([])
        };
        let number = closed
            .as_array()
            .unwrap()
            .iter()
            .map(|pr| pr["number"].as_i64().unwrap())
            .max()
            .unwrap_or(6)
            + 1;
        let url = format!("https://github.com/acme/shop/pull/{number}");
        let pull = json!({"number": number, "url": url, "headRefName": branch,
                          "headRefOid": self.rev(&format!("refs/heads/{branch}")),
                          "baseRefName": self.after("--base"), "title": self.after("--title"),
                          "body": self.after("--body"), "isCrossRepository": false,
                          "statusCheckRollup": []});
        self.write("created", &pull);
        self.write("open", &json!([pull]));
        writeln!(crate::support::stand_in::output(), "{url}").unwrap();
        Value::Null
    }

    fn pr_edit(&self) -> Value {
        let mut rows = self.read("open");
        let number = self.arg(2).to_owned();
        let (title, body) = (self.after("--title"), self.after("--body"));
        let found = rows.as_array_mut().unwrap().iter_mut().find(|pull| {
            pull["number"].as_u64().map(|n| n.to_string()).as_deref() == Some(number.as_str())
        });
        let Some(pull) = found else {
            panic!("{:?}", self.args)
        };
        update(pull, json!({"title": title, "body": body}));
        self.write("open", &rows);
        Value::Null
    }

    fn workflow_runs(&self, head: &str) -> Value {
        let mut run = json!({"id": 42, "path": ".github/workflows/check.yml", "head_sha": head,
                             "head_branch": "trunk", "repository": {"full_name": "acme/shop"},
                             "head_repository": {"full_name": "acme/shop"}, "status": "completed",
                             "conclusion": "success", "run_attempt": 1, "event": "push"});
        let requested = self.arg(1).split("head_sha=").nth(1).unwrap();
        let requested = requested.split('&').next().unwrap().to_owned();
        update(&mut run, json!({"head_sha": requested}));
        update(&mut run, self.read("run"));
        if requested != head {
            if self.has("entry.json")
                && Some(&json!(requested)) == self.promotion().get("headRefOid")
            {
                update(&mut run, json!({"id": 44}));
            } else {
                update(&mut run, json!({"conclusion": "failure"}));
            }
        }
        json!({"total_count": 1, "workflow_runs": [run]})
    }

    fn jobs(&self, head: &str) -> Value {
        let path = self.arg(1);
        let mut jobs = Vec::new();
        for name in self.read("jobs").as_array().unwrap() {
            let mut job = json!({"name": name, "run_id": 42, "head_sha": head,
                                 "status": "completed", "conclusion": "success"});
            update(&mut job, self.read("job"));
            if path.contains("/runs/44/") {
                update(
                    &mut job,
                    json!({"run_id": 44, "head_sha": self.promotion()["headRefOid"]}),
                );
            }
            if path.contains("/runs/43/") {
                update(
                    &mut job,
                    json!({"run_id": 43, "head_sha": self.rev("group")}),
                );
                update(&mut job, self.read("group-job"));
            }
            jobs.push(job);
        }
        json!({"total_count": jobs.len(), "jobs": jobs})
    }

    fn github(&self) -> Value {
        let head = self.rev("trunk");
        let api = self.arg(0) == "api";
        let path = self.arg(1).to_owned();
        if api && path.contains("/git/matching-refs/") {
            let prefix = format!("refs/{}", path.split("/git/matching-refs/").nth(1).unwrap());
            let refs = self.remote_git(&["for-each-ref", "--format=%(refname) %(objectname)"]);
            let rows: Vec<Value> = refs
                .lines()
                .filter_map(|line| line.split_once(' '))
                .filter(|(name, _)| name.starts_with(&prefix))
                .map(|(name, sha)| json!({"ref": name, "object": {"sha": sha, "type": "commit"}}))
                .collect();
            return if self.holds("--slurp") {
                json!([rows])
            } else {
                json!(rows)
            };
        }
        if api && path.ends_with("/git/refs") {
            let (name, sha) = (self.named("ref="), self.named("sha="));
            self.remote_git(&["update-ref", &name, &sha, ZERO]);
            return json!({"ref": name, "object": {"sha": sha}});
        }
        if api && path.contains("/git/refs/") && self.args[2..] == ["-X", "DELETE"] {
            let name = format!("refs/{}", path.split("/git/refs/").nth(1).unwrap());
            self.remote_git(&["update-ref", "-d", &name]);
            self.interrupt_at("after intent delete");
            return Value::Null;
        }
        if self.args == ["finish"] {
            self.finish();
            return Value::Null;
        }
        if self.args.len() >= 2 && self.args[..2] == ["api", "graphql"] {
            return json!({"data": self.graphql()});
        }
        if api && path.contains("actions/variables/") {
            return json!({"value": self.read("queue-branch")});
        }
        if api && path.contains("/git/ref/heads/") {
            return json!({"object": {"sha": self.rev(path.rsplit('/').next().unwrap())}});
        }
        if api && path.contains("/issues?") {
            return self.read("issues");
        }
        if api && path.ends_with("/pulls/7") {
            let state = if truthy(&self.read("merged")) {
                "closed"
            } else {
                "open"
            };
            let sha = self.promotion()["headRefOid"].clone();
            return json!({"number": 7, "state": state, "head": {"sha": sha},
                          "merged_at": self.read("merged"), "merge_commit_sha": self.read("merged")});
        }
        if api && path.contains("/pulls?") {
            if path.contains("state=open") {
                let open = self.read("open");
                let rows: Vec<Value> = open
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|pr| json!({"number": pr["number"], "draft": false}))
                    .collect();
                return json!(rows);
            }
            if self.has("advance-after-history") {
                fs::remove_file(self.dir.join("advance-after-history")).unwrap();
                self.write("entry", &json!({"id": "ENTRY"}));
                self.finish();
                return json!([]);
            }
            return if truthy(&self.read("merged")) {
                json!([{"merged_at": MERGED_AT, "updated_at": MERGED_AT, "number": 7,
                        "merge_commit_sha": self.read("merged")}])
            } else {
                json!([])
            };
        }
        if api && path.ends_with("/actions/runs/43") {
            return json!({"id": 43, "event": "merge_group", "head_sha": self.rev("group"),
                          "run_attempt": 1, "path": ".github/workflows/check.yml",
                          "head_repository": {"full_name": "acme/shop"}});
        }
        if api && path.contains("/actions/artifacts?name=macos-postmerge-") {
            let sha = path.split("name=macos-postmerge-").nth(1).unwrap();
            let sha = sha.split('&').next().unwrap();
            return json!({"total_count": 1, "artifacts": [{
                "name": format!("macos-postmerge-{sha}"), "expired": false,
                "workflow_run": {"id": 45}}]});
        }
        if api && path.ends_with("/actions/runs/45") {
            return json!({"id": 45, "event": "schedule", "head_branch": "main",
                          "status": "completed", "conclusion": "success",
                          "path": ".github/workflows/macos-postmerge.yml",
                          "head_repository": {"full_name": "acme/shop"}});
        }
        let verb = (self.arg(0), self.arg(1));
        if verb == ("issue", "list") {
            return self.read("issues");
        }
        if verb == ("pr", "list") {
            return self.pr_list();
        }
        if self.holds("--disable-auto") {
            fs::write(self.dir.join("armed.json"), "[]").unwrap();
            return Value::Null;
        }
        if verb == ("pr", "close") {
            self.write("closed", &self.read("open"));
            fs::write(self.dir.join("open.json"), "[]").unwrap();
            return Value::Null;
        }
        if verb == ("pr", "create") {
            return self.pr_create();
        }
        if verb == ("pr", "edit") {
            return self.pr_edit();
        }
        if api && path.contains("/rules/branches/") {
            return self.read("rules");
        }
        if api && path.contains("/actions/workflows/") {
            return self.workflow_runs(&head);
        }
        if api && path.contains("/actions/runs?created=") {
            let mut runs = if self.has("entry.json") && truthy(&self.read("entry")) {
                json!([{"id": 43, "run_attempt": 1}])
            } else {
                json!([])
            };
            if self.has("inventory.json") {
                runs = self.read("inventory");
            }
            let count = runs.as_array().map_or(0, Vec::len);
            return json!([{"total_count": count, "workflow_runs": runs}]);
        }
        if api && path.contains("/attempts/1/jobs") {
            return self.jobs(&head);
        }
        panic!("{:?}", self.args)
    }
}
