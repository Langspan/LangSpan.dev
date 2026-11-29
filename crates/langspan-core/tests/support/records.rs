//! Builders for the core records that tests construct most, so a new
//! optional field on a record is added here and not in every test that never
//! sets it (issue #375). Include with
//! `#[path = "support/records.rs"] mod records;`.

use langspan_core::Command;

/// The settings of a `Command::Brief` other than the session. The default is
/// the quiet, undelivered look: no peers, nothing remembered as told.
#[derive(Default)]
#[allow(dead_code)] // Each test file sets only some fields and uses one builder method.
pub struct Brief {
    pub max_peers: u32,
    pub deliver: bool,
    pub mid_turn: bool,
    pub recent: bool,
    pub recent_window_ms: Option<u64>,
    pub mcp: bool,
    pub left: Vec<String>,
    pub changes_only: bool,
    pub confirm: bool,
    pub remote_messages: bool,
}

#[allow(dead_code)]
impl Brief {
    /// The command for `session`. It lists every field, so a new field on
    /// `Command::Brief` is a compile error here and nowhere else.
    pub fn of(self, session: impl Into<String>) -> Command {
        let Brief {
            max_peers,
            deliver,
            mid_turn,
            recent,
            recent_window_ms,
            mcp,
            left,
            changes_only,
            confirm,
            remote_messages,
        } = self;
        Command::Brief {
            session_id: session.into(),
            max_peers,
            deliver,
            mid_turn,
            recent,
            recent_window_ms,
            mcp,
            left,
            changes_only,
            confirm,
            remote_messages,
        }
    }
}
