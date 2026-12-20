use super::*;
use std::{
    io::Write,
    os::unix::fs::PermissionsExt,
    sync::atomic::{AtomicBool, Ordering},
};

#[test]
fn each_hook_gets_a_fresh_deadline() {
    assert_eq!(COMMIT_TIMEOUT, Duration::from_secs(600));
    let dir = std::env::temp_dir().join(private_name());
    fs::create_dir(&dir).unwrap();
    let names = ["pre-commit", "prepare-commit-msg", "commit-msg"];
    let status = crate::process::bounded::run_hook_executable(
        Path::new("/bin/sh"),
        &dir,
        &[
            "-c",
            "mkfifo go-pre-commit go-prepare-commit-msg go-commit-msg",
        ],
        &[],
        Duration::from_secs(10),
    )
    .unwrap();
    assert!(
        status.is_some_and(|s| s.success()),
        "mkfifo failed in {}: {status:?}",
        dir.display()
    );
    let mut gates: Vec<fs::File> = names
        .iter()
        .map(|name| {
            fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(dir.join(format!("go-{name}")))
                .unwrap()
        })
        .collect();
    for name in names {
        let hook = dir.join(name);
        fs::write(
            &hook,
            format!(
                "#!/bin/sh\nif [ \"${{1:-}}\" = \"--prewarm\" ]; then exit 0; fi\nset -e\n: > started-{name}.tmp\nmv started-{name}.tmp started-{name}\nread _ < go-{name}\necho '{name}' \"$@\" >> invoked\n"
            ),
        )
        .unwrap();
        fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
        let warmed = std::process::Command::new(&hook)
            .arg("--prewarm")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .expect("pre-warm commit hook");
        assert!(warmed.success(), "pre-warm {name} hook failed: {warmed}");
    }
    let timeout = Duration::from_secs(10);
    let step = Duration::from_secs(4);
    let started_all = Instant::now();
    let done = AtomicBool::new(false);
    let approve_result = std::thread::scope(|scope| {
        let dir_ref = &dir;
        let done_ref = &done;
        let run = scope.spawn(move || {
            let result = Hooks::Directory(dir_ref.clone()).approve(
                dir_ref,
                &dir_ref.join("index"),
                ("msg", false),
                "",
                timeout,
            );
            done_ref.store(true, Ordering::Release);
            result
        });
        for (index, (name, gate)) in names.iter().zip(gates.iter_mut()).enumerate() {
            let marker = dir.join(format!("started-{name}"));
            let appeared = crate::process::bounded::poll_until(
                Instant::now() + timeout + Duration::from_secs(5),
                Duration::from_millis(10),
                || {
                    if marker.exists() {
                        Ok(Some(true))
                    } else if done.load(Ordering::Acquire) {
                        Ok(Some(false))
                    } else {
                        Ok(None)
                    }
                },
            )
            .unwrap()
            .unwrap_or(false);
            if !appeared {
                break;
            }
            let release_at = started_all + step * u32::try_from(index + 1).unwrap();
            let _ =
                crate::process::bounded::poll_until(release_at, Duration::from_millis(20), || {
                    Ok(done.load(Ordering::Acquire).then_some(()))
                });
            if done.load(Ordering::Acquire) {
                break;
            }
            gate.write_all(b"go\n").unwrap();
        }
        run.join().unwrap()
    });
    drop(gates);
    approve_result.unwrap();
    assert!(
        started_all.elapsed() > timeout,
        "all three hooks finished inside one {} budget ({:?})",
        format_timeout(timeout),
        started_all.elapsed()
    );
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

#[test]
fn hook_timeout_message_names_the_real_deadline() {
    assert_eq!(format_timeout(COMMIT_TIMEOUT), "10 minutes");
    assert_eq!(format_timeout(Duration::from_secs(60)), "1 minute");
    assert_eq!(format_timeout(Duration::from_secs(120)), "2 minutes");
    assert_eq!(format_timeout(Duration::from_secs(1)), "1 second");
    assert_eq!(format_timeout(Duration::from_secs(10)), "10 seconds");
    assert_eq!(format_timeout(Duration::from_secs(90)), "90 seconds");
    assert_eq!(format_timeout(Duration::ZERO), "0 seconds");
    assert_eq!(format_timeout(Duration::from_millis(250)), "250 ms");
    assert_eq!(format_timeout(Duration::from_millis(1500)), "1.5s");
    let dir = std::env::temp_dir().join(private_name());
    fs::create_dir(&dir).unwrap();
    let hook = dir.join("pre-commit");
    fs::write(&hook, "#!/bin/sh\nexec sleep 30\n").unwrap();
    fs::set_permissions(hook, fs::Permissions::from_mode(0o755)).unwrap();
    let error = Hooks::Directory(dir.clone())
        .run(
            &dir,
            ("pre-commit", &[]),
            &dir.join("index"),
            false,
            Duration::from_millis(200),
        )
        .unwrap_err();
    assert_eq!(
        error,
        "the pre-commit hook did not finish within 200 ms and was stopped"
    );
    fs::remove_dir_all(dir).unwrap();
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
    fs::write(
        &script,
        format!(
            "#!/bin/sh\nif [ \"${{1:-}}\" = \"--prewarm\" ]; then exit 0; fi\nset -e\ntest \"$GIT_EDITOR\" = :\ntest \"$GIT_INDEX_FILE\" = '{}'\ngit update-ref HEAD {new} {old}\nsleep 60 &\nprintf '%s %s\\n' \"$$\" \"$!\" > pids.tmp\nmv pids.tmp pids\nwait\n",
            index.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    let warmed = std::process::Command::new(&script)
        .arg("--prewarm")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .expect("pre-warm pre-commit hook");
    assert!(
        warmed.success(),
        "pre-warm pre-commit hook failed: {warmed}"
    );
    let timeout = Duration::from_secs(10);
    let pids_path = root.join("pids");
    let done = AtomicBool::new(false);
    let (result, pids_appeared) = std::thread::scope(|scope| {
        let runner = hooks(dir);
        let root_ref = &root;
        let index_ref = &index;
        let old_ref = &old;
        let done_ref = &done;
        let run = scope.spawn(move || {
            let res = runner.approve(root_ref, index_ref, ("", false), old_ref, timeout);
            done_ref.store(true, Ordering::Release);
            res
        });
        let appeared = crate::process::bounded::poll_until(
            Instant::now() + timeout + Duration::from_secs(5),
            Duration::from_millis(10),
            || {
                if pids_path.exists() {
                    Ok(Some(true))
                } else if done.load(Ordering::Acquire) {
                    Ok(Some(false))
                } else {
                    Ok(None)
                }
            },
        )
        .unwrap()
        .unwrap_or(false);
        (run.join().unwrap(), appeared)
    });
    assert!(
        pids_appeared && pids_path.exists(),
        "pre-commit hook never wrote {} before its {} deadline; approve returned: {result:?}",
        pids_path.display(),
        format_timeout(timeout)
    );
    let pids = fs::read_to_string(&pids_path).unwrap_or_else(|error| {
        panic!(
            "could not read {} after hook timeout: {error}; approve returned: {result:?}",
            pids_path.display()
        )
    });
    let mut survivors = Vec::new();
    for pid in pids.split_whitespace() {
        let pid = rustix::process::Pid::from_raw(pid.parse().unwrap()).unwrap();
        let gone = crate::process::bounded::poll_until(
            Instant::now() + Duration::from_secs(5),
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
        error.contains("pre-commit")
            && error.contains("within 10 seconds")
            && !error.contains("10 minutes")
            && error.contains(&new),
        "{error}"
    );
    fs::remove_dir_all(root).unwrap();
}
