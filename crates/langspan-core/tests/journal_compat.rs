//! A journal written by the #1786 build must still replay (issue #1800).
//! That build wrote `last_contact_wall_ms` on every registration and
//! `ended_by` when its expiry tick ended an idle session; `Event` denies
//! unknown fields, so a build that drops either field cannot start.

use langspan_core::{Event, State, apply};

const JOURNAL_1786: &str = r#"
{"type":"booted","generation":1}
{"type":"clock_anchored","anchor":{"generation":1,"clock_ms":0,"wall_ms":1795000000000}}
{"type":"workspace_registered","workspace":{"workspace_id":"work","root":"/repos/work"}}
{"type":"session_registered","session":{"session_id":"alice","last_contact_wall_ms":1795000000020,"workspace_id":"work","generation":1}}
{"type":"session_ended","session_id":"alice","ended_by":"coordinator"}
"#;

#[test]
fn a_1786_journal_replays_and_snapshots() {
    let mut state = State::default();
    for (index, line) in JOURNAL_1786.lines().filter(|l| !l.is_empty()).enumerate() {
        let event: Event = serde_json::from_str(line)
            .unwrap_or_else(|e| panic!("journal line {} does not parse: {e}", index + 1));
        apply(&mut state, &event)
            .unwrap_or_else(|e| panic!("journal line {} does not apply: {e}", index + 1));
    }
    let snapshot = serde_json::to_string(&state).expect("serialize the state");
    let reloaded: State = serde_json::from_str(&snapshot).expect("reload the snapshot");
    assert_eq!(reloaded.sessions(), state.sessions());
    assert!(snapshot.contains("\"last_contact_wall_ms\":1795000000020"));
}
