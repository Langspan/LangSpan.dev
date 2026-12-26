//! Who asks for something others see or that acts for a session: the
//! session whose shell tool is running the command, found from the run record
//! the pre-tool hook wrote (issues #64, #1013), the session given by name, or
//! the owner in a terminal of their own.
//!
//! This names a sender; it does not authenticate one. Any local process that
//! can reach the owner-only socket can still send under any registered
//! session (ADR 0009).

use crate::shell::{
    Record,
    git_commands::{Lexer, Word, command_words},
};
use langspan_core::{Command, LivenessStatus, OWN_TERMINAL, ProcessIdentity, SessionLiveness};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, io::IsTerminal, path::Path, sync::OnceLock, time::Instant};

/// Where a message's sender came from, as recorded on the message.
const SHELL_HOOK: &str = "shell_hook";
const GIVEN: &str = "given";
const OPERATOR: &str = "operator";
const NEEDS_SESSION: &str =
    "Name your own session: `--session ID` on the command line, `session_id` in MCP.";

/// Who asks. The fields are private, so a command that takes one has asked
/// here: without a session it is the owner's or an unknown sender's.
#[derive(Debug, Clone)]
pub struct Sender {
    session: Option<String>,
    source: Option<&'static str>,
}

impl Sender {
    /// Who runs this command in `root`. `given` is the value of `flag`, which
    /// a process below a known session must give when no hook named it.
    pub fn of(
        state_dir: &Path,
        root: &Path,
        given: Option<String>,
        flag: &str,
    ) -> Result<Self, crate::Error> {
        let mut sender = Self::running(state_dir, root, given, flag)?;
        if sender.session.is_some() {
            return Ok(sender);
        }
        let around = Around::read(state_dir);
        let host = around.as_ref().and_then(Around::host);
        if host.is_some() {
            let ours = around.and_then(|around| around.live_sessions_in(state_dir, root));
            let id = match ours.unwrap_or_default().as_slice() {
                [] => "; `langspan status` lists them".to_owned(),
                [only] => format!(": {only}, or your own if you are its subagent"),
                several => format!(", one of these: {}", several.join(", ")),
            };
            return Err(format!(
                "Only the owner can act in this workspace without a session, and an agent cannot write as the owner. Add `{flag}` with your session ID{id}. If you are a person, use a terminal of your own."
            )
            .into());
        }
        let person = around.is_some_and(|around| around.person());
        sender.source = person.then_some(OWN_TERMINAL);
        Ok(sender)
    }

    pub(crate) fn running(
        state_dir: &Path,
        root: &Path,
        given: Option<String>,
        flag: &str,
    ) -> Result<Self, crate::Error> {
        let (session, source) = resolve(state_dir, root, given, flag)?;
        if let (Some(session), Some(GIVEN)) = (&session, source) {
            not_another(state_dir, session)?;
        }
        Ok(Self { session, source })
    }

    pub(crate) fn mcp(state_dir: &Path, session: String) -> Result<Self, crate::Error> {
        not_another(state_dir, &session)?;
        Ok(Self::recorded(Some(session), "mcp"))
    }

    pub(crate) fn recorded(session: Option<String>, source: &'static str) -> Self {
        let source = session.is_some().then_some(source);
        Self { session, source }
    }

    pub fn session(&self) -> Option<&str> {
        self.session.as_deref()
    }

    pub fn is_owner(&self) -> bool {
        self.source == Some(OWN_TERMINAL)
    }

    pub fn named(&self) -> Result<(&str, &'static str), crate::Error> {
        (self.session().zip(self.source)).ok_or_else(|| NEEDS_SESSION.into())
    }
}

