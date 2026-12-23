//! An agent's push to the default branch is routed to `langspan land`
//! ([ADR 0007](../../docs/adr/0007-check-evidence-integration-and-landing.md#routing-an-agents-push)).
//! Git's `pre-push` hook judges each push by the refs Git is about to update
//! (`pre_push`); the shell hook reads a command's text only for what gets
//! round that hook, and refuses a push while the hook is missing (`check`).

use super::{Config, Reply, ShellCall};
use crate::Error;
use serde_json::json;
use std::{
    path::Path,
    time::{Duration, Instant},
};

/// The start of every routed push's reason.
pub(crate) const PUSH_ROUTED: &str = "LangSpan: push routed to landing.";
pub(crate) const PUSH_REFUSED: &str = "LangSpan: push refused.";
/// `git config langspan.defaultBranchPush direct`: the repository allows
/// direct pushes to its default branch, and no push is judged.
pub(crate) const DIRECT_SETTING: &str = "langspan.defaultBranchPush";
/// Bytes read from one Git query.
const GIT_LIMIT: usize = 64 * 1024;
const DEADLINE: Duration = Duration::from_secs(10);

/// A plain branch or remote name, safe to show in a shell command: letters,
/// digits and `-_./`, not starting with `-`, `.` or `/`, at most 255 bytes.
fn plain(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 255
        && !name.starts_with(['-', '.', '/'])
        && !name.contains("..")
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'/'))
}

/// One line Git gives the hook: what it sends, and what the remote has now.
#[derive(Debug, PartialEq, Eq)]
struct Update<'a> {
    from: &'a str,
    new: &'a str,
    to: &'a str,
    old: &'a str,
}

fn update(line: &str) -> Option<Update<'_>> {
    let mut fields = line.rsplitn(4, ' ');
    let (old, to, new, from) = (
        fields.next()?,
        fields.next()?,
        fields.next()?,
        fields.next()?,
    );
    Some(Update { from, new, to, old })
}

/// Git's name for no commit: a new ref, or a deletion.
fn none(commit: &str) -> bool {
    commit.bytes().all(|byte| byte == b'0')
}

/// A push that would update the default branch.
#[derive(Debug, PartialEq, Eq)]
struct ToDefault {
    remote: String,
    onto: String,
    /// The local branch or commit that would land; `None` for a deletion.
    source: Option<String>,
    force: bool,
    /// The push updates other refs too.
    others: bool,
}

#[derive(Debug, PartialEq, Eq)]
enum Hit {
    Default(ToDefault),
    Deletes(String),
    Overwrites(String),
}

/// Why Git must not make this push, for an agent; `None` lets it through.
/// `refs` is the hook's standard input.
pub fn pre_push(
    state_dir: &Path,
    root: &Path,
    remote: &str,
    url: &str,
    refs: &str,
) -> Option<String> {
    let until = Instant::now() + DEADLINE;
    let updates: Option<Vec<Update>> = refs.lines().map(update).collect();
    if updates.as_ref().is_some_and(Vec::is_empty) {
        return None;
    }
    if let Some(reason) = super::push_woken::reason() {
        return Some(reason);
    }
    let judged = updates
        .ok_or_else(|| Error::from("Git gave the hook a line LangSpan cannot read"))
        .and_then(|updates| hit(root, remote, url, &updates, until));
    let landing = || is_set(root, "hook.langspan.enabled", "false", until);
    if matches!(judged, Ok(None))
        || is_set(root, DIRECT_SETTING, "direct", until)
        || landing()
        || !crate::process::started_by_agent()
    {
        return None;
    }
    Some(match judged {
        Ok(None) => return None,
        Ok(Some(Hit::Default(hit))) => {
            let named = crate::hook_workspace::resolve_swarm_workspace_at(state_dir, root);
            let workspace = named.map_or_else(|_| "WORKSPACE".into(), |named| named.workspace_id);
            denied((state_dir, &workspace, root), &hit, until)
        }
        Ok(Some(Hit::Deletes(name))) => refused(&format!(
            "it deletes {name} on the remote, where others may still use it; ask the owner to delete it"
        )),
        Ok(Some(Hit::Overwrites(name))) => refused(&format!(
            "the remote's {name} has commits this push would drop, or that were never fetched here. Run `git fetch`, rebase or merge onto them and push without a force; ask the owner when it must be overwritten"
        )),
        Err(why) => refused(&format!("LangSpan could not check where it goes: {why}")),
    })
}

