//! Whose each line of a diff is, by the line journal: hunks split between sessions, and owners.

use super::commit::diff;
use super::commit_diff::{FileDiff, Hunk, Piece, body_lines, old_first};
use super::commit_mine::{git_bounded, splits_only_whole};
use super::placement::{Placed, placed};
use crate::ids::is_own;
use crate::ownership::journal::{self, Entry};
use crate::regions::line_keys::diff_lines;
use langspan_core::FileState;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
    time::Instant,
};

/// Whose a hunk, or a whole file, is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Owner {
    Own,
    /// No line of it is this session's; these sessions wrote some of it.
    Others(BTreeSet<String>),
    /// No session wrote any of it.
    Nobody,
    /// Not known: why.
    Unknown(&'static str),
}

fn hunk_claims<'a, 'b>(
    hunk: &'a Hunk,
    path: Option<&'a journal::FileLines<'b>>,
) -> impl Iterator<Item = Option<&'a BTreeSet<&'b str>>> {
    let lookup = move |keys: &'a [String],
                       map: Option<&'a BTreeMap<&'b str, BTreeSet<&'b str>>>| {
        keys.iter()
            .map(move |key| map.and_then(|m| m.get(key.as_str())))
    };
    lookup(&hunk.removed, path.map(|p| &p.removed))
        .chain(lookup(&hunk.added, path.map(|p| &p.added)))
}

pub(super) fn hunk_owner(me: &str, hunk: &Hunk, path: Option<&journal::FileLines<'_>>) -> Owner {
    let theirs_piece = hunk.piece.is_some_and(|piece| piece.side == Side::Theirs);
    let (mut total, mut own, mut shared) = (0, 0, 0);
    let mut others = BTreeSet::new();
    for claimants in hunk_claims(hunk, path) {
        total += 1;
        let Some(claimants) = claimants else { continue };
        let has_own = claimants.iter().any(|s| is_own(me, s));
        let has_theirs = claimants.iter().any(|s| !is_own(me, s));
        if has_own && !(theirs_piece && has_theirs) {
            own += 1;
            shared += usize::from(has_theirs);
        } else {
            others.extend(
                claimants
                    .iter()
                    .filter(|s| !is_own(me, s))
                    .map(|s| (*s).to_owned()),
            );
        }
    }
    let unknown_own = path.is_some_and(|p| p.unknown.iter().any(|s| is_own(me, s)));
    if own == 0 {
        return match (others.is_empty(), unknown_own) {
            (false, _) => Owner::Others(others),
            (true, true) => {
                Owner::Unknown("this session changed this file in lines that are not known")
            }
            (true, false) => Owner::Nobody,
        };
    }
    if own == total {
        return if shared == total {
            Owner::Unknown("each of its lines was written by this session and by another")
        } else {
            Owner::Own
        };
    }
    Owner::Unknown("part of it was written by this session and part by another session or by none")
}

/// Why a hunk that holds this session's lines and another session's is not split between them.
pub(super) const REPLACED: &str = "here a line of one session's replaced another session's, so this hunk cannot be split between them";

/// Whose one line of a hunk is, for splitting it between sessions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Side {
    /// This session's (another's too, perhaps).
    Mine,
    /// Only other sessions'.
    Theirs,
}

/// `None` when no session wrote the line.
fn side(me: &str, claimants: Option<&BTreeSet<&str>>) -> Option<Side> {
    let claimants = claimants.filter(|c| !c.is_empty())?;
    Some(if claimants.iter().any(|s| is_own(me, s)) {
        Side::Mine
    } else {
        Side::Theirs
    })
}

/// Runs of one side, by length.
fn runs(sides: &[Side]) -> Vec<(Side, usize)> {
    let mut out: Vec<(Side, usize)> = Vec::new();
    for &side in sides {
        match out.last_mut() {
            Some((last, count)) if *last == side => *count += 1,
            _ => out.push((side, 1)),
        }
    }
    out
}

/// Whether, by the journal, one session added a line another session removed in this file.
fn replaced_across(me: &str, path: &journal::FileLines<'_>) -> bool {
    let mine = |set: &BTreeSet<&str>| set.iter().any(|s| is_own(me, s));
    let theirs = |set: &BTreeSet<&str>| set.iter().any(|s| !is_own(me, s));
    path.added.iter().any(|(key, adders)| {
        path.removed.get(key).is_some_and(|removers| {
            (mine(adders) && theirs(removers)) || (theirs(adders) && mine(removers))
        })
    })
}

