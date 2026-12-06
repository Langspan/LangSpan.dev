use super::*;
use std::os::unix::fs::PermissionsExt;

#[test]
fn each_hook_gets_a_fresh_deadline() {
    let dir = std::env::temp_dir().join(private_name());
    fs::create_dir(&dir).unwrap();
    for name in ["pre-commit", "prepare-commit-msg", "commit-msg"] {
        let hook = dir.join(name);
        fs::write(
            &hook,
            format!("#!/bin/sh\nsleep 1.2\necho '{name}' \"$@\" >> invoked\n"),
        )
        .unwrap();
        fs::set_permissions(hook, fs::Permissions::from_mode(0o755)).unwrap();
    }
    Hooks::Directory(dir.clone())
        .approve(&dir, &dir.join("index"), "msg", "", Duration::from_secs(3))
        .unwrap();
    assert_eq!(
        fs::read_to_string(dir.join("invoked")).unwrap(),
        "pre-commit\nprepare-commit-msg msg message\ncommit-msg msg\n"
    );
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn timed_out_hook_stops_its_descendant_and_reports_the_observed_head() {
    check_hook_timeout(|_| Hooks::GitHookRun);
}

#[test]
fn timed_out_directory_hook_stops_its_descendant_and_reports_the_observed_head() {
    check_hook_timeout(Hooks::Directory);
}

fn check_hook_timeout(hooks: impl FnOnce(PathBuf) -> Hooks) {
    assert_eq!(COMMIT_TIMEOUT, Duration::from_secs(600));
    let root = std::env::temp_dir().join(private_name());
    fs::create_dir(&root).unwrap();
    let git = |args: &[&str]| {
        let output = git_in(&root, args, None, Instant::now() + Duration::from_secs(30)).unwrap();
        String::from_utf8(output).unwrap().trim().to_owned()
    };
    git(&["init", "-q"]);
    for message in ["old", "new"] {
        git(&[
            "-c",
            "user.name=Owner",
            "-c",
            "user.email=owner@example.invalid",
            "-c",
            "commit.gpgSign=false",
            "-c",
            "core.hooksPath=/dev/null",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            message,
        ]);
    }
    let old = git(&["rev-parse", "HEAD^"]);
    let new = git(&["rev-parse", "HEAD"]);
    git(&["update-ref", "HEAD", &old]);
    fs::write(root.join("peer"), "already staged").unwrap();
    git(&["add", "peer"]);
    let shared = root.join(".git/index");
    let index = root.join(".git/private.index");
    let until = Instant::now() + Duration::from_secs(30);
    git_in(&root, &["read-tree", &old], Some(&index), until).unwrap();
    let private_before = fs::read(&index).unwrap();
    let shared_before = fs::read(&shared).unwrap();
    let dir = root.join(".git/hooks");
    git(&["config", "core.hooksPath", dir.to_str().unwrap()]);
    let script = dir.join("pre-commit");
    fs::write(&script, format!("#!/bin/sh\nset -e\ntest \"$GIT_EDITOR\" = :\ntest \"$GIT_INDEX_FILE\" = '{}'\ngit update-ref HEAD {new} {old}\nsleep 30 &\necho \"$$ $!\" >> pids\nwait\n", index.display())).unwrap();
    fs::set_permissions(script, fs::Permissions::from_mode(0o755)).unwrap();
    let result = hooks(dir).approve(&root, &index, "", &old, Duration::from_secs(1));
    let pids = fs::read_to_string(root.join("pids")).unwrap();
    let mut survivors = Vec::new();
    for pid in pids.split_whitespace() {
        let pid = rustix::process::Pid::from_raw(pid.parse().unwrap()).unwrap();
        let gone = crate::process::bounded::poll_until(
            Instant::now() + Duration::from_secs(2),
            Duration::from_millis(10),
            || {
                Ok(rustix::process::test_kill_process(pid)
                    .is_err()
                    .then_some(()))
            },
        )
        .unwrap();
        if gone.is_none() {
            survivors.push(pid);
            let _ = rustix::process::kill_process(pid, rustix::process::Signal::KILL);
        }
    }
    assert_eq!(pids.split_whitespace().count(), 2);
    assert!(
        survivors.is_empty(),
        "processes survived hook timeout: {survivors:?}"
    );
    assert_eq!(git(&["rev-parse", "HEAD"]), new);
    assert_eq!(fs::read(&shared).unwrap(), shared_before);
    assert_eq!(fs::read(&index).unwrap(), private_before);
    let error = format!("{:?}", result.unwrap_err());
    assert!(
        error.contains("pre-commit") && error.contains(&new),
        "{error}"
    );
    fs::remove_dir_all(root).unwrap();
}
