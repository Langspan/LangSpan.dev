//! The messages held until every session they are owed to has been given them.
use std::collections::VecDeque;
use std::mem;
use std::sync::Arc;

use crate::messages::reach::{agent, ended, is_gone, owed_to};
use crate::*;

/// The most messages one list holds: what a session that stays silent can
/// make LangSpan keep. Past it the oldest is dropped, and each session that
/// had not been given it is told so.
pub const HELD_MESSAGES: usize = 10_000;

type Listed = BTreeMap<String, Vec<Message>>;

/// A snapshot writes a place in a room into `acknowledged`, where an earlier
/// build looks for the sessions that need not be given the message: none of
/// these is a session ID. `#3:ROOM` is the message's place, and `?SESSION`
/// a session whose oldest unread message it is.
const PLACE: char = '#';
const NEXT: char = '?';

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "Listed", into = "Listed")]
pub(crate) struct Mail {
    /// Per workspace, oldest first: to one session, a handoff, or to files.
    direct: BTreeMap<String, Arc<Vec<Arc<Message>>>>,
    /// To everyone, per repository, or per workspace outside one.
    rooms: BTreeMap<String, Room>,
    /// As read, until `settle` places them; all there is in a client's view.
    read: Listed,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Room {
    list: Arc<VecDeque<Arc<Message>>>,
    /// The agents that are owed something. One that is not here has
    /// everything, or started after the newest message.
    unread: BTreeMap<String, Unread>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Unread {
    next: usize,
    ahead: BTreeSet<usize>,
}

impl Room {
    fn owed<'a>(&'a self, session: &'a str) -> impl Iterator<Item = &'a Message> {
        let me = agent(session);
        let unread = self.unread.get(me);
        let from = unread.map_or(self.list.len(), |unread| unread.next);
        (self.list.iter().enumerate().skip(from))
            .filter(move |(at, _)| unread.is_some_and(|unread| !unread.ahead.contains(at)))
            .map(|(_, message)| message.as_ref())
            .filter(move |message| message.from.as_deref().map(agent) != Some(me))
    }

    fn post(&mut self, message: Message, readers: Vec<String>) {
        self.trim();
        let next = self.list.len();
        Arc::make_mut(&mut self.list).push_back(Arc::new(message));
        for reader in readers {
            let ahead = BTreeSet::new();
            self.unread.entry(reader).or_insert(Unread { next, ahead });
        }
    }

    fn give(&mut self, session: &str, given: impl Fn(&Message) -> bool) {
        let Some(unread) = self.unread.get_mut(agent(session)) else {
            return;
        };
        let at = (self.list.iter().enumerate().skip(unread.next))
            .find(|(at, message)| given(message) && !unread.ahead.contains(at));
        if let Some((at, _)) = at {
            unread.ahead.insert(at);
            self.advance();
        }
    }

    fn advance(&mut self) {
        let list = &self.list;
        self.unread.retain(|me, unread| {
            while unread.ahead.remove(&unread.next)
                || (list.get(unread.next))
                    .is_some_and(|message| message.from.as_deref().map(agent) == Some(me))
            {
                unread.next += 1;
            }
            unread.next < list.len()
        });
        self.trim();
    }

    fn trim(&mut self) {
        let next = self.unread.values().map(|unread| unread.next).min();
        let past = next.unwrap_or(self.list.len());
        if past > 0 {
            Arc::make_mut(&mut self.list).drain(..past);
            for unread in self.unread.values_mut() {
                unread.next -= past;
                unread.ahead = unread.ahead.iter().map(|at| at - past).collect();
            }
        }
    }

    fn remove(&mut self, at: usize) -> Option<Arc<Message>> {
        let message = Arc::make_mut(&mut self.list).remove(at);
        for unread in self.unread.values_mut() {
            unread.next -= usize::from(unread.next > at);
            unread.ahead.remove(&at);
            unread.ahead = (unread.ahead.iter())
                .map(|held| held - usize::from(*held > at))
                .collect();
        }
        self.advance();
        message
    }
}

impl Mail {
    pub(crate) fn is_empty(&self) -> bool {
        self.read.is_empty() && self.direct.is_empty() && self.rooms.is_empty()
    }

    /// What `me` has not been given: first what was sent to it, then what
    /// was sent to everyone, each oldest first. A client's view tells only the
    /// first kind: it does not say who has read a message to everyone.
    pub(crate) fn owed<'a>(&'a self, me: &'a Session) -> impl Iterator<Item = &'a Message> {
        let id = me.session_id.as_str();
        let viewed = self.read.get(&me.workspace_id).into_iter().flatten().rev();
        (self.direct.get(&me.workspace_id).into_iter())
            .flat_map(|list| list.iter().map(Arc::as_ref))
            .chain(viewed.filter(|message| !matches!(message.to, Recipient::Everyone {})))
            .filter(move |message| owed_to(message, id, true))
            .chain(self.rooms.values().flat_map(move |room| room.owed(id)))
    }

    pub(crate) fn held(&self, workspace: &str, id: &str) -> Option<(&Message, Vec<String>)> {
        let this = |message: &Message| message.message_id == id;
        let direct = (self.direct.get(workspace).into_iter())
            .flat_map(|list| list.iter())
            .find(|message| this(message));
        if let Some(message) = direct {
            return Some((message, Vec::new()));
        }
        self.rooms.values().find_map(|room| {
            let message =
                (room.list.iter()).find(|held| held.workspace_id == workspace && this(held))?;
            let waiting: Vec<String> = (room.unread.keys())
                .filter(|session| room.owed(session).any(this))
                .cloned()
                .collect();
            (!waiting.is_empty()).then(|| (message.as_ref(), waiting))
        })
    }

    pub(crate) fn take(&mut self, workspace: &str, id: &str) {
        let this = |held: &Arc<Message>| held.workspace_id == workspace && held.message_id == id;
        if let Some(list) = self.direct.get_mut(workspace) {
            Arc::make_mut(list).retain(|held| !this(held));
        }
        for room in self.rooms.values_mut() {
            if let Some(at) = room.list.iter().position(this) {
                room.remove(at);
            }
        }
        self.tidy();
    }

    pub(crate) fn give(
        &mut self,
        workspace: &str,
        id: &str,
        session: &str,
    ) -> Result<(), CoreError> {
        let this = |held: &Message| held.workspace_id == workspace && held.message_id == id;
        if let Some(list) = self.direct.get_mut(workspace)
            && let Some(held) = list.iter().find(|held| this(held))
        {
            if matches!(&held.to, Recipient::NextSession { reserved_for: Some(owner) } if owner != session)
            {
                return Err(error(
                    "invalid_event",
                    "Only the reserved session can acknowledge this handoff",
                ));
            }
            if matches!(held.to, Recipient::Paths { .. }) {
                if owed_to(held, session, true) {
                    let told = Arc::make_mut(list).iter_mut().find(|held| this(held));
                    if let Some(told) = told {
                        Arc::make_mut(told).acknowledged.push(session.to_owned());
                    }
                }
            } else if owed_to(held, session, true) {
                Arc::make_mut(list).retain(|held| !this(held));
            }
        }
        for room in self.rooms.values_mut() {
            room.give(session, this);
        }
        self.tidy();
        Ok(())
    }

    pub(crate) fn offer(&mut self, workspace: &str, id: &str, session: &str) -> bool {
        let held = (self.direct.get_mut(workspace))
            .and_then(|list| (Arc::make_mut(list).iter_mut()).find(|held| held.message_id == id));
        match held.map(|held| &mut Arc::make_mut(held).to) {
            Some(Recipient::NextSession { reserved_for }) => {
                *reserved_for = Some(session.to_owned());
                true
            }
            _ => false,
        }
    }

    fn leave(&mut self, session: &str, gone: impl Fn(&Message) -> bool, no_other: bool) {
        for list in self.direct.values_mut() {
            if list.iter().any(|held| gone(held)) {
                Arc::make_mut(list).retain(|held| !gone(held));
            }
        }
        for room in self.rooms.values_mut() {
            if no_other && room.unread.remove(agent(session)).is_some() {
                room.trim();
            }
        }
        self.tidy();
    }

    pub(crate) fn remove_workspace(&mut self, workspace: &str) {
        self.direct.remove(workspace);
        self.rooms.remove(workspace);
    }

    fn tidy(&mut self) {
        self.direct.retain(|_, list| !list.is_empty());
        self.rooms.retain(|_, room| !room.list.is_empty());
    }

    pub(crate) fn pending(&self, workspace: &str) -> usize {
        let everyone = (self.rooms.values())
            .filter(|room| !room.unread.is_empty())
            .flat_map(|room| room.list.iter());
        self.direct.get(workspace).map_or(0, |list| list.len())
            + everyone
                .filter(|held| held.workspace_id == workspace)
                .count()
    }

    pub(crate) fn listed(&self) -> Listed {
        let mut mail = self.clone();
        mail.rooms.retain(|_, room| !room.unread.is_empty());
        let mut listed = mail.stored();
        for message in listed.values_mut().flatten() {
            if matches!(message.to, Recipient::Everyone {}) {
                message.acknowledged.clear();
            }
        }
        listed
    }

    pub(crate) fn view(&self) -> Self {
        let read = self.listed();
        Self {
            read,
            ..Self::default()
        }
    }

    pub(crate) fn push_read(&mut self, workspace: String, message: Message) {
        self.read.entry(workspace).or_default().push(message);
    }

    fn stored(&self) -> Listed {
        let mut listed = self.read.clone();
        for (workspace, list) in &self.direct {
            let list = list.iter().rev().map(|held| held.as_ref().clone());
            listed.entry(workspace.clone()).or_default().extend(list);
        }
        for (name, room) in &self.rooms {
            let mut marks = BTreeMap::<usize, Vec<String>>::new();
            for (session, unread) in &room.unread {
                let next = marks.entry(unread.next).or_default();
                next.push(format!("{NEXT}{session}"));
                for at in &unread.ahead {
                    marks.entry(*at).or_default().push(session.clone());
                }
            }
            for (at, message) in room.list.iter().enumerate().rev() {
                let mut message = message.as_ref().clone();
                message.acknowledged = vec![format!("{PLACE}{at}:{name}")];
                message
                    .acknowledged
                    .extend(marks.remove(&at).unwrap_or_default());
                let workspace = message.workspace_id.clone();
                listed.entry(workspace).or_default().push(message);
            }
        }
        listed
    }
}

impl TryFrom<Listed> for Mail {
    type Error = CoreError;

    fn try_from(read: Listed) -> Result<Self, CoreError> {
        let mut rooms = BTreeMap::<String, BTreeSet<usize>>::new();
        for (room, at) in read.values().flatten().filter_map(place) {
            rooms.entry(room).or_default().insert(at);
        }
        for (room, places) in rooms {
            if places.last().is_some_and(|last| last + 1 != places.len()) {
                return Err(error(
                    "invalid_event",
                    &format!("messages are missing from the list of {room}"),
                ));
            }
        }
        Ok(Self {
            read,
            ..Self::default()
        })
    }
}

impl From<Mail> for Listed {
    fn from(mail: Mail) -> Self {
        mail.stored()
    }
}

fn place(message: &Message) -> Option<(String, usize)> {
    let mark = message.acknowledged.first()?.strip_prefix(PLACE)?;
    let (at, room) = mark.split_once(':')?;
    Some((room.to_owned(), at.parse().ok()?))
}

/// Place the messages a snapshot held. Those of an earlier build carry no
/// place: they are owed to each session of their workspace that has not
/// acknowledged them.
pub(crate) fn settle(state: &mut State) {
    let mut placed = BTreeMap::new();
    for (workspace, list) in mem::take(&mut state.messages.read) {
        for mut message in list.into_iter().rev() {
            if nobody_waits(state, &message) {
                continue;
            }
            if !matches!(message.to, Recipient::Everyone {}) {
                let list = state.messages.direct.entry(workspace.clone()).or_default();
                Arc::make_mut(list).push(Arc::new(message));
            } else if let Some(place) = place(&message) {
                placed.insert(place, message);
            } else {
                let readers = mem::take(&mut message.acknowledged);
                let id = message.message_id.clone();
                post(state, workspace.clone(), message);
                for room in state.messages.rooms.values_mut() {
                    for reader in &readers {
                        room.give(reader, |held| held.message_id == id);
                    }
                }
            }
        }
    }
    for ((name, at), mut message) in placed {
        let room = state.messages.rooms.entry(name).or_default();
        for mark in mem::take(&mut message.acknowledged).drain(1..) {
            if let Some(session) = mark.strip_prefix(NEXT) {
                let unread = room.unread.entry(agent(session).to_owned()).or_default();
                unread.next = at;
            } else if let Some(unread) = room.unread.get_mut(agent(&mark)) {
                unread.ahead.insert(at);
            }
        }
        Arc::make_mut(&mut room.list).push_back(Arc::new(message));
    }
    for room in state.messages.rooms.values_mut() {
        for unread in room.unread.values_mut() {
            unread.ahead = unread.ahead.split_off(&unread.next);
        }
    }
    state.messages.tidy();
}

fn nobody_waits(state: &State, message: &Message) -> bool {
    match (&message.to, &message.from) {
        (Recipient::Session { session_id }, _) => is_gone(state, session_id),
        (Recipient::Paths { .. }, Some(from)) => {
            !state.sessions.contains_key(from) || ended(state, from)
        }
        _ => false,
    }
}

pub(crate) fn leave(state: &mut State, session: &str) {
    let is_gone = is_gone(state, session);
    let gone = |held: &Message| match &held.to {
        Recipient::Paths { .. } => held.from.as_deref() == Some(session),
        Recipient::Session { session_id } => is_gone && session_id == session,
        _ => false,
    };
    let no_other = !(state.sessions.keys().map(|other| other.as_str()))
        .any(|other| other != session && agent(other) == agent(session) && !ended(state, other));
    state.messages.leave(session, gone, no_other);
}

fn post(state: &mut State, room: String, message: Message) {
    let here = |workspace: &str| {
        workspace == message.workspace_id
            || (state.workspace_git.get(workspace)).is_some_and(|git| git.repository_id == room)
    };
    let readers = (state.sessions.values())
        .filter(|session| here(&session.workspace_id) && !ended(state, &session.session_id))
        .map(|session| agent(&session.session_id))
        .filter(|me| message.from.as_deref().map(agent) != Some(me))
        .map(str::to_owned)
        .collect();
    let held = state.messages.rooms.entry(room).or_default();
    held.post(message, readers);
    if held.list.len() > HELD_MESSAGES {
        let late: Vec<String> = (held.unread.iter())
            .filter(|(_, unread)| unread.next == 0)
            .map(|(session, _)| session.clone())
            .collect();
        held.remove(0);
        for session in late {
            tell_dropped(state, &session);
        }
    }
}

pub(crate) fn send(state: &mut State, message: Message) {
    if matches!(message.to, Recipient::Everyone {}) {
        return post(state, message.workspace_id.clone(), message);
    }
    if matches!(&message.to, Recipient::Session { session_id } if is_gone(state, session_id)) {
        return;
    }
    let list = (state.messages.direct)
        .entry(message.workspace_id.clone())
        .or_default();
    let list = Arc::make_mut(list);
    if let Recipient::Paths {
        at_ms, generation, ..
    } = message.to
    {
        list.retain(|held| !expired(held, generation, at_ms));
    }
    list.push(Arc::new(message));
    if list.len() > HELD_MESSAGES
        && let Recipient::Session { session_id } = &list.remove(0).to
    {
        let session = session_id.clone();
        tell_dropped(state, &session);
    }
}

pub(crate) fn expired(message: &Message, generation: u64, now_ms: u64) -> bool {
    matches!(message.to, Recipient::Paths { at_ms, generation: sent, .. }
        if message.from.is_none()
            && (sent != generation || now_ms.saturating_sub(at_ms) > BRIEF_HORIZON_MS))
}

fn tell_dropped(state: &mut State, session: &str) {
    let Some(me) = state.sessions.get(session) else {
        return;
    };
    let mut message_id = format!("lsh1-notice-dropped-{session}");
    message_id.truncate(128);
    let list = (state.messages.direct)
        .entry(me.workspace_id.clone())
        .or_default();
    if list.iter().any(|held| held.message_id == message_id) {
        return;
    }
    Arc::make_mut(list).push(Arc::new(Message {
        message_id,
        workspace_id: me.workspace_id.clone(),
        from: None,
        to: Recipient::Session {
            session_id: session.to_owned(),
        },
        text: format!(
            "More than {HELD_MESSAGES} messages were waiting for you, so the oldest were dropped."
        ),
        paths: Vec::new(),
        acknowledged: Vec::new(),
        retracted: false,
        remote: state::Removed,
        sender_source: None,
    }));
}

pub(crate) fn widen(state: &mut State, id: &str) {
    let found = state.messages.rooms.iter().find_map(|(name, room)| {
        let last = room.list.back()?;
        let repository = &state.workspace_git.get(name)?.repository_id;
        (last.message_id == id && &last.workspace_id == name)
            .then(|| (name.clone(), repository.clone()))
    });
    if let Some((name, repository)) = found
        && let Some(room) = state.messages.rooms.get_mut(&name)
        && let Some(message) = room.remove(room.list.len() - 1)
    {
        state.messages.tidy();
        post(state, repository, message.as_ref().clone());
    }
}
