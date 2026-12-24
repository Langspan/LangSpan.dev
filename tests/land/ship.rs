#![cfg(unix)]
//! `langspan ship`: a session's own commits put on its pull-request branch,
//! and that branch brought up to date with the default branch, without a
//! checkout. These run the real binary against real Git repositories with a
//! bare remote, because what they verify is Git's behavior: the in-memory
//! cherry-pick, the fast-forward-only push and that the shared checkout is
//! left exactly as it was. `ship` does not talk to the coordinator.

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

use crate::support;

/// `support::git`'s stdout without its trailing newline.
fn git_out(root: &Path, args: &[&str]) -> String {
    support::git(root, args).trim().to_owned()
}

/// A bare remote with `main`, and a shared checkout on `trunk` holding
/// commits of two sessions and another session's uncommitted edit.
struct World {
    base: PathBuf,
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}

impl World {
    fn new() -> Self {
        let base = support::scratch_dir("ls-ship");
        let hub = base.join("hub.git");
        git_out(
            &base,
            &[
                "init",
                "--quiet",
                "--bare",
                "--initial-branch=main",
                hub.to_str().unwrap(),
            ],
        );
        let work = base.join("work");
        git_out(
            &base,
            &[
                "clone",
                "--quiet",
                hub.to_str().unwrap(),
                work.to_str().unwrap(),
            ],
        );
        git_out(&work, &["config", "user.name", "Dev"]);
        git_out(&work, &["config", "user.email", "dev@example.invalid"]);
        git_out(&work, &["checkout", "--quiet", "-b", "main"]);
        for file in ["a.txt", "b.txt", "c.txt"] {
            fs::write(work.join(file), "base\n").unwrap();
        }
        git_out(&work, &["add", "."]);
        git_out(&work, &["commit", "--quiet", "-m", "base"]);
        git_out(&work, &["push", "--quiet", "origin", "main"]);
        git_out(&work, &["remote", "set-head", "origin", "--auto"]);
        git_out(&work, &["checkout", "--quiet", "-b", "trunk"]);
        Self { base }
    }

    fn work(&self) -> PathBuf {
        self.base.join("work")
    }

    fn hub(&self) -> PathBuf {
        self.base.join("hub.git")
    }

    /// Commit `text` to `file` on the shared checkout's branch as `author`.
    fn commit(&self, file: &str, text: &str, author: &str) -> String {
        let work = self.work();
        fs::write(work.join(file), text).unwrap();
        git_out(&work, &["add", file]);
        git_out(
            &work,
            &[
                "commit",
                "--quiet",
                "--author",
                &format!("{author} <{author}@example.invalid>"),
                "-m",
                &format!("change {file}"),
            ],
        );
        git_out(&work, &["rev-parse", "HEAD"])
    }

    fn ship(&self, args: &[&str]) -> (i32, String, String) {
        let output = Command::new(env!("CARGO_BIN_EXE_langspan"))
            .arg("ship")
            .args(args)
            .current_dir(self.work())
            .env("LANGSPAN_AUTOSTART", "off")
            .output()
            .unwrap();
        (
            output.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&output.stdout).into_owned(),
            String::from_utf8_lossy(&output.stderr).into_owned(),
        )
    }

    /// `file` as `branch` of the remote has it.
    fn remote_file(&self, branch: &str, file: &str) -> String {
        git_out(&self.hub(), &["show", &format!("{branch}:{file}")])
    }

    /// HEAD, the index and the working tree of the shared checkout.
    fn checkout_state(&self) -> (String, String, String) {
        let work = self.work();
        (
            git_out(&work, &["rev-parse", "HEAD"]),
            git_out(&work, &["status", "--porcelain=v1", "--branch"]),
            fs::read_to_string(work.join("b.txt")).unwrap(),
        )
    }
}

