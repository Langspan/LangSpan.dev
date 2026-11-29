//! The Git figures. A merged change is a first-parent commit of the branch,
//! at its committer time, as `langspan tokens` counts it. A release is a tag
//! on that first-parent line, at the tag's own time. A change's lead time
//! runs from its landing (that committer time) to the first release that
//! contains it (issue #743). A change waits while no release contains it. A
//! change's subject is repository text: it is only matched against the
//! Conventional Commits types, and never kept or shown.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    time::{Duration, Instant},
};

use serde_json::{Value, json};

use super::policy;
use super::windows::{HOUR_MS, Span, hours, median, minute};
use crate::{Error, git};

const GIT_LIMIT: usize = 16 << 20;
const GIT_TIMEOUT: Duration = Duration::from_secs(20);
/// What `commits` reads.
const LOG_FORMAT: &str = "--format=%H %at %ct %P%x00%s%x00%T";
/// The Git configuration key naming the branch changes land on before
/// `--onto`, such as `origin/trunk`; unset, they land on `--onto` itself.
pub(super) const SETTING: &str = "langspan.dashboardLanded";

/// The branch `SETTING` names in `root`, if it names one.
pub(super) fn landing_branch(root: &Path) -> Result<Option<String>, Error> {
    let deadline = Instant::now() + Duration::from_secs(5);
    let args = ["config", "--get", SETTING];
    let (status, value) = git::run_with_env(root, &args, &[], deadline, 1024)?;
    match status.code() {
        Some(0) => Ok(Some(String::from_utf8_lossy(&value).trim().to_owned())),
        Some(1) => Ok(None),
        _ => Err(format!(
            "cannot read {SETTING} in {}; check it with git config --get {SETTING}",
            root.display()
        )
        .into()),
    }
}
/// A tag name is repository text: shown as data, and never longer than this.
const TAG_CHARS: usize = 100;

#[derive(Debug, PartialEq, Eq)]
struct Commit {
    parents: Vec<String>,
    committer_ms: u64,
    /// `feat` or `fix`, from the subject's Conventional Commits type.
    kind: Option<&'static str>,
    /// What a squash of it carries: its tree, where Git gave it.
    tree: Option<String>,
}

#[derive(Debug, PartialEq, Eq)]
struct Change {
    at: u64,
    kind: Option<&'static str>,
    /// The first release's time.
    release: Option<u64>,
    /// When it first reached the release branch: its own time there, or for
    /// a landing the first release-branch commit that carries its tree.
    promoted: Option<u64>,
    /// Whether it is a commit of the release branch's own line: no
    /// promotion carried it, such as a landing from before the landing
    /// branch began.
    direct: bool,
}

#[derive(Debug, Default)]
pub(super) struct History {
    changes: Vec<Change>,
    /// Newest first.
    releases: Vec<(String, u64)>,
    /// Whether the changes are a landing branch's, promoted in batches.
    landed: bool,
}

/// The types the mix of landed work counts; any other type, or none, is "other".
pub(super) const TYPES: [&str; 7] = ["feat", "fix", "test", "docs", "refactor", "chore", "ci"];

/// A type of `TYPES` when `subject` starts with it and `:`, `(` or `!`.
pub(super) fn kind(subject: &str) -> Option<&'static str> {
    TYPES.into_iter().find(|kind| {
        (subject.strip_prefix(kind)).is_some_and(|rest| rest.starts_with([':', '(', '!']))
    })
}

/// `git log --format=%H %at %ct %P%x00%s%x00%T` output, by commit ID.
fn commits(log: &str) -> Result<BTreeMap<String, Commit>, Error> {
    let mut found = BTreeMap::new();
    for line in log.lines() {
        let (head, rest) = line.split_once('\0').unwrap_or((line, ""));
        let (subject, tree) = rest
            .rsplit_once('\0')
            .map_or((rest, None), |(s, t)| (s, Some(t)));
        let mut words = head.split(' ');
        let (Some(id), Some(author), Some(committer)) = (words.next(), words.next(), words.next())
        else {
            return Err(format!("Git's log had an unreadable line: {line:?}").into());
        };
        let ms = |text: &str| text.parse::<u64>().map(|s| s.saturating_mul(1000));
        ms(author).map_err(|_| "Git's log had a commit without an author time")?;
        let commit = Commit {
            parents: words
                .filter(|word| !word.is_empty())
                .map(str::to_owned)
                .collect(),
            committer_ms: ms(committer)
                .map_err(|_| "Git's log had a commit without a committer time")?,
            kind: kind(subject),
            tree: tree.map(str::to_owned),
        };
        found.insert(id.to_owned(), commit);
    }
    Ok(found)
}

/// `git for-each-ref` output of `%(creatordate:unix)`, the tag's object,
/// the commit it peels to (empty for a lightweight tag) and its name, NUL
/// between fields: each tag's name, time and commit.
fn tags(refs: &str) -> Vec<(String, u64, String)> {
    let read = |line: &str| {
        let mut fields = line.split('\0');
        let at: u64 = fields.next()?.parse().ok()?;
        let (object, peeled) = (fields.next()?, fields.next()?);
        let name: String = fields.next()?.chars().take(TAG_CHARS).collect();
        let commit = if peeled.is_empty() { object } else { peeled };
        Some((name, at.saturating_mul(1000), commit.to_owned()))
    };
    refs.lines().filter_map(read).collect()
}

