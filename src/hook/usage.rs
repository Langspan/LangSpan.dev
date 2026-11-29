//! Token accounting at a stop (issue #92, ADR 0019): with `--usage on`, a
//! Claude Code Stop or SubagentStop reads the turn's new transcript lines
//! and records their counts as `record_usage`. Nothing reaches the agent
//! and nothing is held: the stop's answer is the same either way, and a
//! read that fails records nothing and says why in the hook's log line.

use super::*;

impl Session<'_> {
    /// Record the counts of `transcript`'s lines added since this session's
    /// last stop. Returns what to add to the hook's log detail.
    pub(super) fn record_usage(&self, own: &str, transcript: Option<&str>) -> String {
        let Some(transcript) = transcript else {
            return "; usage not recorded: the event names no transcript".into();
        };
        let session_id = identities_for(self.source, own, "usage").session_id;
        let turn = match crate::usage::read_turn(
            &self.config.state_dir,
            &session_id,
            Path::new(transcript),
        ) {
            Ok(turn) => turn,
            Err(error) => return format!("; usage not recorded: {error}"),
        };
        let delta = &turn.delta;
        let unread = match delta.unread_lines {
            0 => String::new(),
            lines => format!("; {lines} transcript line(s) with usage could not be read"),
        };
        if delta.turns == 0 {
            return match turn.keep() {
                Ok(()) => format!("; no new assistant message in the transcript{unread}"),
                Err(error) => format!("; usage offset not kept: {error}"),
            };
        }
        let command = Command::RecordUsage {
            session_id: session_id.clone(),
            model: delta
                .model
                .clone()
                .filter(|model| langspan_core::validate_model(model).is_ok()),
            tokens: langspan_core::TokenCounts {
                input: delta.input_tokens,
                output: delta.output_tokens,
                cache_write: delta.cache_write_tokens,
                cache_read: delta.cache_read_tokens,
            },
        };
        // The same bytes of the same session are one request, so a retry
        // after a lost answer is not counted twice.
        let request_id = wire_id(
            "usage",
            &[
                &session_id,
                &turn.start.to_string(),
                &delta.offset.to_string(),
            ],
        );
        let messages = delta.turns;
        match self.call(request_id, command) {
            Ok(Response {
                outcome: Outcome::UsageRecorded { .. },
                ..
            }) => match turn.keep() {
                Ok(()) => format!("; tokens of {messages} message(s) recorded{unread}"),
                Err(error) => format!("; tokens recorded but the offset was not kept: {error}"),
            },
            Ok(other) => format!("; usage not recorded: unexpected outcome {other:?}"),
            Err(Failure::Rejected(message) | Failure::Transport(_, message)) => {
                format!("; usage not recorded: {message}")
            }
        }
    }
}
