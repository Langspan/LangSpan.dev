use super::workspace::leading_cd;
use super::{Config, Identities, Operation, Phase, Reply};
use crate::ownership::worktree::{
    MOVES, Own, Touch, after_a_commit, announced, anothers, folder_for, line_back, news,
    own_folder_in, prepare, settle_folder, takes_over, touched, unfinished, wake,
};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const TO_ANSWER: Duration = Duration::from_millis(200);

fn session_of(operation: &Operation) -> String {
    let host = &operation.host_session;
    let host = crate::ids::derived_from(host).unwrap_or(host);
    format!("{}.{host}", operation.source)
}

pub(super) fn tell(reply: &mut Reply, event: &str, said: &str) {
    let mut earlier: serde_json::Value = serde_json::from_str(&reply.stdout).unwrap_or_default();
    let place = "/hookSpecificOutput/additionalContext";
    let Some(context) = earlier.pointer_mut(place) else {
        reply.stdout = Reply::told(event, said);
        return;
    };
    let both = format!("{said}\n{}", context.as_str().unwrap_or_default());
    *context = both.into();
    reply.stdout = earlier.to_string();
}

fn runs<'a>(operation: &'a Operation, config: &Config) -> Option<(&'a String, PathBuf)> {
    let call = operation.shell.as_ref()?;
    let cwd = config.root.join(call.cwd.as_deref().unwrap_or("."));
    Some((&call.command, cwd))
}

pub(super) fn after(operation: &Operation, config: &Config) -> Option<&'static str> {
    matches!(operation.phase, Phase::ShellPost { .. }).then_some(())?;
    let own = runs(operation, config).and_then(|(command, cwd)| own_folder_in(command, &cwd));
    after_a_commit(&config.state_dir, own.as_ref().unwrap_or(&config.root))
}

fn goes_back(command: &str) -> Option<&str> {
    let alone = match leading_cd(command) {
        Some(_) => command.split_once("&&")?.1,
        None => command,
    };
    let id = alone.trim().strip_prefix("langspan line back ")?.trim();
    let is_id = (4..=64).contains(&id.len()) && id.bytes().all(|one| one.is_ascii_hexdigit());
    is_id.then_some(id)
}

pub(super) fn begins(config: &Config, is_new: bool) {
    wake(&config.state_dir, &config.root, is_new);
}

pub(super) fn tell_news(config: &Config, reply: &mut Reply, event: &str, session: &str) {
    if event != "UserPromptSubmit"
        && let Some(news) = news(&config.state_dir, &config.root)
    {
        tell(reply, event, news);
    }
    let start = event == "SessionStart" || config.native_grok && event == "PostToolUse";
    let session = crate::ids::derived_from(session).unwrap_or(session);
    if config.vendor.announces_folder()
        && let Some(path) = announced(&config.state_dir, &config.root, session, start)
    {
        let path = path.display();
        let text = format!(
            "Read here as you like, but make every change in your own folder: {path}. `git commit` there is all."
        );
        tell(reply, event, &text);
    }
    if start && let Some((text, notes)) = unfinished::read(&config.state_dir, &config.root, session)
    {
        tell(reply, event, &text);
        reply.unfinished = notes;
    }
}

pub(super) fn prepare_target(
    config: &Config,
    host: &str,
    cwd: Option<&str>,
    file: Option<&str>,
    shell: Option<&str>,
    deadline: crate::hook_workspace::HookDeadline,
) -> Result<(), Reply> {
    let state = &config.state_dir;
    let target = file.or(shell).unwrap_or_default();
    if !deadline.pre_tool
        || !config.vendor.announces_folder()
        || !target.contains(crate::git::agents::FOLDERS)
    {
        return Ok(());
    }
    let cwd = cwd.map(Path::new).unwrap_or(&config.root);
    let host = crate::ids::derived_from(host).unwrap_or(host);
    let session = format!("{}.{host}", config.source());
    let found = crate::shell::written::written(shell.unwrap_or_default(), cwd);
    let first = file.map(PathBuf::from).or(found.first_cd);
    let paths = first.into_iter().chain(found.known).chain(found.unknown);
    if let Some(until) = deadline.by.checked_sub(TO_ANSWER)
        && let Some(reason) = prepare(state, cwd, &session, paths, until)
    {
        return Err(refusal(reason, "This checkout is the person's."));
    }
    Ok(())
}