/// The last release before `since_ms`: the commit nearest the tip of `line`
/// (`git rev-list --first-parent` output) that a tag made before then names,
/// and older than every commit of `line` a tag made since then names. A
/// change it contains was released before `since_ms`, so nothing it reaches
/// is needed for a later release; a later tag on it or behind it would be
/// left out with it.
fn previous(since_ms: u64, tagged: &[(String, u64, String)], line: &str) -> Option<String> {
    let before: BTreeSet<&str> = (tagged.iter())
        .filter(|(_, at, _)| *at < since_ms)
        .map(|(_, _, commit)| commit.as_str())
        .collect();
    let on_line: BTreeSet<&str> = line.lines().collect();
    let mut newer: BTreeSet<&str> = (tagged.iter())
        .filter(|(_, at, commit)| *at >= since_ms && on_line.contains(commit.as_str()))
        .map(|(_, _, commit)| commit.as_str())
        .collect();
    let found = line.lines().find(|id| {
        let bound = before.contains(id) && newer.is_empty();
        newer.remove(id);
        bound
    })?;
    found
        .bytes()
        .all(|b| b.is_ascii_hexdigit())
        .then(|| found.to_owned())
}

/// Each change on the first-parent `line` (`git rev-list --first-parent`
/// output, tip first) that `all` holds, with its release and lead time. The
/// line comes from Git, not from following parents in `all`: a time filter
/// can leave out a first-parent commit and keep its newer ancestors.
///
/// With a `landing` branch (its log and first-parent line), the changes
/// are its landings instead, each released by the first release of an
/// onto change whose tree is that of the landing or a newer one: a squash
/// of the landing branch carries its tree. A merge that brings an onto
/// commit into the landing branch is no landing.
fn history(
    line: &str,
    all: &BTreeMap<String, Commit>,
    tagged: &[(String, u64, String)],
    landing: Option<(&str, &BTreeMap<String, Commit>)>,
) -> History {
    let onto: BTreeSet<&str> = line.lines().collect();
    let line = held(line, all);
    let on_line: BTreeSet<&str> = line.iter().map(|(id, _)| id.as_str()).collect();
    let mut releases: Vec<(String, u64)> = (tagged.iter())
        .filter(|(_, _, commit)| on_line.contains(commit.as_str()))
        .map(|(name, at, _)| (name.clone(), *at))
        .collect();
    releases.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let tag_at: BTreeMap<&str, u64> = (tagged.iter())
        .filter(|(_, _, commit)| on_line.contains(commit.as_str()))
        .fold(BTreeMap::new(), |mut first, (_, at, commit)| {
            let entry = first.entry(commit.as_str()).or_insert(*at);
            *entry = (*entry).min(*at);
            first
        });
    let own = |_: &str, commit: &Commit| Some(commit.committer_ms);
    let tagged_at = |id: &str, _: &Commit| tag_at.get(id).copied();
    let mut changes = walk(&line, tagged_at, own, |_| false, |_| true);
    if let Some((landing, landed)) = landing {
        // Every onto commit is a change, so the two line up.
        let (mut released, mut promoted) = (BTreeMap::new(), BTreeMap::new());
        for ((_, commit), change) in line.iter().zip(&changes) {
            let Some(tree) = commit.tree.as_deref() else {
                continue;
            };
            let found = [
                (&mut released, change.release),
                (&mut promoted, change.promoted),
            ];
            for (by_tree, at) in found {
                if let Some(at) = at {
                    let entry: &mut u64 = by_tree.entry(tree).or_insert(at);
                    *entry = (*entry).min(at);
                }
            }
        }
        let carried = |by_tree: &BTreeMap<&str, u64>, commit: &Commit| {
            (commit.tree.as_deref()).and_then(|tree| by_tree.get(tree).copied())
        };
        let merges_onto = |commit: &Commit| {
            (commit.parents.get(1)).is_some_and(|parent| onto.contains(parent.as_str()))
        };
        changes = walk(
            &held(landing, landed),
            |_, commit| carried(&released, commit),
            |_, commit| carried(&promoted, commit),
            merges_onto,
            |id| onto.contains(id),
        );
    }
    let landed = landing.is_some();
    History {
        changes,
        releases,
        landed,
    }
}

/// The commits of the first-parent `line`, tip first, that `all` holds.
fn held<'a>(line: &str, all: &'a BTreeMap<String, Commit>) -> Vec<(&'a String, &'a Commit)> {
    (line.lines())
        .filter_map(|id| all.get_key_value(id))
        .collect()
}

