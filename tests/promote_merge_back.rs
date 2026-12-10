#![cfg(unix)]
//! `langspan promote` merges the default branch back into the integration
//! branch (issue #877), under the push turn: before it opens a pull
//! request, and again after a promotion merged.

use serde_json::{Value, json};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::PathBuf,
    process::{Command, Output},
};

mod support;
use support::{Owned, git};

const URL: &str = "https://github.com/acme/shop.git";
const GH: &str = r#"#!/bin/sh
dir=$(dirname "$0")
case "$1 $2" in
  "repo view") cat "$dir/methods.json" 2>/dev/null || echo '{"mergeCommitAllowed":true,"squashMergeAllowed":true}' ;;
  "pr list")
    while [ $# -gt 0 ]; do [ "$1" = --state ] && state=$2; shift; done
    cat "$dir/$state.json" 2>/dev/null || echo "[]" ;;
  "pr create") echo "https://github.com/acme/shop/pull/7" ;;
  "pr close") : > "$dir/closed"; echo '[]' > "$dir/open.json" ;;
  "pr merge")
    while [ $# -gt 0 ]; do
      case "$1" in
        --match-head-commit) head=$2 ;;
        --merge|--squash) method=$1 ;;
      esac
      shift
    done
    hub="$dir/../hub.git"
    tree=$(git --git-dir="$hub" rev-parse "$head^{tree}")
    set -- -p refs/heads/main
    case "$method" in --merge) set -- "$@" -p "$head" ;; --squash) ;; *) exit 1 ;; esac
    commit=$(git --git-dir="$hub" -c user.name=gh -c user.email=gh@example.invalid \
      commit-tree "$tree" "$@" -m "feat: land from trunk (#7)") || exit 1
    git --git-dir="$hub" update-ref refs/heads/main "$commit" ;;
esac
"#;

struct World {
    base: PathBuf,
    daemon: Owned,
}

impl Drop for World {
    fn drop(&mut self) {
        self.daemon.stop();
        let _ = fs::remove_dir_all(&self.base);
    }
}

