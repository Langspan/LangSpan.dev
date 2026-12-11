#![allow(dead_code)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

pub type Files = BTreeMap<String, String>;

#[macro_export]
macro_rules! files {
    (..$base:expr $(; $($k:expr => $v:expr),* $(,)?)?) => {{
        let mut map: $crate::ti_support::Files = ($base).clone();
        $($( map.insert(($k).to_string(), ($v).to_string()); )*)?
        map
    }};
    ($($k:expr => $v:expr),* $(,)?) => {{
        #[allow(unused_mut)]
        let mut map = $crate::ti_support::Files::new();
        $( map.insert(($k).to_string(), ($v).to_string()); )*
        map
    }};
}

pub fn union(a: &Files, b: &Files) -> Files {
    let mut map = a.clone();
    map.extend(b.iter().map(|(k, v)| (k.clone(), v.clone())));
    map
}

pub struct Run {
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

impl Run {
    pub fn all(&self) -> String {
        format!(
            "exit {:?}\nstdout:\n{}\nstderr:\n{}",
            self.code, self.stdout, self.stderr
        )
    }
}

pub fn checker(cwd: &Path, args: &[&str], env: &[(&str, &str)]) -> Run {
    let mut command = Command::new(env!("CARGO_BIN_EXE_gate-checks"));
    command.arg("test-integrity");
    run_checker(command, cwd, args, env)
}

fn run_checker(mut command: Command, cwd: &Path, args: &[&str], env: &[(&str, &str)]) -> Run {
    command
        .args(args)
        .current_dir(cwd)
        .env("PAGER", "cat")
        .env("GIT_PAGER", "cat")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env_remove("LANGSPAN_TEST_INTEGRITY_REQUIRE_PARSE");
    for (key, value) in env {
        command.env(key, value);
    }
    let output = command.output().expect("run the test-integrity checker");
    Run {
        code: output.status.code(),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    }
}

pub struct Repo {
    root: PathBuf,
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

static NEXT: AtomicUsize = AtomicUsize::new(0);

impl Repo {
    pub fn new(branch: &str) -> Repo {
        let root = std::env::temp_dir().join(format!(
            "gate-checks-ti-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("make the repository dir");
        let root = root.canonicalize().expect("canonical repository dir");
        let repo = Repo { root };
        repo.git(&["init", "-q", "-b", branch]);
        repo.git(&["config", "user.name", "Fixture"]);
        repo.git(&["config", "user.email", "fixture@example.org"]);
        repo.git(&["config", "commit.gpgsign", "false"]);
        repo.git(&["config", "core.hooksPath", "/dev/null"]);
        repo
    }

    pub fn path(&self) -> &Path {
        &self.root
    }

    pub fn join(&self, rel: &str) -> PathBuf {
        self.root.join(rel)
    }

    pub fn try_git(&self, args: &[&str]) -> std::process::Output {
        Command::new("git")
            .args(args)
            .current_dir(&self.root)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("PAGER", "cat")
            .env("GIT_PAGER", "cat")
            .output()
            .expect("run git")
    }

    pub fn git(&self, args: &[&str]) -> String {
        let output = self.try_git(args);
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).trim().to_string()
    }

    pub fn write(&self, rel: &str, text: &str) {
        let path = self.root.join(rel);
        std::fs::create_dir_all(path.parent().expect("a parent")).expect("make the parent");
        std::fs::write(path, text).expect("write the file");
    }

    pub fn remove(&self, rel: &str) {
        std::fs::remove_file(self.root.join(rel)).expect("remove the file");
    }

    pub fn commit(&self, message: &str) -> String {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-qm", message]);
        self.git(&["rev-parse", "HEAD"])
    }

    pub fn checker(&self, args: &[&str]) -> Run {
        checker(&self.root, args, &[])
    }

    pub fn checker_env(&self, args: &[&str], env: &[(&str, &str)]) -> Run {
        checker(&self.root, args, env)
    }

    pub fn read_json(&self, rel: &str) -> serde_json::Value {
        let text = std::fs::read_to_string(self.root.join(rel)).expect("read the JSON file");
        serde_json::from_str(&text).expect("parse the JSON file")
    }

    pub fn from_base(base: &Files, head: &Files) -> Repo {
        let repo = Repo::new("main");
        for (rel, content) in base {
            repo.write(rel, content);
        }
        repo.commit("base");
        repo.git(&["tag", "base"]);
        for rel in base.keys() {
            if !head.contains_key(rel) {
                repo.remove(rel);
            }
        }
        for (rel, content) in head {
            repo.write(rel, content);
        }
        repo.commit("head");
        repo
    }
}

pub struct Diff {
    pub run: Run,
    pub data: Option<serde_json::Value>,
}

pub fn run_diff(base: &Files, head: &Files, report: bool) -> Diff {
    let repo = Repo::from_base(base, head);
    diff_in(&repo, report, &[])
}

pub fn diff_in(repo: &Repo, report: bool, env: &[(&str, &str)]) -> Diff {
    let out = repo.join("out.json");
    let out = out.to_str().expect("a UTF-8 path");
    let mut args = vec!["diff", "--base", "base"];
    if report {
        args.extend(["--json", out]);
    }
    let run = repo.checker_env(&args, env);
    let data = report.then(|| repo.read_json("out.json"));
    Diff { run, data }
}

pub fn verdicts(base: &Files, head: &Files) -> (usize, usize) {
    let data = run_diff(base, head, true).data.expect("a report");
    let count = |key: &str| {
        data[key]
            .as_array()
            .unwrap_or_else(|| panic!("{key} is not a list: {data}"))
            .len()
    };
    (count("findings"), count("parse_verdict"))
}

pub const CLEAN: &str = "no test, assertion, golden file or test selection removed or weakened";

pub fn assert_clean(base: &Files, head: &Files) {
    let run = run_diff(base, head, false).run;
    assert_eq!(run.code, Some(0), "{}", run.all());
    assert!(run.stdout.contains(CLEAN), "{}", run.all());
}

pub fn assert_flagged(base: &Files, head: &Files, expected: &str) {
    let run = run_diff(base, head, false).run;
    assert_eq!(run.code, Some(1), "{}", run.all());
    assert!(
        run.stdout.contains(expected),
        "expected {expected:?} in\n{}",
        run.all()
    );
}

pub fn rust_test(name: &str, body: &str) -> String {
    format!("#[test]\nfn {name}() {{\n{body}}}\n")
}
