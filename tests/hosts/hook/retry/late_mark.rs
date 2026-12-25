use super::*;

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
        "edits/open/{}.json",
        identities(ALICE, "edit").operation_id
    ));
    let config = langspan::hook::Config::new(state.clone(), langspan::install::Vendor::ClaudeCode);
    let (returned, resume) = std::sync::mpsc::channel::<()>();
    let daemon = f.state_dir();
    let mark_before_admission = &mark;
    let (reply, published) = with_reader(
        &state,
        move |request| {
            let response = client::call(&daemon, request).unwrap();
            if matches!(request.command, Command::AdmitTool { .. }) {
                assert!(!mark_before_admission.exists());
                let returned = resume.recv_timeout(Duration::from_secs(5));
                assert!(matches!(response.outcome, Outcome::Admitted { .. }));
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
