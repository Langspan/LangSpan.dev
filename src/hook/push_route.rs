//! An agent's push to the default branch is routed to `langspan land`
//! ([ADR 0007](../../docs/adr/0007-check-evidence-integration-and-landing.md#routing-an-agents-push)).
//! Git's `pre-push` hook judges each push by the refs Git is about to update
//! (`pre_push`); the shell hook reads a command's text only for what gets
//! round that hook, and refuses a push while the hook is missing (`check`).

use super::{Config, Reply, ShellCall};
use crate::{
    Error,
    ownership::worktree::push_hook::{self as setup, PushFile},
    shell::PushText,
};
use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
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
/// How long Git waits for the answer to a push at most.
const LIMIT: Duration = Duration::from_secs(5);

fn limit() -> Duration {
    crate::text::test_setting::at_most("LANGSPAN_TEST_PUSH_CHECK_MS", LIMIT)
}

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
pub(super) struct Update<'a> {
    from: &'a str,
    pub(super) new: &'a str,
    pub(super) to: &'a str,
    pub(super) old: &'a str,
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
pub(super) fn none(commit: &str) -> bool {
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
/// `from` says which hook asks. All but the entry in the settings leave the push
/// to that one where the Git that runs them runs both.
/// `refs` reads what Git gives the hook. An agent's push with no answer in
/// `LIMIT` is refused; a person's goes out, and Git says that it was not checked.
pub fn pre_push(
    state_dir: &Path,
    root: &Path,
    (remote, url): (&str, &str),
    from: &str,
    refs: impl FnOnce() -> std::io::Result<String> + Send + 'static,
) -> Result<Option<String>, Error> {
    let (state_dir, root) = (state_dir.to_owned(), root.to_owned());
    let (remote, url, from) = (remote.to_owned(), url.to_owned(), from.to_owned());
    let by_agent = Arc::new(AtomicBool::new(crate::process::marked()));
    let (known, (answer, answered)) = (by_agent.clone(), mpsc::channel());
    std::thread::spawn(move || {
        let marked = known.load(Ordering::Relaxed).then_some(true);
        let Some(agent) = marked.or_else(crate::process::started_by_agent) else {
            return;
        };
        known.store(agent, Ordering::Relaxed);
        let twice =
            || from != setup::ENTRY && setup::runs_the_entry(&root, Instant::now() + limit());
        let judged = (agent && !twice()).then(|| match refs() {
            Ok(refs) if refs.is_empty() && from.is_empty() => Some(list_lost(&state_dir, &root)),
            Ok(refs) => judge(&state_dir, &root, (&remote, &url), &refs),
            Err(error) => Some(refused(&format!(
                "Git's list of refs was not read: {error}"
            ))),
        });
        let _ = answer.send(judged.flatten().map(for_a_person_too));
    });
    match answered.recv_timeout(limit()) {
        Ok(judged) => Ok(judged),
        Err(_) if by_agent.load(Ordering::Relaxed) => Ok(Some(refused(
            "the check of this push took longer than 5 seconds; push again, and fewer branches at a time",
        ))),
        Err(_) => Err("no answer within 5 seconds, or the programs above it cannot be read".into()),
    }
}

/// A hook of the person's own calls the check after it read Git's list.
fn list_lost(state_dir: &Path, root: &Path) -> String {
    let place = crate::git::hook_place(root, "pre-push", Instant::now() + limit());
    let place = place.ok().flatten().map(|(path, _)| path);
    let program = std::env::current_exe().unwrap_or_else(|_| "langspan".into());
    format!(
        "{PUSH_REFUSED} Git's list of what is pushed was read before LangSpan's check could see it. In {}, replace the line with `git-hook run pre-push` by these, and put them right after the `#!` line:\n{}",
        place
            .unwrap_or_else(|| "the pre-push hook".into())
            .display(),
        setup::lines_to_add(&program, state_dir)
    )
}

/// A person's program that an agent started carries the agent's marker.
fn for_a_person_too(reason: String) -> String {
    if crate::process::marked() {
        reason + " (A person: push from a terminal.)"
    } else {
        reason
    }
}

fn judge(state_dir: &Path, root: &Path, (remote, url): (&str, &str), refs: &str) -> Option<String> {
    let until = Instant::now() + limit();
    let pushed_to = root.join(url.strip_prefix("file://").unwrap_or(url));
    if kept_in_temporary_files(root, until) && kept_in_temporary_files(&pushed_to, until) {
        return None;
    }
    let settings = settings(root, remote, until);
    if settings.as_ref().is_ok_and(|settings| settings.passes) {
        return None;
    }
    let judged = match settings {
        Ok(settings) if settings.mirror => {
            return Some(refused(&format!(
                "Ask the owner to push it: `remote.{}.mirror` is set, so this push deletes every branch the remote has and this repository does not",
                if plain(remote) { remote } else { "REMOTE" }
            )));
        }
        Ok(_) => refs
            .lines()
            .filter(|line| !line.is_empty())
            .map(update)
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| Error::from("Git gave the hook a line LangSpan cannot read"))
            .and_then(|updates| hit(root, remote, url, &updates, until)),
        Err(error) => Err(error),
    };
    Some(match judged {
        Ok(None) => return None,
        Ok(Some(Hit::Default(hit))) => {
            let named = crate::hook_workspace::resolve_swarm_workspace_at(state_dir, root);
            let workspace = named.map_or_else(|_| "WORKSPACE".into(), |named| named.workspace_id);
            denied((state_dir, &workspace, root), &hit, until)
        }
        Ok(Some(Hit::Deletes(name))) => refused(&format!(
            "Ask the owner to delete {name} on the remote: this push deletes it, and others may still use it"
        )),
        Ok(Some(Hit::Overwrites(name))) => refused(&format!(
            "Run `git fetch`, rebase or merge onto the remote's {name} and push without a force; ask the owner when it must be overwritten. It has commits this push would drop, or that were never fetched here"
        )),
        Err(why) => refused(&format!("LangSpan could not check where it goes: {why}")),
    })
}