/// Why a hunk whose sessions' lines can be ordered more than one way is not split between them.
pub(super) const ORDER: &str = "here this session's lines and another session's could be in more than one order, so this hunk cannot be split between them";

/// Why a piece of a split hunk is left out: by the journal's kept versions,
/// each of its lines is one this session and another both changed (#1918).
pub(super) const SHARED: &str = "this session and another both changed these lines, so they are left out until the two decide which of them commits them";

/// Bound on `runs(removed) * runs(added)` so the DP table stays a few megabytes.
const MAX_RUN_PAIRS: usize = 1 << 16;

/// A hunk's pieces in order: each piece's side and removed/added counts.
///
/// Pieces alternate sides, each taking one removed run, one added run of the
/// same side, or both. Only when a single alternating order maximizes the
/// number of paired (remove+add) pieces is the hunk split; otherwise `ORDER`.
pub(super) fn pieces(
    removed: &[Side],
    added: &[Side],
) -> Result<Vec<(Side, usize, usize)>, &'static str> {
    let (r, a) = (runs(removed), runs(added));
    let (rn, an) = (r.len(), a.len());
    if (rn + 1).saturating_mul(an + 1) > MAX_RUN_PAIRS {
        return Err(ORDER);
    }
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum LastSide {
        None,
        Mine,
        Theirs,
    }
    impl LastSide {
        const ALL: [Self; 3] = [Self::None, Self::Mine, Self::Theirs];
        fn from_side(side: Side) -> Self {
            match side {
                Side::Mine => Self::Mine,
                Side::Theirs => Self::Theirs,
            }
        }
        fn index(self) -> usize {
            match self {
                Self::None => 0,
                Self::Mine => 1,
                Self::Theirs => 2,
            }
        }
    }
    #[derive(Clone, Copy, Default)]
    struct Best {
        pairs: usize,
        orders: u8,
        next: Option<(Side, bool, bool)>,
    }
    let at = |i: usize, j: usize, last: LastSide| (i * (an + 1) + j) * 3 + last.index();
    let mut best = vec![Best::default(); (rn + 1) * (an + 1) * 3];
    for i in (0..=rn).rev() {
        for j in (0..=an).rev() {
            for last in LastSide::ALL {
                let mut here = Best::default();
                if i == rn && j == an {
                    here.orders = 1;
                } else {
                    for side in [Side::Mine, Side::Theirs] {
                        if LastSide::from_side(side) == last {
                            continue;
                        }
                        let can_r = r.get(i).is_some_and(|run| run.0 == side);
                        let can_a = a.get(j).is_some_and(|run| run.0 == side);
                        for (take_r, take_a) in [(true, true), (true, false), (false, true)] {
                            if (take_r && !can_r) || (take_a && !can_a) {
                                continue;
                            }
                            let next_idx = at(
                                i + usize::from(take_r),
                                j + usize::from(take_a),
                                LastSide::from_side(side),
                            );
                            let then = best.get(next_idx).copied().unwrap_or_default();
                            if then.orders == 0 {
                                continue;
                            }
                            let pairs = then.pairs + usize::from(take_r && take_a);
                            if here.orders == 0 || pairs > here.pairs {
                                here = Best {
                                    pairs,
                                    orders: then.orders,
                                    next: Some((side, take_r, take_a)),
                                };
                            } else if pairs == here.pairs {
                                here.orders = (here.orders + then.orders).min(2);
                            }
                        }
                    }
                }
                if let Some(slot) = best.get_mut(at(i, j, last)) {
                    *slot = here;
                }
            }
        }
    }
    match best.first().map_or(0, |b| b.orders) {
        0 => return Err(REPLACED),
        1 => {}
        _ => return Err(ORDER),
    }
    let (mut i, mut j, mut last) = (0, 0, LastSide::None);
    let mut out = Vec::new();
    while let Some((side, take_r, take_a)) = best.get(at(i, j, last)).and_then(|b| b.next) {
        out.push((
            side,
            if take_r {
                r.get(i).map_or(0, |x| x.1)
            } else {
                0
            },
            if take_a {
                a.get(j).map_or(0, |x| x.1)
            } else {
                0
            },
        ));
        (i, j, last) = (
            i + usize::from(take_r),
            j + usize::from(take_a),
            LastSide::from_side(side),
        );
    }
    Ok(out)
}

/// Split hunks holding both this session's and others' lines at side boundaries (#106).
#[cfg(test)]
pub(super) fn split_between_sessions(
    me: &str,
    file: &mut FileDiff,
    path: Option<&journal::FileLines<'_>>,
) -> Vec<Option<&'static str>> {
    split_counted(me, file, path, None, None)
}