#[test]
fn ships_only_the_named_commits_onto_a_new_branch_from_the_default_branch() {
    let world = World::new();
    let mine_a = world.commit("a.txt", "mine\n", "me");
    world.commit("b.txt", "theirs\n", "other");
    let mine_c = world.commit("c.txt", "mine\n", "me");
    fs::write(world.work().join("b.txt"), "theirs, uncommitted\n").unwrap();
    git_out(&world.work(), &["add", "b.txt"]);
    fs::write(world.work().join("b.txt"), "theirs, unstaged\n").unwrap();
    let before = world.checkout_state();

    let (code, out, err) = world.ship(&["feat", &mine_a, &mine_c]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(out.contains("Shipped 2 commit(s) to origin/feat"), "{out}");
    assert!(out.contains("a new branch from origin/main"), "{out}");

    assert_eq!(world.remote_file("feat", "a.txt"), "mine");
    assert_eq!(world.remote_file("feat", "c.txt"), "mine");
    assert_eq!(world.remote_file("feat", "b.txt"), "base");
    let hub = world.hub();
    assert_eq!(git_out(&hub, &["rev-list", "--count", "main..feat"]), "2");
    assert_eq!(
        git_out(&hub, &["log", "-1", "--format=%an %s", "feat"]),
        "me change c.txt"
    );
    assert_eq!(
        git_out(&hub, &["rev-parse", "feat~2"]),
        git_out(&hub, &["rev-parse", "main"])
    );
    assert_eq!(git_out(&hub, &["rev-list", "--count", "main"]), "1");
    assert_eq!(world.checkout_state(), before);
}

/// Issue #1883 field report: named commits that already sit on the remote
/// tip were re-created with a new committer date, so the hashes workers had
/// cited were gone from the branch. A commit whose parent is the tip so far
/// is kept as it is.
#[test]
fn named_commits_that_already_sit_on_the_tip_are_shipped_as_they_are() {
    let world = World::new();
    git_out(
        &world.work(),
        &["reset", "--quiet", "--hard", "origin/main"],
    );
    let first = world.commit("a.txt", "one\n", "me");
    let second = world.commit("c.txt", "two\n", "me");

    let (code, out, err) = world.ship(&["feat", &first, &second]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(out.contains("Shipped 2 commit(s) to origin/feat"), "{out}");
    let hub = world.hub();
    assert_eq!(git_out(&hub, &["rev-parse", "feat"]), second);
    assert_eq!(git_out(&hub, &["rev-parse", "feat~1"]), first);
}

#[test]
fn a_second_ship_fast_forwards_the_branch_and_a_repeat_ships_nothing() {
    let world = World::new();
    let first = world.commit("a.txt", "one\n", "me");
    assert_eq!(world.ship(&["feat", &first]).0, 0);
    let tip = git_out(&world.hub(), &["rev-parse", "feat"]);
    let second = world.commit("c.txt", "two\n", "me");

    let (code, out, err) = world.ship(&["feat", &first, &second]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(out.contains("Shipped 1 commit(s) to origin/feat"), "{out}");
    assert!(out.contains("a fast-forward"), "{out}");
    assert_eq!(git_out(&world.hub(), &["rev-parse", "feat~1"]), tip);

    let (code, out, _) = world.ship(&["feat", &second]);
    assert_eq!(code, 0);
    assert!(out.contains("Nothing to ship"), "{out}");
    let (code, out, _) = world.ship(&["feat", &second, "--json"]);
    assert_eq!(code, 0);
    let answer: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(answer["result"], "nothing_to_ship", "{out}");
    assert_eq!(answer["onto"], "origin/feat", "{out}");
}

#[test]
fn a_conflict_pushes_nothing_and_names_the_paths() {
    let world = World::new();
    let first = world.commit("a.txt", "one\n", "me");
    assert_eq!(world.ship(&["feat", &first]).0, 0);
    let tip = git_out(&world.hub(), &["rev-parse", "feat"]);
    let work = world.work();
    git_out(&work, &["checkout", "--quiet", "-b", "elsewhere", "main"]);
    let clash = world.commit("a.txt", "clash\n", "me");
    git_out(&work, &["checkout", "--quiet", "trunk"]);

    let (code, out, err) = world.ship(&["feat", &clash]);
    assert_eq!(code, 1, "{out}{err}");
    assert!(
        out.contains("does not apply cleanly onto origin/feat"),
        "{out}"
    );
    assert!(out.contains("  a.txt"), "{out}");
    assert!(out.contains("Nothing was pushed"), "{out}");
    assert_eq!(git_out(&world.hub(), &["rev-parse", "feat"]), tip);
}

#[test]
fn a_push_the_remote_refuses_is_reported_and_not_forced() {
    let world = World::new();
    let hook = world.hub().join("hooks/pre-receive");
    support::write_executable(&hook, "#!/bin/sh\necho 'protected by policy' >&2\nexit 1\n");
    let first = world.commit("a.txt", "one\n", "me");

    let (code, out, err) = world.ship(&["feat", &first]);
    assert_eq!(code, 1, "{out}{err}");
    assert!(out.contains("origin refused the push"), "{out}");
    assert!(out.contains("protected by policy"), "{out}");
    assert!(out.contains("Nothing was forced"), "{out}");
}

#[test]
fn refuses_the_default_branch_merges_and_an_empty_list() {
    let world = World::new();
    let mine = world.commit("a.txt", "one\n", "me");
    for branch in ["main", "HEAD", "refs/heads/feat"] {
        let (code, _, err) = world.ship(&[branch, &mine]);
        assert_eq!(code, 1, "{branch}: {err}");
        assert!(err.contains("not shipped to"), "{branch}: {err}");
    }
    let (code, _, err) = world.ship(&["feat"]);
    assert_eq!(code, 1);
    assert!(err.contains("name the commits to ship"), "{err}");

    let work = world.work();
    git_out(&work, &["checkout", "--quiet", "-b", "side", "main"]);
    world.commit("c.txt", "side\n", "me");
    git_out(&work, &["checkout", "--quiet", "trunk"]);
    git_out(&work, &["merge", "--quiet", "--no-edit", "side"]);
    let merge = git_out(&work, &["rev-parse", "HEAD"]);
    let (code, out, err) = world.ship(&["feat", &merge]);
    assert_eq!(code, 1, "{out}{err}");
    assert!(err.contains("is a merge commit"), "{err}");
    assert!(git_out(&world.hub(), &["branch", "--list", "feat"]).is_empty());
}

#[test]
fn sync_merges_the_default_branch_into_the_pull_request_branch() {
    let world = World::new();
    let mine = world.commit("a.txt", "mine\n", "me");
    assert_eq!(world.ship(&["feat", &mine]).0, 0);
    let (code, out, _) = world.ship(&["feat", "--sync"]);
    assert_eq!(code, 0);
    assert!(out.contains("already contains origin/main"), "{out}");

    let work = world.work();
    git_out(&work, &["checkout", "--quiet", "main"]);
    world.commit("c.txt", "main moved\n", "other");
    git_out(&work, &["push", "--quiet", "origin", "main"]);
    git_out(&work, &["checkout", "--quiet", "trunk"]);
    let before = world.checkout_state();

    let (code, out, err) = world.ship(&["feat", "--sync"]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(out.contains("Merged origin/main into origin/feat"), "{out}");
    let hub = world.hub();
    git_out(&hub, &["merge-base", "--is-ancestor", "main", "feat"]);
    assert_eq!(world.remote_file("feat", "a.txt"), "mine");
    assert_eq!(world.remote_file("feat", "c.txt"), "main moved");
    assert_eq!(world.checkout_state(), before);
}

#[test]
fn sync_with_a_conflict_pushes_nothing_and_names_the_paths() {
    let world = World::new();
    let mine = world.commit("a.txt", "mine\n", "me");
    assert_eq!(world.ship(&["feat", &mine]).0, 0);
    let tip = git_out(&world.hub(), &["rev-parse", "feat"]);
    let work = world.work();
    git_out(&work, &["checkout", "--quiet", "main"]);
    world.commit("a.txt", "main's\n", "other");
    git_out(&work, &["push", "--quiet", "origin", "main"]);
    git_out(&work, &["checkout", "--quiet", "trunk"]);

    let (code, out, err) = world.ship(&["feat", "--sync"]);
    assert_eq!(code, 1, "{out}{err}");
    assert!(
        out.contains("Merging origin/main into origin/feat conflicts"),
        "{out}"
    );
    assert!(out.contains("  a.txt"), "{out}");
    assert_eq!(git_out(&world.hub(), &["rev-parse", "feat"]), tip);

    let (code, _, err) = world.ship(&["missing", "--sync"]);
    assert_eq!(code, 1);
    assert!(err.contains("origin has no branch missing"), "{err}");
}

const GITHUB_URL: &str = "git@github.com:acme/shop.git";
const GITHUB_HTTPS_URL: &str = "https://github.com/acme/shop.git";

const GH_STUB: &str = r#"#!/bin/sh
state=$(dirname "$0")/../gh-state
mkdir -p "$state/calls"
n=$(ls "$state/calls" | wc -l | tr -d ' ')
printf '%s\0' "$@" > "$state/calls/$n"
printf '%s\n%s\n%s\n' "$GH_PROMPT_DISABLED" "$GH_NO_UPDATE_NOTIFIER" "$NO_COLOR" > "$state/env"
if [ -f "$state/fail_cmd" ] && [ "$1 $2" = "$(cat "$state/fail_cmd")" ]; then
  exit 1
fi
case "$1 $2" in
  "api repos/"*)
    method=""
    head=""
    base=""
    limit=""
    state_filter=""
    shift 2
    while [ $# -gt 0 ]; do
      case "$1" in
        -X|--method) method="$2"; shift 2 ;;
        -f|--raw-field)
          case "$2" in
            head=*) head="${2#head=}" ;;
            base=*) base="${2#base=}" ;;
            per_page=*) limit="${2#per_page=}" ;;
            state=*) state_filter="${2#state=}" ;;
          esac
          shift 2 ;;
        *) shift ;;
      esac
    done
    if [ "$method" != "GET" ] || [ "$state_filter" != "open" ]; then
      exit 1
    fi
    if [ ! -f "$state/open.jsonl" ]; then
      echo "[]"
      exit 0
    fi
    out="["
    sep=""
    count=0
    while IFS='|' read -r num url_repo h_owner h_name h_ref b_ref cross; do
      [ -z "$num" ] && continue
      if [ -n "$head" ]; then
        case "$head" in
          *:*)
            want_owner="${head%%:*}"
            want_ref="${head#*:}"
            if [ "$h_owner" != "$want_owner" ] || [ "$h_ref" != "$want_ref" ]; then
              continue
            fi ;;
          *)
            if [ "$h_ref" != "$head" ]; then
              continue
            fi ;;
        esac
      fi
      if [ -n "$base" ] && [ "$b_ref" != "$base" ]; then
        continue
      fi
      if [ -n "$limit" ] && [ "$count" -ge "$limit" ]; then
        break
      fi
      row="{\"number\":${num},\"html_url\":\"https://github.com/${url_repo}/pull/${num}\",\"head\":{\"ref\":\"${h_ref}\",\"repo\":{\"full_name\":\"${h_owner}/${h_name}\"}},\"base\":{\"ref\":\"${b_ref}\"}}"
      out="${out}${sep}${row}"
      sep=","
      count=$((count + 1))
    done < "$state/open.jsonl"
    printf '%s]\n' "$out" ;;
  "pr list")
    cat "$state/merged.json" ;;
  "pr create")
    echo "https://github.com/acme/shop/pull/42" ;;
  "pr edit")
    exit 0 ;;
