//! The agent-written task text and the state the coordinator recorded.
use crate::text::clean;
use langspan_core::{LedgerTask, TaskState};

pub(super) fn print(tasks: &[LedgerTask], next: Option<&str>) {
    if tasks.is_empty() {
        println!("No tasks on this page.");
    }
    for task in tasks {
        let state = match task.state {
            TaskState::Open => "open",
            TaskState::Claimed => "claimed",
            TaskState::Blocked => "blocked",
            TaskState::Verified => "verified",
            TaskState::Done => "done",
        };
        println!(
            "{} · {state} · agent title {:?}",
            task.task_id,
            clean(&task.title, 200)
        );
        if let Some(owner) = &task.owner {
            println!("  Owner: {owner}");
        }
        if let Some(reason) = &task.reason {
            println!("  Agent reason: {:?}", clean(reason, 200));
        }
        if let Some(evidence) = &task.evidence {
            println!("  Agent evidence: {:?}", clean(evidence, 400));
        }
    }
    if let Some(id) = next {
        println!("Next page: repeat task list with --after {id}.");
    }
}