/// Per line key, net copies this session's journaled writes of `path` added minus removed.
fn own_copies(me: &str, path: &str, entries: &[Entry]) -> BTreeMap<String, i64> {
    let mut net: BTreeMap<String, i64> = BTreeMap::new();
    for entry in entries
        .iter()
        .filter(|e| e.path == path && is_own(me, &e.session_id))
    {
        for (keys, sign) in entry
            .lines
            .iter()
            .flat_map(|lines| [(&lines.added, 1), (&lines.removed, -1)])
        {
            for key in keys {
                *net.entry(key.clone()).or_default() += sign;
            }
        }
    }
    net
}

/// Remaining diff copies of each line key, guarding own copies when shared lines go to peers.
struct Shared<'a> {
    own: &'a BTreeMap<String, i64>,
    added: BTreeMap<String, i64>,
    removed: BTreeMap<String, i64>,
}

impl<'a> Shared<'a> {
    fn new(own: &'a BTreeMap<String, i64>, hunks: &[Hunk]) -> Self {
        let count = |side: fn(&Hunk) -> &Vec<String>| {
            let mut map = BTreeMap::new();
            for key in hunks.iter().flat_map(side) {
                *map.entry(key.clone()).or_default() += 1;
            }
            map
        };
        Self {
            own,
            added: count(|h| &h.added),
            removed: count(|h| &h.removed),
        }
    }

    /// Give shared `added`/`removed` keys to peers if every own copy remains accounted for.
    fn give(&mut self, added: &[&String], removed: &[&String]) -> bool {
        let own = |key: &str| self.own.get(key).copied().unwrap_or_default();
        let take =
            |counts: &BTreeMap<String, i64>, keys: &[&String], floor: &dyn Fn(&str) -> i64| {
                let mut left = counts.clone();
                for key in keys {
                    let n = left.entry((*key).clone()).or_default();
                    *n -= 1;
                    if *n < floor(key) {
                        return None;
                    }
                }
                Some(left)
            };
        let Some(added_left) = take(&self.added, added, &own) else {
            return false;
        };
        let Some(removed_left) = take(&self.removed, removed, &|k| -own(k)) else {
            return false;
        };
        (self.added, self.removed) = (added_left, removed_left);
        true
    }
}

/// Resolve `None` (shared) lines to their surrounding side if both neighbors agree
/// (or the single neighbor at an edge); otherwise keep them `Side::Mine`.
fn sides_around(claimed: &[Option<Side>]) -> Vec<Side> {
    let mut last = None;
    let before: Vec<_> = claimed
        .iter()
        .map(|&s| {
            let next = s.or(last);
            std::mem::replace(&mut last, next)
        })
        .collect();
    let mut next = None;
    let mut out: Vec<_> = claimed
        .iter()
        .zip(before)
        .rev()
        .map(|(&cur, prev)| {
            let side = match (cur, prev, next) {
                (Some(s), _, _) => s,
                (None, Some(a), Some(b)) if a == b => a,
                (None, Some(a), None) | (None, None, Some(a)) => a,
                (None, _, _) => Side::Mine,
            };
            next = cur.or(next);
            side
        })
        .collect();
    out.reverse();
    out
}

/// Split hunks between sessions, optionally reassigning shared lines using `own` counts (#141),
/// and placing lines by the journal's kept versions when `placed` holds them (#1918).
fn split_counted(
    me: &str,
    file: &mut FileDiff,
    path: Option<&journal::FileLines<'_>>,
    own: Option<&BTreeMap<String, i64>>,
    placed: Option<&Placed>,
) -> Vec<Option<&'static str>> {
    let (Some(path), false) = (path, splits_only_whole(file)) else {
        return vec![None; file.hunks.len()];
    };
    let mut shared = own.map(|own| Shared::new(own, &file.hunks));
    let mut hunks = Vec::with_capacity(file.hunks.len());
    let mut why = Vec::with_capacity(file.hunks.len());
    for (of, hunk) in std::mem::take(&mut file.hunks).into_iter().enumerate() {
        match split_hunk(me, of, &hunk, path, shared.as_mut(), placed) {
            Ok(Some(split)) => {
                for (piece, reason) in split {
                    hunks.push(piece);
                    why.push(reason);
                }
            }
            Ok(None) => {
                hunks.push(hunk);
                why.push(None);
            }
            Err(reason) => {
                hunks.push(hunk);
                why.push(Some(reason));
            }
        }
    }
    file.hunks = hunks;
    why
}