esac
"#;

fn pr_row(
    number: u64,
    url_repo: &str,
    head_owner: &str,
    head_name: &str,
    head: &str,
    base: &str,
    cross: bool,
) -> String {
    format!("{number}|{url_repo}|{head_owner}|{head_name}|{head}|{base}|{cross}")
}

impl World {
    fn with_github_remote(&self) {
        let hub = self.hub();
        let fork = self.base.join("fork.git");
        let work = self.work();
        let bin = self.base.join("bin");
        fs::create_dir_all(&bin).unwrap();
        fs::create_dir_all(self.base.join("gh-state")).unwrap();
        let fake_ssh = bin.join("fake-ssh");
        let ssh_script = format!(
            "#!/bin/sh\nfor arg in \"$@\"; do cmd=\"$arg\"; done\ncase \"$cmd\" in\n  *\"acme/shop.git\"*) repo='{}' ;;\n  *\"fork/shop.git\"*) repo='{}' ;;\n  *) echo \"unexpected remote: $cmd\" >&2; exit 1 ;;\nesac\ncase \"$cmd\" in\n  git-upload-pack*) exec git upload-pack \"$repo\" ;;\n  git-receive-pack*) exec git receive-pack \"$repo\" ;;\n  *) echo \"unexpected ssh command: $cmd\" >&2; exit 1 ;;\nesac\n",
            hub.display(),
            fork.display()
        );
        support::write_executable(&fake_ssh, &ssh_script);
        git_out(&work, &["remote", "set-url", "origin", GITHUB_URL]);
        git_out(
            &work,
            &["config", "core.sshCommand", fake_ssh.to_str().unwrap()],
        );
        git_out(&work, &["config", "http.proxy", "http://127.0.0.1:1"]);
        support::write_executable(bin.join("gh"), GH_STUB);
    }