fn kept_in_temporary_files(repository: &Path, until: Instant) -> bool {
    let temporary = |path: &Path| {
        path.canonicalize().is_ok_and(|path| {
            [std::env::temp_dir(), "/tmp".into()]
                .iter()
                .any(|dir| dir.canonicalize().is_ok_and(|dir| path.starts_with(dir)))
        })
    };
    let common = ["rev-parse", "--path-format=absolute", "--git-common-dir"];
    temporary(repository)
        && git(repository, &common, until)
            .is_ok_and(|dir| dir.is_some_and(|dir| temporary(Path::new(&dir))))
}

/// The first reason in `updates`; one for the default branch comes first.
fn hit(
    root: &Path,
    remote: &str,
    url: &str,
    updates: &[Update],
    until: Instant,
) -> Result<Option<Hit>, Error> {
    if updates.is_empty() {
        return Ok(None);
    }
    let mut known = defaults(root, remote, url, until)?;
    if known.is_empty() {
        let usual = |update: &&Update| {
            matches!(update.to, "refs/heads/main" | "refs/heads/master") && !none(update.old)
        };
        let usual = updates.iter().find(usual);
        let onto = usual.and_then(|update| update.to.strip_prefix("refs/heads/"));
        known.extend(onto.map(|onto| (remote.to_owned(), onto.to_owned())));
    }
    for (name, onto) in known {
        let target = format!("refs/heads/{onto}");
        if let Some(update) = updates.iter().find(|update| update.to == target) {
            return Ok(Some(Hit::Default(ToDefault {
                remote: name,
                onto,
                source: source(root, update, until)?,
                force: super::push_history::loses(root, update, until)?,
                others: updates.len() > 1,
            })));
        }
    }
    let shown = |update: &Update| {
        let name = update.to.strip_prefix("refs/heads/").unwrap_or(update.to);
        if plain(name) { name } else { "ref" }.to_owned()
    };
    if let Some(gone) = updates.iter().find(|update| none(update.new)) {
        return Ok(Some(Hit::Deletes(shown(gone))));
    }
    if let Some(lost) = super::push_history::first_lost(root, updates, until)? {
        return Ok(Some(Hit::Overwrites(shown(lost))));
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

/// What the repository's settings say about a push to `remote`.
struct Settings {
    /// The owner allows direct pushes, or turned the check off.
    passes: bool,
    mirror: bool,
}

fn settings(root: &Path, remote: &str, until: Instant) -> Result<Settings, Error> {
    let names = r"^(langspan\.defaultbranchpush|hook\.langspan\.enabled|remote\..*\.mirror)$";
    let read = git(root, &["config", "--null", "--get-regexp", names], until)?;
    let mirror = format!("remote.{remote}.mirror");
    let mut found = Settings {
        passes: false,
        mirror: false,
    };
    let (mut direct, mut off) = (false, false);
    for entry in read.as_deref().unwrap_or_default().split_terminator('\0') {
        let (key, value) = entry.split_once('\n').unwrap_or((entry, "true"));
        if key == mirror {
            let value = value.to_ascii_lowercase();
            found.mirror = !matches!(value.as_str(), "" | "false" | "no" | "off" | "0");
        } else if key == "hook.langspan.enabled" {
            off = value == "false";
        } else if key == "langspan.defaultbranchpush" {
            direct = value == "direct";
        }
    }
    found.passes = direct || off;
    Ok(found)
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
    let found = crate::shell::push_text(&call.command);
    if !found.pushes && found.round.is_none() {
        return None;
    }
    let dir = call.cwd.as_deref().map_or(config.root.as_path(), Path::new);
    let why = match found.round {
        Some(why) => why.to_owned(),
        None => unjudged((dir, &config.state_dir), &found, deadline)?,
    };
    (!is_set(dir, DIRECT_SETTING, "direct", deadline)).then(|| not_judged(&why))
}

pub(super) fn not_judged(why: &str) -> Reply {
    let (next, because) = why.split_once(". ").unwrap_or((why, ""));
    Reply::deny(
        "denied_push",
        (&refused(next), because),
        "a push Git's hook would not judge, refused",
    )
}

fn refused(why: &str) -> String {
    format!("{PUSH_REFUSED} {why}.")
}

fn executable() -> String {
    std::env::current_exe()
        .map(|path| quote(&path.to_string_lossy()))
        .unwrap_or_else(|_| "langspan".into())
}

/// Why no hook would judge the push of a line run in `dir`, and what to do.
/// Every Git runs a hook file, and only Git 2.54 or later the one in the
/// settings. So that one counts alone only where the Git that will run is
/// certain, or where the repository has a hook of its own.
fn unjudged((dir, state_dir): (&Path, &Path), found: &PushText, until: Instant) -> Option<String> {
    let mut at = Some(dir.to_owned());
    let mut dirs = vec![at.clone()];
    for next in &found.dirs {
        at = at.zip(next.as_ref()).map(|(at, next)| at.join(next));
        dirs.push(at.clone());
    }
    let entry = std::cell::OnceCell::new();
    dirs.into_iter().find_map(|at| {
        let known = at.filter(|at| at.is_dir());
        if known.as_deref().is_some_and(|at| turned_off(at, until)) {
            return Some("Remove the setting `hook.langspan.enabled`, then push again. It turns Git's check of a push off here; `git config --show-origin hook.langspan.enabled` shows the file it is in.".into());
        }
        let file = known.as_deref().map(|at| setup::push_file(at, until));
        let written = |at: &Path| setup::complete(at, state_dir, until);
        let entry = || *entry.get_or_init(|| !found.other_git && setup::runs_the_entry(dir, until));
        let judged = match file {
            Some(PushFile::Ours | PushFile::NoRepository) => true,
            Some(PushFile::Theirs) | None => entry(),
            Some(PushFile::Missing) => {
                entry() && crate::git::only_one() || known.as_deref().is_some_and(written)
            }
        };
        let command = |at: &Path| {
            let root = match at == dir {
                true => String::new(),
                false => format!(" --root {}", quote(&at.to_string_lossy())),
            };
            format!("`{} git-hook install pre-push{root} --apply`", executable())
        };
        (!judged).then(|| match (known, file) {
            (Some(at), Some(PushFile::Theirs)) if !found.other_git => format!(
                "Run this command once and do what it says, then push again. {} sets up Git's check of a push, which is not here beside this repository's own hook.",
                command(&at)
            ),
            (Some(at), Some(PushFile::Missing)) => format!(
                "Run this command once, then push again. {} sets up Git's check of a push, which is not here, so nothing would look at where this one goes.",
                command(&at)
            ),
            (Some(_), _) => "Call `git` with `PATH` as it is. This line may run another Git (`PATH=`, `command -p`, `xcrun` or a path), which skips the check of a push here.".to_owned(),
            (None, _) => "Run `git push` in its directory as a command of its own. That directory is not there yet or not in the text, so the check of a push cannot be looked up.".to_owned(),
        })
    })
}

/// Whether a setting at `dir` keeps Git from running the check.
fn turned_off(dir: &Path, until: Instant) -> bool {
    let asked = ["config", "--type=bool", "--get", "hook.langspan.enabled"];
    git(dir, &asked, until).is_ok_and(|on| on.as_deref() == Some("false"))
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
            "{PUSH_ROUTED} Ask the owner. This push would delete {onto}, the default branch of the remote, and LangSpan does not delete it."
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
            "{PUSH_ROUTED} Run `{command}`, with CHECK a name for the check and TEST_COMMAND the project's test command (MCP: langspan_integrate_check, then langspan_land, both with rebase). {onto} is the default branch of the remote, and a push to it goes through landing: it fetches {onto}, rebases your commits onto it, runs the check on that exact combined tree and pushes only when it passes. A failing check pushes nothing and says why.{force}{others} Push other branches with `git push` as before."
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn git_waits_five_seconds_for_an_answer_at_most() {
        assert_eq!(LIMIT, Duration::from_secs(5));
    }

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