/// The first reason in `updates`; one for the default branch comes first.
fn hit(
    root: &Path,
    remote: &str,
    url: &str,
    updates: &[Update],
    until: Instant,
) -> Result<Option<Hit>, Error> {
    for (name, onto) in defaults(root, remote, url, until)? {
        let target = format!("refs/heads/{onto}");
        if let Some(update) = updates.iter().find(|update| update.to == target) {
            return Ok(Some(Hit::Default(ToDefault {
                remote: name,
                onto,
                source: source(root, update, until)?,
                force: overwrites(root, update, until)?,
                others: updates.len() > 1,
            })));
        }
    }
    for update in updates {
        let name = update.to.strip_prefix("refs/heads/").unwrap_or(update.to);
        let name = if plain(name) { name } else { "ref" }.to_owned();
        if none(update.new) {
            return Ok(Some(Hit::Deletes(name)));
        }
        if overwrites(root, update, until)? {
            return Ok(Some(Hit::Overwrites(name)));
        }
    }
    Ok(None)
}

/// Each remote the push reaches with its default branch: the one it names, or
/// each that has its URL, once logins are left out, when that one has none.
fn defaults(
    root: &Path,
    remote: &str,
    url: &str,
    until: Instant,
) -> Result<Vec<(String, String)>, Error> {
    if remote != url
        && let Some(onto) = default_branch(root, remote, until)?
    {
        return Ok(vec![(remote.to_owned(), onto)]);
    }
    let listed = git(root, &["remote", "-v"], until)?.unwrap_or_default();
    let same = |line: &str| {
        let (name, rest) = line.split_once('\t')?;
        let pushed = rest.strip_suffix(" (push)")?;
        (anonymous(pushed) == anonymous(url)).then(|| name.to_owned())
    };
    let mut found = Vec::new();
    for name in listed.lines().filter_map(same) {
        if let Some(onto) = default_branch(root, &name, until)? {
            found.push((name, onto));
        }
    }
    Ok(found)
}

/// The branch `refs/remotes/REMOTE/HEAD` names.
fn default_branch(root: &Path, remote: &str, until: Instant) -> Result<Option<String>, Error> {
    let head = format!("refs/remotes/{remote}/HEAD");
    let named = git(root, &["symbolic-ref", "--quiet", &head], until)?;
    let prefix = format!("refs/remotes/{remote}/");
    Ok(named.and_then(|named| named.strip_prefix(&prefix).map(str::to_owned)))
}

/// Whether the remote loses what it has: a tag that moves, or commits the
/// new ones do not hold. Commits that are not here count as lost.
fn overwrites(root: &Path, update: &Update, until: Instant) -> Result<bool, Error> {
    if none(update.old) || none(update.new) || update.old == update.new {
        return Ok(false);
    }
    if update.to.starts_with("refs/tags/") {
        return Ok(true);
    }
    let args = ["merge-base", "--is-ancestor", update.old, update.new];
    let (status, _) = crate::git::run_with_env(root, &args, &[], until, GIT_LIMIT)?;
    Ok(!status.success())
}

/// What would land: the local ref, the current branch's for `HEAD`, or the
/// commit when there is none. It stays fully qualified (`refs/heads/feat`),
/// since a tag of the same name comes first when Git resolves a short one and
/// would land other commits.
fn source(root: &Path, update: &Update, until: Instant) -> Result<Option<String>, Error> {
    if none(update.new) {
        return Ok(None);
    }
    let branch = match update.from {
        "HEAD" => git(root, &["symbolic-ref", "--quiet", "HEAD"], until)?,
        from => from.starts_with("refs/").then(|| from.to_owned()),
    };
    Ok(Some(branch.unwrap_or_else(|| update.new.to_owned())))
}

