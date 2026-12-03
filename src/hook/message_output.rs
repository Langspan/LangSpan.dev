//! The per-session lock covers selection, the host write and its acknowledgement.
use super::*;

pub(super) struct MessageOutput {
    session_id: String,
    pub(super) brief_id: String,
    lock: std::fs::File,
}

impl MessageOutput {
    pub(crate) fn start(
        dir: &std::path::Path,
        session: &str,
        brief_id: String,
    ) -> Result<Self, crate::Error> {
        let lock = crate::briefing::output::try_lock(dir, session)?
            .ok_or("another hook is delivering this session's briefing")?;
        Ok(Self {
            session_id: session.to_owned(),
            brief_id,
            lock,
        })
    }

    pub(crate) fn placed(
        self,
        placed: Option<&langspan_core::Briefing>,
    ) -> Vec<OutputConfirmation> {
        let Some(brief) = placed else {
            return Vec::new();
        };
        let inflight_keys: Vec<_> = brief
            .inflight
            .iter()
            .filter_map(|notice| notice.output_key.clone())
            .collect();
        if inflight_keys.is_empty() && brief.messages.is_empty() {
            return Vec::new();
        }
        let command = Command::ConfirmMessageOutput {
            inflight_keys,
            session_id: self.session_id,
            brief_id: self.brief_id,
            message_ids: brief
                .messages
                .iter()
                .map(|m| m.message_id.clone())
                .collect(),
        };
        vec![(command, std::sync::Arc::new(self.lock))]
    }
}

impl Session<'_> {
    pub(super) fn message_output(
        &self,
        ids: &Identities,
        kind: &str,
    ) -> Result<MessageOutput, crate::Error> {
        MessageOutput::start(
            &self.config.state_dir,
            &ids.session_id,
            wire_id(kind, &[self.source, &ids.operation_id]),
        )
    }
}
