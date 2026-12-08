//! The Swarm section, the control pane of a running swarm (ADR 0063 item
//! 10): a lane for each member, lead first; a flag naming the member that
//! waits on the owner, with a key that moves focus to its pane; messaging
//! one member or all; Stop, confirmed; the task ledger's progress; and
//! Ember in a corner, beside the lanes and never over them.

use super::theme::{Tones, focused};
use super::{Effect, Mode, Tone, View, logo};
use crate::cli::ember::{self, Mood};
use crate::dashboard::terminal::{SwarmLane, SwarmLive, Tasks};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use langspan_core::{SwarmMemberState, WaitKind};
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::Paragraph,
};
use std::time::{Duration, Instant};

/// How long Ember shows a piece shipped: its hop, then the teal light.
const SHIPPED: Duration = Duration::from_secs(2);
/// Columns the lanes keep before Ember takes the corner beside them.
const LANES_MIN: u16 = 56;

/// What a row of the Swarm section is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Pick {
    /// A swarm's member, by swarm and lane.
    Member(usize, usize),
    /// A session outside the swarm, by swarm and its place in the list.
    Outside(usize, usize),
}

/// Something the control pane asks of the swarm's tmux or the coordinator,
/// done off the input thread.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Job {
    #[cfg(unix)]
    RefreshPanes {
        queued: Instant,
        swarm_id: String,
        workspace_id: Option<String>,
    },
    Focus {
        swarm_id: String,
        pane_id: String,
        name: String,
    },
    Flag {
        swarm_id: String,
        name: String,
        title: String,
    },
    Message {
        workspace_id: String,
        to: Vec<(String, String)>,
        text: String,
    },
    End {
        swarm_id: String,
    },
    Stop {
        workspace_id: String,
        swarm_id: String,
    },
}

/// Why a member waits, in words.
pub(super) fn why(kind: WaitKind) -> &'static str {
    match kind {
        WaitKind::Permission => "permission prompt",
        WaitKind::Question => "question",
        WaitKind::NotJoined => "not joined",
        WaitKind::Idle => "idle at its input",
    }
}

/// A lane's state: its mark and word, and whether it needs the owner.
/// Narrow, the word is shorter; it is never left out.
fn state(lane: &SwarmLane, narrow: bool) -> (&'static str, String, bool) {
    match (lane.wait, lane.state) {
        (Some(WaitKind::Question), SwarmMemberState::Exited) if lane.lead => {
            ("⚑", "The lead has left".into(), true)
        }
        (Some(WaitKind::NotJoined), _) => ("⚑", "hasn't joined".into(), true),
        (Some(WaitKind::Permission), _) if lane.inferred => ("⚑", INFERRED.into(), true),
        (Some(WaitKind::Idle), _) if narrow => ("◇", "idle".into(), true),
        (Some(WaitKind::Idle), _) => ("◇", "idle at its input".into(), true),
        (Some(WaitKind::Permission), _) if narrow => ("⚑", "permission".into(), true),
        (Some(kind), _) if narrow => ("⚑", why(kind).into(), true),
        (Some(kind), _) => ("⚑", format!("waiting: {}", why(kind)), true),
        (None, SwarmMemberState::Joined) => (
            "●",
            lane.activity.clone().unwrap_or_else(|| "working".into()),
            false,
        ),
        (None, SwarmMemberState::Started) => ("◌", "starting".into(), false),
        (None, SwarmMemberState::Requested) => ("◌", "requested".into(), false),
        (None, SwarmMemberState::Unstarted) => ("✗", "did not start".into(), false),
        (None, SwarmMemberState::Reserved) => ("◌", "reserved".into(), false),
        (None, SwarmMemberState::Exited) => ("✗", "exited".into(), false),
    }
}

/// The ledger's progress in words.
fn progress(tasks: Option<Tasks>) -> String {
    let Some(t) = tasks else {
        return "Tasks · not read yet; a joined member's list shows them".into();
    };
    if t.total == 0 {
        return "Tasks · none yet; the lead adds them with langspan task add".into();
    }
    let mut said = format!("Tasks · {} of {} done", t.done, t.total);
    for (n, word) in [
        (t.verified, "verified"),
        (t.claimed, "claimed"),
        (t.blocked, "blocked"),
    ] {
        if n > 0 {
            said.push_str(&format!(" · {n} {word}"));
        }
    }
    said
}

