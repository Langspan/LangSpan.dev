use super::*;

#[test]
fn a_kept_shell_report_goes_on_past_a_page_whose_file_changed_since() {
    let mut f = Fixture::new();
    support::git(&f.work(), &["init", "--quiet"]);
    f.start(&[]);
    let proxy = f.base.join("proxy");
    support::private_dir(&proxy);
    let shell = |phase| {
        let mut event = f.event(phase, ALICE, "shell", "a.txt");
        event["tool_name"] = json!("Bash");
        event["tool_input"] =
            json!({"command": "for n in $(seq 100); do echo $n > new-$n.txt; done"});
        event["tool_response"] = json!({"stdout": "", "stderr": "", "interrupted": false});
        event
    };
    let lost = std::sync::atomic::AtomicBool::new(true);
    with_reader(
        &proxy,
        |request| {
            let answer = client::call(&f.state_dir(), request).unwrap();
            let is_lost = lost.load(std::sync::atomic::Ordering::Relaxed)
                && matches!(request.command, Command::ObserveTool { .. });
            (!is_lost).then_some(answer)
        },
        || {
            let before = f.hook_at(&shell("PreToolUse"), &proxy, 4000);
            assert_eq!(before.coverage, "shell_observing", "{before:?}");
            for n in 1..=100 {
                fs::write(f.work().join(format!("new-{n}.txt")), n.to_string()).unwrap();
            }
            let kept = f.hook_at(&shell("PostToolUse"), &proxy, 4000);
            assert!(kept.detail.contains("kept to send again"), "{kept:?}");
            lost.store(false, std::sync::atomic::Ordering::Relaxed);
            fs::write(f.work().join("new-1.txt"), "newer").unwrap();
            let next = f.event("PreToolUse", BOB, "edit", "b.txt");
            let next = f.hook_at(&next, &proxy, 4000);
            assert!(next.detail.contains("sent again"), "{next:?}");
        },
    );
    let recorded: std::collections::BTreeSet<String> = f
        .events()
        .into_iter()
        .filter_map(|event| match event {
            Event::OperationObserved { observation } => Some(observation.paths),
            _ => None,
        })
        .flatten()
        .collect();
    assert_eq!(recorded.len(), 100, "{recorded:?}");
}
