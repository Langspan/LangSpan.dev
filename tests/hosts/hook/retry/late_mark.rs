use super::*;

fn slow_shell_record(shell: &std::path::Path) -> PathBuf {
    let fifo = shell.join("slow.run");
    assert!(
        Process::new("mkfifo")
            .arg(&fifo)
            .status()
            .unwrap()
            .success()
    );
    fifo
}

#[test]
fn a_late_admission_reply_leaves_time_for_the_shell_edit_mark() {
    let mut f = Fixture::new();
    f.start();
    let event = f.event("PreToolUse", ALICE, "edit", "a.txt").to_string();
    let state = f.base.join("proxy");
    support::private_dir(&state);
    let shell = state.join("shell");
    support::private_dir(&shell);
    let mark = shell.join(format!(
        "edits/{}.json",
        identities(ALICE, "edit").operation_id
    ));
    let config = langspan::hook::Config::new(
        state.clone(),
        "demo",
        f.root(),
        langspan::install::Vendor::ClaudeCode,
    );
    let (returned, resume) = std::sync::mpsc::channel::<()>();
    let daemon = f.state_dir();
    let staged_fifo = slow_shell_record(&state);
    let fifo = shell.join("slow.run");
    let mark_before_admission = &mark;
    let (reply, elapsed, published) = with_reader(
        &state,
        move |request| {
            let response = client::call(&daemon, request).unwrap();
            if matches!(request.command, Command::SessionRegister { .. }) {
                assert!(!mark_before_admission.exists());
                fs::rename(&staged_fifo, &fifo).unwrap();
            }
            if matches!(request.command, Command::AdmitTool { .. }) {
                assert!(!mark_before_admission.exists());
                let returned = resume.recv_timeout(Duration::from_secs(5));
                assert!(matches!(response.outcome, Outcome::Admitted { .. }));
                let _release = fs::OpenOptions::new()
                    .read(true)
                    .write(true)
                    .open(&fifo)
                    .unwrap();
                fs::remove_file(&fifo).unwrap();
                assert_eq!(
                    returned,
                    Err(std::sync::mpsc::RecvTimeoutError::Disconnected)
                );
            }
            Some(response)
        },
        || {
            let start = Instant::now();
            let reply = langspan::hook::claude_code::run_until(
                event.as_bytes(),
                &config,
                start + config.budget,
            );
            let elapsed = start.elapsed();
            let published = fs::read(&mark);
            drop(returned);
            (reply, elapsed, published)
        },
    );
    assert!(
        elapsed <= Duration::from_millis(BUDGET_MS + 100),
        "{elapsed:?}: {}",
        reply.detail
    );
    assert_eq!(reply.coverage, "timeout", "{}", reply.detail);
    allowed_uncoordinated(&reply.stdout);
    let edit: langspan::shell::EditMark = serde_json::from_slice(&published.unwrap()).unwrap();
    assert!(edit.files["a.txt"].before.is_some());
    assert!(edit.finished_ms.is_none());
    assert_eq!(granted(&f.events()), 1);
}

#[test]
fn a_stalled_edit_mark_returns_before_admission() {
    let mut f = Fixture::new();
    f.start();
    let event = f.event("PreToolUse", ALICE, "stalled", "a.txt").to_string();
    let shell = f.state_dir().join("shell");
    support::private_dir(&shell);
    let fifo = slow_shell_record(&shell);
    let config = langspan::hook::Config::new(
        f.state_dir(),
        "demo",
        f.root(),
        langspan::install::Vendor::ClaudeCode,
    );
    thread::scope(|scope| {
        let (returned, wait) = std::sync::mpsc::channel::<()>();
        let release = scope.spawn(move || {
            let _ = wait.recv_timeout(Duration::from_millis(BUDGET_MS + 500));
            fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(&fifo)
                .unwrap()
        });
        let start = Instant::now();
        let reply = langspan::hook::claude_code::run_until(
            event.as_bytes(),
            &config,
            start + config.budget,
        );
        let elapsed = start.elapsed();
        drop(returned);
        drop(release.join().unwrap());
        assert!(
            elapsed <= Duration::from_millis(BUDGET_MS + 100),
            "{elapsed:?}: {}",
            reply.detail
        );
        assert_eq!(reply.coverage, "timeout");
        assert!(
            reply.detail.contains("edit mark preparation"),
            "{}",
            reply.detail
        );
        allowed_uncoordinated(&reply.stdout);
    });
    assert_eq!(granted(&f.events()), 0);
}