/// Each change on `line` (tip first) but those `skip` leaves out, with its
/// release and its promotion: the earliest time `released` or `promoted`
/// gives it or a newer commit on the line, which contains it, and whether
/// `direct` finds it on the release branch's own line.
fn walk(
    line: &[(&String, &Commit)],
    released: impl Fn(&str, &Commit) -> Option<u64>,
    promoted: impl Fn(&str, &Commit) -> Option<u64>,
    skip: impl Fn(&Commit) -> bool,
    direct: impl Fn(&str) -> bool,
) -> Vec<Change> {
    let earliest = |seen: Option<u64>, at: Option<u64>| match (seen, at) {
        (Some(seen), Some(at)) => Some(seen.min(at)),
        (seen, at) => seen.or(at),
    };
    let (mut release, mut promotion) = (None, None);
    let mut changes = Vec::new();
    for (id, commit) in line {
        release = earliest(release, released(id, commit));
        promotion = earliest(promotion, promoted(id, commit));
        if !skip(commit) {
            changes.push(Change {
                at: commit.committer_ms,
                kind: commit.kind,
                release,
                promoted: promotion,
                direct: direct(id),
            });
        }
    }
    changes
}

impl History {
    /// Read `onto`'s history in `root` and its tags: back to `since_ms`
    /// while no tag is that new, and otherwise all of it after the last
    /// release before `since_ms`, which a release since then and its lead
    /// times need.
    /// With `landed`, its first-parent changes since `since_ms` are the
    /// changes instead.
    pub(super) fn read(
        root: &Path,
        onto: &str,
        landed: Option<&str>,
        since_ms: u64,
    ) -> Result<Self, Error> {
        if onto.is_empty() || onto.starts_with('-') {
            return Err(format!("--onto {onto:?} is not a branch name").into());
        }
        if let Some(landed) = landed.filter(|b| b.is_empty() || b.starts_with('-')) {
            return Err(format!("{SETTING} {landed:?} is not a branch name").into());
        }
        let deadline = Instant::now() + GIT_TIMEOUT;
        let fail = |error: git::GitError| {
            format!(
                "cannot read the history of {onto} in {}: {error}; check that --onto names a branch there and --root the repository",
                root.display()
            )
        };
        let format =
            "--format=%(creatordate:unix)%00%(objectname)%00%(*objectname)%00%(refname:strip=2)";
        let refs = git::output(
            root,
            &["for-each-ref", format, "refs/tags"],
            deadline,
            GIT_LIMIT,
        )
        .map_err(fail)?;
        let refs = String::from_utf8_lossy(&refs);
        let tagged = tags(&refs);
        let args = ["rev-list", "--first-parent", "--end-of-options", onto, "--"];
        let line = git::output(root, &args, deadline, GIT_LIMIT).map_err(fail)?;
        let line = String::from_utf8_lossy(&line);
        let (mut since, mut after) = (
            Some(format!("--since-as-filter=@{}", since_ms / 1000)),
            None,
        );
        if tagged.iter().any(|(_, at, _)| *at >= since_ms) {
            since = None;
            after = previous(since_ms, &tagged, &line).map(|commit| format!("^{commit}"));
        }
        let mut args = vec!["log", "--topo-order", LOG_FORMAT];
        args.extend(since.as_deref());
        args.extend(["--end-of-options", onto]);
        args.extend(after.as_deref());
        args.push("--");
        let log = git::output(root, &args, deadline, GIT_LIMIT).map_err(fail)?;
        let text = |bytes: Vec<u8>| String::from_utf8_lossy(&bytes).into_owned();
        let mut landing = None;
        if let Some(landed) = landed {
            let args = [
                "rev-list",
                "--first-parent",
                "--end-of-options",
                landed,
                "--",
            ];
            let fail = |error: git::GitError| {
                format!(
                    "cannot read the history of {landed} in {}: {error}; check that {SETTING} names a branch there",
                    root.display()
                )
            };
            let line = git::output(root, &args, deadline, GIT_LIMIT).map_err(fail)?;
            let since = format!("--since-as-filter=@{}", since_ms / 1000);
            let args = [
                "log",
                "--topo-order",
                LOG_FORMAT,
                &since,
                "--end-of-options",
                landed,
                "--",
            ];
            let log = git::output(root, &args, deadline, GIT_LIMIT).map_err(fail)?;
            landing = Some((text(log), text(line)));
        }
        let landing = (landing.as_ref()).map(|(log, line)| (log.as_str(), line.as_str()));
        Self::parse(&text(log), &line, &refs, landing)
    }

    /// The history from `log`, the first-parent `line` and `refs`, and the
    /// landing branch's log and line, the outputs `read` asks Git for.
    pub(super) fn parse(
        log: &str,
        line: &str,
        refs: &str,
        landing: Option<(&str, &str)>,
    ) -> Result<Self, Error> {
        let landed = landing.map(|(log, _)| commits(log)).transpose()?;
        let landing = landing
            .zip(landed.as_ref())
            .map(|((_, line), all)| (line, all));
        Ok(history(line, &commits(log)?, &tags(refs), landing))
    }

    pub(super) fn merged(&self, span: Span) -> u64 {
        self.changes.iter().filter(|c| span.holds(c.at)).count() as u64
    }