const INFERRED: &str = "may be asking you (inferred)";

/// The flag: who waits on the owner and why, or that nobody does.
fn flag(swarm: &SwarmLive) -> Option<String> {
    let lane = swarm.members.get(swarm.waiting?)?;
    if lane.lead && lane.state == SwarmMemberState::Exited {
        return Some("The lead has left".into());
    }
    // A name past 24 characters is cut, as in its lane.
    let mut name: String = lane.name.chars().take(24).collect();
    if name.len() < lane.name.len() {
        name.pop();
        name.push('…');
    }
    Some(match lane.wait? {
        WaitKind::Permission if lane.inferred => format!("{name} {INFERRED}"),
        WaitKind::NotJoined if lane.session_id.starts_with("antigravity.") => format!(
            "{name} hasn't joined. Its project hooks may not be loaded. Check /hooks for the {} group.",
            crate::install::ANTIGRAVITY_PROJECT_GROUP
        ),
        WaitKind::NotJoined => format!(
            "{name} hasn't joined; it may be asking you to trust this folder or to sign in."
        ),
        kind => format!("{name} is waiting on you: {}", why(kind)),
    })
}

impl View {
    fn swarms(&self) -> &[SwarmLive] {
        self.data.as_ref().map_or(&[], |d| d.swarms.as_slice())
    }

    /// The Swarm section's rows: every member, then the sessions outside.
    pub(super) fn picks(&self) -> Vec<Pick> {
        let swarms = self.swarms();
        let members = swarms
            .iter()
            .enumerate()
            .flat_map(|(s, w)| (0..w.members.len()).map(move |m| Pick::Member(s, m)));
        let outside = swarms
            .iter()
            .enumerate()
            .flat_map(|(s, w)| (0..w.outside.len()).map(move |o| Pick::Outside(s, o)));
        members.chain(outside).collect()
    }

    fn picked(&self) -> Option<Pick> {
        self.picks().get(self.selection).copied()
    }

    /// The session of the Swarm section's row `i`, to keep it selected.
    pub(super) fn pick_session(&self, i: usize) -> Option<String> {
        let swarms = self.swarms();
        Some(match *self.picks().get(i)? {
            Pick::Member(s, m) => swarms.get(s)?.members.get(m)?.session_id.clone(),
            Pick::Outside(s, o) => swarms.get(s)?.outside.get(o)?.session_id.clone(),
        })
    }

    pub(super) fn picked_session(&self) -> Option<String> {
        if self.section != super::SWARM {
            return None;
        }
        self.pick_session(self.selection)
    }

    /// The member waiting on the owner, first by the coordinator's ranking.
    pub(super) fn waiting(&self) -> Option<(&SwarmLive, &SwarmLane)> {
        self.swarms()
            .iter()
            .find_map(|s| Some((s, s.members.get(s.waiting?)?)))
    }

    /// The waiting member's name and why, for the window title.
    pub(super) fn waiting_title(&self) -> Option<(&str, &'static str)> {
        let (_, lane) = self.waiting()?;
        Some((
            lane.name.as_str(),
            if lane.inferred {
                INFERRED
            } else {
                why(lane.wait?)
            },
        ))
    }

    /// Ember's mood for the run: waiting on the owner stops it.
    fn mood(&self) -> Mood {
        let lanes = || self.swarms().iter().flat_map(|s| &s.members);
        if self.waiting().is_some() {
            Mood::Waiting
        } else if self.shipped.is_some_and(|at| at.elapsed() < SHIPPED) {
            Mood::Shipped
        } else if lanes().any(|l| {
            matches!(
                l.state,
                SwarmMemberState::Requested
                    | SwarmMemberState::Reserved
                    | SwarmMemberState::Started
            )
        }) {
            Mood::Forming
        } else if lanes().any(|l| l.state == SwarmMemberState::Joined) {
            Mood::Working
        } else {
            Mood::Resting
        }
    }