/// Whether the setting `key` is `value` for the repository at `root`.
fn is_set(root: &Path, key: &str, value: &str, until: Instant) -> bool {
    let read = git(root, &["config", "--get", key], until);
    read.is_ok_and(|read| read.as_deref() == Some(value))
}

/// Git's answer, `None` when it says no (exit 1); a failure otherwise.
fn git(root: &Path, args: &[&str], until: Instant) -> Result<Option<String>, Error> {
    let (status, bytes) = crate::git::run_with_env(root, args, &[], until, GIT_LIMIT)?;
    match status.code() {
        Some(0) => Ok(Some(String::from_utf8_lossy(&bytes).trim().to_owned())),
        Some(1) => Ok(None),
        _ => Err("Git could not read this repository or its remotes".into()),
    }
}

/// `url` as Git shows it after `To`: without a user or password.
fn anonymous(url: &str) -> String {
    if let Some((scheme, rest)) = url.split_once("://") {
        let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
        let host = host.rsplit_once('@').map_or(host, |(_, host)| host);
        let slash = if rest.contains('/') { "/" } else { "" };
        return format!("{scheme}://{host}{slash}{path}");
    }
    match url.split_once(':') {
        Some((host, path)) if !host.contains('/') => {
            let host = host.rsplit_once('@').map_or(host, |(_, host)| host);
            format!("{host}:{path}")
        }
        _ => url.to_owned(),
    }
}

/// `text` quoted for a POSIX shell.
fn quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

/// The shell hook's part: a push that gets round Git's hook is refused, and
/// so is any push while that hook is not there to judge it.
pub(crate) fn check(config: &Config, call: &ShellCall, deadline: Instant) -> Option<Reply> {
    if let Some(reply) = super::push_woken::check(call) {
        return Some(reply);
    }
    let found = crate::shell::push_text(&call.command);
    if !found.pushes && found.round.is_none() {
        return None;
    }
    let dir = call.cwd.as_deref().map_or(config.root.as_path(), Path::new);
    let why = match found.round {
        Some(why) => why.to_owned(),
        None if judges_pushes(dir, deadline) => return None,
        None => format!(
            "Git's check of a push is not set up here, so nothing would look at where this one goes. Run `{} git-hook install pre-push --apply` once, then push again",
            executable()
        ),
    };
    (!is_set(dir, DIRECT_SETTING, "direct", deadline)).then(|| {
        deny(
            refused(&why),
            "a push Git's hook would not judge, refused".into(),
        )
    })
}

pub(super) fn deny(reason: String, detail: String) -> Reply {
    Reply {
        message_output: Vec::new(),
        stdout: json!({
            "hookSpecificOutput": {
                "hookEventName": "PreToolUse",
                "permissionDecision": "deny",
                "permissionDecisionReason": reason,
            }
        })
        .to_string(),
        coverage: "denied_push",
        detail,
    }
}

fn refused(why: &str) -> String {
    format!("{PUSH_REFUSED} {why}.")
}

fn executable() -> String {
    std::env::current_exe()
        .map(|path| quote(&path.to_string_lossy()))
        .unwrap_or_else(|_| "langspan".into())
}

/// Whether an agent's push from `dir` is judged: Git lists the hook as one it
/// runs, or the repository has the file.
fn judges_pushes(dir: &Path, until: Instant) -> bool {
    let listed = crate::git::run_with_env(dir, &["hook", "list", "pre-push"], &[], until, 65536);
    let configured = listed.is_ok_and(|(status, out)| {
        status.success()
            && out
                .split(|byte| *byte == b'\n')
                .any(|name| name == b"langspan")
    });
    configured || calls_the_check(dir, until)
}

