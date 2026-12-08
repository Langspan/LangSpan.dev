use super::{FetchError, fetch, fetch_with_git_selection};
use std::{
    fs,
    process::{Command, Stdio},
    time::{Duration, Instant, SystemTime},
};

#[test]
fn ref_lock_cleanup_requires_both_git_exit_and_the_last_handle_to_close() {
    let root = fs::canonicalize(std::env::temp_dir())
        .unwrap()
        .join(format!("ls-ref-lock-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let deadline = || Instant::now() + Duration::from_secs(15);
    let git_output = |args: &[&str]| crate::git::output(&root, args, deadline(), 4096).unwrap();
    git_output(&["init", "--quiet"]);
    let source = "refs/langspan/peers/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    let oid = String::from_utf8(git_output(&["mktree"])).unwrap();
    git_output(&["update-ref", source, oid.trim()]);
    let reference = "refs/langspan/remote/origin/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    let refspec = format!("+{source}:{reference}");
    let args = ["fetch", "--quiet", "--no-write-fetch-head", ".", &refspec];
    let path = root.join(".git").join(format!("{reference}.lock"));
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let open = fs::File::create_new(&path).unwrap();
    open.set_modified(SystemTime::now() - Duration::from_secs(7200))
        .unwrap();
    drop(open);

    let mut git = Command::new("git")
        .current_dir(&root)
        .args(["hash-object", "--stdin"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let pid = git.id().to_string();
    let removed_on_failed_fetch = || {
        let Err(FetchError::Locked(lock)) =
            fetch_with_git_selection(&root, &args, "origin", deadline(), ["-p", &pid])
        else {
            panic!("the fetch must identify its blocking ref lock");
        };
        assert_eq!(lock.path, path);
        assert!(lock.age >= Duration::from_secs(7200));
        lock.removed
    };
    assert!(
        !removed_on_failed_fetch(),
        "Git can own the lock with its descriptor closed"
    );
    let open = fs::File::open(&path).unwrap();
    drop(git.stdin.take());
    assert!(git.wait().unwrap().success());
    assert!(!removed_on_failed_fetch(), "the lock is still open");
    drop(open);
    assert!(removed_on_failed_fetch(), "the lock is abandoned");
    assert!(!path.exists());
    assert!(fetch(&root, &args, "origin", deadline()).is_ok());
    assert_eq!(git_output(&["rev-parse", reference]), oid.as_bytes());
    fs::remove_dir_all(root).unwrap();
}