/// A split hunk's pieces, each with why it is left out, if it is.
type Split = Vec<(Hunk, Option<&'static str>)>;

fn unmarked(pieces: Vec<Hunk>) -> Split {
    pieces.into_iter().map(|piece| (piece, None)).collect()
}

/// One hunk's pieces, or `None` when it is not split. `of` is its index in its file's diff.
fn split_hunk<'a>(
    me: &str,
    of: usize,
    hunk: &'a Hunk,
    path: &journal::FileLines<'_>,
    shared: Option<&mut Shared<'_>>,
    placed: Option<&Placed>,
) -> Result<Option<Split>, &'static str> {
    let sides = |keys: &[String], claims: &BTreeMap<&str, BTreeSet<&str>>| {
        keys.iter()
            .map(|key| side(me, claims.get(key.as_str())))
            .collect::<Option<Vec<Side>>>()
    };
    let (Some(mut removed), Some(mut added)) = (
        sides(&hunk.removed, &path.removed),
        sides(&hunk.added, &path.added),
    ) else {
        return Ok(None);
    };
    let lines = body_lines(&hunk.body);
    let (minus, plus) = lines.split_at(hunk.removed.len().min(lines.len()));
    let as_listed = lines.len() == removed.len() + added.len()
        && minus.iter().all(|l| l.first() == Some(&b'-'))
        && plus.iter().all(|l| l.first() == Some(&b'+'));
    let both_sides = |sides: &[Side]| sides.contains(&Side::Mine) && sides.contains(&Side::Theirs);
    let keyed: Vec<Side> = removed.iter().chain(&added).copied().collect();
    if as_listed
        && both_sides(&keyed)
        && let Some(split) = placed.and_then(|placed| by_place(me, of, hunk, path, placed))
    {
        return Ok(Some(split));
    }
    let mut given = false;
    if let Some(shared) = shared {
        let resolve = |keys: &'a [String], claims: &BTreeMap<&str, BTreeSet<&str>>, s: &[Side]| {
            let claimed: Vec<Option<Side>> = keys
                .iter()
                .zip(s)
                .map(|(key, &side)| {
                    let both = claims.get(key.as_str()).is_some_and(|c| {
                        c.iter().any(|s| is_own(me, s)) && c.iter().any(|s| !is_own(me, s))
                    });
                    (!both).then_some(side)
                })
                .collect();
            let to = sides_around(&claimed);
            let given: Vec<&'a String> = keys
                .iter()
                .zip(claimed.into_iter().zip(&to))
                .filter_map(|(k, (c, &side))| (c.is_none() && side == Side::Theirs).then_some(k))
                .collect();
            (to, given)
        };
        let (to_r, given_r) = resolve(&hunk.removed, &path.removed, &removed);
        let (to_a, given_a) = resolve(&hunk.added, &path.added, &added);
        if shared.give(&given_a, &given_r) {
            given = !given_a.is_empty() || !given_r.is_empty();
            (removed, added) = (to_r, to_a);
        }
    }
    if !as_listed {
        return Ok(None);
    }
    let has = |target| removed.iter().chain(&added).any(|&s| s == target);
    if !has(Side::Mine) {
        return Ok(given.then(|| {
            unmarked(cut(
                hunk,
                of,
                &[(Side::Theirs, hunk.removed.len(), hunk.added.len())],
            ))
        }));
    }
    if !has(Side::Theirs) {
        return Ok(None);
    }
    if replaced_across(me, path) {
        return Err(REPLACED);
    }
    Ok(Some(unmarked(cut(hunk, of, &pieces(&removed, &added)?))))
}

/// `hunk` split by where the journal's kept versions place its lines
/// (#1918): each run of one session's lines is a piece of its own, and a
/// line both changed is a piece left out for both. `None` when the places
/// do not split it between this session and another in one order.
fn by_place(
    me: &str,
    of: usize,
    hunk: &Hunk,
    path: &journal::FileLines<'_>,
    placed: &Placed,
) -> Option<Split> {
    let (removed, added, both) = placed.sides(me, hunk, path)?;
    let sides: Vec<Side> = removed.iter().chain(&added).copied().collect();
    if !sides.contains(&Side::Mine) || !sides.contains(&Side::Theirs) {
        return None;
    }
    let mut layout = Vec::new();
    let mut reasons = Vec::new();
    let mut at = 0;
    for (side, removed, added) in pieces(&removed, &added).ok()? {
        let marks = both.get(at..at + added)?;
        at += added;
        if !marks.contains(&true) {
            layout.push((side, removed, added));
            reasons.push(None);
            continue;
        }
        if removed > 0 {
            layout.push((side, removed, 0));
            reasons.push(None);
        }
        for run in marks.chunk_by(|a, b| a == b) {
            layout.push((side, 0, run.len()));
            reasons.push((run.first() == Some(&true)).then_some(SHARED));
        }
    }
    Some(cut(hunk, of, &layout).into_iter().zip(reasons).collect())
}

