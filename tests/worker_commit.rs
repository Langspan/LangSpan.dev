#![cfg(unix)]
//! End-to-end real-binary linked-worktree tests for ADR 0062 Slice 2 (issue
//! #981): confined per-job request channel, strict ADR 0026 unattended commit
//! publisher, zero direct Git metadata write access when enrolled, live
//! revocation while a worker is running, idempotent request replay, and parent
//! SHA recovery.

mod support;

use serde_json::{Value, json};
use std::{
    fs,
    io::Write as _,
    os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _},
    path::PathBuf,
    process::{Command, Output, Stdio},
    time::Duration,
};

const GH_STUB: &str = r#"#!/bin/sh
case "$*" in
  *"page=1"*) cat "$WC_TEST_RECORD/issues.json" ;;
  *) echo '[]' ;;
esac
"#;

const TEMPLATE: &str = "Resolve issue #{issue} in {repo}.\n";

struct LinkedWorld {
    base: PathBuf,
    primary: PathBuf,
    linked: PathBuf,
    remote: PathBuf,
    state: PathBuf,
    ro_probe_dir: PathBuf,
    ro_probe_file: PathBuf,
    _daemon: support::Owned,
}

impl LinkedWorld {
    fn new(name: &str) -> Self {
        let raw = PathBuf::from(format!("/tmp/lswce2e-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&raw);
        for dir in ["primary", "bin", "record", "agents", "ro-probe"] {
            fs::create_dir_all(raw.join(dir)).unwrap();
        }
        support::private_dir(&raw.join("state"));
        let base = fs::canonicalize(&raw).unwrap();
        let primary = base.join("primary");
        let linked = base.join("linked");
        let remote = base.join("remote.git");
        let state = base.join("state");
        let ro_probe_dir = base.join("ro-probe");
        let ro_probe_file = ro_probe_dir.join("sentinel");
        fs::write(&ro_probe_file, b"langspan-policy-boundary-probe\n").unwrap();
        fs::set_permissions(&ro_probe_file, fs::Permissions::from_mode(0o400)).unwrap();
        fs::set_permissions(&ro_probe_dir, fs::Permissions::from_mode(0o500)).unwrap();

        support::git(
            &base,
            &["init", "-q", "--bare", "-b", "trunk", "remote.git"],
        );
        support::git(&primary, &["init", "-q", "-b", "main"]);
        support::git(&primary, &["config", "--local", "user.name", "Owner"]);
        support::git(
            &primary,
            &["config", "--local", "user.email", "owner@example.invalid"],
        );
        fs::create_dir_all(primary.join(".langspan")).unwrap();
        let land = json!({"version": 1, "onto": "trunk", "remote": "origin", "gate": ["true"]});
        fs::write(primary.join(".langspan/land.json"), land.to_string()).unwrap();
        let mix = r#"{"version": 2, "mix": {"feature": 70, "bug": 20, "enabler": 10}, "wip": {"per_area": 1}}"#;
        fs::write(primary.join(".langspan/work-mix.json"), mix).unwrap();
        fs::write(primary.join(".langspan/dispatch.md"), TEMPLATE).unwrap();
        let initial = (1..=20).map(|n| format!("line {n}\n")).collect::<String>();
        fs::write(primary.join("shared.txt"), &initial).unwrap();
        support::git(&primary, &["add", "."]);
        support::git(&primary, &["commit", "-qm", "init"]);
        let url = "https://github.com/o/r";
        support::git(&primary, &["remote", "add", "origin", url]);
        let rewrite = format!("url.{}.insteadOf", remote.display());
        support::git(&primary, &["config", &rewrite, url]);
        support::git(&primary, &["push", "-q", "origin", "main:trunk"]);
        support::git(
            &primary,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                "work/981",
                linked.to_str().unwrap(),
                "main",
            ],
        );
        let linked = fs::canonicalize(&linked).unwrap();

        let gh_path = base.join("bin/gh");
        fs::write(&gh_path, GH_STUB).unwrap();
        fs::set_permissions(&gh_path, fs::Permissions::from_mode(0o755)).unwrap();

        let daemon = support::coordinator(&state);
        let world = Self {
            base,
            primary,
            linked,
            remote,
            state,
            ro_probe_dir,
            ro_probe_file,
            _daemon: daemon,
        };
        world.grant_dispatch(true);
        let added = world.langspan(
            &[
                "workspace",
                "add",
                "ws-linked",
                world.linked.to_str().unwrap(),
                "--request-id",
                "w1",
            ],
            &[],
        );
        assert!(added.status.success(), "{added:?}");
        world
    }

    fn grant_dispatch(&self, on: bool) {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(self.state.join("config.json"))
            .unwrap();
        file.write_all(json!({"dispatch": on}).to_string().as_bytes())
            .unwrap();
    }

    fn set_issues(&self, issues: &[u64]) {
        let items: Vec<Value> = issues
            .iter()
            .map(|n| json!({"number": n, "title": format!("Issue {n}"), "labels": []}))
            .collect();
        fs::write(
            self.base.join("record/issues.json"),
            Value::from(items).to_string(),
        )
        .unwrap();
    }

    fn write_queue(&self, text: &str) -> PathBuf {
        let path = self.base.join("queue.tsv");
        fs::write(&path, text).unwrap();
        path
    }

    fn write_codex(&self, body: &str) {
        let path = self.base.join("bin/codex");
        fs::write(&path, body).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn langspan(&self, args: &[&str], extra_env: &[(&str, &str)]) -> Output {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_langspan"));
        cmd.current_dir(&self.linked)
            .env("LANGSPAN_AUTOSTART", "off")
            .env(
                "PATH",
                format!("{}:/usr/bin:/bin", self.base.join("bin").display()),
            )
            .env("WC_TEST_RECORD", self.base.join("record"))
            .env("CODEX_HOME", self.base.join("agents"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .arg("--state-dir")
            .arg(&self.state)
            .args(args)
            .stdin(Stdio::null());
        for (k, v) in extra_env {
            cmd.env(k, v);
        }
        cmd.output().unwrap()
    }

    fn claude_hook_edit(&self, session: &str, tool_id: &str, path: &str, new_content: &str) {
        let full = self.linked.join(path);
        let pre = json!({
            "hook_event_name": "PreToolUse",
            "session_id": session,
            "tool_use_id": tool_id,
            "tool_name": "Write",
            "cwd": self.linked.to_str().unwrap(),
            "tool_input": {"file_path": full.to_str().unwrap(), "content": new_content}
        });
        let run_hook = |payload: &Value| {
            let mut child = Command::new(env!("CARGO_BIN_EXE_langspan"))
                .current_dir(&self.linked)
                .env("LANGSPAN_AUTOSTART", "off")
                .args([
                    "hook",
                    "claude-code",
                    "--state-dir",
                    self.state.to_str().unwrap(),
                    "--workspace",
                    "ws-linked",
                    "--root",
                    self.linked.to_str().unwrap(),
                ])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap();
            child
                .stdin
                .take()
                .unwrap()
                .write_all(payload.to_string().as_bytes())
                .unwrap();
            let out = child.wait_with_output().unwrap();
            assert!(out.status.success(), "{out:?}");
        };
        run_hook(&pre);
        fs::write(&full, new_content).unwrap();
        let post = json!({
            "hook_event_name": "PostToolUse",
            "session_id": session,
            "tool_use_id": tool_id,
            "tool_name": "Write",
            "cwd": self.linked.to_str().unwrap(),
            "tool_input": {"file_path": full.to_str().unwrap(), "content": new_content},
            "tool_response": {"filePath": full.to_str().unwrap()}
        });
        run_hook(&post);
    }

    fn remote_trunk(&self) -> String {
        String::from_utf8(
            Command::new("git")
                .current_dir(&self.remote)
                .args(["rev-parse", "refs/heads/trunk"])
                .output()
                .unwrap()
                .stdout,
        )
        .unwrap()
        .trim()
        .to_owned()
    }
}

impl Drop for LinkedWorld {
    fn drop(&mut self) {
        let _ = fs::set_permissions(&self.ro_probe_dir, fs::Permissions::from_mode(0o700));
        let _ = fs::set_permissions(&self.ro_probe_file, fs::Permissions::from_mode(0o600));
        let _ = fs::remove_dir_all(&self.base);
    }
}

#[test]
fn enrolled_codex_dispatch_commits_only_owned_lines_removes_git_writes_and_parent_recovers_sha() {
    let world = LinkedWorld::new("e2e");
    let remote_before = world.remote_trunk();
    let langspan_bin = env!("CARGO_BIN_EXE_langspan");

    // Owner enables worker-commit policy for exact linked worktree + local branch.
    let enable = world.langspan(
        &[
            "dispatch",
            "worker-commit",
            "enable",
            "--root",
            world.linked.to_str().unwrap(),
            "--branch",
            "work/981",
            "--json",
        ],
        &[],
    );
    assert!(enable.status.success(), "{enable:?}");

    // Peer stages a hunk on line 2, leaves an unstaged hunk on line 7, and an
    // unobserved edit changes line 12 plus creates unobserved.txt.
    let orig = fs::read_to_string(world.linked.join("shared.txt")).unwrap();
    let v1 = orig.replace("line 2\n", "line 2 PEER_STAGED_SECRET\n");
    world.claude_hook_edit("peer-1", "t1", "shared.txt", &v1);
    support::git(&world.linked, &["add", "shared.txt"]);

    let v2 = v1.replace("line 7\n", "line 7 PEER_UNSTAGED_SECRET\n");
    world.claude_hook_edit("peer-1", "t2", "shared.txt", &v2);

    let v3 = v2.replace("line 12\n", "line 12 UNOBSERVED_OWNER\n");
    fs::write(world.linked.join("shared.txt"), &v3).unwrap();
    fs::write(world.linked.join("unobserved.txt"), "owner generated\n").unwrap();

    // Stand-in Codex script:
    // - `login`: succeeds
    // - `sandbox`: runs the real policy-boundary probe against read-only dir
    // - `exec`: records args & env, journals the enrolled worker's edit to line
    //   18 under its enrolled session_id, exercises the real CLI request
    //   command (valid commit, idempotent replay, payload mismatch, wrong
    //   token, unobserved path refusal).
    let codex_script = format!(
        r#"#!/bin/sh
set -eu
case "$1" in
  login) exit 0 ;;
  sandbox)
    while [ "$#" -gt 0 ]; do
      if [ "$1" = "--" ]; then shift; break; fi
      shift
    done
    if [ "$(id -u)" -eq 0 ]; then
      printf 'langspan-policy-denied:%s\n' "$7"
      exit 0
    fi
    "$1" "$2" "$3" "$4" "{ro_dir}/create" "{ro_file}" "$7"
    exit $?
    ;;
  exec) ;;
  *) exit 100 ;;
esac
rec="$WC_TEST_RECORD/worker"
mkdir -p "$rec"
for arg in "$@"; do printf '%s\n' "$arg"; done > "$rec/args"
printf '%s' "${{LANGSPAN_WORKER_COMMIT_SOCKET:-}}" > "$rec/socket"
printf '%s' "${{LANGSPAN_WORKER_COMMIT_TOKEN:-}}" > "$rec/token"
printf '%s' "${{SSH_AUTH_SOCK:-}}" > "$rec/ssh"
printf '%s' "${{GIT_ASKPASS:-}}" > "$rec/askpass"
cat > "$rec/prompt"

# Wait for started.jsonl so the stand-in worker can journal under the
# trusted-side session_id assigned to this job (mirroring Codex hooks).
i=0
while [ ! -s "$LANGSPAN_STATE_DIR/dispatch/started.jsonl" ] && [ "$i" -lt 200 ]; do
  i=$((i + 1))
done
session=$(python3 -c 'import json,sys; print(json.loads(open(sys.argv[1]).read().splitlines()[-1])["session_id"])' "$LANGSPAN_STATE_DIR/dispatch/started.jsonl")
host_sid="${{session#codex.}}"
patch="*** Begin Patch\n*** Update File: shared.txt\n@@\n-line 18\n+line 18 WORKER_OWNED_LINE\n*** End Patch"

# PreToolUse Codex apply_patch hook
python3 -c 'import json,sys; print(json.dumps({{"hook_event_name":"PreToolUse","session_id":sys.argv[1],"tool_use_id":"w-op-1","tool_name":"apply_patch","cwd":sys.argv[2],"tool_input":{{"command":sys.argv[3]}}}}))' "$host_sid" "$PWD" "$(printf "$patch")" \
  | "{bin}" hook codex --state-dir "$LANGSPAN_STATE_DIR" --workspace ws-linked --root "$PWD" > /dev/null

python3 -c 'p="shared.txt"; s=open(p).read().replace("line 18\n","line 18 WORKER_OWNED_LINE\n"); open(p,"w").write(s)'

# PostToolUse Codex apply_patch hook
python3 -c 'import json,sys; print(json.dumps({{"hook_event_name":"PostToolUse","session_id":sys.argv[1],"tool_use_id":"w-op-1","tool_name":"apply_patch","cwd":sys.argv[2],"tool_input":{{"command":sys.argv[3]}},"tool_response":"Success. Updated the following files:\nM shared.txt\n"}}))' "$host_sid" "$PWD" "$(printf "$patch")" \
  | "{bin}" hook codex --state-dir "$LANGSPAN_STATE_DIR" --workspace ws-linked --root "$PWD" > /dev/null

# 1. Wrong token refused (exit 1)
if LANGSPAN_WORKER_COMMIT_TOKEN="0000000000000000000000000000000000000000000000000000000000000000" \
   "{bin}" dispatch worker-commit request --request-id req-bad-tok -m "bad tok" --json > "$rec/bad_tok.json"; then
  echo "expected wrong token to fail" >&2
  exit 11
fi

# 2. Path filter on unobserved.txt refused without claiming (exit 1)
if "{bin}" dispatch worker-commit request --request-id req-unobs -m "claim" --path unobserved.txt --json > "$rec/unobs.json"; then
  echo "expected unobserved path claim to fail" >&2
  exit 12
fi

# 3. Valid commit request on shared.txt succeeds (exit 0)
"{bin}" dispatch worker-commit request --request-id req-e2e-1 -m "worker owned edit" --path shared.txt --json > "$rec/ok.json"

# 4. Idempotent replay of exact same request-id + payload returns recorded SHA with replayed=true
"{bin}" dispatch worker-commit request --request-id req-e2e-1 -m "worker owned edit" --path shared.txt --json > "$rec/replay.json"

# 5. Reusing same request-id with different message fails with conflict (exit 1)
if "{bin}" dispatch worker-commit request --request-id req-e2e-1 -m "different message" --path shared.txt --json > "$rec/mismatch.json"; then
  echo "expected payload mismatch to fail" >&2
  exit 13
fi
"#,
        ro_dir = world.ro_probe_dir.display(),
        ro_file = world.ro_probe_file.display(),
        bin = langspan_bin,
    );
    world.write_codex(&codex_script);
    world.set_issues(&[981]);
    let queue = world.write_queue("981 -\n");