/// Names who asks: every request from the command line, which runs in `root`,
/// and from MCP, which has none, passes here.
pub fn sign(
    state_dir: &Path,
    root: Option<&Path>,
    request: &mut crate::protocol::Request,
) -> Result<(), crate::Error> {
    let mut unsaid = None;
    let ours = is_notice(&request.request_id);
    let (flag, session, source) = match &mut request.command {
        Command::SendMessage {
            from,
            sender_source,
            ..
        } => ("--from", from, sender_source),
        Command::Decide {
            author,
            sender_source,
            ..
        } => ("--session", author, sender_source),
        Command::Remember { author, .. } => ("--session", author, &mut unsaid),
        Command::EndDeadSession { ended_by, .. } => {
            let given = Some(std::mem::take(ended_by));
            let given = given.filter(|by| !["", OPERATOR].contains(&by.as_str()));
            let sender = Sender::of(state_dir, root.ok_or(NEEDS_SESSION)?, given, "--session")?;
            let unnamed = if sender.is_owner() {
                OPERATOR
            } else {
                "unknown-sender"
            };
            *ended_by = sender.session.unwrap_or_else(|| unnamed.to_owned());
            return Ok(());
        }
        acting => {
            let session = langspan_core::acting_session(acting);
            return match (session.map(str::to_owned), root) {
                (None, _) => Ok(()),
                (Some(session), None) => not_another(state_dir, &session),
                (session, Some(root)) => {
                    Sender::running(state_dir, root, session, "the command").map(drop)
                }
            };
        }
    };
    let sender = match (session.take(), root) {
        (Some(session), None) => Sender::mcp(state_dir, session)?,
        (None, None) => return Err(NEEDS_SESSION.into()),
        (given, Some(root)) => Sender::of(state_dir, root, given, flag)?,
    };
    if ours && sender.session.is_none() {
        return Err("request ID lsh1-notice-... is for LangSpan's own messages".into());
    }
    let named = sender.session.is_some();
    *session = sender.session;
    *source = sender.source.map(str::to_owned);
    let anyones = matches!(
        request.command,
        Command::SendMessage { .. } | Command::Remember { .. }
    );
    if !named && !anyones && above().is_some_and(in_tmux) {
        return Err(IN_TMUX.into());
    }
    Ok(())
}

pub(crate) fn message(
    workspace_id: &str,
    sender: &Sender,
    to: &str,
    text: String,
    paths: Vec<String>,
) -> Command {
    Command::SendMessage {
        workspace_id: workspace_id.to_owned(),
        from: sender.session.clone(),
        to: Some(to.to_owned()),
        text,
        paths,
        to_paths: Vec::new(),
        sender_source: sender.source.map(str::to_owned),
    }
}

pub(crate) fn notice(
    (kind, fields): (&str, &[&str]),
    (workspace_id, to): (&str, &str),
    text: String,
    paths: Vec<String>,
) -> crate::protocol::Request {
    let id = crate::ids::wire_id(&format!("notice-{kind}"), fields);
    let nobody = Sender::recorded(None, "");
    crate::protocol::Request::new(id, message(workspace_id, &nobody, to, text, paths))
}

fn is_notice(message_id: &str) -> bool {
    message_id.starts_with("lsh1-notice-")
}

pub(crate) fn unnamed(message_id: &str, source: &Option<String>) -> &'static str {
    match source.as_deref() {
        _ if is_notice(message_id) => "LangSpan",
        Some(OWN_TERMINAL) => "the owner",
        _ => "unknown sender",
    }
}

/// An agent can open a pane, look at it and type into it as a person does.
const IN_TMUX: &str =
    "Inside tmux LangSpan cannot tell you from an agent. Run this in a plain terminal window.";

fn in_tmux(above: &[(ProcessIdentity, String)]) -> bool {
    above.iter().any(|(_, name)| name.starts_with("tmux"))
}

/// Whether the owner asks, at the terminal, for what only the owner may do.
pub fn owner_asks(state_dir: &Path) -> Result<bool, crate::Error> {
    if above().is_some_and(in_tmux) {
        return Err(IN_TMUX.into());
    }
    Ok(Sender::of(state_dir, state_dir, None, "").is_ok_and(|who| who.is_owner()))
}

/// The processes above this one and those of the known sessions.
pub(crate) struct Around {
    above: &'static [(ProcessIdentity, String)],
    known: Vec<SessionLiveness>,
}

fn above() -> Option<&'static [(ProcessIdentity, String)]> {
    use crate::process::{STOP_LISTING_TIMEOUT, ancestors};
    static ABOVE: OnceLock<Option<Vec<(ProcessIdentity, String)>>> = OnceLock::new();
    ABOVE
        .get_or_init(|| ancestors(64, STOP_LISTING_TIMEOUT).map(|(above, _)| above))
        .as_deref()
}

impl Around {
    fn read(state_dir: &Path) -> Option<Self> {
        let above = above()?;
        let deadline = Instant::now() + crate::process::STOP_LISTING_TIMEOUT;
        let known = crate::ipc::client::session_processes(state_dir, deadline).ok()?;
        Some(Self { above, known })
    }

