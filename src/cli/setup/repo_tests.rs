use super::*;
use std::fs;
use std::{
    path::PathBuf,
    process::Command,
    sync::atomic::{AtomicUsize, Ordering},
};

struct Checkout(PathBuf);
impl Checkout {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let root = std::env::temp_dir().join(format!(
            "ls-guide-policy-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        let case = Self(root);
        case.git(&["init", "-q", "-b", "main"]);
        case.git(&["commit", "-q", "--allow-empty", "-m", "initial"]);
        case
    }
    fn git(&self, args: &[&str]) {
        let out = Command::new("git")
            .current_dir(&self.0)
            .args([
                "-c",
                "user.email=test@example.invalid",
                "-c",
                "user.name=Test",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{:?}", out);
    }
}
impl Drop for Checkout {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn recommends_an_existing_integration_branch_and_reads_cached_remote_default() {
    let case = Checkout::new();
    case.git(&["remote", "add", "team", "."]);
    case.git(&["update-ref", "refs/remotes/team/main", "HEAD"]);
    case.git(&[
        "symbolic-ref",
        "refs/remotes/team/HEAD",
        "refs/remotes/team/main",
    ]);
    case.git(&["switch", "-q", "-c", "feature/example"]);
    assert!(inspect::suggestion(&case.0, "team").unwrap().is_none());
    assert_eq!(
        inspect::remote_head(&case.0, "team").unwrap().as_deref(),
        Some("main")
    );
    case.git(&["branch", "trunk"]);
    assert_eq!(
        inspect::suggestion(&case.0, "team").unwrap().unwrap().0,
        "trunk"
    );
    assert!(
        inspect::branch(&case.0, "team", "invented")
            .unwrap()
            .is_none()
    );
    assert!(inspect::branch(&case.0, "team", "HEAD").unwrap().is_none());
    case.git(&["update-ref", "refs/remotes/team/trunk", "HEAD"]);
    case.git(&[
        "symbolic-ref",
        "refs/remotes/team/HEAD",
        "refs/remotes/team/trunk",
    ]);
    assert!(inspect::suggestion(&case.0, "team").unwrap().is_none());
    case.git(&["branch", "develop"]);
    assert_eq!(
        inspect::suggestion(&case.0, "team").unwrap().unwrap().0,
        "develop"
    );
    assert!(
        inspect::branch(&case.0, "team", "refs/heads/trunk")
            .unwrap()
            .is_none()
    );
    fs::create_dir(case.0.join("scripts")).unwrap();
    fs::write(case.0.join(SCRIPT), "#!/bin/sh\n").unwrap();
    assert!(!inspect::regular_blob(&case.0, "HEAD", SCRIPT).unwrap());
    case.git(&["add", SCRIPT]);
    case.git(&["commit", "-q", "-m", "declare gate"]);
    assert!(inspect::regular_blob(&case.0, "HEAD", SCRIPT).unwrap());
}
#[test]
fn new_policy_preserves_an_existing_policy_and_rejects_directory_symlinks() {
    let case = Checkout::new();
    let bytes = br#"{"version":1,"onto":"trunk","remote":"origin","gate":["make","check"]}"#;
    create::policy(&case.0, bytes).unwrap();
    assert!(create::policy(&case.0, b"replacement").is_err());
    assert_eq!(fs::read(case.0.join(POLICY)).unwrap(), bytes);
    assert!(!inspect::in_index(&case.0).unwrap());
    case.git(&["add", POLICY]);
    assert!(inspect::in_index(&case.0).unwrap());
    case.git(&["commit", "-q", "-m", "set policy"]);
    let config = inspect::policy_at(&case.0, "HEAD").unwrap().unwrap();
    assert_eq!(config.onto, "trunk");
    assert!(!config.promote);
    #[cfg(unix)]
    {
        let other = Checkout::new();
        fs::remove_dir_all(case.0.join(".langspan")).unwrap();
        std::os::unix::fs::symlink(&other.0, case.0.join(".langspan")).unwrap();
        assert!(create::policy(&case.0, b"unexpected").is_err());
        assert!(!other.0.join("land.json").exists());
    }
}

#[test]
fn an_accepted_quarantine_offer_names_the_file_and_creates_an_empty_list() {
    let case = Checkout::new();
    let gate = ["make".to_owned(), "check".to_owned()];
    let bytes = policy_bytes("trunk", "origin", &gate, true).unwrap();
    let config = gate::parse(&bytes).unwrap();
    assert_eq!(config.quarantine.as_deref(), Some(QUARANTINE));
    create::policy(&case.0, &bytes).unwrap();
    assert!(create::quarantine(&case.0).unwrap());
    let list: serde_json::Value =
        serde_json::from_slice(&fs::read(case.0.join(QUARANTINE)).unwrap()).unwrap();
    assert_eq!(list, serde_json::json!({"version": 1, "tests": []}));
    let kept = br#"{"version":1,"tests":[{"test":"a","issue":1,"expires":"2026-12-20"}]}"#;
    fs::write(case.0.join(QUARANTINE), kept).unwrap();
    assert!(!create::quarantine(&case.0).unwrap());
    assert_eq!(fs::read(case.0.join(QUARANTINE)).unwrap(), kept);
    let mut left: Vec<_> = fs::read_dir(case.0.join(".langspan"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    left.sort();
    assert_eq!(left, ["land.json", "quarantine.json"]);
}

#[test]
fn a_declined_quarantine_offer_leaves_the_policy_without_one() {
    let gate = ["make".to_owned()];
    let bytes = policy_bytes("trunk", "origin", &gate, false).unwrap();
    assert!(gate::parse(&bytes).unwrap().quarantine.is_none());
    let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert!(value.get("quarantine").is_none());
}

#[test]
fn plain_check_commands_are_arguments_and_shell_syntax_needs_explicit_quoting() {
    assert_eq!(command("npm test").unwrap(), ["npm", "test"]);
    assert_eq!(command("make  check").unwrap(), ["make", "check"]);
    for text in [
        "make check && git push",
        "echo $HOME",
        "make 'check all'",
        "x | y",
    ] {
        assert!(command(text).is_none());
    }
    assert_eq!(
        command(r#"["make","check all"]"#).unwrap(),
        ["make", "check all"]
    );
}