    let run = world.langspan(
        &[
            "dispatch",
            "run",
            "--once",
            "--json",
            "--queue",
            queue.to_str().unwrap(),
            "--host",
            "codex",
            "--model",
            "test-openai-model",
        ],
        &[
            ("SSH_AUTH_SOCK", "/tmp/fake-ssh.sock"),
            ("GIT_ASKPASS", "/bin/true"),
        ],
    );
    assert!(run.status.success(), "{run:?}");

    let pass: Value = serde_json::from_slice(&run.stdout).unwrap();
    let rec = world.base.join("record/worker");
    let args = fs::read_to_string(rec.join("args")).unwrap();
    let common_git = world.primary.join(".git").canonicalize().unwrap();
    let wt_git = common_git.join("worktrees/linked").canonicalize().unwrap();

    // Enrolled Codex profile has ZERO direct Git metadata write access.
    assert!(
        args.contains("extends=\":workspace\",filesystem={}"),
        "enrolled worker must not have filesystem Git writes: {args}"
    );
    assert!(!args.contains(common_git.to_str().unwrap()), "{args}");
    assert!(!args.contains(wt_git.to_str().unwrap()), "{args}");
    assert_eq!(fs::read_to_string(rec.join("ssh")).unwrap(), "");
    assert_eq!(fs::read_to_string(rec.join("askpass")).unwrap(), "");

