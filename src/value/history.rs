//! The Git figures. A merged change is a first-parent commit of the branch,
//! at its committer time, as `langspan tokens` counts it. A release is a tag
//! on that first-parent line, at the tag's own time. A change's lead time
//! runs from its first commit (the earliest author time of the commits it
//! brought in) to the first release that contains it. A change's subject is
//! repository text: it is only matched against `feat` and `fix`, the
//! Conventional Commits types, and never kept or shown.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    time::{Duration, Instant},
};

use serde_json::{Value, json};

use super::windows::{Span, hours, median, minute};
use crate::{Error, git};

const GIT_LIMIT: usize = 16 << 20;
const GIT_TIMEOUT: Duration = Duration::from_secs(20);
/// A tag name is repository text: shown as data, and never longer than this.
const TAG_CHARS: usize = 100;

#[derive(Debug, PartialEq, Eq)]
struct Commit {
    parents: Vec<String>,
    author_ms: u64,
    committer_ms: u64,
    /// `feat` or `fix`, from the subject's Conventional Commits type.
    kind: Option<&'static str>,
}

#[derive(Debug, PartialEq, Eq)]
struct Change {
    at: u64,
    kind: Option<&'static str>,
    /// The first release's time and the lead time to it.
    release: Option<(u64, u64)>,
}

#[derive(Debug, Default)]
pub(super) struct History {
    changes: Vec<Change>,
    /// Newest first.
    releases: Vec<(String, u64)>,
}

/// `feat` or `fix` when `subject` starts with that type and `:`, `(` or `!`.
fn kind(subject: &str) -> Option<&'static str> {
    ["feat", "fix"].into_iter().find(|kind| {
        (subject.strip_prefix(kind)).is_some_and(|rest| rest.starts_with([':', '(', '!']))
    })
}

