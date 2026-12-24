//! Messages read back from the event log: a sent message, and who was given it.

use super::sql::{RETRACTED_AFTER, SENT_MESSAGE, SENT_WHERE};
use super::{Store, StoreResult};
use langspan_core::{
    AckRecord, AdoptReason, Command, Decision, Delivery, Event, Message, OWN_TERMINAL, Outcome,
    Recipient, SentRecord, owed_messages,
};
use rusqlite::{Connection, OptionalExtension, params};

/// Acknowledgements of one message read at most. A session acknowledges a
/// message once.
const ACK_ROWS: i64 = 4096;

/// The messages sent in the workspace whose field at `path` is `value`,
/// newest first, until `found` answers.
pub(super) fn find_sent<T>(
    connection: &Connection,
    workspace_id: &str,
    (path, value): (&str, Option<&str>),
    mut found: impl FnMut(i64, Message) -> StoreResult<Option<T>>,
) -> StoreResult<Option<T>> {
    let mut statement = connection.prepare_cached(SENT_WHERE)?;
    let mut rows = statement.query(params![workspace_id, path, value])?;
    while let Some(row) = rows.next()? {
        let Event::MessageSent { message, .. } = serde_json::from_str(&row.get::<_, String>(1)?)?
        else {
            return Err("a message_sent row holds another event".into());
        };
        if let Some(found) = found(row.get(0)?, message)? {
            return Ok(Some(found));
        }
    }
    Ok(None)
}

/// Whether a `message_retracted` event after sequence `after` withdrew
/// the message. A withdrawal is its own later event; the sent one never
/// changes.
pub(super) fn retracted_after(
    connection: &Connection,
    after: i64,
    workspace_id: &str,
    message_id: &str,
) -> StoreResult<bool> {
    let sql = params![after, workspace_id, message_id];
    Ok(connection.query_row(RETRACTED_AFTER, sql, |row| row.get(0))?)
}

impl Store {
    /// Does the original offer still name a pending message for this reader?
    /// A withdrawal or another confirmation can supersede a saved receipt.
    pub(super) fn pending_output(&self, session: &str, offered: &Message) -> bool {
        let me = self.state.sessions().get(session);
        me.is_some_and(|me| owed_messages(&self.state, me).any(|held| {
            held.message_id == offered.message_id && held.workspace_id == offered.workspace_id
                && !matches!(&held.to, Recipient::NextSession { reserved_for } if reserved_for.as_deref() != Some(session))
        }))
    }

    pub(super) fn inflight_output_told(&self, session: &str, key: &str) -> bool {
        self.state
            .activity()
            .get(session)
            .is_some_and(|activity| activity.inflight_told.iter().any(|held| held == key))
    }