/// Whether the repository's own `pre-push` file runs the check, and the
/// setting that turns it off is not on.
fn calls_the_check(dir: &Path, until: Instant) -> bool {
    let read = |args: &[&str]| {
        let read = crate::git::run_with_env(dir, args, &[], until, 65536);
        read.map(|(_, out)| String::from_utf8_lossy(&out).trim().to_owned())
    };
    let file = read(&[
        "rev-parse",
        "--path-format=absolute",
        "--git-path",
        "hooks/pre-push",
    ]);
    file.is_ok_and(|file| {
        std::fs::read_to_string(file).is_ok_and(|text| text.contains("git-hook run pre-push"))
    }) && read(&["config", "--get", "hook.langspan.enabled"]).is_ok_and(|set| set != "false")
}

fn denied(
    (state_dir, workspace, root): (&Path, &str, &Path),
    hit: &ToDefault,
    deadline: Instant,
) -> String {
    let name =
        |text: &str, placeholder: &str| if plain(text) { text } else { placeholder }.to_owned();
    let onto = name(&hit.onto, "DEFAULT_BRANCH");
    let source = hit
        .source
        .as_deref()
        .map_or_else(|| "BRANCH".to_owned(), |source| name(source, "BRANCH"));
    let executable = executable();
    let remote = match hit.remote.as_str() {
        "origin" => String::new(),
        remote => format!(" --remote {}", name(remote, "REMOTE")),
    };
    let command = format!(
        "{executable} --state-dir {} land {} --onto {onto}{remote} --name CHECK {source} --apply --rebase --check-again -- TEST_COMMAND",
        quote(&state_dir.to_string_lossy()),
        quote(workspace),
    );
    let policy = match crate::git::output(
        root,
        &[
            "ls-tree",
            "HEAD",
            "--",
            crate::git::landing_policy::CONFIG_PATH,
        ],
        deadline,
        4096,
    ) {
        Ok(bytes) if bytes.is_empty() => None,
        Ok(_) => match crate::git::landing_policy::File::read(root, "HEAD", deadline) {
            Ok(policy) => Some(policy),
            Err(e) => return refused(&format!("unreadable landing policy: {e}")),
        },
        Err(e) => return refused(&format!("could not inspect the landing policy: {e}")),
    };
    if hit.source.is_none() {
        format!(
            "{PUSH_ROUTED} This push would delete {onto}, the default branch of the remote. LangSpan does not delete it; ask the owner."
        )
    } else if let Some(policy) = policy.filter(|p| p.remote() == hit.remote && p.onto != hit.onto) {
        format!(
            "{PUSH_ROUTED} Run `langspan land COMMIT...` on {} with your commits oldest first. A change reaches {onto} from there through a pull request.",
            name(&policy.onto, "INTEGRATION_BRANCH")
        )
    } else {
        let force = if hit.force {
            " This push forces; landing never does, so a forced push to the default branch is never made for an agent."
        } else {
            ""
        };
        let others = if hit.others {
            " This push updates other refs too: push the other branches by name."
        } else {
            ""
        };
        format!(
            "{PUSH_ROUTED} {onto} is the default branch of the remote, and a push to it goes through landing: it fetches {onto}, rebases your commits onto it, runs the check on that exact combined tree and pushes only when it passes. A failing check pushes nothing and says why.{force}{others} Run `{command}`, with CHECK a name for the check and TEST_COMMAND the project's test command (MCP: langspan_integrate_check, then langspan_land, both with rebase). Push other branches with `git push` as before."
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_is_read_from_its_end_as_the_local_name_may_hold_spaces() {
        let read = update("main@{1 day ago} 12 refs/heads/main 34").unwrap();
        let expected = Update {
            from: "main@{1 day ago}",
            new: "12",
            to: "refs/heads/main",
            old: "34",
        };
        assert_eq!(read, expected);
        assert_eq!(update("refs/heads/main 12 34"), None);
        assert!(none("0000") && !none("0001"));
    }

    #[test]
    fn a_url_is_compared_without_its_user() {
        for (url, shown) in [
            ("https://u:p@h.example/r.git", "https://h.example/r.git"),
            ("ssh://git@h.example:22/r", "ssh://h.example:22/r"),
            ("git@h.example:o/r.git", "h.example:o/r.git"),
            ("../o@x/r.git", "../o@x/r.git"),
        ] {
            assert_eq!(anonymous(url), shown);
        }
    }
}