    fn set_open_prs(&self, rows: &[String]) {
        let mut body = rows.join("\n");
        if !body.is_empty() {
            body.push('\n');
        }
        fs::write(self.base.join("gh-state/open.jsonl"), body).unwrap();
    }

    fn fail_gh_command(&self, subcommand: &str) {
        fs::write(self.base.join("gh-state/fail_cmd"), subcommand).unwrap();
    }

    fn clear_fail_gh(&self) {
        let _ = fs::remove_file(self.base.join("gh-state/fail_cmd"));
    }

    fn gh_calls(&self) -> Vec<Vec<String>> {
        let dir = self.base.join("gh-state/calls");
        let mut calls = Vec::new();
        for n in 0.. {
            let Ok(text) = fs::read_to_string(dir.join(n.to_string())) else {
                break;
            };
            calls.push(text.split_terminator('\0').map(str::to_owned).collect());
        }
        let _ = fs::remove_dir_all(&dir);
        calls
    }

    fn ship_with_path(&self, args: &[&str], path: &str) -> (i32, String, String) {
        let output = Command::new(env!("CARGO_BIN_EXE_langspan"))
            .arg("ship")
            .args(args)
            .current_dir(self.work())
            .env("PATH", path)
            .env("LANGSPAN_AUTOSTART", "off")
            .output()
            .unwrap();
        (
            output.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&output.stdout).into_owned(),
            String::from_utf8_lossy(&output.stderr).into_owned(),
        )
    }

    fn ship_with_stub_gh(&self, args: &[&str]) -> (i32, String, String) {
        let path = format!(
            "{}:{}",
            self.base.join("bin").display(),
            std::env::var("PATH").unwrap()
        );
        self.ship_with_path(args, &path)
    }
}

fn flag_value<'a>(call: &'a [String], flag: &str) -> &'a str {
    let at = call.iter().position(|word| word == flag).unwrap();
    &call[at + 1]
}