    /// After an update: a task newly done is a piece shipped.
    pub(super) fn count_shipped(&mut self) {
        let done: usize = (self.swarms().iter())
            .filter_map(|s| s.tasks.map(|t| t.done))
            .sum();
        if done > self.done && self.data.is_some() && self.done_seen {
            self.shipped = Some(Instant::now());
        }
        self.done = done;
        self.done_seen = true;
    }

    /// Focus the pane of `lane`, when it has one.
    fn focus(&mut self, swarm: usize, lane: usize) {
        let Some(s) = self.swarms().get(swarm) else {
            return;
        };
        let Some(member) = s.members.get(lane) else {
            return;
        };
        match &member.pane_id {
            Some(pane) => {
                let job = Job::Focus {
                    swarm_id: s.swarm_id.clone(),
                    pane_id: pane.clone(),
                    name: member.name.clone(),
                };
                self.effects.push(Effect::Pane(job));
            }
            None => {
                let said = format!("{} has no pane yet", member.name);
                self.notice(&said, Tone::Warn);
            }
        }
    }

    /// The jump key: the pane of the member waiting first.
    pub(super) fn jump(&mut self) {
        let found = self.swarms().iter().enumerate().find_map(|(i, s)| {
            let lane = s.waiting?;
            Some((i, lane))
        });
        match found {
            Some((swarm, lane)) => self.focus(swarm, lane),
            None => self.notice("No agent is waiting on you", Tone::Info),
        }
    }

    /// The Swarm section's own keys; false leaves the key to the others.
    pub(super) fn swarm_key(&mut self, key: KeyEvent) -> bool {
        match key.code {
            KeyCode::Enter => match self.picked() {
                Some(Pick::Member(swarm, lane)) => self.focus(swarm, lane),
                Some(Pick::Outside(..)) | None => return false,
            },
            KeyCode::Char('M') => {
                if self.swarms().is_empty() {
                    self.notice("No swarm is running here", Tone::Info);
                } else {
                    let one = self.picked().is_some();
                    self.mode = Mode::Message(String::new(), !one);
                }
            }
            KeyCode::Char('E') | KeyCode::End => {
                if let Some(Pick::Member(i, _) | Pick::Outside(i, _)) = self.picked()
                    && let Some(s) = self.swarms().get(i)
                    && s.ended.is_none()
                {
                    self.mode = Mode::End(s.swarm_id.clone());
                }
            }
            KeyCode::Char('X') => {
                if let Some(Pick::Member(i, _) | Pick::Outside(i, _)) = self.picked()
                    && self.swarms().get(i).is_some_and(|s| s.ended.is_some())
                {
                    self.notice(
                        "This run has ended. Close its panes after review.",
                        Tone::Info,
                    );
                    return true;
                }
                if self.swarms().is_empty() {
                    self.notice("No swarm is running here", Tone::Info);
                } else {
                    self.mode = Mode::Stop;
                }
            }
            KeyCode::Char('/') => {}
            _ => return false,
        }
        true
    }

    /// Who a message goes to: the selected row, or every joined member.
    fn recipients(&self, all: bool) -> Option<(String, Vec<(String, String)>)> {
        let swarms = self.swarms();
        let one = |session: &str, name: &str| vec![(session.to_owned(), name.to_owned())];
        match (all, self.picked()) {
            (false, Some(Pick::Member(s, m))) => {
                let swarm = swarms.get(s)?;
                let lane = swarm.members.get(m)?;
                Some((
                    swarm.workspace_id.clone(),
                    one(&lane.session_id, &lane.name),
                ))
            }
            (false, Some(Pick::Outside(s, o))) => {
                let swarm = swarms.get(s)?;
                let other = swarm.outside.get(o)?;
                Some((
                    swarm.workspace_id.clone(),
                    one(&other.session_id, &other.label),
                ))
            }
            (_, picked) => {
                let s = match picked {
                    Some(Pick::Member(s, _) | Pick::Outside(s, _)) => s,
                    None => 0,
                };
                let swarm = swarms.get(s)?;
                let joined = (swarm.members.iter())
                    .filter(|l| l.state == SwarmMemberState::Joined)
                    .map(|l| (l.session_id.clone(), l.name.clone()))
                    .collect();
                Some((swarm.workspace_id.clone(), joined))
            }
        }
    }