    fn holds(&self, process: &ProcessIdentity) -> bool {
        self.above.iter().any(|(above, _)| above == process)
    }

    fn host(&self) -> Option<&SessionLiveness> {
        (self.above.iter())
            .find_map(|(process, _)| self.known.iter().find(|seen| seen.process == *process))
    }

    fn live_sessions_in(&self, state_dir: &Path, root: &Path) -> Option<Vec<String>> {
        use crate::ipc::client::{asking, records_of};
        let host = &self.host()?.process;
        let ask = || {
            asking(
                state_dir,
                Instant::now() + crate::process::STOP_LISTING_TIMEOUT,
            )
        };
        let here = self.known.iter().filter(|seen| seen.process == *host);
        let ids = here.map(|seen| &*seen.session_id).collect();
        let state = records_of(&["session", "activity"], &ids, ask()).ok()?;
        let places = state.sessions().values().map(|own| &*own.workspace_id);
        let places = records_of(&["workspace"], &places.collect(), ask()).ok()?;
        let live = |id: &&str| {
            let own = state.sessions().get(*id);
            let place = own.and_then(|own| places.workspaces().get(&own.workspace_id));
            place.is_some_and(|place| root.starts_with(&place.root))
                && !state.activity().get(*id).is_some_and(|seen| seen.ended)
        };
        Some(ids.into_iter().filter(live).map(str::to_owned).collect())
    }

    /// The one rule for who is no person: a known session or an agent's
    /// program above, an agent's marker in the environment, or nothing above.
    fn agent(&self) -> bool {
        self.above.is_empty()
            || crate::process::marker()
            || self.host().is_some()
            || (self.above.iter()).any(|(_, name)| crate::process::is_agent(name))
    }

    fn person(&self) -> bool {
        let terminal = std::io::stdin().is_terminal() || std::io::stderr().is_terminal();
        terminal && !self.agent() && std::env::var_os("STY").is_none() && !in_tmux(self.above)
    }
}

/// Refuses `session` when it runs in a live process elsewhere and this one
/// runs below another known session. What cannot be read is let be.
pub(crate) fn not_another(state_dir: &Path, session: &str) -> Result<(), crate::Error> {
    let Some(around) = Around::read(state_dir) else {
        return Ok(());
    };
    let there = (around.known.iter())
        .find(|seen| crate::ids::is_own(&seen.session_id, session))
        .filter(|there| !around.holds(&there.process))
        .filter(|there| crate::process::probe(&there.process) == LivenessStatus::Alive);
    match (around.host(), there) {
        (Some(here), Some(_)) => Err(format!(
            "sender_differs: name your own session. This runs below session {}, and {session} is another live session",
            here.session_id
        )
        .into()),
        _ => Ok(()),
    }
}

/// A sender-taking `langspan` invocation parsed from a shell command line.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct SenderCall {
    pub(crate) subcommand: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) request_digest: Option<String>,
}

/// The sender of a command run in `root`, and where that came from.
///
/// - One session is running this command through its shell tool: it is the
///   sender (`shell_hook`); `--from` may repeat it, never name another.
/// - Several are: `--from` must pick one of them.
/// - None (a terminal, or open records belonging only to other independent
///   host processes in the same checkout): `--from` as given, or nobody.
/// - An open record in the checkout could neither be matched to this caller
///   nor ruled out: `--from` as given, or refuse explaining that the caller
///   cannot be determined rather than attributing it to another's session.
fn resolve(
    state_dir: &Path,
    root: &Path,
    from: Option<String>,
    flag: &str,
) -> Result<(Option<String>, Option<&'static str>), crate::Error> {
    let Some(invocation) = current_invocation() else {
        return decide(from, vec![], vec![], flag);
    };
    let workspace = crate::shell::workspace_identity(root);
    let records = crate::shell::sending_records(state_dir, &workspace);
    let above: Option<Vec<_>> =
        above().map(|above| above.iter().map(|(id, _)| id.clone()).collect());
    let (mut matched, mut unverified) = classify(&records, above.as_deref(), Some(&invocation));
    if above.is_none() && matched.is_empty() {
        let thread = std::env::var("CODEX_THREAD_ID").ok();
        matched.extend(named_by_codex(thread, &mut unverified));
    }
    decide(
        from,
        matched.into_iter().collect(),
        unverified.into_iter().collect(),
        flag,
    )
}