/// Cut `hunk` (the `of`th of its diff) into `layout`'s pieces (side, removed count, added count).
pub(super) fn cut(hunk: &Hunk, of: usize, layout: &[(Side, usize, usize)]) -> Vec<Hunk> {
    let lines = body_lines(&hunk.body);
    let (minus, plus) = lines.split_at(hunk.removed.len().min(lines.len()));
    let new_first = hunk.new_start + u32::from(hunk.new_len == 0);
    let (mut rs, mut as_) = (0, 0);
    let mut out = Vec::with_capacity(layout.len());
    for &(side, rc, ac) in layout {
        let (old_at, new_at) = (old_first(hunk) + rs as u32, new_first + as_ as u32);
        out.push(Hunk {
            piece: Some(Piece { of, side }),
            old_start: old_at - u32::from(rc == 0),
            old_len: rc as u32,
            new_start: new_at - u32::from(ac == 0),
            new_len: ac as u32,
            removed: hunk.removed.get(rs..rs + rc).unwrap_or_default().to_vec(),
            added: hunk.added.get(as_..as_ + ac).unwrap_or_default().to_vec(),
            body: minus
                .get(rs..rs + rc)
                .unwrap_or_default()
                .iter()
                .chain(plus.get(as_..as_ + ac).unwrap_or_default())
                .flat_map(|line| line.iter().copied())
                .collect(),
        });
        (rs, as_) = (rs + rc, as_ + ac);
    }
    out
}

/// The owner of a file attributed whole: the session whose journaled write left it as it is now.
fn whole_owner(
    me: &str,
    current: Option<&FileState>,
    path: Option<&journal::FileLines<'_>>,
    baseline: Option<u64>,
) -> Owner {
    let Some(path) = path else {
        return Owner::Nobody;
    };
    let latest = current.and_then(|current| {
        path.versions
            .iter()
            .filter(|(at, _, after)| *after == current && baseline.is_none_or(|base| *at >= base))
            .max_by_key(|(at, _, _)| *at)
    });
    match latest {
        Some((_, session, _)) if is_own(me, session) => Owner::Own,
        Some((_, session, _)) => Owner::Others(BTreeSet::from([(*session).to_owned()])),
        None if path.versions.iter().any(|(_, s, _)| is_own(me, s)) => {
            Owner::Unknown("this session changed this file, and it has changed again since")
        }
        None => Owner::Nobody,
    }
}

/// How one file splits between this session and the rest.
pub(super) struct FileOwners {
    /// Per hunk, or one entry for a file attributed whole.
    pub(super) owners: Vec<Owner>,
    /// For each owner: other sessions that wrote some of it where this session did not.
    pub(super) foreign: Vec<BTreeSet<String>>,
    /// Attributed as one whole file.
    pub(super) whole: bool,
}

/// Of a hunk's lines, those no own session wrote: the sessions that did.
fn foreign_sessions(
    me: &str,
    hunk: &Hunk,
    path: Option<&journal::FileLines<'_>>,
) -> BTreeSet<String> {
    hunk_claims(hunk, path)
        .flatten()
        .filter(|claimants| !claimants.iter().any(|s| is_own(me, s)))
        .flat_map(|claimants| claimants.iter().map(|s| (*s).to_owned()))
        .collect()
}

/// Why a hunk of this session's lines is not committed when another session also made unknown edits.
const UNSEEN_COPY: &str = "another session changed this file in lines that are not known, and some of this hunk's lines appear more often than this session wrote them";
const COMMITTED_COPY: &str = "another session changed this file in lines that are not known, and this session's writes of some of this hunk's lines may already be committed";
const UNCOUNTED_COPY: &str = "another session changed this file in lines that are not known, and the file's changes since HEAD, or the commits made since this session wrote it, could not be read";

/// The most moves of `HEAD` read back to find what was committed since this session's writes.
const MAX_MOVES: usize = 256;

