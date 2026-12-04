//! Build a task ledger request for a joined agent.
use langspan_core::{Command, TaskAction};
use std::collections::BTreeMap;

const USAGE: &str = "Give task add a title or task claim|block|verify|release|done|reopen a task ID. Use task list to find the ID.";

pub(super) fn command(
    words: &[&str],
    options: &mut BTreeMap<String, String>,
) -> Result<Command, langspan::Error> {
    let session_id = options
        .remove("--session")
        .ok_or("task requires --session SESSION")?;
    let command = match words {
        ["add", title] => Command::TaskAdd {
            session_id,
            title: (*title).into(),
        },
        ["list"] => Command::TaskList {
            session_id,
            after: options.remove("--after"),
        },
        [action, task_id] => {
            let action = match *action {
                "claim" => TaskAction::Claim,
                "block" => TaskAction::Block,
                "verify" => TaskAction::Verify,
                "release" => TaskAction::Release,
                "done" => TaskAction::Done,
                "reopen" => TaskAction::Reopen,
                _ => return Err("unknown task action; run langspan --help".into()),
            };
            let reason = if action == TaskAction::Block {
                Some(
                    options
                        .remove("--reason")
                        .ok_or("task block requires --reason TEXT")?,
                )
            } else {
                None
            };
            let evidence = if action == TaskAction::Verify {
                Some(
                    options
                        .remove("--evidence")
                        .ok_or("task verify requires --evidence TEXT")?,
                )
            } else {
                None
            };
            Command::TaskUpdate {
                session_id,
                task_id: (*task_id).into(),
                action,
                reason,
                evidence,
            }
        }
        _ => return Err(USAGE.into()),
    };
    Ok(command)
}
