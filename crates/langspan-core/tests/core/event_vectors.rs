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
    Booted => "booted-event-v12.json",
    ClockAnchored => "clock-anchored-event-v12.json",
    WriteRefused => "write-refused-event-v12.json",
    WriteWaited => "write-waited-event-v12.json",
    RefusalSettled => "refusal-settled-event-v12.json",
    PolicySet => "policy-set-event-v12.json",
    WorkspaceRegistered => "workspace-registered-event-v12.json",
    WorkspaceMoved => "workspace-moved-event-v12.json",
    WorkspaceRemoved => "workspace-removed-event-v12.json",
    SessionRegistered => "session-registered-event-v12.json",
    SessionLivenessObserved => "session-liveness-observed-event-v12.json",
    SessionResumed => "session-resumed-event-v12.json",
    SessionSeen => "session-seen-event-v12.json",
    IntentSet => "intent-set-event-v12.json",
    IntentEnded => "intent-ended-event-v12.json",
    LeaseGranted => "lease-granted-event-v12.json",
    LeaseKept => "lease-kept-event-v12.json",
    LeaseCompleted => "lease-completed-event-v12.json",
    LeaseExpired => "lease-expired-event-v12.json",
    OperationObserved => "operation-observed-event-v12.json",
    DiskObserved => "disk-observed-event-v12.json",
    BranchObserved => "branch-observed-event-v12.json",
    WorkspaceGitObserved => "workspace-git-observed-event-v12.json",
    SessionPrompted => "session-prompted-event-v12.json",
    PromptTargetsSet => "prompt-targets-set-event-v12.json",
    SessionEnded => "session-ended-event-v12.json",
    SessionAdopted => "session-adopted-event-v12.json",
    SessionStopped => "session-stopped-event-v12.json",
    ToolBatchObserved => "tool-batch-observed-event-v12.json",
    BriefingDelivered => "briefing-delivered-event-v12.json",
    ContextAdded => "context-added-event-v12.json",
    ToldForgotten => "told-forgotten-event-v12.json",
    InflightDelivered => "inflight-delivered-event-v12.json",
    InterfaceAlerted => "interface-alerted-event-v12.json",
    InterfaceNoticesTold => "interface-notices-told-event-v12.json",
    SourceObserved => "source-observed-event-v12.json",
    InterfaceChanged => "interface-changed-event-v12.json",
    Remembered => "remembered-event-v12.json",
    Forgotten => "forgotten-event-v12.json",
    Decided => "decided-event-v12.json",
    DecisionForgotten => "decision-forgotten-event-v12.json",
    NoteAnchorChanged => "note-anchor-changed-event-v12.json",
    MessageSent => "message-sent-event-v12.json",
    HandoffOffered => "handoff-offered-event-v12.json",
    MessagesRead => "messages-read-event-v12.json",
    ScanFailed => "scan-failed-event-v12.json",
    ScanRecovered => "scan-recovered-event-v12.json",
    ScanCoverageObserved => "scan-coverage-observed-event-v12.json",
    CheckoutChanged => "checkout-changed-event-v12.json",
    CheckoutRunObserved => "checkout-run-observed-event-v12.json",
    UncoordinatedChanged => "uncoordinated-changed-event-v12.json",
    UncoordinatedDelivered => "uncoordinated-delivered-event-v12.json",
    HostNotInstalled => "host-not-installed-event-v12.json",
    HostCleared => "host-cleared-event-v12.json",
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
        .filter(|name| name.ends_with("-event-v12.json"))
        .collect();
    assert_eq!(on_disk, named, "a vector on disk that no variant names");
}