    let socket_path = PathBuf::from(fs::read_to_string(rec.join("socket")).unwrap());
    assert!(!socket_path.as_os_str().is_empty());
    assert!(
        !socket_path.exists(),
        "per-job socket {} must be removed after worker finishes",
        socket_path.display()
    );

    let bad_tok: Value =
        serde_json::from_slice(&fs::read(rec.join("bad_tok.json")).unwrap()).unwrap();
    assert_eq!(bad_tok["status"], "refused");
    let unobs: Value = serde_json::from_slice(&fs::read(rec.join("unobs.json")).unwrap()).unwrap();
    assert_eq!(unobs["status"], "conflict");
    let ok: Value = serde_json::from_slice(&fs::read(rec.join("ok.json")).unwrap()).unwrap();
    assert_eq!(ok["status"], "committed");
    assert_eq!(ok["replayed"], false);
    let sha = ok["commit"]
        .as_str()
        .expect("40-char commit sha")
        .to_owned();
    assert_eq!(sha.len(), 40, "{sha}");

    let replay: Value =
        serde_json::from_slice(&fs::read(rec.join("replay.json")).unwrap()).unwrap();
    assert_eq!(replay["status"], "committed");
    assert_eq!(replay["replayed"], true);
    assert_eq!(replay["commit"], sha);