/// How one attribution reads Git: deadline, commit just made by `commit --mine`, and named paths.
#[derive(Clone, Copy)]
pub(super) struct Reading<'a> {
    pub(super) head: Option<&'a str>,
    pub(super) deadline: Instant,
    pub(super) made: Option<&'a str>,
    /// Files named in `commit --mine PATH...`: unowned lines count as own when no peer edited (#685).
    pub(super) named: Option<&'a BTreeSet<String>>,
    /// The state directory whose kept file versions place the lines of a
    /// hunk two sessions share (#1918); `None` reads none.
    pub(super) versions: Option<&'a Path>,
}

/// Decides whether this session's uncommitted writes account for every copy of a hunk's lines
/// when another session changed unknown lines in the file (#99).
struct Copies<'a> {
    net: &'a BTreeMap<String, i64>,
    full: Option<FileDiff>,
    committed: Option<BTreeSet<String>>,
}

impl<'a> Copies<'a> {
    fn read(
        me: &str,
        root: &Path,
        file: &FileDiff,
        entries: &[Entry],
        net: &'a BTreeMap<String, i64>,
        reading: Reading,
    ) -> Self {
        let (mut added, mut removed) = (BTreeSet::new(), BTreeSet::new());
        let mut since: Option<u64> = None;
        for entry in entries
            .iter()
            .filter(|e| e.path == file.path && is_own(me, &e.session_id))
        {
            since = Some(since.map_or(entry.at_ms, |at| at.min(entry.at_ms)));
            if let Some(lines) = &entry.lines {
                added.extend(lines.added.iter().cloned());
                removed.extend(lines.removed.iter().cloned());
            }
        }
        let full = if file.untracked {
            Some(file.clone())
        } else {
            diff(
                root,
                &["HEAD"],
                &[format!(":(literal){}", file.path)],
                reading.deadline,
            )
            .ok()
            .map(|files| {
                files
                    .into_iter()
                    .find(|f| f.path == file.path)
                    .unwrap_or_else(|| FileDiff {
                        hunks: Vec::new(),
                        ..file.clone()
                    })
            })
        };
        let committed = match since {
            Some(since) => committed_since(root, &file.path, since, (&added, &removed), reading),
            None => Some(BTreeSet::new()),
        };
        Self {
            net,
            full,
            committed,
        }
    }

    /// Whether uncommitted own writes account for every copy of `hunk`'s lines in `file` and `full`.
    fn accounted(&self, file: &FileDiff, hunk: &Hunk) -> Result<(), &'static str> {
        let (Some(full), Some(committed)) = (&self.full, &self.committed) else {
            return Err(UNCOUNTED_COPY);
        };
        if hunk
            .added
            .iter()
            .chain(&hunk.removed)
            .any(|key| committed.contains(key))
        {
            return Err(COMMITTED_COPY);
        }
        let count = |key: &str, side: fn(&Hunk) -> &Vec<String>| {
            [file, full]
                .into_iter()
                .map(|f| {
                    f.hunks
                        .iter()
                        .flat_map(side)
                        .filter(|k| k.as_str() == key)
                        .count() as i64
                })
                .max()
                .unwrap_or_default()
        };
        let net = |key: &str| self.net.get(key).copied().unwrap_or_default();
        let all = hunk
            .added
            .iter()
            .all(|key| count(key, |h| &h.added) <= net(key))
            && hunk
                .removed
                .iter()
                .all(|key| count(key, |h| &h.removed) <= -net(key));
        if all { Ok(()) } else { Err(UNSEEN_COPY) }
    }
}

/// Line keys from `added`/`removed` also added/removed by a `HEAD` reflog move at or after
/// `since_ms` (excluding `reading.made`). `None` if the reflog cannot rule out a move.
fn committed_since(
    root: &Path,
    path: &str,
    since_ms: u64,
    (added, removed): (&BTreeSet<String>, &BTreeSet<String>),
    reading: Reading,
) -> Option<BTreeSet<String>> {
    let deadline = reading.deadline;
    let limit = format!("-n{}", MAX_MOVES + 1);
    let listed = git_bounded(
        root,
        &[
            "reflog",
            "show",
            "--format=%H %gd",
            "--date=unix",
            &limit,
            "HEAD",
            "--",
        ],
        None,
        deadline,
        1024 * 1024,
    )
    .ok()?;
    let text = String::from_utf8(listed).ok()?;
    let moves: Vec<(&str, u64)> = text
        .lines()
        .map(|line| {
            let (commit, selector) = line.split_once(' ')?;
            let seconds = selector
                .strip_prefix("HEAD@{")?
                .strip_suffix('}')?
                .parse()
                .ok()?;
            Some((commit, seconds))
        })
        .collect::<Option<_>>()?;
    if moves.is_empty() {
        return None;
    }
    let mut found = BTreeSet::new();
    for (index, &(commit, seconds)) in moves.iter().enumerate() {
        if seconds.saturating_mul(1000).saturating_add(999) < since_ms {
            return Some(found);
        }
        let from = match moves.get(index + 1) {
            Some(&(from, _)) => Some(from),
            None if moves.len() > MAX_MOVES => return None,
            None => None,
        };
        if from == Some(commit) || reading.made == Some(commit) {
            continue;
        }
        let before = match from {
            Some(from) => journal::head_content(root, path, Some(from), deadline)?,
            None => Vec::new(),
        };
        let after = journal::head_content(root, path, Some(commit), deadline)?;
        let lines = diff_lines(&before, &after)?;
        found.extend(lines.added.into_iter().filter(|k| added.contains(k)));
        found.extend(lines.removed.into_iter().filter(|k| removed.contains(k)));
    }
    Some(found)
}

