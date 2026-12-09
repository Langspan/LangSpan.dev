use super::{DIR, Error, Issue, RECORDS_LIMIT, Started};
use crate::fs::local;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs::File,
    path::{Component, Path, PathBuf},
    time::Instant,
};

const FILE: &str = "failures.json";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Offer {
    pub(super) root: PathBuf,
    pub(super) repository: String,
    pub(super) issue_text: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Kind {
    Deterministic,
    Transient,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Cause {
    pub(crate) kind: Kind,
    pub(crate) check: String,
    pub(crate) tree: String,
    pub(crate) definition: String,
    pub(crate) cause: String,
}

impl Cause {
    fn validate(&self) -> Result<(), Error> {
        let oid = |s: &str| {
            matches!(s.len(), 40 | 64)
                && s.bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        };
        if !oid(&self.tree) || !oid(&self.definition) {
            return Err("Pass the full Git tree and check definition object IDs.".into());
        }
        for value in [&self.check, &self.cause] {
            if value.trim().is_empty()
                || value.len() > 512
                || value.chars().any(char::is_control)
                || crate::text::redact::contains_secret(value)
            {
                return Err(
                    "Give a short check path and cause without control characters or secrets."
                        .into(),
                );
            }
        }
        if !Path::new(&self.check)
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
        {
            return Err("Give the check definition's path relative to the checkout root.".into());
        }
        Ok(())
    }

    fn definition_matches(&self, root: &Path, deadline: Instant) -> Result<bool, Error> {
        let path = root.join(&self.check);
        let path = match path.canonicalize() {
            Ok(path) if path.starts_with(root) && path.is_file() => path,
            Ok(_) => return Ok(false),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(error.into()),
        };
        let path = path.to_str().ok_or("The check path must be UTF-8.")?;
        let hash = crate::git::output(
            root,
            &["hash-object", "--no-filters", "--", path],
            deadline,
            128,
        )?;
        Ok(std::str::from_utf8(&hash)?.trim() == self.definition)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Parking {
    Parked,
    InputsDiffer,
    Released,
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct Failure {
    pub(crate) issue: u64,
    pub(crate) attempt: u32,
    #[serde(flatten)]
    offer: Offer,
    #[serde(flatten)]
    pub(crate) failure: Cause,
    parking: Parking,
}

impl Failure {
    pub(crate) fn next_action(&self) -> String {
        format!(
            "Fix the cause or run `langspan dispatch retry {}` in {:?}.",
            self.issue, self.offer.root
        )
    }

    pub(crate) fn parked_message(&self) -> String {
        format!(
            "Parked #{} after {} failed on tree {} ({}). {}",
            self.issue,
            self.failure.check,
            self.failure.tree,
            self.failure.cause,
            self.next_action()
        )
    }
}

pub(crate) fn decision_lock(state: &Path) -> Result<File, Error> {
    let dir = state.join(DIR);
    local::private_directory(&dir)?;
    let lock = local::private_file(&dir.join("attempts.lock"), true)?;
    lock.lock()?;
    Ok(lock)
}

#[derive(Default, Serialize, Deserialize)]
pub(crate) struct History(Vec<Failure>);

impl History {
    pub(crate) fn read(state: &Path) -> Result<Self, Error> {
        let path = state.join(DIR).join(FILE);
        let Some(bytes) = local::read_private(&path, RECORDS_LIMIT)? else {
            return Ok(Self::default());
        };
        serde_json::from_slice(&bytes).map_err(|error| {
            crate::text::newer_record(&path, &error).map_or_else(|| error.into(), Error::from)
        })
    }

    fn save(&self, state: &Path) -> Result<(), Error> {
        let bytes = serde_json::to_vec(self)?;
        if bytes.len() as u64 > RECORDS_LIMIT {
            return Err(
                "Dispatch failure history is full. Archive it before recording another failure."
                    .into(),
            );
        }
        local::replace_private(&state.join(DIR), FILE, &bytes)
    }

    pub(crate) fn update(
        state: &Path,
        issue: u64,
        report: Option<(u32, Cause)>,
    ) -> Result<(), Error> {
        let root = std::env::current_dir()?.canonicalize()?;
        let _lock = decision_lock(state)?;
        let records = super::records(state)?;
        let (attempt, offer) = records.iter().rev().find_map(|record| {
            let offer = record.offer.as_ref()?;
            (record.issue == issue && offer.root == root).then_some((record.attempt, offer))
        }).ok_or_else(|| format!("No dispatch attempt for #{issue} in this checkout. Run the command from the checkout root."))?;
        let mut history = Self::read(state)?;
        let same_attempt = |f: &Failure| f.issue == issue && f.attempt == attempt;
        match report {
            Some((reported_attempt, cause)) => {
                cause.validate()?;
                if attempt != reported_attempt {
                    return Err(format!(
                        "Attempt {reported_attempt} is stale. Check dispatch status for #{issue}."
                    )
                    .into());
                }
                if history
                    .0
                    .iter()
                    .any(|f| same_attempt(f) && f.failure == cause)
                {
                    return Ok(());
                }
                let mut parking = match cause.kind {
                    Kind::Deterministic => Parking::Parked,
                    Kind::Transient => Parking::Released,
                };
                for old in history
                    .0
                    .iter_mut()
                    .filter(|f| same_attempt(f) && f.failure.kind == Kind::Deterministic)
                {
                    old.parking = Parking::Released;
                    parking = Parking::Released;
                }
                history.0.push(Failure {
                    issue,
                    attempt,
                    offer: offer.clone(),
                    failure: cause,
                    parking,
                });
            }
            None => {
                let old = history
                    .0
                    .iter_mut()
                    .rev()
                    .find(|f| same_attempt(f))
                    .ok_or_else(|| {
                        format!(
                            "Dispatch has no recorded failure for #{issue} on attempt {attempt}."
                        )
                    })?;
                old.parking = Parking::Released;
            }
        }
        history.save(state)
    }

    fn pending<'a>(&'a self, records: &[Started]) -> Vec<&'a Failure> {
        let mut latest = BTreeMap::new();
        for r in records {
            if let Some(o) = &r.offer {
                latest.insert((&o.root, &o.repository, r.issue), r.attempt);
            }
        }
        self.0
            .iter()
            .filter(|f| {
                f.parking != Parking::Released
                    && f.failure.kind == Kind::Deterministic
                    && latest.get(&(&f.offer.root, &f.offer.repository, f.issue))
                        == Some(&f.attempt)
            })
            .collect()
    }

    pub(crate) fn transient(&self) -> Vec<&Failure> {
        self.0
            .iter()
            .filter(|f| f.failure.kind == Kind::Transient)
            .collect()
    }

    pub(crate) fn parked<'a>(&'a self, records: &[Started]) -> Vec<&'a Failure> {
        self.pending(records)
            .into_iter()
            .filter(|f| f.parking == Parking::Parked)
            .collect()
    }

    pub(super) fn matching(
        setup: &super::Setup,
        repository: &str,
        records: &[Started],
        open: &BTreeMap<u64, Issue>,
        candidate_tree: impl FnOnce(Instant) -> Result<String, Error>,
        deadline: Instant,
        dry_run: bool,
    ) -> Result<BTreeMap<u64, String>, Error> {
        let mut history = Self::read(&setup.state_dir)?;
        let mut blocked = BTreeMap::new();
        let mut changed = BTreeMap::new();
        let root = setup.root.canonicalize()?;
        let relevant: Vec<_> = history
            .pending(records)
            .into_iter()
            .filter(|f| f.offer.root == root && f.offer.repository == repository)
            .map(|f| {
                (
                    f,
                    open.get(&f.issue)
                        .is_some_and(|issue| issue.text_digest == f.offer.issue_text),
                )
            })
            .collect();
        let tree = relevant
            .iter()
            .any(|(_, same_text)| *same_text)
            .then(|| candidate_tree(deadline))
            .transpose()?;
        for (f, same_text) in relevant {
            let parking = if same_text
                && Some(&f.failure.tree) == tree.as_ref()
                && f.failure.definition_matches(&root, deadline)?
            {
                blocked.insert(f.issue, f.parked_message());
                Parking::Parked
            } else {
                Parking::InputsDiffer
            };
            if parking != f.parking {
                changed.insert((f.issue, f.attempt), parking);
            }
        }
        if !dry_run && !changed.is_empty() {
            for f in &mut history.0 {
                if let Some(&parking) = changed.get(&(f.issue, f.attempt))
                    && f.parking != Parking::Released
                {
                    f.parking = parking;
                }
            }
            history.save(&setup.state_dir)?;
        }
        Ok(blocked)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failure_history_from_a_newer_build_is_refused_naming_the_file() {
        let state = std::env::temp_dir().join(format!("ls-failures-newer-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&state);
        local::private_directory(&state).unwrap();
        local::replace_private(
            &state.join(DIR),
            FILE,
            br#"[{"parking":"from_the_future"}]"#,
        )
        .unwrap();
        let path = state.join(DIR).join(FILE).display().to_string();
        assert_eq!(
            History::read(&state).err().unwrap().to_string(),
            format!(
                "{path} was written by a newer LangSpan (`from_the_future` is unknown to this build); upgrade, or move {path} aside"
            )
        );
        std::fs::remove_dir_all(state).unwrap();
    }
}