fn classify(
    records: &[Record],
    ancestors: Option<&[ProcessIdentity]>,
    invocation: Option<&SenderCall>,
) -> (BTreeSet<String>, BTreeSet<String>) {
    let mut matched = BTreeSet::new();
    let mut unverified = BTreeSet::new();
    for record in records {
        let known = invocation.filter(|_| !record.sender_calls.is_empty());
        let any = |same: fn(&SenderCall, &SenderCall) -> bool| {
            known.map(|mine| record.sender_calls.iter().any(|call| same(call, mine)))
        };
        let seen = match (ancestors, &record.caller) {
            (Some(chain), Some(caller)) if !chain.contains(caller) => continue,
            (Some(_), Some(_)) => true,
            _ => any(call_matches_request) == Some(true),
        };
        if any(call_compatible) != Some(false) {
            let found = if seen { &mut matched } else { &mut unverified };
            found.insert(record.session_id.clone());
        }
    }
    (matched, unverified)
}

fn named_by_codex(thread: Option<String>, unverified: &mut BTreeSet<String>) -> Option<String> {
    let own = format!("codex.{}", thread?);
    let another = |id: &String| !id.starts_with("codex.") || id.starts_with(&format!("{own}."));
    if unverified.iter().any(another) {
        return None;
    }
    unverified.take(&own)
}

fn call_compatible(recorded: &SenderCall, mine: &SenderCall) -> bool {
    recorded.subcommand == mine.subcommand
        && (recorded.request_digest.is_none()
            || mine.request_digest.is_none()
            || recorded.request_digest == mine.request_digest)
}

fn call_matches_request(recorded: &SenderCall, mine: &SenderCall) -> bool {
    recorded.subcommand == mine.subcommand
        && recorded.request_digest.is_some()
        && recorded.request_digest == mine.request_digest
}

fn decide(
    from: Option<String>,
    matched: Vec<String>,
    unverified: Vec<String>,
    flag: &str,
) -> Result<(Option<String>, Option<&'static str>), crate::Error> {
    if !matched.is_empty() {
        return match (from, matched.as_slice()) {
            (None, [only]) => Ok((Some(only.clone()), Some(SHELL_HOOK))),
            (None, several) => Err(format!(
                "sessions {} are running this command through their shell tools at once, so the sender is not clear; pass {flag} SESSION naming one of them",
                several.join(", ")
            )
            .into()),
            (Some(from), running) if running.contains(&from) => Ok((Some(from), Some(SHELL_HOOK))),
            (Some(from), running) => Err(format!(
                "sender_differs: {flag} names session {from}, but this command is running through the shell tool of {}; name that session or none",
                running.join(", ")
            )
            .into()),
        };
    }
    if unverified.is_empty() || from.is_some() {
        let source = from.is_some().then_some(GIVEN);
        return Ok((from, source));
    }
    Err(format!(
        "sender_unclear: could not determine the caller from open shell records for {}; retry when those calls finish",
        unverified.join(", ")
    )
    .into())
}

/// Parse sender-taking `langspan` invocations from a shell command string.
pub(crate) fn sender_calls(command: &str) -> Vec<SenderCall> {
    if command.len() > crate::shell::MAX_COMMAND_BYTES {
        return Vec::new();
    }
    let segments = Lexer::new(command).segments().unwrap_or_default();
    segments.iter().filter_map(|it| parse_segment(it)).collect()
}

fn current_invocation() -> Option<SenderCall> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    parse_invocation(&args)
}

fn parse_segment(words: &[Word]) -> Option<SenderCall> {
    let mut words = command_words(words);
    while let [option, rest @ ..] = words
        && option.text.starts_with('-')
    {
        let value = usize::from(matches!(option.text.as_str(), "-u" | "-C"));
        words = command_words(rest.get(value..)?);
    }
    let (program, args) = words.split_first()?;
    let base = program.text.rsplit(['/', '\\']).next()?;
    let args = args
        .iter()
        .map(|arg| arg.literal().unwrap_or("$").to_owned());
    matches!(base, "langspan" | "langspan.exe")
        .then(|| parse_invocation(&args.collect::<Vec<_>>()))?
}

