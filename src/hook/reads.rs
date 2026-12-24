use super::*;
use crate::hook_workspace::resolve_workspace;

/// The workspace key of an existing path a tool looked at, if it is one.
pub(super) fn looked_key(root: &Path, cwd: Option<&str>, path: &str) -> Option<String> {
    let key = file_key(root, cwd, path).ok()?;
    let inside_git = Path::new(&key)
        .components()
        .next()
        .is_some_and(|first| first.as_os_str() == ".git");
    (!inside_git && root.join(&key).symlink_metadata().is_ok()).then_some(key)
}

/// A `Grep` call's path scope and pattern, from its tool input.
pub fn search_inputs(input: Option<&Value>) -> (Option<&str>, Option<&str>) {
    let field = |name| input?.get(name)?.as_str();
    (field("path"), field("pattern"))
}

/// A completed search (Claude Code's `Grep`): the path it was
/// scoped to, or the directory it ran in, is where its session is looking
/// (roadmap A13). Of the pattern, only a plain name is read, to say where
/// the index defines it (roadmap A12, `search_context`); every other input
/// is never read. A search of the whole checkout names no place. Never a
/// decision, so a failure only changes the diagnostic.
#[allow(clippy::too_many_arguments)]
pub fn search(
    source: &str,
    host_session: &str,
    parent: Option<&str>,
    tool_use_id: &str,
    (scope, pattern): (Option<&str>, Option<&str>),
    cwd: Option<&str>,
    config: &Config,
    deadline: Instant,
) -> Reply {
    if !valid_host_id(host_session) || !valid_host_id(tool_use_id) {
        return Reply::none("unsupported", "missing or unusable native tool identity");
    }
    let config = match resolve_workspace(config, cwd, deadline) {
        Ok(config) => config,
        Err(reply) => return reply,
    };
    let ids = identities_for(source, host_session, tool_use_id);
    let session = Session::new(&config, deadline, source, parent, false);
    let mut reply = record_search(&session, &ids, scope, cwd);
    if let Some(name) = pattern.and_then(super::search_context::plain_name) {
        let (stdout, why) = super::search_context::answer(&session, &ids, &name);
        reply.detail = format!("{}; index answer: {why}", reply.detail);
        if let Some(context) = stdout {
            reply.stdout = context;
        }
    }
    if config.native_grok && reply.stdout.is_empty() {
        return session.told_waiting(&ids, reply);
    }
    reply
}

/// The search's scope, recorded as the session's presence.
fn record_search(
    session: &Session,
    ids: &Identities,
    scope: Option<&str>,
    cwd: Option<&str>,
) -> Reply {
    let config = session.config;
    if !config.presence {
        return Reply::none(
            "presence_off",
            "presence is off; the search is not recorded",
        );
    }
    let Some(key) = scope
        .filter(|scope| !scope.is_empty())
        .or(cwd)
        .and_then(|scope| looked_key(&config.root, cwd, scope))
    else {
        return Reply::none(
            "unsupported",
            "the search names no existing path inside the checkout other than the checkout itself",
        );
    };
    if let Err(failure) = session.attach(ids) {
        return failure_reply(failure);
    }
    match session.look(ids, langspan_core::PresenceKind::Search, vec![key]) {
        Ok(_) => Reply::none("presence_recorded", "search scope recorded as presence"),
        Err(failure) => failure_reply(failure),
    }
}