pub(super) fn before(
    operation: &Operation,
    config: &Config,
    ids: &Identities,
    deadline: Instant,
) -> Option<Reply> {
    let writes = matches!(operation.phase, Phase::Pre | Phase::ShellPre { .. });
    if !writes {
        return None;
    }
    let runs = runs(operation, config);
    let written = runs
        .as_ref()
        .and_then(|(command, cwd)| own_folder_in(command, cwd));
    let writes = written.is_some() || !operation.paths.is_empty();
    let own = written.as_ref().unwrap_or(&config.root);
    let until = deadline.checked_sub(TO_ANSWER)?;
    let more = super::MAX_BUDGET.saturating_sub(config.budget);
    if let Some(why) = settle_folder(&config.state_dir, own, until) {
        let cut_off = "Git was cut off in this folder. Look at `git status`, then go on.";
        let said = match why == MOVES {
            true => (MOVES, ""),
            false => (cut_off, &*why),
        };
        return Some(Reply::deny("denied_cut_off", said, "a cut-off move"));
    }
    let session = session_of(operation);
    if writes && let Err(why) = takes_over(&config.state_dir, own, &session, until) {
        let next = "Do this again in a moment: the folder of an ended session becomes yours.";
        let why = why.to_string();
        return Some(Reply::deny("denied_taken_over", (next, &why), "a takeover"));
    }
    if let Some((command, _)) = &runs
        && let Some(id) = goes_back(command)
        && let Some((next, said)) = line_back(&config.state_dir, own, (&session, id), until + more)
    {
        return Some(Reply::deny("denied_done", (next, &said), "a line back"));
    }
    let (root, touch) = match &runs {
        Some((command, cwd)) => touched(&config.state_dir, command, cwd, &session)?,
        None if operation.paths.is_empty() => return None,
        None => (config.root.clone(), Touch::Write),
    };
    let person = anothers(&root, &session);
    let whose = match &person {
        Some(_) => "That folder is another session's.",
        None => "This checkout is the person's.",
    };
    let root = person.unwrap_or(root);
    let asks = (session.as_str(), &*ids.session_id, &*ids.operation_id);
    let known = touch != Touch::Maybe;
    let folder = folder_for(&config.state_dir, &root, asks, known, until + more);
    if touch == Touch::Stash {
        let (path, begins) = match &folder {
            Some(Own::Ready(path, begins)) => (path.display().to_string(), begins.as_str()),
            Some(Own::Soon(path, _)) => (path.display().to_string(), ""),
            _ => (String::new(), ""),
        };
        let why = format!(
            "{path} `git stash` is shared with the person and all agents here. Only `list` and `show` are allowed. {begins}"
        );
        let next = "Commit in your own folder instead:";
        return Some(Reply::deny("denied_stash", (next, &why), "a shared stash"));
    }
    Some(refusal(folder?, whose))
}

fn refusal(folder: Own, whose: &str) -> Reply {
    let after = format!(
        "`git commit` there is all: LangSpan takes it from there. {whose} Make no other copy."
    );
    let (coverage, next, why) = match folder {
        Own::Ready(path, begins) => (
            "denied_own_folder",
            "Do this in your own folder. It is ready:",
            format!("{} {after} {begins}", path.display()),
        ),
        Own::Soon(path, seconds) => (
            "denied_folder_soon",
            "Wait, then do this again. Your own folder is being made:",
            format!("{} Wait {seconds} s. {whose}", path.display()),
        ),
        Own::Taken(writer, why) => (
            "denied_not_your_turn",
            "Wait for your turn. A folder cannot be made.",
            format!(
                "{writer:.24} writes here until it has committed or ended its turn, or been idle 5 minutes with no open tools. Why: {}",
                crate::text::clean(&why, 80)
            ),
        ),
        Own::Never(why) => (
            "denied_no_folder",
            "Do this again, here. Your own folder cannot be made; tell the person why:",
            crate::text::clean(&why, 170),
        ),
    };
    Reply::deny(coverage, (next, &why), "sent to its own folder")
}