fn parse_invocation(args: &[String]) -> Option<SenderCall> {
    let mut positional: Vec<&str> = Vec::new();
    let mut request_digest = None;
    let (mut mine, mut shared) = (false, false);
    let mut iter = args.iter();
    let mut literal = false;
    while let Some(arg) = iter.next() {
        if literal {
            positional.push(arg.as_str());
            continue;
        }
        if arg == "--" {
            literal = true;
            continue;
        }
        if let Some((flag, value)) = arg.split_once('=')
            && flag.starts_with("--")
        {
            if flag == "--request-id" {
                request_digest = valid_request_digest(value);
            }
            continue;
        }
        if takes_value(arg) {
            if let Some(value) = iter.next()
                && arg == "--request-id"
            {
                request_digest = valid_request_digest(value);
            }
            continue;
        }
        if arg.starts_with('-') {
            mine |= arg == "--mine";
            shared |= arg == "--shared";
            continue;
        }
        positional.push(arg.as_str());
    }
    let first = *positional.first()?;
    let subcommand = match (first, positional.get(1).copied()) {
        ("message" | "remember" | "decide" | "handoff" | "land" | "adopt", _) => first,
        ("commit", _) if mine || shared => first,
        ("status" | "check", _) if mine => first,
        ("session", Some("end")) => "session end",
        _ => return None,
    };
    Some(SenderCall {
        subcommand: subcommand.to_owned(),
        request_digest,
    })
}

fn valid_request_digest(value: &str) -> Option<String> {
    langspan_core::validate_request_id(value)
        .is_ok()
        .then(|| crate::ids::sha256::hex(&crate::ids::sha256::digest(value.as_bytes())))
}