/// `git log --format=%H %at %ct %P%x00%s` output, tip first, by commit ID.
fn commits(log: &str) -> Result<(Option<String>, BTreeMap<String, Commit>), Error> {
    let mut found = BTreeMap::new();
    let mut tip = None;
    for line in log.lines() {
        let (head, subject) = line.split_once('\0').unwrap_or((line, ""));
        let mut words = head.split(' ');
        let (Some(id), Some(author), Some(committer)) = (words.next(), words.next(), words.next())
        else {
            return Err(format!("Git's log had an unreadable line: {line:?}").into());
        };
        let ms = |text: &str| text.parse::<u64>().map(|s| s.saturating_mul(1000));
        let commit = Commit {
            parents: words
                .filter(|word| !word.is_empty())
                .map(str::to_owned)
                .collect(),
            author_ms: ms(author).map_err(|_| "Git's log had a commit without an author time")?,
            committer_ms: ms(committer)
                .map_err(|_| "Git's log had a commit without a committer time")?,
            kind: kind(subject),
        };
        tip.get_or_insert_with(|| id.to_owned());
        found.insert(id.to_owned(), commit);
    }
    Ok((tip, found))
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

/// Each first-parent change from `tip`, with its release and lead time.
fn history(
    tip: Option<&str>,
    all: &BTreeMap<String, Commit>,
    tagged: &[(String, u64, String)],
) -> History {
    let mut line = Vec::new();
    let mut next = tip;
    while let Some(commit) = next.and_then(|id| all.get_key_value(id)) {
        line.push(commit);
        next = commit.1.parents.first().map(String::as_str);
    }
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
    // From the tip back, the earliest tag at or after each change contains it.
    let mut released = None::<u64>;
    let mut changes = Vec::new();
    for (id, commit) in &line {
        if let Some(at) = tag_at.get(id.as_str()) {
            released = Some(released.map_or(*at, |seen| seen.min(*at)));
        }
        let first = brought_in(commit, all, &on_line);
        changes.push(Change {
            at: commit.committer_ms,
            kind: commit.kind,
            release: released.map(|at| (at, at.saturating_sub(first))),
        });
    }
    History { changes, releases }
}

/// The earliest author time of `merge` and the commits its other parents
/// brought in, stopping at the branch's own line.
fn brought_in(merge: &Commit, all: &BTreeMap<String, Commit>, on_line: &BTreeSet<&str>) -> u64 {
    let mut earliest = merge.author_ms;
    let mut seen = BTreeSet::new();
    let mut queue: Vec<&str> = merge.parents.iter().skip(1).map(String::as_str).collect();
    while let Some(id) = queue.pop() {
        if on_line.contains(id) || !seen.insert(id) {
            continue;
        }
        if let Some(commit) = all.get(id) {
            earliest = earliest.min(commit.author_ms);
            queue.extend(commit.parents.iter().map(String::as_str));
        }
    }
    earliest
}

impl History {
    /// Read `onto`'s history in `root` back to `since_ms`, and its tags.
    pub(super) fn read(root: &Path, onto: &str, since_ms: u64) -> Result<Self, Error> {
        if onto.is_empty() || onto.starts_with('-') {
            return Err(format!("--onto {onto:?} is not a branch name").into());
        }
        let deadline = Instant::now() + GIT_TIMEOUT;
        let since = format!("--since-as-filter=@{}", since_ms / 1000);
        let args = [
            "log",
            "--topo-order",
            "--format=%H %at %ct %P%x00%s",
            &since,
            "--end-of-options",
            onto,
            "--",
        ];
        let fail = |error: git::GitError| {
            format!(
                "cannot read the history of {onto} in {}: {error}; check that --onto names a branch there and --root the repository",
                root.display()
            )
        };
        let log = git::output(root, &args, deadline, GIT_LIMIT).map_err(fail)?;
        let format =
            "--format=%(creatordate:unix)%00%(objectname)%00%(*objectname)%00%(refname:strip=2)";
        let refs = git::output(
            root,
            &["for-each-ref", format, "refs/tags"],
            deadline,
            GIT_LIMIT,
        )
        .map_err(fail)?;
        Self::parse(
            &String::from_utf8_lossy(&log),
            &String::from_utf8_lossy(&refs),
        )
    }

    /// The history from `log` and `refs`, the outputs `read` asks Git for.
    pub(super) fn parse(log: &str, refs: &str) -> Result<Self, Error> {
        let (tip, all) = commits(log)?;
        Ok(history(tip.as_deref(), &all, &tags(refs)))
    }

    pub(super) fn merged(&self, span: Span) -> u64 {
        self.changes.iter().filter(|c| span.holds(c.at)).count() as u64
    }

    pub(super) fn figures(&self, span: Span) -> Value {
        let leads = (self.changes.iter())
            .filter_map(|change| change.release.filter(|(at, _)| span.holds(*at)))
            .map(|(_, lead)| lead);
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

    pub(super) fn releases(&self, from: u64) -> Value {
        let shown = self.releases.iter().filter(|(_, at)| *at >= from);
        shown
            .map(|(tag, at)| json!({"tag": tag, "t": minute(*at)}))
            .collect()
    }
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

    fn change(at: u64, kind: Option<&'static str>, release: Option<(u64, u64)>) -> Change {
        Change { at, kind, release }
    }

    fn tagged() -> Vec<(String, u64, String)> {
        tags("21600\0t1\0m\0v1\n39600\0s\0\0v2\n50000\0x\0\0off\nnot a time\0\0\0bad\n")
    }

    #[test]
    fn changes_releases_and_lead_times_follow_the_first_parent_line() {
        let (tip, all) = commits(LOG).unwrap();
        assert_eq!(tip.as_deref(), Some("s"));
        let found = history(tip.as_deref(), &all, &tagged());
        assert_eq!(
            found.changes,
            [
                change(36_000_000, Some("fix"), Some((39_600_000, H))),
                change(18_000_000, None, Some((21_600_000, 4 * H))),
                change(0, Some("feat"), Some((21_600_000, 6 * H)))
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
        assert_eq!(
            found.figures(span),
            json!({"merged": 3, "feat": 1, "fix": 1, "rework": 33, "deploys": 2, "lead_h": 4.0})
        );
        let later = Span {
            from: 30_000_000,
            to: 40_000_000,
        };
        assert_eq!(
            found.figures(later),
            json!({"merged": 1, "feat": 0, "fix": 1, "rework": 100, "deploys": 1, "lead_h": 1.0})
        );
        assert_eq!(
            found.releases(30_000_000),
            json!([{"tag": "v2", "t": "1970-01-01T11:00Z"}])
        );
    }

    #[test]
    fn an_unreleased_change_has_no_lead_time_and_bad_lines_fail() {
        let (tip, all) = commits(LOG).unwrap();
        let found = history(tip.as_deref(), &all, &[]);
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
            ("refactor: fix", None),
        ] {
            assert_eq!(kind(subject), expected, "{subject}");
        }
        assert!(commits("abc 12\n").is_err());
        assert!(commits("abc x 12\n").is_err());
        assert_eq!(commits("").unwrap(), (None, BTreeMap::new()));
        let long = format!("1\0a\0\0{}\n", "t".repeat(500));
        assert_eq!(tags(&long)[0].0.len(), TAG_CHARS);
    }
}
