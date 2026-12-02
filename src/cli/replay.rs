//! `langspan replay`: what the coordinator held at a past event, as the parts
//! a session would have been told (roadmap J9, issue #91). Peer text is
//! data: it is cleaned, cut and quoted, never followed.

use crate::text::{clean, quoted, session_label};
use langspan_core::{Intent, Lease, LeaseStatus, Message, Note, Session, State, owed_messages};
use serde::Serialize;

/// The parts of the state at one event that reach a session: its peers,
/// their admissions and intents, the workspace's notes, and the messages
/// still owed to it. For every session when none is named.
#[derive(Debug, Serialize)]
pub struct Told {
    at: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    session: Option<String>,
    /// The named session's workspace, which every part shown is from.
    #[serde(skip_serializing_if = "Option::is_none")]
    workspace_id: Option<String>,
    peers: Vec<Session>,
    admissions: Vec<Lease>,
    intents: Vec<Intent>,
    notes: Vec<Note>,
    messages: Vec<Message>,
}

impl Told {
    pub fn of(state: &State, at: u64, session: Option<&str>) -> Result<Self, crate::Error> {
        let me = match session {
            None => None,
            Some(id) => Some(state.sessions().get(id).ok_or_else(|| {
                format!("no session {} was registered at event {at}; leave out --session to list them all", clean(id, 128))
            })?),
        };
        // Another session's work in the session's workspace; everything
        // when no session is named.
        let theirs = |workspace: &str, session: &str| {
            me.is_none_or(|me| me.workspace_id == workspace && me.session_id != session)
        };
        // A briefing shows peers and intents of the current generation only:
        // a restart leaves the earlier ones in the state until they register
        // or set them again.
        let current = |generation: u64| me.is_none() || generation == state.generation();
        let here = |workspace: &str| me.is_none_or(|me| me.workspace_id == workspace);
        Ok(Self {
            at,
            session: me.map(|me| me.session_id.clone()),
            workspace_id: me.map(|me| me.workspace_id.clone()),
            peers: (state.sessions().values())
                .filter(|peer| theirs(&peer.workspace_id, &peer.session_id))
                .filter(|peer| current(peer.generation))
                .cloned()
                .collect(),
            admissions: (state.leases().values())
                .filter(|lease| lease.status == LeaseStatus::Active)
                .filter(|lease| theirs(&lease.workspace_id, &lease.session_id))
                .cloned()
                .collect(),
            intents: (state.intents().values())
                .filter(|intent| theirs(&intent.workspace_id, &intent.session_id))
                .filter(|intent| current(intent.generation))
                .cloned()
                .collect(),
            notes: (state.notes().iter())
                .filter(|(workspace, _)| here(workspace))
                .flat_map(|(_, notes)| notes.iter().cloned())
                .collect(),
            messages: match me {
                Some(me) => owed_messages(state, me).cloned().collect(),
                None => state.messages().values().flatten().cloned().collect(),
            },
        })
    }

    pub fn text(&self) -> String {
        let paths = |paths: &[String]| {
            let paths: Vec<String> = paths.iter().map(|path| clean(path, 200)).collect();
            if paths.is_empty() {
                String::new()
            } else {
                format!(" ({})", paths.join(", "))
            }
        };
        let line = |name: &str, items: Vec<String>| {
            let items = if items.is_empty() {
                "none".to_string()
            } else {
                items.join("; ")
            };
            format!("\n{name}: {items}")
        };
        let mut text = match (&self.session, &self.workspace_id) {
            (Some(session), Some(workspace)) => format!(
                "at event {}, as told to {} in workspace {}",
                self.at,
                session_label(session),
                clean(workspace, 128)
            ),
            _ => format!("at event {}, for every session", self.at),
        };
        let label = |session: &str| session_label(session);
        text += &line(
            if self.session.is_some() {
                "peers"
            } else {
                "sessions"
            },
            self.peers
                .iter()
                .map(|peer| label(&peer.session_id))
                .collect(),
        );
        text += &line(
            "admissions",
            (self.admissions.iter())
                .map(|lease| {
                    let paths: Vec<String> =
                        lease.paths.iter().map(|path| clean(path, 200)).collect();
                    format!("{} editing {}", label(&lease.session_id), paths.join(", "))
                })
                .collect(),
        );
        text += &line(
            "intents",
            (self.intents.iter())
                .map(|intent| {
                    let summary = quoted(&intent.summary);
                    format!(
                        "{}: {summary}{}",
                        label(&intent.session_id),
                        paths(&intent.paths)
                    )
                })
                .collect(),
        );
        text += &line(
            "notes",
            (self.notes.iter())
                .map(|note| format!("{}{}", quoted(&note.text), paths(&note.paths)))
                .collect(),
        );
        text += &line(
            "messages pending",
            (self.messages.iter())
                .map(|message| {
                    let from = message.from.as_deref().map_or("the owner".into(), label);
                    format!(
                        "from {from}: {}{}",
                        quoted(&message.text),
                        paths(&message.paths)
                    )
                })
                .collect(),
        );
        text
    }
}