    pub(super) fn message_key(&mut self, key: KeyEvent) {
        let Mode::Message(text, all) = &mut self.mode else {
            return;
        };
        let control = key.modifiers.contains(KeyModifiers::CONTROL);
        match key.code {
            KeyCode::Esc => self.mode = Mode::Browse,
            KeyCode::Tab | KeyCode::BackTab => *all = !*all,
            KeyCode::Backspace => {
                text.pop();
            }
            KeyCode::Char(c) if !c.is_control() && !control && text.chars().count() < 2000 => {
                text.push(c)
            }
            KeyCode::Enter => {
                let (text, all) = (text.trim().to_owned(), *all);
                if text.is_empty() {
                    return;
                }
                self.mode = Mode::Browse;
                match self.recipients(all) {
                    Some((workspace_id, to)) if !to.is_empty() => {
                        self.effects.push(Effect::Pane(Job::Message {
                            workspace_id,
                            to,
                            text,
                        }));
                    }
                    _ => self.notice("No member has joined yet to read it", Tone::Warn),
                }
            }
            _ => {}
        }
    }

    pub(super) fn stop_key(&mut self, key: KeyEvent) {
        self.mode = Mode::Browse;
        if !matches!(key.code, KeyCode::Char('y' | 'Y')) {
            self.notice("Kept the swarm running", Tone::Info);
            return;
        }
        let Some(swarm) = self.swarms().first() else {
            return;
        };
        let job = Job::Stop {
            workspace_id: swarm.workspace_id.clone(),
            swarm_id: swarm.swarm_id.clone(),
        };
        self.notice("Stopping the swarm's panes…", Tone::Warn);
        self.effects.push(Effect::Pane(job));
    }

    /// The inspector's text for a session outside the swarm.
    pub(super) fn inspect_swarm(&self) -> Option<(String, Option<String>)> {
        let swarms = self.swarms();
        match self.picked()? {
            Pick::Member(s, m) => {
                let swarm = swarms.get(s)?;
                let lane = swarm.members.get(m)?;
                let (_, word, _) = state(lane, false);
                let mut text = format!(
                    "{}\n{} · {word}\nSession {}\nSwarm {}",
                    lane.name,
                    if lane.lead { "lead" } else { "agent" },
                    lane.session_id,
                    swarm.swarm_id
                );
                if let Some(work) = &lane.work {
                    text.push_str(&format!("\n\nNow  {work}"));
                }
                Some((text, Some(lane.session_id.clone())))
            }
            Pick::Outside(s, o) => {
                let other = swarms.get(s)?.outside.get(o)?;
                let text = format!(
                    "{}\nOutside the swarm: coordinated and messageable, with no pane here.\nSession {}",
                    other.label, other.session_id
                );
                Some((text, Some(other.session_id.clone())))
            }
        }
    }