    pub(super) fn figures(&self, span: Span) -> Value {
        let leads = (self.changes.iter()).filter_map(|change| {
            let release = change.release.filter(|at| span.holds(*at))?;
            Some(release.saturating_sub(change.at))
        });
        let merged = self.merged(span);
        let of = |kind| {
            let changes = self.changes.iter().filter(|c| span.holds(c.at));
            changes.filter(|c| c.kind == Some(kind)).count() as u64
        };
        json!({
            "merged": merged,
            "feat": of("feat"),
            "fix": of("fix"),
            // The share of merged changes that are fixes, in percent.
            "rework": (merged > 0).then(|| (of("fix") * 200 + merged) / (2 * merged)),
            "deploys": self.releases.iter().filter(|(_, at)| span.holds(*at)).count(),
            "lead_h": median(leads.collect()).map(hours),
        })
    }

    /// What kind of work landed in the last 24 hours and 7 days before
    /// `now_ms`: each type's count and its share of the landings, in percent.
    pub(super) fn mix(&self, now_ms: u64) -> Value {
        let of = |back_ms: u64| {
            let span = Span {
                from: now_ms.saturating_sub(back_ms),
                to: now_ms.saturating_add(1),
            };
            let held: Vec<_> = self.changes.iter().filter(|c| span.holds(c.at)).collect();
            let total = held.len() as u64;
            let entry = |count: u64| {
                let share = (total > 0).then(|| (count * 200 + total) / (2 * total));
                json!({"count": count, "share": share})
            };
            let mut types = serde_json::Map::new();
            for name in TYPES.iter().map(|t| Some(*t)).chain([None]) {
                let count = held.iter().filter(|c| c.kind == name).count() as u64;
                types.insert(name.unwrap_or("other").to_owned(), entry(count));
            }
            // The classes of the work-mix policy (issue #741).
            let mut classes = serde_json::Map::new();
            for name in policy::CLASSES.iter().map(|c| Some(*c)).chain([None]) {
                let count = held
                    .iter()
                    .filter(|c| policy::class(c.kind) == name)
                    .count();
                let key = name.unwrap_or("unclassified").to_owned();
                classes.insert(key, entry(count as u64));
            }
            json!({"total": total, "types": types, "classes": classes})
        };
        json!({"last_24h": of(24 * HOUR_MS), "last_7d": of(7 * 24 * HOUR_MS)})
    }

    /// The releases since `from`, newest first, each with the changes it
    /// was the first to contain, by work-mix class. Two tags at one time
    /// share those changes; the first named holds them.
    pub(super) fn releases(&self, from: u64) -> Value {
        let mut seen = BTreeSet::new();
        let shown = self.releases.iter().filter(|(_, at)| *at >= from);
        shown
            .map(|(tag, at)| {
                let first = seen.insert(*at);
                let held = self
                    .changes
                    .iter()
                    .filter(|c| first && c.release == Some(*at));
                let mut out = classes(held);
                out.insert("tag".into(), tag.as_str().into());
                out.insert("t".into(), minute(*at).into());
                Value::Object(out)
            })
            .collect()
    }

    /// The changes no release contains yet, by class: how many, how many of
    /// them reached the release branch, and when the oldest landed.
    pub(super) fn waiting(&self) -> Value {
        let waiting = || self.changes.iter().filter(|c| c.release.is_none());
        let mut out = classes(waiting());
        let promoted = waiting().filter(|c| c.promoted.is_some()).count();
        out.insert("promoted".into(), promoted.into());
        let oldest = waiting().map(|c| c.at).min().map(minute);
        out.insert("oldest".into(), json!(oldest));
        Value::Object(out)
    }

    /// For landings, each promotion since `from`, newest first: its time and
    /// how many landings it was the first to carry. `null` when the changes
    /// are the release branch's own commits, which come one at a time.
    pub(super) fn promotions(&self, from: u64) -> Value {
        if !self.landed {
            return Value::Null;
        }
        let batches = self.batches();
        let shown = batches.range(from..).rev();
        let shown = shown.map(|(at, batch)| json!({"t": minute(*at), "batch": batch}));
        shown.collect()
    }

    /// The median landings per promotion since `from`, for landings.
    pub(super) fn batch(&self, from: u64) -> Option<u64> {
        let batches = self.batches();
        let sizes = batches.range(from..).map(|(_, batch)| *batch);
        self.landed.then(|| median(sizes.collect())).flatten()
    }

    /// How many landings each promotion was the first to carry, by its time.
    fn batches(&self) -> BTreeMap<u64, u64> {
        let mut batches: BTreeMap<u64, u64> = BTreeMap::new();
        let carried = self.changes.iter().filter(|c| !c.direct);
        for at in carried.filter_map(|c| c.promoted) {
            *batches.entry(at).or_default() += 1;
        }
        batches
    }
}

/// How many of `changes` are in each work-mix class, and in all.
fn classes<'a>(changes: impl Iterator<Item = &'a Change>) -> serde_json::Map<String, Value> {
    let held: Vec<Option<&str>> = changes.map(|c| policy::class(c.kind)).collect();
    let mut counts = serde_json::Map::new();
    for name in policy::CLASSES.iter().map(|c| Some(*c)).chain([None]) {
        let count = held.iter().filter(|class| **class == name).count();
        counts.insert(name.unwrap_or("unclassified").to_owned(), count.into());
    }
    counts.insert("total".into(), held.len().into());
    counts
}