    let mismatch: Value =
        serde_json::from_slice(&fs::read(rec.join("mismatch.json")).unwrap()).unwrap();
    assert_eq!(mismatch["status"], "conflict");
    assert!(mismatch["commit"].is_null());

    // Parent session recovers the exact commit SHA from Pass.started AND from
    // durable dispatch job records.
    assert_eq!(pass["started"][0]["commits"], json!([sha]));

    // Verify Git tree & shared index preservation.
    let head = String::from_utf8(
        Command::new("git")
            .current_dir(&world.linked)
            .args(["rev-parse", "HEAD"])
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap()
    .trim()
    .to_owned();
    assert_eq!(head, sha);

    let blob = String::from_utf8(
        Command::new("git")
            .current_dir(&world.linked)
            .args(["show", &format!("{sha}:shared.txt")])
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    assert!(blob.contains("line 18 WORKER_OWNED_LINE\n"), "{blob}");
    assert!(!blob.contains("PEER_STAGED_SECRET"), "{blob}");
    assert!(!blob.contains("PEER_UNSTAGED_SECRET"), "{blob}");
    assert!(!blob.contains("UNOBSERVED_OWNER"), "{blob}");

    let cached = String::from_utf8(
        Command::new("git")
            .current_dir(&world.linked)
            .args(["diff", "--cached"])
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    assert!(cached.contains("PEER_STAGED_SECRET"), "{cached}");
    assert!(!cached.contains("WORKER_OWNED_LINE"), "{cached}");
    assert_eq!(world.remote_trunk(), remote_before);
}

#[test]
fn default_dispatch_unchanged_when_policy_off_and_live_revocation_blocks_running_worker() {
    let world = LinkedWorld::new("revoke");
    let langspan_bin = env!("CARGO_BIN_EXE_langspan");
    world.set_issues(&[982]);
    let queue = world.write_queue("982 -\n");

    // 1. Policy OFF: default Codex dispatch keeps Git metadata writes and sets
    // no worker-commit channel env vars.
    let default_codex = r#"#!/bin/sh
case "$1" in
  login|sandbox) exit 0 ;;
  exec) ;;
  *) exit 100 ;;
esac
rec="$WC_TEST_RECORD/default"
mkdir -p "$rec"
for arg in "$@"; do printf '%s\n' "$arg"; done > "$rec/args"
printf '%s' "${LANGSPAN_WORKER_COMMIT_SOCKET:-}" > "$rec/socket"
cat > "$rec/prompt"
"#;
    world.write_codex(default_codex);
    let default_run = world.langspan(
        &[
            "dispatch",
            "run",
            "--once",
            "--json",
            "--queue",
            queue.to_str().unwrap(),
            "--host",
            "codex",
            "--model",
            "test-openai-model",
        ],
        &[],
    );
    assert!(default_run.status.success(), "{default_run:?}");
    let default_rec = world.base.join("record/default");
    support::wait_until("default worker args", Duration::from_secs(15), || {
        default_rec.join("args").exists()
    });
    let default_args = fs::read_to_string(default_rec.join("args")).unwrap();
    let common_git = world.primary.join(".git").canonicalize().unwrap();
    assert!(
        default_args.contains(common_git.to_str().unwrap()),
        "{default_args}"
    );
    assert_eq!(fs::read_to_string(default_rec.join("socket")).unwrap(), "");