/// Whose each of `file`'s hunks is, after splitting hunks shared across sessions.
pub(super) fn file_owners(
    me: &str,
    root: &Path,
    file: &mut FileDiff,
    claims: &BTreeMap<&str, journal::FileLines<'_>>,
    entries: &[Entry],
    current: &impl Fn(&Path, &str) -> Option<FileState>,
    reading: Reading,
) -> FileOwners {
    let path = claims.get(file.path.as_str());
    let oversize = fs::symlink_metadata(root.join(&file.path))
        .is_ok_and(|m| m.len() > journal::MAX_FILE_BYTES);
    let unknown_own = path.is_some_and(|p| p.unknown.iter().any(|s| is_own(me, s)));
    if file.whole || oversize || unknown_own {
        let head = path
            .filter(|p| p.versions.iter().any(|(_, s, _)| !is_own(me, s)))
            .and(reading.head)
            .and_then(|oid| journal::head_state(root, &file.path, Some(oid), reading.deadline));
        let baseline = path
            .into_iter()
            .flat_map(|p| &p.versions)
            .filter(|(_, _, after)| Some(*after) == head.as_ref())
            .map(|(at, _, _)| *at)
            .max();
        let mut owner = whole_owner(me, current(root, &file.path).as_ref(), path, baseline);
        let comparable = owner == Owner::Own
            && head.is_some()
            && !file.whole
            && !file.mode_change
            && !file.hunks.is_empty();
        let keys = |side: fn(&Hunk) -> &Vec<String>| -> BTreeSet<&str> {
            file.hunks
                .iter()
                .flat_map(side)
                .map(String::as_str)
                .collect()
        };
        let added = keys(|h| &h.added);
        let removed = keys(|h| &h.removed);
        let mut history = None;
        let others: BTreeSet<String> = entries
            .iter()
            .filter(|e| e.path == file.path && !is_own(me, &e.session_id))
            .filter(|e| {
                (e.partial || Some(&e.after) != head.as_ref())
                    && baseline.is_none_or(|base| e.at_ms >= base)
            })
            .filter(|e| {
                !comparable
                    || e.partial
                    || e.lines.as_ref().is_none_or(|lines| {
                        (lines.added.is_empty() && lines.removed.is_empty())
                            || lines.added.iter().any(|k| added.contains(k.as_str()))
                            || lines.removed.iter().any(|k| removed.contains(k.as_str()))
                    })
                    || !history
                        .get_or_insert_with(|| committed_versions(root, &file.path, reading))
                        .contains(&e.after)
            })
            .map(|e| e.session_id.clone())
            .collect();
        if owner == Owner::Own && !others.is_empty() {
            owner = Owner::Unknown(
                "another session also changed this file, and its lines cannot be told apart",
            );
        }
        let foreign = if owner == Owner::Nobody {
            BTreeSet::new()
        } else {
            others
        };
        return FileOwners {
            owners: vec![owner],
            foreign: vec![foreign],
            whole: true,
        };
    }
    let unseen: BTreeSet<String> = path
        .into_iter()
        .flat_map(|p| &p.unknown)
        .map(|s| (*s).to_owned())
        .collect();
    let own = own_copies(me, &file.path, entries);
    let placed = placed_lines(me, root, &file.path, path, entries, reading);
    let unsplit = split_counted(me, file, path, Some(&own), placed.as_ref());
    let file = &*file;
    let mut copies: Option<Copies<'_>> = None;
    let mut owners = Vec::with_capacity(file.hunks.len());
    let mut foreign = Vec::with_capacity(file.hunks.len());
    for (hunk, unsplit) in file.hunks.iter().zip(unsplit) {
        let mut owner = match (hunk_owner(me, hunk, path), unsplit) {
            (_, Some(SHARED)) => Owner::Unknown(SHARED),
            (Owner::Unknown(_), Some(why)) => Owner::Unknown(why),
            (owner, _) => owner,
        };
        let mut theirs = foreign_sessions(me, hunk, path);
        if matches!(owner, Owner::Unknown(_)) {
            theirs.extend(
                hunk_claims(hunk, path)
                    .flatten()
                    .flatten()
                    .filter(|id| !is_own(me, id))
                    .map(|id| (*id).to_owned()),
            );
        }
        if !unseen.is_empty() {
            owner = match owner {
                Owner::Own => match copies
                    .get_or_insert_with(|| Copies::read(me, root, file, entries, &own, reading))
                    .accounted(file, hunk)
                {
                    Ok(()) => Owner::Own,
                    Err(why) => Owner::Unknown(why),
                },
                Owner::Nobody => Owner::Others(unseen.clone()),
                Owner::Others(mut sessions) => {
                    sessions.extend(unseen.iter().cloned());
                    Owner::Others(sessions)
                }
                unknown => unknown,
            };
            if owner != Owner::Own {
                theirs.extend(unseen.iter().cloned());
            }
        }
        owners.push(owner);
        foreign.push(theirs);
    }
    FileOwners {
        owners,
        foreign,
        whole: false,
    }
}

