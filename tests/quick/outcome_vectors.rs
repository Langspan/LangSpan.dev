//! One golden vector per `Outcome` variant, at the current protocol version
//! (issue #322). Each fixture holds one response frame and must read back and
//! encode to the same bytes.
use std::collections::BTreeSet;
use std::path::Path;

use langspan::protocol::{PROTOCOL_VERSION, Response, encode};
use langspan_core::Outcome;

macro_rules! vectors {
    ($($variant:ident => $file:literal,)*) => {
        /// Each variant's fixture. The match is exhaustive, so a new variant
        /// fails to compile here until it has a vector.
        fn fixture(outcome: &Outcome) -> &'static str {
            match outcome {
                $(Outcome::$variant { .. } => $file,)*
            }
        }

        const FIXTURES: &[&str] = &[$($file),*];
    };
}

vectors! {
    Workspace => "workspace-outcome-v11.json",
    Workspaces => "workspaces-outcome-v11.json",
    WorkspaceMoved => "workspace-moved-outcome-v11.json",
    WorkspaceRemoval => "workspace-removal-outcome-v11.json",
    Session => "session-outcome-v11.json",
    SessionLiveness => "session-liveness-outcome-v11.json",
    SessionSeen => "session-seen-outcome-v11.json",
    ContextRecorded => "context-recorded-outcome-v11.json",
    ToldForgotten => "told-forgotten-outcome-v11.json",
    ToldConfirmed => "told-confirmed-outcome-v11.json",
    Intent => "intent-outcome-v11.json",
    IntentEnded => "intent-ended-outcome-v11.json",
    Admitted => "admitted-outcome-v11.json",
    Conflict => "conflict-outcome-v11.json",
    Completed => "completed-outcome-v11.json",
    Observed => "observed-outcome-v11.json",
    DiskObserved => "disk-observed-outcome-v11.json",
    BranchObserved => "branch-observed-outcome-v11.json",
    Status => "status-outcome-v11.json",
    StatusRecords => "status-records-outcome-v11.json",
    Events => "events-outcome-v11.json",
    WorkspaceGit => "workspace-git-outcome-v11.json",
    SessionPrompted => "session-prompted-outcome-v11.json",
    PromptTargets => "prompt-targets-outcome-v11.json",
    SessionEnded => "session-ended-outcome-v11.json",
    Adopted => "adopted-outcome-v11.json",
    SessionStopped => "session-stopped-outcome-v11.json",
    ToolBatchObserved => "tool-batch-observed-outcome-v11.json",
    Briefing => "briefing-outcome-v11.json",
    StaleBase => "stale-base-outcome-v11.json",
    UnreadLines => "unread-lines-outcome-v11.json",
    InterfaceHeld => "interface-held-outcome-v11.json",
    SourceObserved => "source-observed-outcome-v11.json",
    CheckRecorded => "check-recorded-outcome-v11.json",
    InterfaceObserved => "interface-observed-outcome-v11.json",
    Remembered => "remembered-outcome-v11.json",
    NoteAnchorsObserved => "note-anchors-observed-outcome-v11.json",
    Forgotten => "forgotten-outcome-v11.json",
    Decided => "decided-outcome-v11.json",
    Decisions => "decisions-outcome-v11.json",
    MessageSent => "message-sent-outcome-v11.json",
    MessageOutputConfirmed => "message-output-confirmed-outcome-v11.json",
    MessageShown => "message-shown-outcome-v11.json",
    ScanObserved => "scan-observed-outcome-v11.json",
    HostsObserved => "hosts-observed-outcome-v11.json",
    CheckoutObserved => "checkout-observed-outcome-v11.json",
    CheckoutRunObserved => "checkout-run-observed-outcome-v11.json",
    UncoordinatedObserved => "uncoordinated-observed-outcome-v11.json",
    Recall => "recall-outcome-v11.json",
    StateSummary => "state-summary-outcome-v11.json",
    StatusLine => "status-line-outcome-v11.json",
    RefusalRecorded => "refusal-recorded-outcome-v11.json",
    Policy => "policy-outcome-v11.json",
    Holders => "holders-outcome-v11.json",
    WaitRecorded => "wait-recorded-outcome-v11.json",
    Version => "version-outcome-v11.json",
    Graph => "graph-outcome-v11.json",
    GraphContext => "graph-context-outcome-v11.json",
    CallBreaks => "call-breaks-outcome-v11.json",
    InterfaceAcknowledged => "interface-acknowledged-outcome-v11.json",
    Error => "error-outcome-v11.json",
}

#[test]
fn every_outcome_variant_has_a_golden_vector_that_round_trips_byte_for_byte() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures");
    let mut named = BTreeSet::new();
    for &file in FIXTURES {
        assert!(named.insert(file.to_string()), "{file} is named twice");
        let wire = std::fs::read(dir.join(file))
            .unwrap_or_else(|error| panic!("{file}: {error}; add the vector"));
        let response: Response = serde_json::from_slice(&wire)
            .unwrap_or_else(|error| panic!("{file} does not read as a response: {error}"));
        assert_eq!(response.version, PROTOCOL_VERSION, "{file}");
        assert_eq!(
            fixture(&response.outcome),
            file,
            "{file} holds another variant"
        );
        assert_eq!(
            encode(&response).unwrap(),
            wire,
            "{file} does not encode to its own bytes"
        );
    }
    let on_disk: BTreeSet<String> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| name.ends_with("-outcome-v11.json"))
        .collect();
    assert_eq!(on_disk, named, "a vector on disk that no variant names");
}