    /// The lane rows as lines, and the line each pick is drawn on.
    fn lane_lines(
        &self,
        picks: &[Pick],
        width: usize,
        t: &Tones,
    ) -> (Vec<Line<'static>>, Vec<(usize, usize)>) {
        let Some(data) = &self.data else {
            return (Vec::new(), Vec::new());
        };
        let cut = |text: &str, room: usize| -> String {
            if text.chars().count() <= room {
                return text.to_owned();
            }
            let mut out: String = text.chars().take(room.saturating_sub(1)).collect();
            out.push('…');
            out
        };
        let mut lines: Vec<Line> = Vec::new();
        // The line each row is drawn on, for scrolling and clicks.
        let mut at = Vec::with_capacity(picks.len());
        // Narrow, the role goes and the words shorten, so the name and
        // its state in words still fit on the lane's one line.
        let narrow = width < 64;
        let longest = (data.swarms.iter().flat_map(|s| &s.members))
            .map(|l| state(l, narrow).1.chars().count() + 2)
            .max()
            .unwrap_or(0);
        let role_width = if narrow { 0 } else { 7 };
        let names = (data.swarms.iter().flat_map(|s| &s.members))
            .map(|l| l.name.chars().count())
            .max()
            .unwrap_or(0)
            .min(24)
            .min(width.saturating_sub(4 + role_width + longest).max(4));
        for (i, pick) in picks.iter().enumerate() {
            let selected = i == self.selection;
            let pointer = Span::styled(if selected { "› " } else { "  " }, t.accent);
            let row = match *pick {
                Pick::Member(s, m) => {
                    let Some((swarm, lane)) = data
                        .swarms
                        .get(s)
                        .and_then(|s| Some((s, s.members.get(m)?)))
                    else {
                        continue;
                    };
                    if m == 0
                        && let Some(end) = &swarm.ended
                    {
                        use langspan_core::SwarmExitReason::*;
                        let reason = match end.reason {
                            AllLeft => "all_left",
                            LeadEnded => "lead_ended",
                            OwnerEnded => "owner_ended",
                            ServerGone => "server_gone",
                            PaneClosed => "pane_closed",
                            SessionEnded => "session_ended",
                        };
                        lines.push(Line::styled(
                            format!("Run ended: {reason}"),
                            t.accent.bold(),
                        ));
                        if let Some(summary) = &end.summary {
                            lines.push(Line::styled(format!("Lead summary: {summary}"), t.muted));
                        }
                    }
                    let (mark, mut word, needs) =
                        if swarm.ended.is_some() && lane.state == SwarmMemberState::Joined {
                            ("◇", "open for review".into(), false)
                        } else {
                            state(lane, narrow)
                        };
                    if lane.lead && swarm.notice_count > 0 {
                        let count = swarm.notice_count;
                        let noun = if count == 1 { "notice" } else { "notices" };
                        word.push_str(&format!(" · {count} {noun} waiting"));
                    }
                    let tone = match (needs, lane.state) {
                        (true, _) => t.warn.bold(),
                        (false, SwarmMemberState::Joined) => t.good,
                        _ => t.muted,
                    };
                    let role = match (narrow, lane.lead) {
                        (true, _) => "",
                        (false, true) => "lead   ",
                        (false, false) => "agent  ",
                    };
                    let name = cut(&lane.name, names);
                    let mut spans = vec![
                        pointer,
                        Span::styled(format!("{name:<names$}  "), Style::new().bold()),
                        Span::styled(role, t.muted),
                        Span::styled(format!("{mark} {word}"), tone),
                    ];
                    let used: usize = spans.iter().map(|s| s.width()).sum();
                    if let Some(work) = &lane.work {
                        let room = width.saturating_sub(used + 3);
                        if room > 4 {
                            spans.push(Span::styled(format!(" · {}", cut(work, room)), t.muted));
                        }
                    }
                    Line::from(spans)
                }
                Pick::Outside(s, o) => {
                    let Some(other) = data.swarms.get(s).and_then(|s| s.outside.get(o)) else {
                        continue;
                    };
                    if !matches!(picks.get(i.wrapping_sub(1)), Some(Pick::Outside(..))) {
                        lines.push(Line::styled("Outside the swarm", t.muted));
                    }
                    Line::from(vec![
                        pointer,
                        Span::raw(cut(&other.label, width.saturating_sub(4))),
                    ])
                }
            };
            at.push((i, lines.len()));
            lines.push(if selected {
                row.style(t.selected())
            } else {
                row
            });
        }
        if picks.is_empty() {
            lines.push(Line::styled("  No members yet", t.muted));
        }
        for swarm in data.swarms.iter().filter(|s| s.ended.is_none()) {
            lines.push(Line::styled(cut(&progress(swarm.tasks), width), t.muted));
        }
        if data.more_swarms > 0 {
            lines.push(Line::styled(
                cut(
                    &format!(
                        "{} more swarms are running; name one with langspan swarm view ID",
                        data.more_swarms
                    ),
                    width,
                ),
                t.muted,
            ));
        }
        (lines, at)
    }