    /// The saved brief binds a confirmation to its original session, message
    /// set and delivery method, including a wake's message from another workspace.
    pub(super) fn message_output_decision(
        &self,
        command: &Command,
        now_ms: u64,
    ) -> StoreResult<Decision> {
        let Command::ConfirmMessageOutput {
            session_id,
            brief_id,
            message_ids,
            inflight_keys,
        } = command
        else {
            return Err("expected a message output confirmation".into());
        };
        let receipt: Option<(String, String)> = self
            .connection
            .query_row(
                "SELECT command_json, outcome_json FROM receipts WHERE request_id = ?1",
                [brief_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let reason =
            "The output confirmation needs items offered in this session's saved hook briefing";
        let missing = || Decision {
            events: Vec::new(),
            outcome: Outcome::Error {
                code: "invalid_request".into(),
                message: reason.into(),
            },
        };
        let Some((original, answer)) = receipt else {
            return Ok(missing());
        };
        let Command::Brief {
            session_id: owner,
            confirm_messages: true,
            deliver: true,
            mid_turn,
            ..
        } = serde_json::from_str(&original)?
        else {
            return Ok(missing());
        };
        if &owner != session_id {
            return Ok(missing());
        }
        let Outcome::Briefing { briefing } = serde_json::from_str(&answer)? else {
            return Ok(missing());
        };
        if (message_ids.is_empty() && inflight_keys.is_empty())
            || inflight_keys.len() > langspan_core::INFLIGHT_LINES
            || !inflight_keys.iter().all(|key| {
                briefing
                    .inflight
                    .iter()
                    .any(|notice| notice.output_key.as_ref() == Some(key))
            })
            || message_ids.len() > langspan_core::BRIEF_MESSAGES
            || !message_ids
                .iter()
                .all(|id| briefing.messages.iter().any(|m| m.message_id == *id))
        {
            return Ok(missing());
        }
        let mut events: Vec<_> = briefing
            .messages
            .iter()
            .filter(|m| message_ids.contains(&m.message_id))
            .filter(|m| self.pending_output(session_id, m))
            .map(|m| Event::MessageAcknowledged {
                workspace_id: m.workspace_id.clone(),
                message_id: m.message_id.clone(),
                session_id: session_id.clone(),
                via: Some(if mid_turn {
                    Delivery::MidTurn
                } else {
                    Delivery::Briefing
                }),
                at_ms: Some(now_ms),
                generation: Some(self.state.generation()),
            })
            .collect();
        let confirmed = events.len();
        let keys = briefing
            .inflight
            .iter()
            .filter_map(|notice| notice.output_key.as_ref())
            .filter(|key| {
                inflight_keys.contains(key) && !self.inflight_output_told(session_id, key)
            })
            .cloned()
            .collect();
        events.extend(langspan_core::in_flight_delivered(
            &self.state,
            &session_id.as_str().into(),
            keys,
        ));
        let outcome = Outcome::MessageOutputConfirmed {
            session_id: session_id.clone(),
            confirmed: confirmed as u32,
        };
        Ok(Decision { events, outcome })
    }

    /// Withdraw a message: its record and its readers are in the log.
    pub(super) fn retract_decision(
        &self,
        command: &Command,
        request_id: &str,
        now_ms: u64,
    ) -> StoreResult<Decision> {
        let Command::RetractMessage {
            workspace_id,
            from,
            message_id,
            sender_source,
        } = command
        else {
            return Err("expected a withdrawal".into());
        };
        let id = match message_id {
            Some(id) => Some(id.clone()),
            None => self.newest_sent(workspace_id, from.as_deref())?,
        };
        let (mut message, mut readers) = (None, Vec::new());
        if let Some(id) = id {
            message = match self.sent_event(workspace_id, &id)? {
                Some((seq, SentRecord { mut message, .. })) => {
                    message.retracted = retracted_after(&self.connection, seq, workspace_id, &id)?;
                    readers = self.acknowledgements(seq, workspace_id, &id)?;
                    Some(message)
                }
                None => self.held_message(workspace_id, &id),
            };
        }
        Ok(langspan_core::retract(
            &self.state,
            workspace_id,
            (from, sender_source),
            (message.as_ref(), &readers),
            request_id,
            now_ms,
        )
        .unwrap_or_else(|error| Decision {
            events: Vec::new(),
            outcome: Outcome::Error {
                code: error.code,
                message: error.message,
            },
        }))
    }

    /// The newest message `from`, or the owner, sent in the workspace.
    fn newest_sent(&self, workspace_id: &str, from: Option<&str>) -> StoreResult<Option<String>> {
        let sender = match from {
            Some(from) => ("$.message.from", Some(from)),
            None => ("$.message.sender_source", Some(OWN_TERMINAL)),
        };
        find_sent(&self.connection, workspace_id, sender, |_, message| {
            Ok(Some(message.message_id))
        })
    }

    fn held_message(&self, workspace_id: &str, message_id: &str) -> Option<Message> {
        let mut held = self.state.messages().remove(workspace_id)?.into_iter();
        held.find(|message| message.message_id == message_id)
    }

    /// Name the handoff between the two sessions as the reason of an
    /// adoption: a message the ended one sent the other, or one it took.
    pub(super) fn name_handoff(&self, decision: &mut Decision) -> StoreResult<()> {
        let [Event::SessionAdopted { adoption }] = decision.events.as_mut_slice() else {
            return Ok(());
        };
        let (workspace, session) = (&adoption.workspace_id, &adoption.session_id);
        let sender = ("$.message.from", Some(adoption.from.as_str()));
        let handoff = find_sent(&self.connection, workspace, sender, |seq, message| {
            let id = &message.message_id;
            let theirs = match &message.to {
                Recipient::Session { session_id } => session_id == session,
                Recipient::NextSession { .. } => {
                    let takers = self.acknowledgements(seq, workspace, id)?;
                    takers.iter().any(|taker| &taker.session_id == session)
                }
                Recipient::Everyone {} | Recipient::Paths { .. } => false,
            };
            let kept = theirs && !retracted_after(&self.connection, seq, workspace, id)?;
            Ok(kept.then_some(message.message_id))
        })?;
        if let Some(message_id) = handoff {
            adoption.reason = Some(AdoptReason::Handoff { message_id });
            if let Outcome::Adopted { adoption: told, .. } = &mut decision.outcome {
                *told = adoption.clone();
            }
        }
        Ok(())
    }

    /// One message as it was sent, read from its `message_sent` event, so
    /// it is there after every recipient has acknowledged it, and marked
    /// retracted when a later `message_retracted` event withdrew it. One
    /// that someone is still owed outlives its event. Read-only and never recorded. Messages
    /// are rare, so the scan reads few rows past the cheap prefix test; a
    /// sent message is at most 400 bytes of text and 8 paths, so the answer
    /// fits a frame.
    pub(super) fn show_message(
        &self,
        workspace_id: &str,
        message_id: &str,
    ) -> StoreResult<Outcome> {
        if !self.state.workspaces().contains_key(workspace_id) {
            return Ok(Outcome::Error {
                code: "unknown_workspace".into(),
                message: format!(
                    "no workspace {workspace_id:?} is registered; `langspan status` lists them"
                ),
            });
        }
        if let Err(error) = langspan_core::validate_request_id(message_id) {
            return Ok(Outcome::Error {
                code: error.code,
                message: error.message,
            });
        }
        let stored = self.sent_event(workspace_id, message_id)?;
        let Some((sent_seq, SentRecord { mut message, .. })) = stored else {
            if let Some(message) = self.held_message(workspace_id, message_id) {
                return Ok(Outcome::MessageShown {
                    message: message.into(),
                });
            }
            if let Some(first_kept) = self.first_kept_event()? {
                return Ok(Outcome::Error {
                    code: "message_not_kept".into(),
                    message: format!(
                        "message {message_id:?} is not in the event log of workspace {workspace_id:?}, which keeps events from sequence {first_kept} on; if it was sent before then, its full text is no longer kept. `langspan status --json` lists the messages still pending"
                    ),
                });
            }
            return Ok(Outcome::Error {
                code: "unknown_message".into(),
                message: format!(
                    "no message {message_id:?} was sent in workspace {workspace_id:?}; `langspan status --json` lists the messages still pending"
                ),
            });
        };
        message.retracted = retracted_after(&self.connection, sent_seq, workspace_id, message_id)?;
        Ok(Outcome::MessageShown {
            message: message.into(),
        })
    }

    /// The newest `message_sent` event for the message, and its sequence.
    fn sent_event(
        &self,
        workspace_id: &str,
        message_id: &str,
    ) -> StoreResult<Option<(i64, SentRecord)>> {
        let stored: Option<(i64, String)> = self
            .connection
            .query_row(SENT_MESSAGE, params![workspace_id, message_id], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })
            .optional()?;
        let Some((seq, json)) = stored else {
            return Ok(None);
        };
        let Event::MessageSent {
            message,
            at_ms,
            generation,
        } = serde_json::from_str(&json)?
        else {
            return Err("a message_sent row holds another event".into());
        };
        let sent = SentRecord {
            message,
            at_ms,
            generation,
        };
        Ok(Some((seq, sent)))
    }

    /// The `message_acknowledged` events of a message after sequence `after`,
    /// in order: at most `ACK_ROWS` and one more.
    fn acknowledgements(
        &self,
        after: i64,
        workspace_id: &str,
        message_id: &str,
    ) -> StoreResult<Vec<AckRecord>> {
        let mut statement = self.connection.prepare_cached(
            r#"SELECT event_json FROM events
             WHERE seq > ?1
               AND event_json LIKE '{"type":"message_acknowledged",%'
               AND json_valid(event_json)
               AND json_extract(event_json, '$.type') = 'message_acknowledged'
               AND json_extract(event_json, '$.workspace_id') = ?2
               AND json_extract(event_json, '$.message_id') = ?3
             ORDER BY seq LIMIT ?4"#,
        )?;
        let mut rows = statement.query(params![after, workspace_id, message_id, ACK_ROWS + 1])?;
        let mut acks = Vec::new();
        while let Some(row) = rows.next()? {
            let Event::MessageAcknowledged {
                session_id,
                via,
                at_ms,
                generation,
                ..
            } = serde_json::from_str(&row.get::<_, String>(0)?)?
            else {
                return Err("a message_acknowledged row holds another event".into());
            };
            acks.push(AckRecord {
                session_id,
                via,
                at_ms,
                generation,
            });
        }
        Ok(acks)
    }

    /// Who was given a sent message (roadmap E12): the core reads its held
    /// record with the `message_sent`, `message_acknowledged` and
    /// `message_retracted` events the log still keeps. Read-only and never
    /// recorded. Past `ACK_ROWS` acknowledgements the answer is `partial`.
    pub(super) fn message_status(
        &self,
        workspace_id: &str,
        from: Option<&str>,
        message_id: Option<&str>,
        now_ms: u64,
    ) -> StoreResult<Outcome> {
        if let Err(error) =
            langspan_core::validate_message_query(&self.state, workspace_id, from, message_id)
        {
            return Ok(if error.code == "workspace_not_found" {
                Outcome::Error {
                    code: "unknown_workspace".into(),
                    message: format!(
                        "no workspace {workspace_id:?} is registered; `langspan status` lists them"
                    ),
                }
            } else {
                Outcome::Error {
                    code: error.code,
                    message: error.message,
                }
            });
        }
        let id = match message_id {
            Some(id) => Some(id.to_owned()),
            None => self.newest_sent(workspace_id, from)?,
        };
        let Some(id) = id else {
            return Ok(Outcome::Error {
                code: "unknown_message".into(),
                message: "The log holds no message of this sender in this workspace".into(),
            });
        };
        let (after, sent) = self.sent_event(workspace_id, &id)?.unzip();
        let after = after.unwrap_or(0);
        let mut acks = self.acknowledgements(after, workspace_id, &id)?;
        let cut = acks.len() as i64 > ACK_ROWS;
        acks.truncate(ACK_ROWS as usize);
        let Some(mut status) = langspan_core::message_status(
            &self.state,
            workspace_id,
            &id,
            sent.as_ref(),
            &acks,
            retracted_after(&self.connection, after, workspace_id, &id)?,
            now_ms,
        ) else {
            return self.no_status(workspace_id, &id);
        };
        status.partial |= cut;
        Ok(Outcome::MessageStatus { status })
    }

    /// The refusal for a message neither held nor in the log.
    fn no_status(&self, workspace_id: &str, message_id: &str) -> StoreResult<Outcome> {
        Ok(if self.first_kept_event()?.is_some() {
            Outcome::Error {
                code: "message_not_kept".into(),
                message: format!(
                    "message {message_id:?} is neither held nor in the event log of workspace {workspace_id:?}; if it was sent before the log's oldest kept event, who received it is no longer kept"
                ),
            }
        } else {
            Outcome::Error {
                code: "unknown_message".into(),
                message: format!(
                    "no message {message_id:?} was sent in workspace {workspace_id:?}; `langspan status --json` lists the messages still pending"
                ),
            }
        })
    }

    /// `Some(N)` once events before sequence N have been deleted (by
    /// retention): the first kept event is past 1, or every row is gone
    /// while the sequence counter has advanced. `None` while the log is
    /// whole.
    fn first_kept_event(&self) -> StoreResult<Option<i64>> {
        let first: Option<i64> =
            self.connection
                .query_row("SELECT MIN(seq) FROM events", [], |row| row.get(0))?;
        let counter: Option<i64> = self
            .connection
            .query_row(
                "SELECT seq FROM sqlite_sequence WHERE name = 'events'",
                [],
                |row| row.get(0),
            )
            .optional()?;
        Ok(match (first, counter) {
            (Some(first), _) if first > 1 => Some(first),
            (None, Some(last)) if last > 0 => Some(last + 1),
            _ => None,
        })
    }
}