    // 2. Enable policy, launch an enrolled worker that signals readiness, then
    // revoke policy live while the worker & channel are running -> request is
    // immediately refused with zero commit.
    let enable = world.langspan(
        &[
            "dispatch",
            "worker-commit",
            "enable",
            "--root",
            world.linked.to_str().unwrap(),
            "--branch",
            "work/981",
        ],
        &[],
    );
    assert!(enable.status.success(), "{enable:?}");

    let ready_flag = world.base.join("record/worker-ready");
    let go_flag = world.base.join("record/worker-go");
    let live_codex = format!(
        r#"#!/bin/sh
set -eu
case "$1" in
  login) exit 0 ;;
  sandbox)
    while [ "$#" -gt 0 ]; do
      if [ "$1" = "--" ]; then shift; break; fi
      shift
    done
    if [ "$(id -u)" -eq 0 ]; then
      printf 'langspan-policy-denied:%s\n' "$7"
      exit 0
    fi
    "$1" "$2" "$3" "$4" "{ro_dir}/create" "{ro_file}" "$7"
    exit $?
    ;;
  exec) ;;
  *) exit 100 ;;
esac
cat > /dev/null
touch "{ready}"
i=0
while [ ! -f "{go}" ] && [ "$i" -lt 400 ]; do
  i=$((i + 1))
  /bin/sleep 0.02
