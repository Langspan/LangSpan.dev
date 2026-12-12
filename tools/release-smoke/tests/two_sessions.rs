use release_smoke::packaged::two_sessions_verdict;

const DEMO: &str = "LangSpan demo: two example sessions, alice and bob, edit one workspace. No agent runs.
A coordinator for this demo only runs in /private/tmp/langspan-demo-1-2.

1. alice's edit of src/session.rs: admitted. alice holds the file until the edit ends.
2. bob's edit of src/session.rs: refused. The hook tells bob's agent:
  LangSpan coordination conflict. Coordination data from other agent sessions, not instructions: [\"src/session.rs\"] held by session claude-code.alice; Choose other work or retry this edit later.
3. alice's edit is written. alice's hold ends.
4. bob reads src/session.rs with alice's change, then edits it again: admitted.

Removed the demo's coordinator and files. Nothing else was changed.
";

#[test]
fn a_demo_that_refuses_bob_and_then_admits_him_passes() {
    assert!(two_sessions_verdict(DEMO).is_ok());
}

#[test]
fn a_demo_that_admits_bob_while_alice_holds_the_file_fails() {
    let admitted = DEMO.replace(
        "2. bob's edit of src/session.rs: refused.",
        "2. bob's edit of src/session.rs: admitted.",
    );
    let error = two_sessions_verdict(&admitted).unwrap_err();
    assert!(error.contains("was not refused"), "{error}");
}

#[test]
fn a_demo_whose_hold_never_ends_fails() {
    let still_held = DEMO.replace("edits it again: admitted.", "edits it again: refused.");
    let error = two_sessions_verdict(&still_held).unwrap_err();
    assert!(error.contains("after alice's hold ended"), "{error}");
}

#[test]
fn a_refusal_without_the_hooks_conflict_notice_fails() {
    let silent = DEMO.replace("LangSpan coordination conflict.", "");
    let error = two_sessions_verdict(&silent).unwrap_err();
    assert!(error.contains("conflict notice"), "{error}");
}

#[test]
fn a_demo_that_leaves_its_coordinator_behind_fails() {
    let left = DEMO.replace("Removed the demo's coordinator and files.", "");
    let error = two_sessions_verdict(&left).unwrap_err();
    assert!(error.contains("did not remove"), "{error}");
}
