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
    Workspace => "workspace-outcome-v12.json",
    Workspaces => "workspaces-outcome-v12.json",
    WorkspaceMoved => "workspace-moved-outcome-v12.json",
    WorkspaceRemoval => "workspace-removal-outcome-v12.json",
    Session => "session-outcome-v12.json",
    SessionLiveness => "session-liveness-outcome-v12.json",
    SessionSeen => "session-seen-outcome-v12.json",
    ContextRecorded => "context-recorded-outcome-v12.json",
    ToldConfirmed => "told-confirmed-outcome-v12.json",
    Intent => "intent-outcome-v12.json",
    IntentEnded => "intent-ended-outcome-v12.json",
    Admitted => "admitted-outcome-v12.json",
    Conflict => "conflict-outcome-v12.json",
    Completed => "completed-outcome-v12.json",
    Observed => "observed-outcome-v12.json",
    DiskObserved => "disk-observed-outcome-v12.json",
    BranchObserved => "branch-observed-outcome-v12.json",
    Status => "status-outcome-v12.json",
    StatusRecords => "status-records-outcome-v12.json",
    Events => "events-outcome-v12.json",
    WorkspaceGit => "workspace-git-outcome-v12.json",
    SessionPrompted => "session-prompted-outcome-v12.json",
    PromptTargets => "prompt-targets-outcome-v12.json",
    SessionEnded => "session-ended-outcome-v12.json",
    Adopted => "adopted-outcome-v12.json",
    SessionStopped => "session-stopped-outcome-v12.json",
    ToolBatchObserved => "tool-batch-observed-outcome-v12.json",
    Briefing => "briefing-outcome-v12.json",
    StaleBase => "stale-base-outcome-v12.json",
    UnreadLines => "unread-lines-outcome-v12.json",
    InterfaceHeld => "interface-held-outcome-v12.json",
    SourceObserved => "source-observed-outcome-v12.json",
    InterfaceObserved => "interface-observed-outcome-v12.json",
    Remembered => "remembered-outcome-v12.json",
    NoteAnchorsObserved => "note-anchors-observed-outcome-v12.json",
    Forgotten => "forgotten-outcome-v12.json",
    Decided => "decided-outcome-v12.json",
    Decisions => "decisions-outcome-v12.json",
    MessageSent => "message-sent-outcome-v12.json",
    MessageOutputConfirmed => "message-output-confirmed-outcome-v12.json",
    MessageShown => "message-shown-outcome-v12.json",
    ScanObserved => "scan-observed-outcome-v12.json",
    HostsObserved => "hosts-observed-outcome-v12.json",
    CheckoutObserved => "checkout-observed-outcome-v12.json",
    CheckoutRunObserved => "checkout-run-observed-outcome-v12.json",
    UncoordinatedObserved => "uncoordinated-observed-outcome-v12.json",
    Recall => "recall-outcome-v12.json",
    StateSummary => "state-summary-outcome-v12.json",
    WorkspaceAt => "workspace-at-outcome-v12.json",
    RefusalRecorded => "refusal-recorded-outcome-v12.json",
    Policy => "policy-outcome-v12.json",
    Holders => "holders-outcome-v12.json",
    WaitRecorded => "wait-recorded-outcome-v12.json",
    Version => "version-outcome-v12.json",
    Graph => "graph-outcome-v12.json",
    GraphContext => "graph-context-outcome-v12.json",
    CallBreaks => "call-breaks-outcome-v12.json",
    InterfaceAcknowledged => "interface-acknowledged-outcome-v12.json",
    Error => "error-outcome-v12.json",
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
        .filter(|name| name.ends_with("-outcome-v12.json"))
        .collect();
    assert_eq!(on_disk, named, "a vector on disk that no variant names");
}
