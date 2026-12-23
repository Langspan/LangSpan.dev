use super::gate::{Config, UNLANDED_LIMIT};
use crate::{Error, checks::integrate, git, ownership::commit::mine_session_from_reflog};
use std::{collections::BTreeMap, path::Path, time::Instant};

pub(super) fn commits(
    root: &Path,
    config: &Config,
    session: &str,
    tip: &str,
    deadline: Instant,
) -> Result<Vec<String>, Error> {
    let base = integrate::remote_tip(root, &config.remote, &config.onto, deadline)?;
    let range = format!("{base}..{tip}");
    let history = git::output(
        root,
        &["rev-list", "--reverse", "--parents", &range, "--"],
        deadline,
        UNLANDED_LIMIT,
    )?;
    let recovery = format!(
        "name the producer's reviewed commit IDs oldest first with `langspan land COMMIT... --submit --session {}`",
        crate::checks::landing::shell_word(session)
    );
    let mut commits = Vec::new();
    for line in std::str::from_utf8(&history)?.lines() {
        let mut words = line.split_ascii_whitespace();
        let (Some(oid), Some(_parent), None) = (words.next(), words.next(), words.next()) else {
            return Err(format!(
                "the reviewed range {range} is not linear from the integration branch; {recovery}"
            )
            .into());
        };
        commits.push(oid.to_owned());
    }
    if commits.is_empty() {
        return Err(format!(
            "{tip} is already on {}/{}; inspect the existing landing receipt",
            config.remote, config.onto
        )
        .into());
    }
    let mut verified: BTreeMap<_, _> = commits
        .iter()
        .map(|oid| (oid.as_str(), oid == tip))
        .collect();
    let moves = git::output(
        root,
        &[
            "log",
            "--walk-reflogs",
            "--all",
            "--fixed-strings",
            "--grep-reflog=langspan commit --mine ",
            "--format=%H %gs",
            "--",
        ],
        deadline,
        UNLANDED_LIMIT,
    )?;
    for line in std::str::from_utf8(&moves)?.lines() {
        if let Some((oid, message)) = line.split_once(' ')
            && let Some(found) = verified.get_mut(oid)
            && let Some(producer) = mine_session_from_reflog(message)
        {
            if producer != session {
                return Err(format!("commit {oid} belongs to another session; {recovery}").into());
            }
            *found = true;
        }
    }
    if let Some((oid, _)) = verified.into_iter().find(|(_, found)| !found) {
        return Err(format!("cannot verify the producer of commit {oid}; {recovery}").into());
    }
    Ok(commits)
}

#[cfg(test)]
#[path = "../../../tests/properties/landing_review.rs"]
mod landing_properties;