fn takes_value(flag: &str) -> bool {
    matches!(
        flag,
        "--state-dir"
            | "--request-id"
            | "--from"
            | "--session"
            | "--to"
            | "--remote"
            | "--workspace"
            | "--root"
            | "--tag"
            | "--symbol"
            | "--keep"
            | "--avoid"
            | "--ttl-ms"
            | "--budget-ms"
            | "--max-peers"
            | "--adopt"
            | "--handoff"
            | "--report"
            | "--wait-s"
            | "--message"
            | "-m"
            | "--after"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(ids: &[&str]) -> Vec<String> {
        ids.iter().map(|id| (*id).into()).collect()
    }

    fn identity(pid: u32) -> ProcessIdentity {
        ProcessIdentity {
            pid,
            start_token: format!("{pid:064x}"),
        }
    }

    fn record(session_id: &str, caller: Option<ProcessIdentity>, calls: Vec<SenderCall>) -> Record {
        Record {
            session_id: session_id.into(),
            workspace: std::path::PathBuf::new(),
            started_ms: 0,
            admitted: false,
            before: Err("test".into()),
            finished_ms: None,
            changed: None,
            unobserved: None,
            contested: Vec::new(),
            pending: false,
            named: Vec::new(),
            writes_only_named: false,
            process_unseen: false,
            background: false,
            names_sender: true,
            caller,
            sender_calls: calls,
            edited_elsewhere: Vec::new(),
            reformatted: Vec::new(),
            command: None,
            moves_checkout: false,
            checkout: None,
            started_clock_ms: 0,
            finished_clock_ms: None,
        }
    }

    #[test]
    fn the_running_session_is_the_sender_and_a_terminal_keeps_what_was_given() {
        assert_eq!(
            decide(None, ids(&["bob"]), vec![], "--from").unwrap(),
            (Some("bob".into()), Some(SHELL_HOOK))
        );
        assert_eq!(
            decide(Some("bob".into()), ids(&["bob"]), vec![], "--from").unwrap(),
            (Some("bob".into()), Some(SHELL_HOOK))
        );
        assert_eq!(
            decide(None, vec![], vec![], "--from").unwrap(),
            (None, None)
        );
        assert_eq!(
            decide(Some("amy".into()), vec![], vec![], "--from").unwrap(),
            (Some("amy".into()), Some(GIVEN))
        );
    }

    #[test]
    fn another_session_or_an_unclear_one_is_refused_naming_them() {
        let other = decide(Some("amy".into()), ids(&["bob"]), vec![], "--from")
            .unwrap_err()
            .to_string();
        assert!(other.contains("sender_differs") && other.contains("amy") && other.contains("bob"));
        let several = decide(None, ids(&["amy", "bob"]), vec![], "--from")
            .unwrap_err()
            .to_string();
        assert!(several.contains("--from") && several.contains("amy, bob"));
        assert_eq!(
            decide(Some("amy".into()), ids(&["amy", "bob"]), vec![], "--from")
                .unwrap()
                .1,
            Some(SHELL_HOOK)
        );
        let given = decide(Some("codex.a".into()), vec![], ids(&["agy.b"]), "--from");
        assert_eq!(given.unwrap(), (Some("codex.a".into()), Some(GIVEN)));
        let unclear_omitted = decide(None, vec![], ids(&["antigravity.b"]), "--from")
            .unwrap_err()
            .to_string();
        assert!(
            unclear_omitted.contains("sender_unclear") && unclear_omitted.contains("antigravity.b"),
            "{unclear_omitted}"
        );
    }

    #[test]
    fn codex_names_its_own_open_command_where_its_sandbox_hides_the_processes() {
        let mine = parse_invocation(&["status".into(), "--mine".into()]).unwrap();
        let open = [
            record("codex.a", Some(identity(200)), vec![mine.clone()]),
            record("codex.b", Some(identity(300)), vec![mine.clone()]),
        ];
        let asks = |open: &[Record], thread: Option<&str>| {
            let (matched, mut unverified) = classify(open, None, Some(&mine));
            assert!(matched.is_empty());
            let named = named_by_codex(thread.map(str::to_owned), &mut unverified);
            let rest = unverified.into_iter().collect();
            decide(None, named.into_iter().collect(), rest, "--session")
        };
        assert_eq!(
            asks(&open, Some("a")).unwrap(),
            (Some("codex.a".into()), Some(SHELL_HOOK))
        );
        for unknown in [None, Some("c"), Some("")] {
            let refused = asks(&open, unknown).unwrap_err().to_string();
            assert!(refused.contains("sender_unclear"), "{refused}");
        }
        for inherits in ["claude-code.c", "antigravity.d", "codex.a.worker"] {
            let mut open = open.to_vec();
            open.push(record(inherits, Some(identity(400)), vec![mine.clone()]));
            let refused = asks(&open, Some("a")).unwrap_err().to_string();
            assert!(refused.contains("sender_unclear"), "{refused}");
        }
    }

    #[test]
    fn unrelated_commands_mentioning_langspan_and_message_do_not_match() {
        for command in [
            "cargo test --test messages -p langspan",
            "rg message /opt/langspan/src",
            "git commit -m 'fix langspan message output'",
            "langspan message-status m-1 --json",
            "PATH=/opt/langspan/bin:$PATH python3 check_message.py",
        ] {
            assert!(
                sender_calls(command).is_empty(),
                "false positive on {command:?}"
            );
        }
        assert!(
            sender_calls(&format!(
                "langspan message work '{}'",
                "x".repeat(crate::shell::MAX_COMMAND_BYTES + 1)
            ))
            .is_empty(),
            "oversized commands must not be parsed"
        );
        assert_eq!(
            sender_calls(
                "cd /repo && '/opt/bin/langspan' --state-dir '/s' message work 'hi' --from codex.1 --remote on --request-id req-1"
            ),
            vec![SenderCall {
                subcommand: "message".into(),
                request_digest: valid_request_digest("req-1"),
            }]
        );
        assert_eq!(
            sender_calls("langspan --remote off message work 'hi' --request-id=req-2"),
            vec![SenderCall {
                subcommand: "message".into(),
                request_digest: valid_request_digest("req-2"),
            }]
        );
        assert_eq!(
            sender_calls("langspan handoff claude-code.alice 'done' --request-id h-1"),
            vec![SenderCall {
                subcommand: "handoff".into(),
                request_digest: valid_request_digest("h-1"),
            }]
        );
        assert_eq!(
            sender_calls("ID=req-3; langspan message work 'hi' --request-id \"$ID\""),
            vec![SenderCall {
                subcommand: "message".into(),
                request_digest: None,
            }]
        );
    }

    #[test]
    fn a_message_takes_a_sender_in_every_form_the_cli_accepts() {
        for command in [
            "langspan message work hi",
            "langspan --state-dir /s message work 'hi; there' --to a",
            "langspan --json --to a message work hi",
            "langspan message work -- -hi",
            "FOO=1 env -u BAR -C /x command -p langspan message work hi",
            "cd /repo && FOO=1 '/opt/my bin/langspan' --state-dir '/s' \"message\" work hi",
        ] {
            let calls = sender_calls(command);
            assert_eq!(calls.len(), 1, "{command:?}");
            assert_eq!(calls[0].subcommand, "message", "{command:?}");
        }
        for command in [
            "langspan status",
            "langspan show message",
            "cat <<'E'\nlangspan message work hi\nE",
        ] {
            assert!(sender_calls(command).is_empty(), "{command:?}");
        }
    }

    #[test]
    fn independent_host_processes_do_not_claim_each_others_commands() {
        let agy = record(
            "antigravity.a",
            Some(identity(100)),
            sender_calls("langspan message work 'hi' --request-id agy-1"),
        );
        let codex = record(
            "codex.b",
            Some(identity(200)),
            sender_calls("langspan message work 'follow-up' --from codex.b --request-id codex-2"),
        );
        let mine = SenderCall {
            subcommand: "message".into(),
            request_digest: valid_request_digest("codex-2"),
        };
        let (matched, unverified) = classify(
            &[agy.clone(), codex.clone()],
            Some(&[identity(250), identity(200), identity(50)]),
            Some(&mine),
        );
        assert_eq!(matched, BTreeSet::from(["codex.b".to_owned()]));
        assert!(unverified.is_empty());

        let agy_no_id = record(
            "antigravity.a",
            Some(identity(100)),
            sender_calls("langspan message work 'hi'"),
        );
        let mine_no_id = SenderCall {
            subcommand: "message".into(),
            request_digest: None,
        };
        let (matched, unverified) = classify(
            &[agy_no_id],
            Some(&[identity(250), identity(200), identity(50)]),
            Some(&mine_no_id),
        );
        assert!(matched.is_empty());
        assert!(unverified.is_empty());
        assert_eq!(
            decide(
                Some("codex.b".into()),
                matched.into_iter().collect(),
                unverified.into_iter().collect(),
                "--from",
            )
            .unwrap(),
            (Some("codex.b".into()), Some(GIVEN))
        );

        let (matched, unverified) = classify(&[agy.clone(), codex], None, Some(&mine));
        assert_eq!(matched, BTreeSet::from(["codex.b".to_owned()]));
        assert!(unverified.is_empty());

        let (matched, unverified) = classify(std::slice::from_ref(&agy), None, Some(&mine));
        assert!(matched.is_empty());
        assert!(unverified.is_empty());

        let (matched, unverified) = classify(&[agy], None, Some(&mine_no_id));
        assert!(matched.is_empty());
        assert_eq!(unverified, BTreeSet::from(["antigravity.a".to_owned()]));
    }

    #[test]
    fn shared_ancestor_excludes_distinct_calls_but_refuses_same_host_spoofing() {
        let shared_parent = identity(50);
        let agy = record(
            "antigravity.a",
            Some(shared_parent.clone()),
            sender_calls("langspan message work 'agy update' --request-id agy-1"),
        );
        let codex_call = SenderCall {
            subcommand: "message".into(),
            request_digest: valid_request_digest("codex-2"),
        };
        let (matched, unverified) = classify(
            std::slice::from_ref(&agy),
            Some(&[identity(250), shared_parent.clone()]),
            Some(&codex_call),
        );
        assert!(matched.is_empty());
        assert!(unverified.is_empty());
        assert_eq!(
            decide(
                Some("codex.b".into()),
                matched.into_iter().collect(),
                unverified.into_iter().collect(),
                "--from",
            )
            .unwrap(),
            (Some("codex.b".into()), Some(GIVEN))
        );

        let remember = record(
            "antigravity.a",
            Some(shared_parent.clone()),
            sender_calls("langspan remember work 'note'"),
        );
        let (matched, unverified) = classify(
            &[remember],
            Some(&[identity(250), shared_parent.clone()]),
            Some(&codex_call),
        );
        assert!(matched.is_empty());
        assert!(unverified.is_empty());

        for (recorded_cmd, mine_req) in [
            (
                "langspan message work 'spoof' --from codex.b --request-id spoof-1",
                Some("spoof-1"),
            ),
            ("langspan message work 'spoof' --from codex.b", None),
            (
                "WHO=codex.b; ID=spoof-2; langspan message work 'spoof' --from \"$WHO\" --request-id \"$ID\"",
                Some("spoof-2"),
            ),
        ] {
            let alice = record(
                "claude-code.alice",
                Some(identity(100)),
                sender_calls(recorded_cmd),
            );
            let mine = SenderCall {
                subcommand: "message".into(),
                request_digest: mine_req.and_then(valid_request_digest),
            };
            let (matched, unverified) =
                classify(&[alice], Some(&[identity(150), identity(100)]), Some(&mine));
            assert_eq!(
                matched,
                BTreeSet::from(["claude-code.alice".to_owned()]),
                "{recorded_cmd}"
            );
            assert!(unverified.is_empty());
            let err = decide(
                Some("codex.b".into()),
                matched.into_iter().collect(),
                unverified.into_iter().collect(),
                "--from",
            )
            .unwrap_err()
            .to_string();
            assert!(
                err.contains("sender_differs")
                    && err.contains("claude-code.alice")
                    && err.contains("codex.b"),
                "{recorded_cmd}: {err}"
            );
        }

        let alice_dynamic_from = record(
            "claude-code.alice",
            None,
            sender_calls(
                "WHO=codex.b; langspan message work 'spoof' --from \"$WHO\" --request-id spoof-3",
            ),
        );
        let mine = SenderCall {
            subcommand: "message".into(),
            request_digest: valid_request_digest("spoof-3"),
        };
        let (matched, unverified) = classify(&[alice_dynamic_from], None, Some(&mine));
        assert_eq!(matched, BTreeSet::from(["claude-code.alice".to_owned()]));
        assert!(unverified.is_empty());
        let err = decide(
            Some("codex.b".into()),
            matched.into_iter().collect(),
            unverified.into_iter().collect(),
            "--from",
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("sender_differs"), "{err}");

        let legacy = record("antigravity.legacy", None, vec![]);
        let (matched, unverified) = classify(
            std::slice::from_ref(&legacy),
            Some(&[identity(250), identity(200)]),
            Some(&codex_call),
        );
        assert!(matched.is_empty());
        assert_eq!(
            unverified,
            BTreeSet::from(["antigravity.legacy".to_owned()])
        );
        let err = decide(
            None,
            matched.into_iter().collect(),
            unverified.into_iter().collect(),
            "--from",
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("sender_unclear"), "{err}");

        let codex = record(
            "codex.b",
            Some(identity(200)),
            sender_calls("langspan message work 'follow-up' --request-id codex-2"),
        );
        let (matched, unverified) = classify(
            &[legacy, codex],
            Some(&[identity(250), identity(200)]),
            Some(&codex_call),
        );
        assert_eq!(matched, BTreeSet::from(["codex.b".to_owned()]));
        assert_eq!(
            unverified,
            BTreeSet::from(["antigravity.legacy".to_owned()])
        );
        assert_eq!(
            decide(
                None,
                matched.into_iter().collect(),
                unverified.into_iter().collect(),
                "--from",
            )
            .unwrap(),
            (Some("codex.b".into()), Some(SHELL_HOOK))
        );
    }

    #[test]
    fn commands_that_act_for_a_session_match_only_actual_langspan_invocations() {
        for matched in [
            "langspan commit --mine -m 'fix'",
            "cd /repo && '/opt/bin/langspan' --state-dir '/s' commit --mine --adopt claude-code.alice -m 'fix' --json",
            "langspan --state-dir=/s status --mine --json",
            "FOO=1 env -u BAR langspan adopt claude-code.alice",
            "langspan adopt -- -weird-session",
            "langspan commit -m 'fix' --mine",
            "langspan check --mine -- cargo test",
            "langspan --state-dir /s check --mine --session claude-code.alice -- true",
            "langspan commit --shared -m 'both' --wait-s 5 a.txt",
            "langspan commit --mine --handoff claude-code.lead --report r.md -m done",
            "langspan land 1234abcd --session claude-code.alice",
            "cd /repo && langspan --json land",
            "langspan session end claude-code.bob",
        ] {
            assert_eq!(
                sender_calls(matched).len(),
                1,
                "expected match for {matched:?}"
            );
        }
        for ignored in [
            "codex exec \"Commit with langspan commit --mine -m msg --adopt claude-code.alice\"",
            "cargo nextest run -p langspan-core --test adoption",
            "git commit -m 'fix langspan commit --mine'",
            "langspan status --json",
            "langspan commit -m '--mine'",
            "langspan commit -- --mine",
            "langspan check -- session",
            "langspan status --shared",
        ] {
            assert!(
                sender_calls(ignored).is_empty(),
                "unexpected match for {ignored:?}"
            );
        }
    }
}