#[cfg(test)]
mod tests {
    use super::*;

    const H: u64 = 3_600_000;

    /// `c` and `d` are a topic branch merged by `m`, its first commit two
    /// hours before; `s` is a squashed change. `v1` tags `m`, `v2` the tip,
    /// and `off` a commit beside the line, which is no release.
    const LOG: &str = "s 36000 36000 m\0fix(api): a fix\n\
                       m 18000 18000 a d\0Merge branch 'topic'\n\
                       d 10800 14400 c\0feat: on the topic branch\n\
                       c 7200 10800 a\0fixture\n\
                       x 3600 3600 a\0fix: beside the line\n\
                       a 0 0\0feat!: the first change\n";
    /// `LOG`'s first-parent line, as `git rev-list --first-parent` gives it.
    const LINE: &str = "s\nm\na\n";

    fn change(
        at: u64,
        kind: Option<&'static str>,
        release: Option<u64>,
        promoted: Option<u64>,
    ) -> Change {
        Change {
            at,
            kind,
            release,
            promoted,
            direct: true,
        }
    }

    /// A landing a promotion carried to the release branch.
    fn carried(
        at: u64,
        kind: Option<&'static str>,
        release: Option<u64>,
        promoted: Option<u64>,
    ) -> Change {
        let direct = false;
        Change {
            direct,
            ..change(at, kind, release, promoted)
        }
    }

    fn tagged() -> Vec<(String, u64, String)> {
        tags("21600\0t1\0m\0v1\n39600\0s\0\0v2\n50000\0x\0\0off\nnot a time\0\0\0bad\n")
    }

    #[test]
    fn the_mix_counts_each_type_in_both_windows_with_shares_of_the_landings() {
        let now = 10 * 24 * H;
        let at = |hours_ago: u64, kind| change(now - hours_ago * H, kind, None, None);
        let found = History {
            landed: false,
            changes: vec![
                at(1, Some("feat")),
                at(2, Some("fix")),
                at(3, Some("test")),
                at(30, Some("docs")),
                at(100, None),
                at(200, Some("feat")),
            ],
            releases: Vec::new(),
        };
        let mix = found.mix(now);
        let (day, week) = (&mix["last_24h"], &mix["last_7d"]);
        assert_eq!((&day["total"], &week["total"]), (&json!(3), &json!(5)));
        assert_eq!(day["types"]["feat"], json!({"count": 1, "share": 33}));
        assert_eq!(week["types"]["feat"], json!({"count": 1, "share": 20}));
        assert_eq!(week["types"]["docs"], json!({"count": 1, "share": 20}));
        assert_eq!(week["types"]["other"], json!({"count": 1, "share": 20}));
        assert_eq!(day["types"]["docs"], json!({"count": 0, "share": 0}));
        // feat is a feature, fix a bug, test and docs enablers, no type none.
        let classes = |window: &Value| {
            ["feature", "bug", "enabler", "unclassified"].map(|c| window["classes"][c].clone())
        };
        let entry = |count: u64, share: u64| json!({"count": count, "share": share});
        let want = [entry(1, 33), entry(1, 33), entry(1, 33), entry(0, 0)];
        assert_eq!(classes(day), want);
        let want = [entry(1, 20), entry(1, 20), entry(2, 40), entry(1, 20)];
        assert_eq!(classes(week), want);
        let empty = History::default().mix(now);
        assert_eq!(empty["last_24h"]["types"]["feat"]["share"], Value::Null);
    }

    #[test]
    fn changes_releases_and_lead_times_follow_the_first_parent_line() {
        let found = history(LINE, &commits(LOG).unwrap(), &tagged(), None);
        assert_eq!(
            found.changes,
            [
                change(36_000_000, Some("fix"), Some(39_600_000), Some(36_000_000)),
                change(18_000_000, None, Some(21_600_000), Some(18_000_000)),
                change(0, Some("feat"), Some(21_600_000), Some(0))
            ]
        );
        assert_eq!(
            found.releases,
            [("v2".to_owned(), 39_600_000), ("v1".to_owned(), 21_600_000)]
        );
        let span = Span {
            from: 0,
            to: 40_000_000,
        };
        // Lead times run from each landing: 1 h, 1 h and 6 h.
        assert_eq!(
            found.figures(span),
            json!({"merged": 3, "feat": 1, "fix": 1, "rework": 33, "deploys": 2, "lead_h": 1.0})
        );
        let later = Span {
            from: 30_000_000,
            to: 40_000_000,
        };
        assert_eq!(
            found.figures(later),
            json!({"merged": 1, "feat": 0, "fix": 1, "rework": 100, "deploys": 1, "lead_h": 1.0})
        );
        let v2 = json!({"tag": "v2", "t": "1970-01-01T11:00Z", "feature": 0, "bug": 1,
            "enabler": 0, "unclassified": 0, "total": 1});
        assert_eq!(found.releases(30_000_000), json!([v2]));
        let v1 = &found.releases(0)[1];
        assert_eq!(
            (&v1["feature"], &v1["unclassified"]),
            (&json!(1), &json!(1))
        );
        let waiting = found.waiting();
        assert_eq!(
            (&waiting["total"], &waiting["oldest"]),
            (&json!(0), &Value::Null)
        );
        assert_eq!(found.promotions(0), Value::Null, "no landing branch");
    }