    pub(super) fn draw_swarm(&mut self, frame: &mut Frame<'_>, body: Rect, t: &Tones) {
        let title = match self.swarms() {
            [one] => format!(" Swarm {} ", one.swarm_id),
            _ => " Swarm ".into(),
        };
        let block = focused(&title, t);
        let inside = if body.height < 5 {
            body
        } else {
            let inside = block.inner(body);
            frame.render_widget(block, body);
            inside
        };
        let stale = !self.paused && self.status(Instant::now()) != "Up to date";
        let base = if stale {
            Style::new().add_modifier(Modifier::DIM)
        } else {
            Style::new()
        };
        let Some(data) = &self.data else {
            let said = match &self.error {
                Some(error) => vec![
                    Line::styled("✗ The coordinator is not reachable", t.bad),
                    Line::styled(error.clone(), t.muted),
                ],
                None => vec![Line::styled("◌ Connecting to the coordinator…", t.muted)],
            };
            frame.render_widget(Paragraph::new(said), inside);
            return;
        };
        if data.swarms.is_empty() {
            let lines = vec![
                Line::from(vec![
                    Span::styled("✓ ", t.good),
                    Span::raw("No swarm is running here"),
                ]),
                Line::styled(
                    "langspan swarm start --lead claude-code starts one in tmux panes.",
                    t.muted,
                ),
            ];
            frame.render_widget(Paragraph::new(lines).style(base), inside);
            return;
        }
        // What needs the owner comes first, across the whole width and
        // wrapped, never cut: the not-joined label says what to look for.
        let said = match self.waiting().and_then(|(s, _)| flag(s)) {
            Some(said) => Line::from(vec![
                Span::styled(format!("⚑ {said}"), t.warn.bold()),
                Span::styled("  w goes there", t.muted),
            ]),
            None => Line::from(vec![
                Span::styled("✓ ", t.good),
                Span::raw("No agent is waiting on you"),
            ]),
        };
        let tall = u16::try_from(said.width().div_ceil(usize::from(inside.width.max(1))))
            .unwrap_or(u16::MAX)
            .clamp(1, 3);
        let [top, inside] =
            Layout::vertical([Constraint::Length(tall), Constraint::Min(0)]).areas(inside);
        frame.render_widget(
            Paragraph::new(said)
                .style(base)
                .wrap(ratatui::widgets::Wrap { trim: true }),
            top,
        );
        // Ember takes the corner when the lanes keep their room; never over them.
        let corner = inside.width >= LANES_MIN + ember::WIDTH + 2 && inside.height > ember::HEIGHT;
        let (lanes, corner) = if corner {
            let [lanes, corner] = Layout::horizontal([
                Constraint::Min(LANES_MIN),
                Constraint::Length(ember::WIDTH + 2),
            ])
            .areas(inside);
            (lanes, Some(corner))
        } else {
            (inside, None)
        };
        let width = usize::from(lanes.width);
        let picks = self.picks();
        let (mut lines, at) = self.lane_lines(&picks, width, t);
        // Keep the selected row on screen.
        let height = usize::from(lanes.height);
        let selected = (at.iter())
            .find(|(i, _)| *i == self.selection)
            .map_or(0, |a| a.1);
        // The waiting member's lane also stays in view when both fit.
        let waiting = (data.swarms.iter().enumerate())
            .find_map(|(s, w)| Some(Pick::Member(s, w.waiting?)))
            .and_then(|w| picks.iter().position(|p| *p == w))
            .and_then(|w| at.iter().find(|(i, _)| *i == w))
            .map_or(selected, |a| a.1);
        let (first, last) = (selected.min(waiting), selected.max(waiting));
        let scroll = if last - first < height {
            last + 1
        } else {
            selected + 1
        };
        let scroll = scroll.saturating_sub(height).min(lines.len());
        lines.drain(..scroll);
        let hits: Vec<(Rect, super::Hit)> = (at.into_iter())
            .filter(|(_, line)| *line >= scroll && line - scroll < height)
            .map(|(i, line)| {
                let y = lanes.y + u16::try_from(line - scroll).unwrap_or(u16::MAX);
                (Rect::new(lanes.x, y, lanes.width, 1), super::Hit::Row(i))
            })
            .collect();
        frame.render_widget(Paragraph::new(lines).style(base), lanes);
        if let Some(corner) = corner {
            let mood = self.mood();
            let since = match (mood, self.shipped) {
                (Mood::Shipped, Some(at)) => u64::try_from(at.elapsed().as_millis()).unwrap_or(0),
                _ => crate::store::wall_now_ms(),
            };
            let pose = ember::pose(mood, since, self.animate);
            let mut art = logo::lines(t, pose);
            art.push(Line::styled(mood.word(), logo::light(t, mood.light())));
            let area = Rect::new(corner.x + 1, corner.y, corner.width - 1, corner.height);
            frame.render_widget(Paragraph::new(art), area);
        }
        self.hits.extend(hits);
    }

