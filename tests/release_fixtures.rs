#![cfg(unix)]
//! `scripts/release-fixtures.sh` on the release pull request and at the tag
//! (ADR 0058). The release pull request carries its own fixtures, so the
//! script accepts a head with no tag yet when its manifest names the
//! version, and `--check` at the tag finds frozen lists made from an older
//! commit than the one that merged. These run the script with bash in
//! temporary Git repositories: what is verified is how it reads Git refs
//! and the working tree. Building and running a release (the stores) is
//! left to the release workflow.

#[allow(dead_code)]
mod support;

use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

/// The two lists `src/lib.rs` and `fixtures/a-event-v10.json` give.
const EVENT_TYPES: &str = "alpha\n";
const WIRE_FIELDS: &str = "name\noutcome:done\n";

struct Repo(PathBuf);

fn gate_checks_sources(root: &Path) -> Vec<PathBuf> {
    let mut found = vec![
        PathBuf::from("tools/gate-checks/Cargo.toml"),
        PathBuf::from("tools/gate-checks/Cargo.lock"),
    ];
    let mut dirs = vec![PathBuf::from("tools/gate-checks/src")];
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(root.join(&dir)).unwrap() {
            let name = dir.join(entry.unwrap().file_name());
            if root.join(&name).is_dir() {
                dirs.push(name);
            } else if name.extension().is_some_and(|ext| ext == "rs") {
                found.push(name);
            }
        }
    }
    found
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl Repo {
    /// A repository carrying `version` in its manifest, with the scripts and
    /// the gate-checks sources they build, one event vector and one source
    /// file, committed.
    fn new(version: &str) -> Repo {
        let dir = support::scratch_dir("ls-release-fixtures");
        let repo = Repo(dir);
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let scripts = [
            "scripts/release-fixtures.sh",
            "scripts/gate-checks.sh",
            "rust-toolchain.toml",
        ];
        for file in scripts
            .into_iter()
            .map(PathBuf::from)
            .chain(gate_checks_sources(root))
        {
            let text = fs::read_to_string(root.join(&file)).unwrap();
            repo.write(&file.to_string_lossy(), &text);
        }
        repo.write(
            ".release-please-manifest.json",
            &format!("{{\".\": \"{version}\"}}\n"),
        );
        repo.write("fixtures/a-event-v10.json", "{\"type\": \"alpha\"}\n");
        repo.write(
            "src/lib.rs",
            "#[derive(Deserialize)]\npub struct Request {\n    pub name: String,\n}\n\
             pub enum Outcome {\n    Done,\n}\n",
        );
        support::git(&repo.0, &["init", "-q"]);
        repo.commit("the release");
        repo
    }

    fn write(&self, path: &str, text: &str) {
        let file = self.0.join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, text).unwrap();
    }

    fn read(&self, path: &str) -> String {
        fs::read_to_string(self.0.join(path)).unwrap()
    }

    fn commit(&self, message: &str) {
        support::git(&self.0, &["add", "-A"]);
        support::git(&self.0, &["commit", "-qm", message]);
    }

    fn lists(&self, version: &str) {
        self.write(&format!("fixtures/event-types/{version}.txt"), EVENT_TYPES);
        self.write(&format!("fixtures/wire-fields/{version}.txt"), WIRE_FIELDS);
    }

    fn status(&self) -> String {
        support::git(&self.0, &["status", "--porcelain"])
    }

    fn run(&self, program: &str, args: &[&str], release_ref: Option<&str>) -> Output {
        let mut command = Command::new(program);
        command
            .args(args)
            .current_dir(&self.0)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env(
                "LANGSPAN_GATE_CHECKS_CACHE",
                Path::new(env!("CARGO_TARGET_TMPDIR")).join("gate-checks"),
            )
            .env_remove("RELEASE_REF");
        if let Some(release_ref) = release_ref {
            command.env("RELEASE_REF", release_ref);
        }
        command.output().unwrap()
    }

    fn fixtures(&self, args: &[&str]) -> Output {
        let script = ["scripts/release-fixtures.sh"];
        self.run("bash", &[&script[..], args].concat(), None)
    }
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// The release pull request's head has no tag yet: the script takes it when
/// its manifest names the version, and goes on to the fixtures (here it
/// stops at the existing list, past the ref checks), and refuses another
/// version or a check with no tag.
#[test]
fn the_release_pull_request_head_is_taken_for_its_own_version_only() {
    let repo = Repo::new("1.2.0");
    repo.lists("1.2.0");
    repo.commit("lists");

    let head = repo.fixtures(&["1.2.0"]);
    assert_eq!(head.status.code(), Some(1), "{head:?}");
    assert!(
        stderr(&head).contains("fixtures/event-types/1.2.0.txt exists"),
        "{}",
        stderr(&head)
    );

    let other = repo.fixtures(&["1.3.0"]);
    assert_eq!(other.status.code(), Some(1), "{other:?}");
    assert!(
        stderr(&other).contains("HEAD carries 1.2.0"),
        "{}",
        stderr(&other)
    );

    let check = repo.fixtures(&["--check", "1.2.0"]);
    assert_eq!(check.status.code(), Some(1), "{check:?}");
    assert!(
        stderr(&check).contains("no tag v1.2.0"),
        "{}",
        stderr(&check)
    );
}

/// `gate-checks wire-fields` reads the commit RELEASE_REF names, so the
/// release pull request's head gives the list its tag will hold.
#[test]
fn the_wire_field_list_is_read_from_the_release_ref() {
    let repo = Repo::new("1.2.0");
    fs::create_dir_all(repo.0.join("fixtures/wire-fields")).unwrap();
    let written = repo.run(
        "bash",
        &["scripts/gate-checks.sh", "wire-fields", "1.2.0"],
        Some("HEAD"),
    );
    assert!(written.status.success(), "{written:?}");
    assert_eq!(repo.read("fixtures/wire-fields/1.2.0.txt"), WIRE_FIELDS);
}

/// At a tag whose lists are the ones its code gives, the check passes and
/// leaves the checkout as it was.
#[test]
fn the_check_passes_at_a_tag_holding_the_lists_its_code_gives() {
    let repo = Repo::new("1.2.0");
    repo.lists("1.2.0");
    repo.commit("lists");
    support::git(&repo.0, &["tag", "v1.2.0"]);

    let check = repo.fixtures(&["--check", "1.2.0"]);
    assert!(check.status.success(), "{check:?}");
    assert_eq!(repo.status(), "");
}

/// The release pull request merged behind main: an event type came in after
/// its lists were made. The check fails, and the committed lists stay.
#[test]
fn the_check_fails_when_the_tag_has_code_its_lists_were_not_made_from() {
    let repo = Repo::new("1.2.0");
    repo.lists("1.2.0");
    repo.commit("lists");
    repo.write("fixtures/b-event-v10.json", "{\"type\": \"beta\"}\n");
    repo.commit("an event type the lists miss");
    support::git(&repo.0, &["tag", "v1.2.0"]);

    let check = repo.fixtures(&["--check", "1.2.0"]);
    assert_eq!(check.status.code(), Some(1), "{check:?}");
    assert!(stderr(&check).contains("+beta"), "{}", stderr(&check));
    assert!(
        stderr(&check).contains("frozen lists differ"),
        "{}",
        stderr(&check)
    );
    assert_eq!(repo.read("fixtures/event-types/1.2.0.txt"), EVENT_TYPES);
    assert_eq!(repo.status(), "");
}
