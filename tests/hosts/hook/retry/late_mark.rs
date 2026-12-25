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
    f.start(&[]);
    let event = f.event("PreToolUse", ALICE, "edit", "a.txt").to_string();
    let state = f.base.join("proxy");
    support::private_dir(&state);
    let shell = state.join("shell");
    support::private_dir(&shell);
    let mark = shell.join(format!(
        "edits/{}.json",
        identities(ALICE, "edit").operation_id
    ));
    let config = langspan::hook::Config::new(state.clone(), langspan::install::Vendor::ClaudeCode);
    let (returned, resume) = std::sync::mpsc::channel::<()>();
    let daemon = f.state_dir();
    let staged_fifo = slow_shell_record(&state);
    let fifo = shell.join("slow.run");
    let mark_before_admission = &mark;
    let mut registrations = 0;
    let (reply, published) = with_reader(
        &state,
        move |request| {
            let response = client::call(&daemon, request).unwrap();
            if matches!(request.command, Command::SessionRegister { .. }) {
                assert!(!mark_before_admission.exists());
                registrations += 1;
                if registrations == 2 {
                    fs::rename(&staged_fifo, &fifo).unwrap();
                }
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
            let reply = langspan::hook::claude_code::run_until(
                event.as_bytes(),
                &config,
                Instant::now() + config.budget,
            );
            let published = fs::read(&mark);
            drop(returned);
            (reply, published)
        },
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
    f.start(&[]);
    let event = f.event("PreToolUse", ALICE, "stalled", "a.txt").to_string();
    let shell = f.state_dir().join("shell");
    support::private_dir(&shell);
    let fifo = slow_shell_record(&shell);
    let config = langspan::hook::Config::new(f.state_dir(), langspan::install::Vendor::ClaudeCode);
    thread::scope(|scope| {
        let (returned, wait) = std::sync::mpsc::channel::<()>();
        let release = scope.spawn(move || {
            let returned = wait.recv_timeout(Duration::from_secs(30));
            let released = fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(&fifo)
                .unwrap();
            (returned, released)
        });
        let reply = langspan::hook::claude_code::run_until(
            event.as_bytes(),
            &config,
            Instant::now() + config.budget,
        );
        drop(returned);
        let (returned, released) = release.join().unwrap();
        drop(released);
        assert_eq!(
            returned,
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected),
            "the hook returned only once its edit mark could go on: {}",
            reply.detail
        );
        assert_eq!(reply.coverage, "denied_unanswered");
        assert!(
            reply.detail.contains("edit mark preparation"),
            "{}",
            reply.detail
        );
        held_back(&reply.stdout);
    });
    assert_eq!(granted(&f.events()), 0);
}
