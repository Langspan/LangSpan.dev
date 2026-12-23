//! A lock left on a teammate's tracking ref is named and cleared, and any
//! other ref's lock is left alone (issue #1310). Compiled into the library's
//! tests from `src/git/ref_lock.rs`, as Git's process selection is private.

use super::*;
use crate::fs::core_scratch;
use proptest::prelude::*;
use std::process::Command;
use std::time::SystemTime;

#[test]
fn a_stale_lock_on_a_tracking_ref_is_named_and_stops_no_later_fetch() {
    let scratch = core_scratch::Scratch::new();
    let root = scratch.path();
    let deadline = || Instant::now() + Duration::from_secs(20);
    let git = |args: &[&str]| crate::git::output(root, args, deadline(), 4096).unwrap();
    git(&["init", "--quiet"]);
    let source = "refs/langspan/peers/0";
    let oid = String::from_utf8(git(&["mktree"])).unwrap();
    git(&["update-ref", source, oid.trim()]);
    let mut exited = Command::new("true").spawn().unwrap();
    let exited_pid = exited.id().to_string();
    exited.wait().unwrap();
    let config = core_scratch::config(
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/proptest-regressions/properties/core_ref_lock.txt"
        ),
        5,
    );
    proptest!(config, |(
        namespace in prop::sample::select(vec![
            "refs/langspan/remote", "refs/langspan/remote-branch", "refs/remotes",
        ]),
        remote in prop::sample::select(vec!["origin", "up-stream", "team.git"]),
        peer in "[0-9a-f]{32}",
        age_s in prop_oneof![2 => 0..500_u64, 1 => 700..100_000_u64],
    )| {
        let reference = format!("{namespace}/{remote}/{peer}");
        let refspec = format!("+{source}:{reference}");
        let args = ["fetch", "--quiet", "--no-write-fetch-head", ".", &refspec];
        let lock = root.join(".git").join(format!("{reference}.lock"));
        fs::create_dir_all(lock.parent().unwrap()).unwrap();
        let file = fs::File::create_new(&lock).unwrap();
        file.set_modified(SystemTime::now() - Duration::from_secs(age_s)).unwrap();
        drop(file);

        let ours = namespace != "refs/remotes";
        let fetched = fetch_with_git_selection(root, &args, remote, deadline(), ["-p", &exited_pid]);
        match fetched {
            Err(FetchError::Locked(found)) => {
                prop_assert!(ours, "another ref's lock was taken for ours");
                prop_assert_eq!(&found.path, &lock);
                prop_assert_eq!(found.removed, age_s > 600);
                let detail = found.detail();
                prop_assert!(detail.contains(&*lock.to_string_lossy()), "{}", detail);
                prop_assert!(!detail.contains("reachable"), "{}", detail);
            }
            Err(FetchError::Git(error)) => prop_assert!(!ours, "{}", error),
            Ok(()) => prop_assert!(false, "a locked ref was fetched"),
        }
        prop_assert_eq!(lock.exists(), !(ours && age_s > 600));
        let _ = fs::remove_file(&lock);
        prop_assert!(fetch(root, &args, remote, deadline()).is_ok());
        prop_assert_eq!(git(&["rev-parse", &reference]), oid.as_bytes());
    });
}
