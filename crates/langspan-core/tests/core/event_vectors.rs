//! One golden vector per `Event` variant, at the current protocol version
//! (issue #320). Events are the persisted format: each fixture holds one
//! event as the store writes it, and must read back and encode to the same
//! bytes.
use std::collections::BTreeSet;
use std::path::Path;

use langspan_core::Event;

macro_rules! vectors {
    ($($variant:ident => $file:literal,)*) => {
        /// Each variant's fixture. The match is exhaustive, so a new variant
        /// fails to compile here until it has a vector.
        fn fixture(event: &Event) -> &'static str {
            match event {
                $(Event::$variant { .. } => $file,)*
            }
        }

        const FIXTURES: &[&str] = &[$($file),*];
    };
}

vectors! {
    Booted => "booted-event-v11.json",
    ClockAnchored => "clock-anchored-event-v11.json",
    WriteRefused => "write-refused-event-v11.json",
    WriteWaited => "write-waited-event-v11.json",
    RefusalSettled => "refusal-settled-event-v11.json",
    PolicySet => "policy-set-event-v11.json",
    WorkspaceRegistered => "workspace-registered-event-v11.json",
    WorkspaceMoved => "workspace-moved-event-v11.json",
    WorkspaceRemoved => "workspace-removed-event-v11.json",
    SessionRegistered => "session-registered-event-v11.json",
    SessionLivenessObserved => "session-liveness-observed-event-v11.json",
    SessionResumed => "session-resumed-event-v11.json",
    SessionSeen => "session-seen-event-v11.json",
    IntentSet => "intent-set-event-v11.json",
    IntentEnded => "intent-ended-event-v11.json",
    LeaseGranted => "lease-granted-event-v11.json",
    LeaseCompleted => "lease-completed-event-v11.json",
    LeaseExpired => "lease-expired-event-v11.json",
    OperationObserved => "operation-observed-event-v11.json",
    DiskObserved => "disk-observed-event-v11.json",
    BranchObserved => "branch-observed-event-v11.json",
    WorkspaceGitObserved => "workspace-git-observed-event-v11.json",
    SessionPrompted => "session-prompted-event-v11.json",
    PromptTargetsSet => "prompt-targets-set-event-v11.json",
    SessionEnded => "session-ended-event-v11.json",
    SessionAdopted => "session-adopted-event-v11.json",
    SessionStopped => "session-stopped-event-v11.json",
    ToolBatchObserved => "tool-batch-observed-event-v11.json",
    BriefingDelivered => "briefing-delivered-event-v11.json",
    ContextAdded => "context-added-event-v11.json",
    ToldForgotten => "told-forgotten-event-v11.json",
    InflightDelivered => "inflight-delivered-event-v11.json",
    InterfaceAlerted => "interface-alerted-event-v11.json",
    InterfaceNoticesTold => "interface-notices-told-event-v11.json",
    SourceObserved => "source-observed-event-v11.json",
    CheckRecorded => "check-recorded-event-v11.json",
    InterfaceChanged => "interface-changed-event-v11.json",
    Remembered => "remembered-event-v11.json",
    Forgotten => "forgotten-event-v11.json",
    Decided => "decided-event-v11.json",
    DecisionForgotten => "decision-forgotten-event-v11.json",
    NoteAnchorChanged => "note-anchor-changed-event-v11.json",
    MessageSent => "message-sent-event-v11.json",
    HandoffOffered => "handoff-offered-event-v11.json",
    MessagesRead => "messages-read-event-v11.json",
    ScanFailed => "scan-failed-event-v11.json",
    ScanRecovered => "scan-recovered-event-v11.json",
    ScanCoverageObserved => "scan-coverage-observed-event-v11.json",
    CheckoutChanged => "checkout-changed-event-v11.json",
    CheckoutRunObserved => "checkout-run-observed-event-v11.json",
    UncoordinatedChanged => "uncoordinated-changed-event-v11.json",
    UncoordinatedDelivered => "uncoordinated-delivered-event-v11.json",
    HostNotInstalled => "host-not-installed-event-v11.json",
    HostCleared => "host-cleared-event-v11.json",
}

#[test]
fn every_event_variant_has_a_golden_vector_that_round_trips_byte_for_byte() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures");
    let mut named = BTreeSet::new();
    for &file in FIXTURES {
        assert!(named.insert(file.to_string()), "{file} is named twice");
        let wire = std::fs::read_to_string(dir.join(file))
            .unwrap_or_else(|error| panic!("{file}: {error}; add the vector"));
        let event: Event = serde_json::from_str(&wire)
            .unwrap_or_else(|error| panic!("{file} does not read as an event: {error}"));
        assert_eq!(fixture(&event), file, "{file} holds another variant");
        assert_eq!(
            format!("{}\n", serde_json::to_string(&event).unwrap()),
            wire,
            "{file} does not encode to its own bytes"
        );
    }
    let on_disk: BTreeSet<String> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| name.ends_with("-event-v11.json"))
        .collect();
    assert_eq!(on_disk, named, "a vector on disk that no variant names");
}