    /// The message line or the Stop question, over the footer's place.
    pub(super) fn draw_swarm_prompt(&self, frame: &mut Frame<'_>, area: Rect, t: &Tones) {
        let line = match &self.mode {
            Mode::Message(text, all) => {
                let to = if *all {
                    "every joined member".to_owned()
                } else {
                    self.recipients(false)
                        .and_then(|(_, to)| to.first().map(|(_, name)| name.clone()))
                        .unwrap_or_else(|| "every joined member".into())
                };
                Line::from(vec![
                    Span::styled(format!(" To {to}: "), t.accent.bold()),
                    Span::raw(text.clone()),
                    Span::styled("▏", t.accent),
                    Span::styled("  tab one or all · enter send · esc cancel", t.muted),
                ])
            }
            Mode::End(_) => Line::styled(
                " End run for review? y end · any other key cancels",
                t.warn.bold(),
            ),
            Mode::Stop => {
                let panes: usize = (self.swarms().first()).map_or(0, |s| {
                    s.members.iter().filter(|l| l.pane_id.is_some()).count()
                });
                Line::from(vec![
                    Span::styled(
                        format!(" Stop the swarm and close its {panes} agent panes? "),
                        t.bad.bold(),
                    ),
                    Span::styled("y stop · any other key keeps them", t.muted),
                ])
            }
            _ => return,
        };
        frame.render_widget(ratatui::widgets::Clear, area);
        frame.render_widget(line, area);
    }
}

#[cfg(unix)]
pub(super) fn queue_refresh(
    control: Option<&str>,
    result: &Result<super::Live, crate::Error>,
    jobs: &Jobs,
) -> Result<(), crate::Error> {
    let (Some(id), Ok(live)) = (control, result) else {
        return Ok(());
    };
    if std::env::var("LANGSPAN_SWARM").as_deref() != Ok(id) {
        return Ok(());
    }
    let workspace_id = match live.swarms.iter().find(|s| s.swarm_id == id) {
        Some(s) => Some(s.workspace_id.clone()),
        None if live.more_swarms > 0 => None,
        _ => return Ok(()),
    };
    jobs.send(Job::RefreshPanes {
        queued: Instant::now(),
        swarm_id: id.into(),
        workspace_id,
    })?;
    Ok(())
}

type Jobs = std::sync::mpsc::Sender<Job>;
type Done = std::sync::mpsc::Receiver<(String, Tone)>;

/// Run the control pane's jobs off the input thread, each bounded by
/// tmux's per-call timeout or the coordinator's, and report each as a notice.
pub(super) fn worker(state: std::path::PathBuf) -> std::io::Result<(Jobs, Done)> {
    use std::sync::mpsc;
    let (ask, jobs) = mpsc::channel::<Job>();
    let (tell, notices) = mpsc::channel();
    std::thread::Builder::new()
        .name("langspan-live-swarm".into())
        .spawn(move || {
            #[cfg(unix)]
            let mut last_poll = None;
            #[cfg(unix)]
            let mut watchers = std::collections::BTreeMap::new();
            while let Ok(job) = jobs.recv() {
                #[cfg(unix)]
                if let Job::RefreshPanes { queued, .. } = &job {
                    if last_poll.is_some_and(|last: Instant| {
                        queued.saturating_duration_since(last) < super::REFRESH
                    }) {
                        continue;
                    }
                    last_poll = Some(Instant::now());
                }
                if let Some(said) = run(
                    &state,
                    job,
                    #[cfg(unix)]
                    &mut watchers,
                ) && tell.send(said).is_err()
                {
                    break;
                }
            }
        })?;
    Ok((ask, notices))
}