#[test]
fn ship_pr_opens_a_pull_request_and_never_merges() {
    let world = World::new();
    world.with_github_remote();
    let mine = world.commit("a.txt", "mine\n", "me");
    let body_path = world.base.join("body.md");
    let body_text = "Summary of change\n\nRefs #12\n";
    fs::write(&body_path, body_text).unwrap();
    let body_arg = body_path.to_str().unwrap();

    let (code, out, err) = world.ship_with_stub_gh(&[
        "feat",
        &mine,
        "--pr",
        "--title",
        "feat: add a",
        "--body-file",
        body_arg,
    ]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(out.contains("Shipped 1 commit(s) to origin/feat"), "{out}");
    assert!(
        out.contains("Opened pull request #42: https://github.com/acme/shop/pull/42"),
        "{out}"
    );
    assert!(!out.contains("gh pr create"), "{out}");

    let calls = world.gh_calls();
    assert_eq!(calls.len(), 2, "{calls:?}");
    assert_eq!(&calls[0][..2], ["api", "repos/acme/shop/pulls"]);
    assert_eq!(flag_value(&calls[0], "-X"), "GET");
    assert!(
        calls[0].contains(&"state=open".to_owned()),
        "{:?}",
        calls[0]
    );
    assert!(
        calls[0].contains(&"head=acme:feat".to_owned()),
        "{:?}",
        calls[0]
    );
    assert!(calls[0].contains(&"base=main".to_owned()), "{:?}", calls[0]);
    assert_eq!(&calls[1][..2], ["pr", "create"]);
    assert_eq!(flag_value(&calls[1], "-R"), "github.com/acme/shop");
    assert_eq!(flag_value(&calls[1], "--head"), "feat");
    assert_eq!(flag_value(&calls[1], "--base"), "main");
    assert_eq!(flag_value(&calls[1], "--title"), "feat: add a");
    assert_eq!(flag_value(&calls[1], "--body"), body_text);
    assert!(
        calls
            .iter()
            .all(|c| c.get(1).map(String::as_str) != Some("merge"))
    );
    assert_eq!(
        fs::read_to_string(world.base.join("gh-state/env")).unwrap(),
        "1\n1\n1\n"
    );

    let (code, out, err) = world.ship_with_stub_gh(&[
        "feat-base",
        &mine,
        "--pr",
        "--title",
        "feat: custom base",
        "--body-file",
        body_arg,
        "--base",
        "release",
        "--json",
    ]);
    assert_eq!(code, 0, "{out}{err}");
    let answer: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(answer["result"], "pushed", "{out}");
    assert_eq!(answer["pr"]["number"], 42, "{out}");
    assert_eq!(
        answer["pr"]["url"], "https://github.com/acme/shop/pull/42",
        "{out}"
    );
    assert_eq!(answer["pr"]["action"], "created", "{out}");
    let calls = world.gh_calls();
    assert!(
        calls[0].contains(&"head=acme:feat-base".to_owned()),
        "{:?}",
        calls[0]
    );
    assert!(
        calls[0].contains(&"base=release".to_owned()),
        "{:?}",
        calls[0]
    );
    assert_eq!(flag_value(&calls[1], "--base"), "release");
    assert!(
        calls
            .iter()
            .all(|c| c.get(1).map(String::as_str) != Some("merge"))
    );
}

#[test]
fn ship_pr_updates_an_existing_open_pull_request_and_never_merges() {
    let world = World::new();
    world.with_github_remote();
    world.set_open_prs(&[pr_row(
        19,
        "acme/shop",
        "acme",
        "shop",
        "feat",
        "main",
        false,
    )]);
    let mine = world.commit("a.txt", "mine\n", "me");
    let body_path = world.base.join("body.md");
    fs::write(&body_path, "Updated body\n").unwrap();
    let body_arg = body_path.to_str().unwrap();

    let (code, out, err) = world.ship_with_stub_gh(&[
        "feat",
        &mine,
        "--pr",
        "--title",
        "feat: updated",
        "--body-file",
        body_arg,
        "--json",
    ]);
    assert_eq!(code, 0, "{out}{err}");
    let answer: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(answer["result"], "pushed", "{out}");
    assert_eq!(answer["pr"]["number"], 19, "{out}");
    assert_eq!(
        answer["pr"]["url"], "https://github.com/acme/shop/pull/19",
        "{out}"
    );
    assert_eq!(answer["pr"]["action"], "updated", "{out}");

    let calls = world.gh_calls();
    assert_eq!(calls.len(), 2, "{calls:?}");
    assert_eq!(&calls[0][..2], ["api", "repos/acme/shop/pulls"]);
    assert!(
        calls[0].contains(&"head=acme:feat".to_owned()),
        "{:?}",
        calls[0]
    );
    assert_eq!(&calls[1][..3], ["pr", "edit", "19"]);
    assert_eq!(flag_value(&calls[1], "-R"), "github.com/acme/shop");
    assert_eq!(flag_value(&calls[1], "--title"), "feat: updated");
    assert_eq!(flag_value(&calls[1], "--body"), "Updated body\n");
    assert!(
        calls
            .iter()
            .all(|c| c.get(1).map(String::as_str) != Some("merge"))
    );

    let (code, out, err) = world.ship_with_stub_gh(&[
        "feat",
        &mine,
        "--pr",
        "--title",
        "feat: updated again",
        "--body-file",
        body_arg,
    ]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(out.contains("Nothing to ship"), "{out}");
    assert!(
        out.contains("Updated pull request #19: https://github.com/acme/shop/pull/19"),
        "{out}"
    );
    let calls = world.gh_calls();
    assert_eq!(calls.len(), 2, "{calls:?}");
    assert_eq!(&calls[1][..3], ["pr", "edit", "19"]);
}

#[test]
fn ship_pr_reports_gh_missing_auth_failure_and_flag_errors() {
    let world = World::new();
    let mine = world.commit("a.txt", "mine\n", "me");
    let body_path = world.base.join("body.md");
    fs::write(&body_path, "Body\n").unwrap();
    let body_arg = body_path.to_str().unwrap();

    let (code, _, err) = world.ship(&["feat", &mine, "--pr"]);
    assert_eq!(code, 1);
    assert!(err.contains("--title"), "{err}");

    let (code, _, err) = world.ship(&["feat", &mine, "--pr", "--title", "t"]);
    assert_eq!(code, 1);
    assert!(err.contains("--body-file"), "{err}");

    let (code, _, err) = world.ship(&["feat", &mine, "--title", "t"]);
    assert_eq!(code, 1);
    assert!(err.contains("--pr"), "{err}");

    let (code, _, err) = world.ship(&[
        "feat",
        "--sync",
        "--pr",
        "--title",
        "t",
        "--body-file",
        body_arg,
    ]);
    assert_eq!(code, 1);
    assert!(err.contains("--sync"), "{err}");

    let (code, _, err) = world.ship(&[
        "feat",
        &mine,
        "--pr",
        "--title",
        "t",
        "--body-file",
        body_arg,
    ]);
    assert_eq!(code, 1);
    assert!(err.contains("is not a github.com remote"), "{err}");
    assert!(git_out(&world.hub(), &["branch", "--list", "feat"]).is_empty());

    world.with_github_remote();
    let no_gh = world.base.join("no-gh");
    fs::create_dir_all(&no_gh).unwrap();
    let git_bin = std::env::split_paths(&std::env::var_os("PATH").unwrap())
        .map(|d| d.join("git"))
        .find(|p| p.is_file())
        .unwrap();
    std::os::unix::fs::symlink(&git_bin, no_gh.join("git")).unwrap();
    let (code, _, err) = world.ship_with_path(
        &[
            "feat",
            &mine,
            "--pr",
            "--title",
            "t",
            "--body-file",
            body_arg,
        ],
        no_gh.to_str().unwrap(),
    );
    assert_eq!(code, 1);
    assert!(err.contains("gh auth login"), "{err}");
    assert!(git_out(&world.hub(), &["branch", "--list", "feat"]).is_empty());

    world.fail_gh_command("api repos/acme/shop/pulls");
    let (code, _, err) = world.ship_with_stub_gh(&[
        "feat",
        &mine,
        "--pr",
        "--title",
        "t",
        "--body-file",
        body_arg,
    ]);
    assert_eq!(code, 1);
    let pushed_tip = git_out(&world.hub(), &["rev-parse", "feat"]);
    assert!(err.contains("origin/feat"), "{err}");
    assert!(err.contains(&pushed_tip), "{err}");
    assert!(
        err.contains("gh api repos/acme/shop/pulls failed (exit 1)"),
        "{err}"
    );
    assert!(err.contains("gh auth status"), "{err}");

    world.clear_fail_gh();
    let (code, out, err) = world.ship_with_stub_gh(&[
        "feat",
        &mine,
        "--pr",
        "--title",
        "t",
        "--body-file",
        body_arg,
    ]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(out.contains("Nothing to ship"), "{out}");
    assert!(
        out.contains("Opened pull request #42: https://github.com/acme/shop/pull/42"),
        "{out}"
    );
    assert_eq!(git_out(&world.hub(), &["rev-parse", "feat"]), pushed_tip);

    world.fail_gh_command("pr create");
    let (code, _, err) = world.ship_with_stub_gh(&[
        "feat",
        &mine,
        "--pr",
        "--title",
        "t",
        "--body-file",
        body_arg,
    ]);
    assert_eq!(code, 1);
    assert!(err.contains("gh pr create failed (exit 1)"), "{err}");
    assert!(err.contains("gh auth status"), "{err}");

    let create_branch = "feat-create-fail";
    let (code, _, err) = world.ship_with_stub_gh(&[
        create_branch,
        &mine,
        "--pr",
        "--title",
        "t",
        "--body-file",
        body_arg,
    ]);
    assert_eq!(code, 1);
    let create_tip = git_out(&world.hub(), &["rev-parse", create_branch]);
    assert!(err.contains("origin/feat-create-fail"), "{err}");
    assert!(err.contains(&create_tip), "{err}");
    assert!(err.contains("gh pr create failed (exit 1)"), "{err}");
    assert!(err.contains("gh auth status"), "{err}");

    world.clear_fail_gh();
    let (code, out, err) = world.ship_with_stub_gh(&[
        create_branch,
        &mine,
        "--pr",
        "--title",
        "t",
        "--body-file",
        body_arg,
    ]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(out.contains("Nothing to ship"), "{out}");
    assert!(
        out.contains("Opened pull request #42: https://github.com/acme/shop/pull/42"),
        "{out}"
    );
    assert_eq!(
        git_out(&world.hub(), &["rev-parse", create_branch]),
        create_tip
    );

    world.set_open_prs(&[pr_row(
        19,
        "acme/shop",
        "acme",
        "shop",
        "feat",
        "main",
        false,
    )]);
    world.fail_gh_command("pr edit");
    let (code, _, err) = world.ship_with_stub_gh(&[
        "feat",
        &mine,
        "--pr",
        "--title",
        "t",
        "--body-file",
        body_arg,
    ]);
    assert_eq!(code, 1);
    assert!(err.contains("gh pr edit failed (exit 1)"), "{err}");
    assert!(err.contains("gh auth status"), "{err}");
    world.clear_fail_gh();
}

#[test]
fn ship_pr_ignores_fork_pull_requests_with_same_branch_name() {
    let world = World::new();
    world.with_github_remote();
    let mine = world.commit("a.txt", "mine\n", "me");
    let body_path = world.base.join("body.md");
    fs::write(&body_path, "Body\n").unwrap();
    let body_arg = body_path.to_str().unwrap();

    world.set_open_prs(&[pr_row(
        77,
        "acme/shop",
        "other",
        "shop",
        "feat",
        "main",
        true,
    )]);
    let (code, out, err) = world.ship_with_stub_gh(&[
        "feat",
        &mine,
        "--pr",
        "--title",
        "feat: same-repo",
        "--body-file",
        body_arg,
        "--json",
    ]);
    assert_eq!(code, 0, "{out}{err}");
    let answer: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(answer["result"], "pushed", "{out}");
    assert_eq!(answer["pr"]["number"], 42, "{out}");
    assert_eq!(answer["pr"]["action"], "created", "{out}");
    let calls = world.gh_calls();
    assert_eq!(calls.len(), 2, "{calls:?}");
    assert_eq!(&calls[0][..2], ["api", "repos/acme/shop/pulls"]);
    assert!(
        calls[0].contains(&"head=acme:feat".to_owned()),
        "{:?}",
        calls[0]
    );
    assert!(calls[0].contains(&"base=main".to_owned()), "{:?}", calls[0]);
    assert_eq!(&calls[1][..2], ["pr", "create"]);

    world.set_open_prs(&[
        pr_row(77, "acme/shop", "other", "shop", "feat", "main", true),
        pr_row(19, "acme/shop", "acme", "shop", "feat", "main", false),
    ]);
    let (code, out, err) = world.ship_with_stub_gh(&[
        "feat",
        &mine,
        "--pr",
        "--title",
        "feat: update same-repo",
        "--body-file",
        body_arg,
        "--json",
    ]);
    assert_eq!(code, 0, "{out}{err}");
    let answer: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(answer["result"], "nothing_to_ship", "{out}");
    assert_eq!(answer["pr"]["number"], 19, "{out}");
    assert_eq!(
        answer["pr"]["url"], "https://github.com/acme/shop/pull/19",
        "{out}"
    );
    assert_eq!(answer["pr"]["action"], "updated", "{out}");
    let calls = world.gh_calls();
    assert_eq!(calls.len(), 2, "{calls:?}");
    assert_eq!(&calls[0][..2], ["api", "repos/acme/shop/pulls"]);
    assert_eq!(&calls[1][..3], ["pr", "edit", "19"]);
}

#[test]
fn ship_pr_finds_same_repo_pull_request_past_hundred_fork_prs() {
    let world = World::new();
    world.with_github_remote();
    let mine = world.commit("a.txt", "mine\n", "me");
    let body_path = world.base.join("body.md");
    fs::write(&body_path, "Body\n").unwrap();
    let body_arg = body_path.to_str().unwrap();

    let mut rows: Vec<String> = (1..=100)
        .map(|i| {
            pr_row(
                1000 + i,
                "acme/shop",
                &format!("fork-{i}"),
                "shop",
                "feat",
                "main",
                true,
            )
        })
        .collect();
    rows.push(pr_row(
        19,
        "acme/shop",
        "acme",
        "shop",
        "feat",
        "main",
        false,
    ));
    world.set_open_prs(&rows);

    let (code, out, err) = world.ship_with_stub_gh(&[
        "feat",
        &mine,
        "--pr",
        "--title",
        "feat: past 100 forks",
        "--body-file",
        body_arg,
        "--json",
    ]);
    assert_eq!(code, 0, "{out}{err}");
    let answer: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(answer["result"], "pushed", "{out}");
    assert_eq!(answer["pr"]["number"], 19, "{out}");
    assert_eq!(
        answer["pr"]["url"], "https://github.com/acme/shop/pull/19",
        "{out}"
    );
    assert_eq!(answer["pr"]["action"], "updated", "{out}");
    let calls = world.gh_calls();
    assert_eq!(calls.len(), 2, "{calls:?}");
    assert_eq!(&calls[0][..2], ["api", "repos/acme/shop/pulls"]);
    assert!(
        calls[0].contains(&"head=acme:feat".to_owned()),
        "{:?}",
        calls[0]
    );
    assert_eq!(&calls[1][..3], ["pr", "edit", "19"]);
    assert!(
        calls
            .iter()
            .all(|c| c.get(1).map(String::as_str) != Some("merge"))
    );
}

#[test]
fn ship_pr_rejects_split_fetch_and_push_remotes_before_pushing() {
    let world = World::new();
    world.with_github_remote();
    let work = world.work();
    let fork_hub = world.base.join("fork.git");
    git_out(
        &world.base,
        &[
            "init",
            "--quiet",
            "--bare",
            "--initial-branch=main",
            fork_hub.to_str().unwrap(),
        ],
    );
    let fork_url = "git@github.com:fork/shop.git";
    git_out(&work, &["remote", "set-url", "--push", "origin", fork_url]);

    let mine = world.commit("a.txt", "mine\n", "me");
    let body_path = world.base.join("body.md");
    fs::write(&body_path, "Body\n").unwrap();
    let body_arg = body_path.to_str().unwrap();

    let (code, _, err) = world.ship_with_stub_gh(&[
        "feat",
        &mine,
        "--pr",
        "--title",
        "t",
        "--body-file",
        body_arg,
    ]);
    assert_eq!(code, 1);
    assert!(err.contains("acme/shop"), "{err}");
    assert!(err.contains("fork/shop"), "{err}");
    assert!(git_out(&world.hub(), &["branch", "--list", "feat"]).is_empty());
    assert!(git_out(&fork_hub, &["branch", "--list", "feat"]).is_empty());
    assert!(world.gh_calls().is_empty());

    let add_push = ["remote", "set-url", "--add", "--push", "origin", GITHUB_URL];
    git_out(&work, &add_push);
    let (code, _, err) = world.ship_with_stub_gh(&[
        "feat",
        &mine,
        "--pr",
        "--title",
        "t",
        "--body-file",
        body_arg,
    ]);
    assert_eq!(code, 1);
    assert!(err.contains("multiple"), "{err}");
    assert!(git_out(&world.hub(), &["branch", "--list", "feat"]).is_empty());
    assert!(git_out(&fork_hub, &["branch", "--list", "feat"]).is_empty());
    assert!(world.gh_calls().is_empty());

    let push_instead_of = "url.git@github.com:fork/.pushInsteadOf";
    git_out(&work, &["config", "--unset-all", "remote.origin.pushurl"]);
    git_out(&work, &["config", push_instead_of, "git@github.com:acme/"]);
    let (code, _, err) = world.ship_with_stub_gh(&[
        "feat",
        &mine,
        "--pr",
        "--title",
        "t",
        "--body-file",
        body_arg,
    ]);
    assert_eq!(code, 1);
    assert!(err.contains("acme/shop"), "{err}");
    assert!(err.contains("fork/shop"), "{err}");
    assert!(git_out(&world.hub(), &["branch", "--list", "feat"]).is_empty());
    assert!(git_out(&fork_hub, &["branch", "--list", "feat"]).is_empty());
    assert!(world.gh_calls().is_empty());
    git_out(&work, &["config", "--unset-all", push_instead_of]);

    let https_to_ssh_fork = "url.git@github.com:fork/.insteadOf";
    git_out(
        &work,
        &["remote", "set-url", "--push", "origin", GITHUB_HTTPS_URL],
    );
    git_out(
        &work,
        &["config", https_to_ssh_fork, "https://github.com/acme/"],
    );
    let (code, _, err) = world.ship_with_stub_gh(&[
        "feat",
        &mine,
        "--pr",
        "--title",
        "t",
        "--body-file",
        body_arg,
    ]);
    assert_eq!(code, 1);
    assert!(err.contains("acme/shop"), "{err}");
    assert!(err.contains("fork/shop"), "{err}");
    assert!(git_out(&world.hub(), &["branch", "--list", "feat"]).is_empty());
    assert!(git_out(&fork_hub, &["branch", "--list", "feat"]).is_empty());
    assert!(world.gh_calls().is_empty());
    git_out(&work, &["config", "--unset-all", https_to_ssh_fork]);

    let https_to_https_fork = "url.https://github.com/fork/.insteadOf";
    git_out(
        &work,
        &["config", https_to_https_fork, "https://github.com/acme/"],
    );
    let (code, _, err) = world.ship_with_stub_gh(&[
        "feat",
        &mine,
        "--pr",
        "--title",
        "t",
        "--body-file",
        body_arg,
    ]);
    assert_eq!(code, 1);
    assert!(err.contains("acme/shop"), "{err}");
    assert!(err.contains("fork/shop"), "{err}");
    assert!(git_out(&world.hub(), &["branch", "--list", "feat"]).is_empty());
    assert!(git_out(&fork_hub, &["branch", "--list", "feat"]).is_empty());
    assert!(world.gh_calls().is_empty());
    git_out(&work, &["config", "--unset-all", https_to_https_fork]);

    let https_to_ssh_same = "url.git@github.com:.insteadOf";
    git_out(&work, &["config", https_to_ssh_same, "https://github.com/"]);
    let (code, out, err) = world.ship_with_stub_gh(&[
        "feat",
        &mine,
        "--pr",
        "--title",
        "t",
        "--body-file",
        body_arg,
    ]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(
        out.contains("Opened pull request #42: https://github.com/acme/shop/pull/42"),
        "{out}"
    );
    assert!(!git_out(&world.hub(), &["branch", "--list", "feat"]).is_empty());
    assert!(git_out(&fork_hub, &["branch", "--list", "feat"]).is_empty());
}

fn effective_host(call: &[String], ambient: &str) -> String {
    if let Some(at) = call.iter().position(|word| word == "--hostname") {
        return call[at + 1].clone();
    }
    if let Some(at) = call.iter().position(|word| word == "-R") {
        let repo = &call[at + 1];
        if repo.matches('/').count() == 2 {
            return repo.split('/').next().unwrap().to_owned();
        }
    }
    ambient.to_owned()
}

#[test]
fn ship_pr_pins_the_remote_host_over_an_ambient_enterprise_gh_host() {
    let world = World::new();
    world.with_github_remote();
    let mine = world.commit("a.txt", "mine\n", "me");
    let body_path = world.base.join("body.md");
    fs::write(&body_path, "Body\n").unwrap();
    let body_arg = body_path.to_str().unwrap();
    let ambient = "ghe.example.com";
    let path = format!(
        "{}:{}",
        world.base.join("bin").display(),
        std::env::var("PATH").unwrap()
    );
    let run = |branch: &str| {
        let output = Command::new(env!("CARGO_BIN_EXE_langspan"))
            .args(["ship", branch, &mine, "--pr", "--title", "t"])
            .args(["--body-file", body_arg])
            .current_dir(world.work())
            .env("PATH", &path)
            .env("GH_HOST", ambient)
            .env("LANGSPAN_AUTOSTART", "off")
            .output()
            .unwrap();
        let out = String::from_utf8_lossy(&output.stdout).into_owned();
        let err = String::from_utf8_lossy(&output.stderr).into_owned();
        assert_eq!(output.status.code(), Some(0), "{out}{err}");
        out
    };

    let out = run("feat");
    assert!(out.contains("Opened pull request #42"), "{out}");
    let calls = world.gh_calls();
    assert_eq!(calls.len(), 2, "{calls:?}");
    assert_eq!(&calls[0][..2], ["api", "repos/acme/shop/pulls"]);
    assert_eq!(&calls[1][..2], ["pr", "create"]);
    for call in &calls {
        assert_eq!(effective_host(call, ambient), "github.com", "{call:?}");
    }
    assert_eq!(flag_value(&calls[1], "-R"), "github.com/acme/shop");

    world.set_open_prs(&[pr_row(
        19,
        "acme/shop",
        "acme",
        "shop",
        "feat-two",
        "main",
        false,
    )]);
    let out = run("feat-two");
    assert!(out.contains("Updated pull request #19"), "{out}");
    let calls = world.gh_calls();
    assert_eq!(calls.len(), 2, "{calls:?}");
    assert_eq!(&calls[1][..3], ["pr", "edit", "19"]);
    for call in &calls {
        assert_eq!(effective_host(call, ambient), "github.com", "{call:?}");
    }
    assert_eq!(flag_value(&calls[1], "-R"), "github.com/acme/shop");
}

/// A squash merge left the integration branch's own commit off `main`, and
/// the branch edited those files again (issue #1192): the sync counts from
/// the merged commit, so it keeps the newer text.
#[test]
fn sync_after_the_integration_branch_was_squashed_keeps_what_it_changed_since() {
    for (edited, promote) in [(0, false), (7, true)] {
        let world = World::new();
        world.with_github_remote();
        let work = world.work();
        let write = |path: &str, text: &str| fs::write(work.join(path), text).unwrap();
        let commit = |message: &str| {
            git_out(&work, &["add", "-A"]);
            git_out(&work, &["commit", "--quiet", "-m", message]);
            git_out(&work, &["rev-parse", "HEAD"])
        };
        fs::create_dir(work.join(".langspan")).unwrap();
        write(
            ".langspan/land.json",
            &format!(r#"{{"version":1,"onto":"trunk","gate":["true"],"promote":{promote}}}"#),
        );
        for n in 0..edited {
            write(&format!("doc{n}.md"), "first\n");
        }
        write("a.txt", "base\nparagraph\n");
        let merged = commit("docs: merged");
        git_out(&work, &["push", "--quiet", "origin", "trunk"]);
        git_out(&work, &["checkout", "--quiet", "main"]);
        git_out(&work, &["merge", "--quiet", "--squash", "trunk"]);
        let squash = commit("docs: land 1 change from trunk (#8)");
        write("CHANGELOG.md", "## 1.0.0\n");
        commit("chore(main): release 1.0.0 (#9)");
        git_out(&work, &["push", "--quiet", "origin", "main"]);
        git_out(&work, &["checkout", "--quiet", "trunk"]);
        for n in 0..edited {
            write(&format!("doc{n}.md"), "newer\n");
        }
        write("a.txt", "base\n");
        commit("docs: newer");
        git_out(&work, &["push", "--quiet", "origin", "trunk"]);
        let pulls = serde_json::json!([{"headRefOid": merged,
            "headRefName": format!("promote/{}", &merged[..12]),
            "isCrossRepository": false, "mergedAt": "2026-12-04T15:30:26Z",
            "mergeCommit": {"oid": squash}}]);
        fs::write(world.base.join("gh-state/merged.json"), pulls.to_string()).unwrap();
        let (code, out, err) = world.ship_with_stub_gh(&["trunk", "--sync"]);
        assert_eq!(code, 0, "{edited} file(s): {out}{err}");
        assert!(out.contains(&format!("Counted from {merged}")), "{out}");
        for n in 0..edited {
            assert_eq!(world.remote_file("trunk", &format!("doc{n}.md")), "newer");
        }
        assert_eq!(world.remote_file("trunk", "a.txt"), "base");
        assert_eq!(world.remote_file("trunk", "CHANGELOG.md"), "## 1.0.0");
    }
}