    /// Two tags at one time, and a change after the last release: the first
    /// tag holds the changes they share, and the new change waits on the
    /// release branch itself.
    #[test]
    fn shared_tags_count_once_and_a_change_after_the_last_release_waits() {
        let log = "b 50000 50000 a\0feat: after\na 10000 10000\0fix: first\n";
        let refs = "20000\0a\0\0v1\n20000\0a\0\0v1-again\n";
        let found = History::parse(log, "b\na\n", refs, None).unwrap();
        let released = found.releases(0);
        let totals: Vec<_> = (released.as_array().unwrap().iter())
            .map(|r| (r["tag"].clone(), r["total"].clone(), r["bug"].clone()))
            .collect();
        assert_eq!(
            totals,
            [
                (json!("v1"), json!(1), json!(1)),
                (json!("v1-again"), json!(0), json!(0))
            ]
        );
        let waiting = found.waiting();
        let want = json!({"feature": 1, "bug": 0, "enabler": 0, "unclassified": 0,
            "total": 1, "promoted": 1, "oldest": minute(50_000_000)});
        assert_eq!(waiting, want);
    }

    /// Changes land on `trunk` one by one, and `s` on main squashes them up
    /// to `l2`, whose tree it carries; `v1` releases `s`. The landings are
    /// the changes, released by `v1` up to `l2`; `l3` is not released yet,
    /// and `mm`, which merges main back into trunk, is no landing.
    #[test]
    fn landings_are_the_changes_and_a_squash_s_tree_releases_them() {
        let main = "s 30000 30000 a\0Landed on trunk: 2 changes\0ts\n\
                    a 0 0\0start\0ta\n";
        let trunk = "mm 45000 45000 l3 s\0Merge main into trunk\0t4\n\
                     l3 40000 40000 l2\0feat: three\0t3\n\
                     l2 20000 20000 l1\0fix: two\0ts\n\
                     l1 10000 10000 a\0feat: one\0t1\n\
                     a 0 0\0start\0ta\n";
        let landing = Some((trunk, "mm\nl3\nl2\nl1\na\n"));
        let found = History::parse(main, "s\na\n", "50000\0s\0\0v1\n", landing).unwrap();
        let s = 1000;
        assert_eq!(
            found.changes,
            [
                carried(40_000 * s, Some("feat"), None, None),
                carried(20_000 * s, Some("fix"), Some(50_000 * s), Some(30_000 * s)),
                carried(10_000 * s, Some("feat"), Some(50_000 * s), Some(30_000 * s)),
                change(0, None, Some(50_000 * s), Some(0))
            ]
        );
        assert_eq!(found.releases, [("v1".to_owned(), 50_000 * s)]);
        // `s` carried `l1` and `l2` to main at once; `a` is main's own commit,
        // from before trunk began, so no promotion carried it.
        let batches = json!([{"t": minute(30_000 * s), "batch": 2}]);
        assert_eq!(found.promotions(0), batches);
        assert_eq!(found.promotions(30_000 * s + 1), json!([]));
        assert_eq!(
            (found.batch(0), found.batch(30_000 * s + 1)),
            (Some(2), None)
        );
        let own = History::parse("a 1 1\0feat: a\n", "a\n", "", None).unwrap();
        assert_eq!(own.batch(0), None, "a release branch's own commits");
        let waiting = found.waiting();
        assert_eq!(
            (
                &waiting["feature"],
                &waiting["promoted"],
                &waiting["oldest"]
            ),
            (&json!(1), &json!(0), &json!(minute(40_000 * s)))
        );
    }

    #[test]
    fn the_last_release_before_the_windows_is_the_nearest_on_the_line() {
        let tagged =
            tags("100\0bb\0\0old\n200\0cc\0\0older-on-line\n900\0aa\0\0new\n50\0ff\0\0beside\n");
        let line = "aa\ncc\nbb\n";
        assert_eq!(previous(500_000, &tagged, line).as_deref(), Some("cc"));
        assert_eq!(previous(150_000, &tagged, line).as_deref(), Some("bb"));
        assert_eq!(previous(10_000, &tagged, line), None, "no tag that old");
        assert_eq!(previous(500_000, &tagged, "aa\nff-not-on-line\n"), None);
        let named = tags("100\0x\0\0not-hex\n");
        assert_eq!(previous(500_000, &named, "x\n"), None);
    }

    /// A release candidate before the windows and the stable release since,
    /// on one commit: that commit is not the bound, so the stable release
    /// stays in the history. The same holds for a new tag behind the last
    /// old one, and a new tag beside the line changes nothing.
    #[test]
    fn a_new_tag_on_or_behind_the_last_old_release_moves_the_bound_back() {
        let line = "aa\ncc\nbb\n";
        let same = tags("100\0bb\0\0v0\n200\0cc\0\0rc\n900\0t\0cc\0stable\n");
        assert_eq!(previous(500_000, &same, line).as_deref(), Some("bb"));
        let behind = tags("100\0bb\0\0v0\n200\0cc\0\0old\n900\0bb\0\0late\n");
        assert_eq!(previous(500_000, &behind, line), None);
        let beside = tags("200\0cc\0\0old\n900\0ff\0\0beside\n");
        assert_eq!(previous(500_000, &beside, line).as_deref(), Some("cc"));
    }