fn run(
    state: &std::path::Path,
    job: Job,
    #[cfg(unix)] watchers: &mut std::collections::BTreeMap<String, crate::swarm::inferred::Watcher>,
) -> Option<(String, Tone)> {
    let failed = |what: &str, error: crate::Error| Some((format!("{what}: {error}"), Tone::Bad));
    match job {
        #[cfg(unix)]
        Job::RefreshPanes {
            swarm_id,
            workspace_id,
            ..
        } => {
            let workspace = match workspace_id {
                Some(id) => Ok(id),
                None => crate::cli::swarm_workspace(state).map(|w| w.workspace_id),
            };
            workspace
                .and_then(|id| crate::swarm::refresh_panes(state, &id, &swarm_id, watchers))
                .err()
                .and_then(|e| failed("Could not refresh the swarm panes", e))
        }
        Job::Focus {
            swarm_id,
            pane_id,
            name,
        } => match crate::swarm::control(state, &swarm_id).and_then(|c| c.focus(&pane_id)) {
            Ok(true) => None,
            Ok(false) => Some((
                format!("{name}'s pane is not tagged for this swarm; focus stays here"),
                Tone::Warn,
            )),
            Err(error) => failed(&format!("Could not focus {name}"), error),
        },
        Job::Flag {
            swarm_id,
            name,
            title,
        } => match crate::swarm::control(state, &swarm_id).and_then(|c| c.flag(&name, &title)) {
            Ok(()) => None,
            Err(error) => failed("Could not set the window title", error),
        },
        Job::Message {
            workspace_id,
            to,
            text,
        } => {
            let now = crate::store::wall_now_ms().to_string();
            for (session, name) in &to {
                let command = langspan_core::Command::SendMessage {
                    workspace_id: workspace_id.clone(),
                    from: None,
                    to: Some(session.clone()),
                    text: text.clone(),
                    paths: Vec::new(),
                    to_paths: Vec::new(),
                    to_symbol: None,
                    remote: false,
                    sender_source: None,
                    now: false,
                };
                let id =
                    crate::ids::wire_id("swarm-message", &[&workspace_id, session, &text, &now]);
                let request = crate::protocol::Request::new(id, command);
                match crate::ipc::client::call(state, &request).map(|r| r.outcome) {
                    Ok(langspan_core::Outcome::Error { message, .. }) => {
                        return failed(&format!("Not sent to {name}"), message.into());
                    }
                    Ok(_) => {}
                    Err(error) => return failed(&format!("Not sent to {name}"), error.into()),
                }
            }
            let said = match to.as_slice() {
                [(_, name)] => format!("Sent to {name}; it reads it at its next step"),
                all => format!(
                    "Sent to {} agents; each reads it at its next step",
                    all.len()
                ),
            };
            Some((said, Tone::Good))
        }
        Job::End { swarm_id } => {
            let id = crate::ids::wire_id("swarm-owner-end", &[&swarm_id]);
            let request = crate::protocol::Request::new(
                id,
                langspan_core::Command::SwarmEnd {
                    swarm_id,
                    by: None,
                    confirmed: true,
                    summary: None,
                },
            );
            match crate::ipc::client::call(state, &request).map(|r| r.outcome) {
                Ok(langspan_core::Outcome::Error { message, .. }) => {
                    failed("Could not end the swarm", message.into())
                }
                Ok(_) => Some(("Run ended. Panes are open for review.".into(), Tone::Good)),
                Err(error) => failed("Could not end the swarm", error.into()),
            }
        }
        Job::Stop {
            workspace_id,
            swarm_id,
        } => match crate::swarm::stop_selected(state, &workspace_id, Some(&swarm_id)) {
            Ok(stopped) if !stopped.left.is_empty() => Some((
                format!(
                    "Stopped swarm {swarm_id}. Panes left open: {}",
                    stopped.left.join(", ")
                ),
                Tone::Warn,
            )),
            Ok(stopped) => Some((
                format!(
                    "Stopped swarm {swarm_id}; closed {} panes",
                    stopped.killed.len()
                ),
                Tone::Good,
            )),
            Err(error) => failed("Could not stop the swarm", error),
        },
    }
}