/// `file`'s lines placed by the journal's kept versions, when this session
/// and another both wrote lines of it and `reading` names where they are
/// kept (#1918).
fn placed_lines(
    me: &str,
    root: &Path,
    file: &str,
    path: Option<&journal::FileLines<'_>>,
    entries: &[Entry],
    reading: Reading,
) -> Option<Placed> {
    let writers: BTreeSet<&str> = path
        .into_iter()
        .flat_map(|p| p.added.values().chain(p.removed.values()))
        .flatten()
        .copied()
        .collect();
    let shared = writers.iter().any(|s| is_own(me, s)) && writers.iter().any(|s| !is_own(me, s));
    let state_dir = reading.versions.filter(|_| shared)?;
    placed(state_dir, root, file, entries, reading)
}

fn committed_versions(root: &Path, path: &str, reading: Reading) -> Vec<FileState> {
    let deadline = reading.deadline;
    let Some(head) = reading.head else {
        return Vec::new();
    };
    let Ok(bytes) = git_bounded(
        root,
        &[
            "--literal-pathspecs",
            "log",
            "--no-show-signature",
            "--no-notes",
            "--first-parent",
            "-32",
            "--format=%H",
            head,
            "--",
            path,
        ],
        None,
        deadline,
        4096,
    ) else {
        return Vec::new();
    };
    String::from_utf8_lossy(&bytes)
        .lines()
        .take_while(|_| Instant::now() < deadline)
        .filter_map(|commit| journal::head_state(root, path, Some(commit), deadline))
        .collect()
}

/// Whether `session`, or an ancestor session it is a subagent of, is live.
pub(crate) fn is_live(live: &BTreeSet<String>, session: &str) -> bool {
    let mut name = session;
    loop {
        if live.contains(name) {
            return true;
        }
        match name.rsplit_once('.') {
            Some((parent, _)) if parent.contains('.') => name = parent,
            _ => return false,
        }
    }
}

/// First line and line count of a hunk in the working file (or in `HEAD` for pure removals).
pub(super) fn span(hunk: &Hunk) -> (u32, u32) {
    if hunk.new_len == 0 {
        (hunk.old_start, hunk.old_len)
    } else {
        (hunk.new_start, hunk.new_len)
    }
}

/// Lines `start`-`end` of a hunk, for people.
pub(super) fn lines_of(hunk: &Hunk) -> String {
    let (start, len) = span(hunk);
    if len <= 1 {
        format!("line {start}")
    } else {
        format!("lines {start}-{}", start + len - 1)
    }
}

#[cfg(test)]
#[path = "../../tests/properties/attribution.rs"]
pub(crate) mod properties;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pieces_pairs_alternating_mine_and_theirs_runs_uniquely() {
        assert_eq!(
            pieces(
                &[Side::Mine, Side::Theirs],
                &[Side::Mine, Side::Mine, Side::Theirs],
            ),
            Ok(vec![(Side::Mine, 1, 2), (Side::Theirs, 1, 1)])
        );
        assert!(pieces(&[Side::Mine], &[Side::Theirs]).is_err());
    }
}