    /// Two releases on one commit, the candidate before the windows: the
    /// stable release is a deploy in them, and the change the candidate
    /// released keeps the candidate's time, outside them.
    #[test]
    fn a_stable_release_on_a_candidate_s_commit_is_a_deploy() {
        let refs = "1000\0a\0\0v0\n30000\0t\0b\0rc\n90000\0b\0\0v1\n";
        let since = 60_000_000;
        assert_eq!(previous(since, &tags(refs), "b\na\n").as_deref(), Some("a"));
        // The log `read` asks for, which leaves out `a`.
        let found = History::parse("b 20000 20000 a\0feat: b\n", "b\na\n", refs, None).unwrap();
        // The candidate released `b` first, so the stable release adds none.
        let v1 = json!({"tag": "v1", "t": minute(90_000_000), "feature": 0, "bug": 0,
            "enabler": 0, "unclassified": 0, "total": 0});
        assert_eq!(found.releases(since), json!([v1]));
        let figures = found.figures(Span {
            from: since,
            to: 100_000_000,
        });
        assert_eq!(
            (&figures["deploys"], &figures["lead_h"]),
            (&json!(1), &Value::Null)
        );
    }

    const NOW_S: u64 = 1_795_638_600;
    const DAY_S: u64 = 86_400;

    /// An empty temporary directory named for this test process and `name`.
    fn scratch(name: &str) -> std::path::PathBuf {
        let root = std::fs::canonicalize(std::env::temp_dir())
            .unwrap()
            .join(format!("ls-value-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    /// Runs Git in `root` with its author and committer dates at `at`.
    fn git_at(root: &Path, at: u64, args: &[&str]) {
        let date = format!("@{at} +0000");
        let output = std::process::Command::new("git")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_AUTHOR_DATE", &date)
            .env("GIT_COMMITTER_DATE", &date)
            .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
            .arg("-C")
            .arg(root)
            .args(args)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
    }

    /// The time filter leaves out `b`, a first-parent commit dated before
    /// the windows, and keeps `a`, its newer parent: the line from Git
    /// still reaches `a`.
    #[test]
    fn a_first_parent_commit_left_out_by_time_does_not_cut_the_line() {
        let log = "c 9000 9000 b\0feat: tip\na 8000 8000 o\0fix: recent\n";
        let found = History::parse(log, "c\nb\na\no\n", "", None).unwrap();
        let figures = found.figures(Span {
            from: 0,
            to: 10_000_000,
        });
        assert_eq!(
            (&figures["merged"], &figures["fix"]),
            (&json!(2), &json!(1))
        );
    }

    /// Against a real repository, because what is checked is which commits
    /// Git's `--since-as-filter` leaves out: with no tag, a commit dated
    /// before the windows between two recent ones on the first-parent line.
    #[test]
    fn a_tagless_history_keeps_recent_commits_behind_an_old_dated_one() {
        let root = scratch("history-tagless");
        let git = |at: u64, args: &[&str]| git_at(&root, at, args);
        git(NOW_S, &["init", "--quiet", "--initial-branch=main"]);
        let commit = |at, message| git(at, &["commit", "--quiet", "--allow-empty", "-m", message]);
        commit(NOW_S - 40 * DAY_S, "start");
        commit(NOW_S - DAY_S, "fix: recent");
        commit(NOW_S - 20 * DAY_S, "feat: dated before the windows");
        commit(NOW_S - 3600, "feat: tip");

        let since = (NOW_S - 2 * DAY_S) * 1000;
        let found = History::read(&root, "main", None, since).unwrap();
        std::fs::remove_dir_all(&root).unwrap();
        let figures = found.figures(Span {
            from: since,
            to: NOW_S * 1000,
        });
        assert_eq!(
            (&figures["merged"], &figures["fix"], &figures["feat"]),
            (&json!(2), &json!(1), &json!(1))
        );
    }

    /// Against a real repository, because what is checked is which commits
    /// Git's `rev-list` and `log` give for the bound `read` asks for. A tag
    /// made now on a commit a month old is a release in the windows, with
    /// the lead times of the changes since the release before it, `v0`.
    #[test]
    fn a_new_release_of_old_commits_reads_back_to_the_release_before_it() {
        let root = scratch("history");
        let now = NOW_S;
        let git = |at: u64, args: &[&str]| git_at(&root, at, args);
        let day = DAY_S;
        git(now, &["init", "--quiet", "--initial-branch=main"]);
        let commit = |at, message| git(at, &["commit", "--quiet", "--allow-empty", "-m", message]);
        commit(now - 40 * day, "start");
        git(now - 39 * day, &["tag", "-a", "-m", "v0", "v0"]);
        commit(now - 30 * day, "feat: one");
        commit(now - 20 * day, "fix: two");
        git(now - 3600, &["tag", "-a", "-m", "v1", "v1"]);

        let since = (now - 2 * day) * 1000;
        let found = History::read(&root, "main", None, since).unwrap();
        std::fs::remove_dir_all(&root).unwrap();
        let v1 = json!({"tag": "v1", "t": minute((now - 3600) * 1000), "feature": 1, "bug": 1,
            "enabler": 0, "unclassified": 0, "total": 2});
        assert_eq!(found.releases(since), json!([v1]));
        let all = Span {
            from: 0,
            to: now * 1000,
        };
        assert_eq!(found.merged(all), 2, "nothing v0 released is read");
        let figures = found.figures(Span { from: since, ..all });
        assert_eq!(figures["deploys"], 1);
        assert_eq!(figures["lead_h"], json!(hours(20 * day * 1000 - 3_600_000)));
    }

    /// Against a real repository, because what is checked is the trees and
    /// lines Git gives for two branches, and the setting Git reads: three
    /// landings on `trunk`, the first two squashed onto main and released.
    #[test]
    fn a_landing_branch_counts_its_landings_and_their_release() {
        let root = scratch("history-landed");
        let git = |at: u64, args: &[&str]| git_at(&root, at, args);
        let land = |at: u64, message: &str| {
            std::fs::write(root.join(message.replace([' ', ':'], "-")), message).unwrap();
            git(at, &["add", "--all"]);
            git(at, &["commit", "--quiet", "-m", message]);
        };
        let h = 3600;
        git(NOW_S, &["init", "--quiet", "--initial-branch=main"]);
        land(NOW_S - 40 * DAY_S, "start");
        git(NOW_S, &["switch", "--quiet", "-c", "trunk"]);
        land(NOW_S - 5 * h, "feat: one");
        land(NOW_S - 4 * h, "fix: two");
        git(NOW_S, &["switch", "--quiet", "main"]);
        git(NOW_S, &["merge", "--quiet", "--squash", "trunk"]);
        git(
            NOW_S - 3 * h,
            &["commit", "--quiet", "-m", "Landed on trunk"],
        );
        git(NOW_S - 2 * h, &["tag", "-a", "-m", "v1", "v1"]);
        git(NOW_S, &["switch", "--quiet", "trunk"]);
        land(NOW_S - h, "feat: three");
        assert_eq!(landing_branch(&root).unwrap(), None);
        git(NOW_S, &["config", "langspan.dashboardLanded", "trunk"]);
        assert_eq!(landing_branch(&root).unwrap().as_deref(), Some("trunk"));

        let since = (NOW_S - 2 * DAY_S) * 1000;
        let found = History::read(&root, "main", Some("trunk"), since).unwrap();
        std::fs::remove_dir_all(&root).unwrap();
        let figures = found.figures(Span {
            from: since,
            to: NOW_S * 1000,
        });
        assert_eq!(
            figures,
            json!({"merged": 3, "feat": 2, "fix": 1, "rework": 33, "deploys": 1, "lead_h": 2.0})
        );
        // The squash carried both landings to main in one batch, and v1
        // released them; "feat: three" waits, not yet on main.
        let batch = &found.promotions(since)[0];
        assert_eq!(
            (&batch["t"], &batch["batch"]),
            (&json!(minute((NOW_S - 3 * h) * 1000)), &json!(2))
        );
        let v1 = &found.releases(since)[0];
        assert_eq!((&v1["feature"], &v1["bug"]), (&json!(1), &json!(1)));
        let waiting = found.waiting();
        assert_eq!(
            (&waiting["feature"], &waiting["total"], &waiting["promoted"]),
            (&json!(1), &json!(1), &json!(0))
        );
        assert_eq!(waiting["oldest"], json!(minute((NOW_S - h) * 1000)));
    }

    #[test]
    fn an_unreleased_change_has_no_lead_time_and_bad_lines_fail() {
        let found = history(LINE, &commits(LOG).unwrap(), &[], None);
        assert!(found.changes.iter().all(|c| c.release.is_none()));
        let empty = found.figures(Span { from: 1, to: 2 });
        assert_eq!(
            (&empty["lead_h"], &empty["rework"]),
            (&Value::Null, &Value::Null)
        );
        for (subject, expected) in [
            ("feat(x): y", Some("feat")),
            ("fix!: y", Some("fix")),
            ("fixture: y", None),
            ("Feat: y", None),
            ("refactor: fix", Some("refactor")),
            ("test(core): y", Some("test")),
            ("docs: y", Some("docs")),
            ("chore!: y", Some("chore")),
            ("ci: y", Some("ci")),
            ("perf: y", None),
            ("circle: y", None),
        ] {
            assert_eq!(kind(subject), expected, "{subject}");
        }
        assert!(commits("abc 12\n").is_err());
        assert!(commits("abc x 12\n").is_err());
        assert_eq!(commits("").unwrap(), BTreeMap::new());
        let long = format!("1\0a\0\0{}\n", "t".repeat(500));
        assert_eq!(tags(&long)[0].0.len(), TAG_CHARS);
    }
}