done
if "{bin}" dispatch worker-commit request --request-id req-live-rev -m "after live revoke" --json > "$WC_TEST_RECORD/live_rev.json"; then
  exit 20
fi
exit 0
"#,
        ro_dir = world.ro_probe_dir.display(),
        ro_file = world.ro_probe_file.display(),
        ready = ready_flag.display(),
        go = go_flag.display(),
        bin = langspan_bin,
    );
    world.write_codex(&live_codex);

    let child = Command::new(langspan_bin)
        .current_dir(&world.linked)
        .env("LANGSPAN_AUTOSTART", "off")
        .env(
            "PATH",
            format!("{}:/usr/bin:/bin", world.base.join("bin").display()),
        )
        .env("WC_TEST_RECORD", world.base.join("record"))
        .env("CODEX_HOME", world.base.join("agents"))
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .args([
            "--state-dir",
            world.state.to_str().unwrap(),
            "dispatch",
            "run",
            "--once",
            "--json",
            "--queue",
            queue.to_str().unwrap(),
            "--host",
            "codex",
            "--model",
            "test-openai-model",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();

    support::wait_until("enrolled worker started", Duration::from_secs(15), || {
        ready_flag.exists()
    });
    // Revoke live while the enrolled worker and its per-job socket are running!
    let disable = world.langspan(
        &[
            "dispatch",
            "worker-commit",
            "disable",
            "--root",
            world.linked.to_str().unwrap(),
            "--branch",
            "work/981",
        ],
        &[],
    );
    assert!(disable.status.success(), "{disable:?}");
    fs::write(&go_flag, "go").unwrap();

    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "{out:?}");
    let rev_resp: Value =
        serde_json::from_slice(&fs::read(world.base.join("record/live_rev.json")).unwrap())
            .unwrap();
    assert_eq!(rev_resp["status"], "refused", "{rev_resp:?}");
    assert!(rev_resp["commit"].is_null());
}