impl World {
    /// `main` with three files; `trunk` from it deletes `gone.txt` and
    /// changes `shared.txt`; then `main` changes both and adds a changelog,
    /// as a release does. `work` is registered with a coordinator.
    fn new(snapshot: bool) -> Self {
        Self::gated(snapshot, json!(["true"]))
    }
    fn gated(snapshot: bool, gate: Value) -> Self {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let base = fs::canonicalize(std::env::temp_dir())
            .unwrap()
            .join(format!("ls-merge-back-{}-{id}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(base.join("bin")).unwrap();
        let gh = base.join("bin/gh");
        support::write_executable(&gh, GH);
        let hub = base.join("hub.git");
        let hub = hub.to_str().unwrap();
        git(
            &base,
            &["init", "-q", "--bare", "--initial-branch=main", hub],
        );
        git(&base, &["init", "-q", "--initial-branch=main", "work"]);
        let work = base.join("work");
        git(&work, &["config", "user.name", "Dev"]);
        git(&work, &["config", "user.email", "dev@example.invalid"]);
        git(&work, &["remote", "add", "origin", URL]);
        git(&work, &["config", &format!("url.{hub}.insteadOf"), URL]);
        fs::create_dir(work.join(".langspan")).unwrap();
        let config = json!({"version": 1, "onto": "trunk", "gate": gate, "snapshot": snapshot});
        fs::write(work.join(".langspan/land.json"), config.to_string()).unwrap();
        fs::write(work.join("gone.txt"), "old\n").unwrap();
        fs::write(work.join("shared.txt"), "one\n").unwrap();
        let commit = |message: &str| {
            git(&work, &["add", "-A"]);
            git(&work, &["commit", "-q", "-m", message]);
        };
        commit("chore: start");
        git(&work, &["push", "-q", "origin", "main"]);
        git(&work, &["checkout", "-q", "-b", "trunk"]);
        fs::remove_file(work.join("gone.txt")).unwrap();
        fs::write(work.join("shared.txt"), "trunk\n").unwrap();
        commit("refactor: drop gone.txt");
        git(&work, &["push", "-q", "origin", "trunk"]);
        git(&work, &["checkout", "-q", "main"]);
        fs::write(work.join("gone.txt"), "main\n").unwrap();
        fs::write(work.join("shared.txt"), "main\n").unwrap();
        fs::write(work.join("CHANGELOG.md"), "## 1.0.0\n").unwrap();
        commit("chore(main): release 1.0.0 (#8)");
        git(&work, &["push", "-q", "origin", "main"]);
        git(&work, &["checkout", "-q", "trunk"]);
        let state = base.join("state");
        fs::create_dir(&state).unwrap();
        fs::set_permissions(&state, fs::Permissions::from_mode(0o700)).unwrap();
        let daemon = support::coordinator(&state);
        let world = Self { base, daemon };
        let add = ["workspace", "add", "app", work.to_str().unwrap()];
        let added = world.run(&[&add[..], &["--request-id", "ws"]].concat());
        assert!(added.status.success(), "{added:?}");
        world
    }
    fn hub(&self, args: &[&str]) -> String {
        git(&self.base.join("hub.git"), args).trim().to_owned()
    }
    fn run(&self, args: &[&str]) -> Output {
        let path = format!(
            "{}:{}",
            self.base.join("bin").display(),
            std::env::var("PATH").unwrap()
        );
        Command::new(support::langspan_executable())
            .arg("--state-dir")
            .arg(self.base.join("state"))
            .args(args)
            .current_dir(self.base.join("work"))
            .env("PATH", path)
            .env("LANGSPAN_AUTOSTART", "off")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .output()
            .unwrap()
    }
    fn promote(&self, flags: &[&str]) -> (i32, Value) {
        let output = self.run(&[&["promote", "--json"], flags].concat());
        let value = serde_json::from_slice(&output.stdout)
            .unwrap_or_else(|_| json!({"said": format!("{output:?}")}));
        (output.status.code().unwrap(), value)
    }
}

#[test]
fn promote_merges_the_default_branch_back_with_the_integration_branchs_side_winning() {
    let w = World::new(false);
    let (trunk, main) = (
        w.hub(&["rev-parse", "trunk"]),
        w.hub(&["rev-parse", "main"]),
    );

    let (code, said) = w.promote(&[]);
    assert_eq!((code, &said["result"]), (0, &json!("opened")), "{said}");
    let merged = &said["merged_back"];
    assert_eq!(merged["result"], "merged", "{said}");
    assert_eq!(merged["main"], main.as_str());
    let tip = w.hub(&["rev-parse", "trunk"]);
    assert_eq!(merged["commit"], tip.as_str());
    assert_eq!(
        w.hub(&["rev-list", "--parents", "-n", "1", "trunk"]),
        format!("{tip} {trunk} {main}"),
        "a merge of main onto trunk, pushed without force"
    );
    assert_eq!(
        w.hub(&["log", "-1", "--format=%s", "trunk"]),
        "Merge main into trunk"
    );
    assert_eq!(w.hub(&["ls-tree", "--name-only", "trunk", "gone.txt"]), "");
    assert_eq!(w.hub(&["show", "trunk:shared.txt"]), "trunk");
    assert_eq!(w.hub(&["show", "trunk:CHANGELOG.md"]), "## 1.0.0");
    assert_eq!(w.hub(&["rev-parse", "main"]), main, "main is not pushed to");

    let (code, said) = w.promote(&[]);
    assert_eq!(code, 0, "{said}");
    assert!(said.get("merged_back").is_none(), "{said}");
    assert_eq!(w.hub(&["rev-parse", "trunk"]), tip);

    let open = json!([{"number": 7, "url": "https://github.com/acme/shop/pull/7",
        "title": "t", "body": "b", "headRefOid": tip,
        "statusCheckRollup": [{"name": "Linux", "status": "COMPLETED", "conclusion": "SUCCESS"}]}]);
    fs::write(w.base.join("bin/open.json"), open.to_string()).unwrap();
    fs::write(
        w.base.join("bin/methods.json"),
        r#"{"mergeCommitAllowed":false,"squashMergeAllowed":true}"#,
    )
    .unwrap();
    let (code, said) = w.promote(&["--merge"]);
    assert_eq!(
        (code, &said["result"]),
        (0, &json!("merge_requested")),
        "{said}"
    );
    let squash = w.hub(&["rev-parse", "main"]);
    assert_ne!(squash, main, "GitHub merged");
    assert_eq!(w.hub(&["show", "-s", "--format=%P", "main"]), main);
    assert_eq!(said["merged_back"]["result"], "merged", "{said}");
    assert_eq!(said["merged_back"]["main"], squash.as_str());
    w.hub(&["merge-base", "--is-ancestor", "main", "trunk"]);
}

#[test]
fn two_promotions_preserve_each_landed_head_and_merge_back_without_new_content() {
    let w = World::new(false);
    let (_, start) = w.promote(&[]);
    assert_eq!(start["merged_back"]["result"], "merged", "{start}");
    let work = w.base.join("work");
    for change in ["first", "second"] {
        git(&work, &["fetch", "-q", "origin"]);
        git(&work, &["merge", "--ff-only", "origin/trunk"]);
        fs::write(work.join("feature"), change).unwrap();
        git(&work, &["add", "feature"]);
        git(&work, &["commit", "-qm", "fix: update feature"]);
        git(&work, &["push", "-q", "origin", "trunk"]);
        let head = w.hub(&["rev-parse", "trunk"]);
        let main = w.hub(&["rev-parse", "main"]);
        let open = json!([{"number":7,"url":"https://github.com/acme/shop/pull/7",
            "title":"t","body":"b","headRefOid":head,
            "statusCheckRollup":[{"name":"Linux","status":"COMPLETED","conclusion":"SUCCESS"}]}]);
        fs::write(w.base.join("bin/open.json"), open.to_string()).unwrap();
        let (code, said) = w.promote(&["--merge"]);
        assert_eq!(
            (code, &said["result"]),
            (0, &json!("merge_requested")),
            "{said}"
        );
        let parents = w.hub(&["show", "-s", "--format=%P", "main"]);
        assert_eq!(
            parents,
            format!("{main} {head}"),
            "{change} promotion lost the checked head"
        );
        assert_eq!(said["merged_back"]["result"], "merged", "{said}");
        w.hub(&["merge-base", "--is-ancestor", "main", "trunk"]);
        w.hub(&["diff", "--exit-code", &head, "main"]);
        w.hub(&["diff", "--exit-code", "main", "trunk"]);
        println!(
            "{change}: {} parents {parents}, synced tree {}",
            w.hub(&["rev-parse", "main"]),
            w.hub(&["rev-parse", "trunk^{tree}"])
        );
    }
}

/// The merge's tree is new (main's release meets trunk's changes), so the
/// gate runs on it; when it fails, trunk is left as it was.
#[test]
fn a_merge_back_the_gate_fails_on_is_not_pushed() {
    let w = World::gated(
        false,
        json!(["sh", "-c", "echo red; test ! -e CHANGELOG.md"]),
    );
    let (trunk, main) = (
        w.hub(&["rev-parse", "trunk"]),
        w.hub(&["rev-parse", "main"]),
    );
    let (code, said) = w.promote(&[]);
    assert_eq!(code, 0, "{said}");
    let merged = &said["merged_back"];
    assert_eq!(merged["result"], "gate_failed", "{said}");
    assert_eq!(merged["main"], main.as_str());
    assert_eq!(w.hub(&["rev-parse", "trunk"]), trunk, "nothing was pushed");
    let log = fs::read_to_string(merged["log"].as_str().unwrap()).unwrap();
    assert!(log.contains("red"), "{log}");
}

fn gate_counting_runs_and_failing_while_fail_exists() -> Value {
    json!([
        "sh",
        "-c",
        "d=$(git rev-parse --path-format=absolute --git-common-dir); echo run >> \"$d/gate-runs\"; test ! -e \"$d/fail\""
    ])
}

fn gate_runs(w: &World) -> usize {
    fs::read_to_string(w.base.join("work/.git/gate-runs"))
        .unwrap_or_default()
        .lines()
        .count()
}

#[test]
fn a_merge_back_reuses_the_gates_passed_or_failed_record_for_exactly_its_tree_issue_1178() {
    let w = World::gated(false, gate_counting_runs_and_failing_while_fail_exists());
    let trunk = w.hub(&["rev-parse", "trunk"]);
    let (code, said) = w.promote(&[]);
    assert_eq!(code, 0, "{said}");
    assert_eq!(said["merged_back"]["result"], "merged", "{said}");
    assert_eq!(gate_runs(&w), 1);
    let gated = w.hub(&["rev-parse", "trunk^{tree}"]);
    w.hub(&["update-ref", "refs/heads/trunk", &trunk]);
    let (code, said) = w.promote(&[]);
    assert_eq!(code, 0, "{said}");
    assert_eq!(said["merged_back"]["result"], "merged", "{said}");
    assert_eq!(gate_runs(&w), 1, "the passed record answered");
    assert_eq!(w.hub(&["rev-parse", "trunk^{tree}"]), gated);

    let w = World::gated(false, gate_counting_runs_and_failing_while_fail_exists());
    let trunk = w.hub(&["rev-parse", "trunk"]);
    fs::write(w.base.join("work/.git/fail"), "").unwrap();
    let mut said = Value::Null;
    for _ in 0..2 {
        let code;
        (code, said) = w.promote(&[]);
        assert_eq!(code, 0, "{said}");
        assert_eq!(said["merged_back"]["result"], "gate_failed", "{said}");
    }
    assert_eq!(gate_runs(&w), 1, "the failed record answered");
    assert_eq!(w.hub(&["rev-parse", "trunk"]), trunk, "nothing was pushed");
    let log = fs::read_to_string(said["merged_back"]["log"].as_str().unwrap()).unwrap();
    assert!(log.contains("already failed"), "{log}");
}

const GATE_TOOL: &str = "langspan-merge-back-gate-tool";

fn gate_calling_a_tool(announces_steps_like_land_tier1_without_cargo: bool) -> Value {
    let count =
        "d=$(git rev-parse --path-format=absolute --git-common-dir); echo run >> \"$d/gate-runs\"";
    let script = if announces_steps_like_land_tier1_without_cargo {
        format!(
            "{count}; command -v {GATE_TOOL} >/dev/null || {{ echo \"land-gate: failed: [Errno 2] No such file or directory: '{GATE_TOOL}'\" >&2; exit 1; }}; echo \"land-gate: 2026-12-10T09:00:00Z {GATE_TOOL} (limit 5s)\"; {GATE_TOOL}"
        )
    } else {
        format!("{count}; {GATE_TOOL}")
    };
    json!(["sh", "-c", script])
}

fn install_gate_tool_failing_while_fail_exists(w: &World) {
    support::write_executable(
        w.base.join("bin").join(GATE_TOOL),
        "#!/bin/sh\nd=$(git rev-parse --path-format=absolute --git-common-dir)\ntest ! -e \"$d/fail\"\n",
    );
}

#[test]
fn a_merge_back_gate_that_could_not_start_its_tool_runs_again_once_it_can_issue_1361() {
    for steps in [true, false] {
        let w = World::gated(false, gate_calling_a_tool(steps));
        let trunk = w.hub(&["rev-parse", "trunk"]);
        let (code, first) = w.promote(&[]);
        assert_eq!(code, 0, "{first}");
        assert_eq!(w.hub(&["rev-parse", "trunk"]), trunk, "nothing was pushed");

        install_gate_tool_failing_while_fail_exists(&w);
        let (code, said) = w.promote(&[]);
        assert_eq!(code, 0, "{said}");
        assert_eq!(
            said["merged_back"]["result"], "merged",
            "steps {steps}: a retry with the tool reused the first run: {said}"
        );
        assert_eq!(gate_runs(&w), 2, "steps {steps}: the gate ran again");
        w.hub(&["merge-base", "--is-ancestor", "main", "trunk"]);

        let merged = &first["merged_back"];
        assert_eq!(merged["result"], "not_now", "steps {steps}: {first}");
        let reason = merged["reason"].as_str().unwrap();
        for words in [
            "the gate could not start",
            &format!("`{GATE_TOOL}` is missing"),
            "no check ran",
            "a retry runs the gate again",
        ] {
            assert!(reason.contains(words), "steps {steps}: {reason}");
        }
    }
}

#[test]
fn a_merge_back_gate_that_failed_a_check_it_started_is_still_reused_issue_1361() {
    let count =
        "d=$(git rev-parse --path-format=absolute --git-common-dir); echo run >> \"$d/gate-runs\"";
    let step_running_a_missing_binary = json!([
        "sh",
        "-c",
        format!("{count}; echo \"land-gate: 2026-12-10T09:00:00Z {GATE_TOOL}\"; {GATE_TOOL}")
    ]);
    for (case, gate, tool_fails) in [
        ("a started step failed", gate_calling_a_tool(true), true),
        (
            "a started step ran a missing binary (exit 127)",
            step_running_a_missing_binary,
            false,
        ),
    ] {
        let w = World::gated(false, gate);
        if tool_fails {
            install_gate_tool_failing_while_fail_exists(&w);
            fs::write(w.base.join("work/.git/fail"), "").unwrap();
        }
        let trunk = w.hub(&["rev-parse", "trunk"]);
        for _ in 0..2 {
            let (code, said) = w.promote(&[]);
            assert_eq!(code, 0, "{case}: {said}");
            assert_eq!(
                said["merged_back"]["result"], "gate_failed",
                "{case}: {said}"
            );
        }
        assert_eq!(gate_runs(&w), 1, "{case}: the failed record answered");
        assert_eq!(
            w.hub(&["rev-parse", "trunk"]),
            trunk,
            "{case}: nothing was pushed"
        );
    }
}

/// A merge that leaves trunk's tree as it is, as merging back a snapshot
/// promotion does, is pushed without running the gate again.
#[test]
fn a_merge_back_that_keeps_trunks_tree_skips_the_gate() {
    let w = World::gated(true, json!(["false"]));
    let (trunk, main) = (
        w.hub(&["rev-parse", "trunk"]),
        w.hub(&["rev-parse", "main"]),
    );
    let snapshot = w.hub(&[
        "-c",
        "user.name=gh",
        "-c",
        "user.email=gh@example.invalid",
        "commit-tree",
        &format!("{trunk}^{{tree}}"),
        "-p",
        &main,
        "-m",
        "snapshot",
    ]);
    w.hub(&["update-ref", "refs/heads/main", &snapshot, &main]);
    let (code, said) = w.promote(&[]);
    assert_eq!(code, 0, "{said}");
    assert_eq!(said["merged_back"]["result"], "merged", "{said}");
    assert_eq!(
        w.hub(&["rev-parse", "trunk^{tree}"]),
        w.hub(&["rev-parse", &format!("{trunk}^{{tree}}")])
    );
}

#[test]
fn a_red_line_holds_the_merge_back_until_a_green_verdict() {
    let w = World::new(false);
    let main = w.hub(&["rev-parse", "main"]);
    let trunk = w.hub(&["rev-parse", "trunk"]);
    let base = w.hub(&["merge-base", "main", "trunk"]);
    w.hub(&["update-ref", "refs/heads/main", &base, &main]);
    let check = |conclusion: &str| {
        let open = json!([{"number": 7, "url": "https://github.com/acme/shop/pull/7",
            "title": "t", "body": "b", "headRefOid": trunk,
            "statusCheckRollup": [{"name": "Linux", "status": "COMPLETED", "conclusion": conclusion}]}]);
        fs::write(w.base.join("bin/open.json"), open.to_string()).unwrap();
        let (code, result) = w.promote(&[]);
        assert_eq!(code, 0, "{result}");
        result
    };
    assert_eq!(check("FAILURE")["line"]["verdict"], "red");
    w.hub(&["update-ref", "refs/heads/main", &main, &base]);
    let held = check("SUCCESS");
    assert_eq!(held["merged_back"]["result"], "not_now", "{held}");
    assert_eq!(held["line"]["verdict"], "green", "{held}");
    assert_eq!(w.hub(&["rev-parse", "trunk"]), trunk);
    assert_eq!(check("SUCCESS")["merged_back"]["result"], "merged");
    w.hub(&["merge-base", "--is-ancestor", "main", "trunk"]);
}

#[test]
fn a_conflicting_snapshot_is_replaced_after_main_is_merged_back() {
    let w = World::new(true);
    let old = w.hub(&["rev-parse", "trunk"]);
    let name = format!("promote/{}", &old[..12]);
    w.hub(&["update-ref", &format!("refs/heads/{name}"), &old]);
    let open = json!([{"number": 7, "url": "https://github.com/acme/shop/pull/7",
        "title": "t", "body": "b", "headRefOid": old, "headRefName": name,
        "mergeable": "CONFLICTING", "statusCheckRollup": []}]);
    let bin = w.base.join("bin");
    fs::write(bin.join("open.json"), open.to_string()).unwrap();

    let (code, dry) = w.promote(&["--dry-run"]);
    assert_eq!(code, 0, "{dry}");
    assert_eq!(w.hub(&["rev-parse", "trunk"]), old);
    assert!(!bin.join("closed").exists());

    let (code, said) = w.promote(&[]);
    assert_eq!((code, &said["result"]), (0, &json!("opened")), "{said}");
    assert!(bin.join("closed").exists());
    let tip = w.hub(&["rev-parse", "trunk"]);
    w.hub(&["merge-base", "--is-ancestor", "main", "trunk"]);
    assert_eq!(
        w.hub(&["rev-parse", &format!("promote/{}", &tip[..12])]),
        tip
    );
}

#[test]
fn a_merge_back_after_a_squash_promotion_does_not_bring_back_what_trunk_removed_issue_1192() {
    let w = World::new(false);
    let work = w.base.join("work");
    let commit = |message: &str| {
        git(&work, &["add", "-A"]);
        git(&work, &["commit", "-q", "-m", message]);
        git(&work, &["rev-parse", "HEAD"]).trim().to_owned()
    };
    git(&work, &["checkout", "-q", "main"]);
    fs::write(work.join("notes.md"), "keep\n").unwrap();
    commit("docs: notes");
    git(&work, &["push", "-q", "origin", "main"]);
    let (code, said) = w.promote(&[]);
    assert_eq!(said["merged_back"]["result"], "merged", "{code} {said}");
    git(&work, &["fetch", "-q", "origin"]);
    git(&work, &["checkout", "-q", "-B", "trunk", "origin/trunk"]);
    fs::write(work.join("notes.md"), "keep\nparagraph\n").unwrap();
    let promoted = commit("docs: promoted");
    git(&work, &["push", "-q", "origin", "trunk"]);
    git(&work, &["checkout", "-q", "-B", "main", "origin/main"]);
    git(&work, &["merge", "-q", "--squash", "origin/trunk"]);
    let squash = commit("docs: land 1 change(s) from trunk (#7)");
    git(&work, &["push", "-q", "origin", "main"]);
    git(&work, &["checkout", "-q", "trunk"]);
    fs::write(work.join("notes.md"), "keep\n").unwrap();
    commit("docs: drop the paragraph");
    git(&work, &["push", "-q", "origin", "trunk"]);
    let merged = json!([{"headRefOid": promoted, "headRefName": "trunk", "isCrossRepository": false,
        "mergedAt": "2026-12-04T15:30:26Z", "mergeCommit": {"oid": squash}}]);
    fs::write(w.base.join("bin/merged.json"), merged.to_string()).unwrap();
    let (code, said) = w.promote(&[]);
    assert_eq!(said["merged_back"]["result"], "merged", "{code} {said}");
    assert_eq!(w.hub(&["show", "trunk:notes.md"]), "keep");
}
