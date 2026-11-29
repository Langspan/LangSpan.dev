//! Worked examples (roadmap C11): `langspan example list` and `retire`, and
//! the record of an offer. Task lines, names, paths and signatures are
//! repository and prompt text: quoted, as data.

use super::ago;
use langspan_core::{ExampleDefinition, ListedExample, Outcome};

fn named(definitions: &[ExampleDefinition]) -> String {
    let names: Vec<String> = definitions
        .iter()
        .map(|d| format!("{:?} in {:?}", d.name, d.path))
        .collect();
    names.join(", ")
}

fn print_listed(listed: &ListedExample, wall_ms: u64) {
    let example = &listed.example;
    let mut state = Vec::new();
    match listed.fresh {
        Some(false) => state.push("stale: a helper it used changed or went, so it is not offered"),
        None => state.push("not checked against the index: not offered until it is"),
        Some(true) => {}
    }
    if listed.expired {
        state.push("expired: not offered");
    }
    if listed.offered {
        state.push("offered to this session");
    }
    println!(
        "{}  session {}  task {:?}  check {:?} passed, recorded {}{}",
        example.example_id,
        example.session_id,
        example.task,
        example.check_name,
        ago(wall_ms.saturating_sub(example.recorded_wall_ms)),
        state.iter().map(|s| format!("; {s}")).collect::<String>(),
    );
    println!("  added: {}", named(&example.added));
    if !example.used.is_empty() {
        println!("  used: {}", named(&example.used));
    }
    println!("  files: {:?}", example.files);
}

/// The human form of a worked-example outcome; any other is left alone.
pub(super) fn print(outcome: &Outcome) {
    match outcome {
        Outcome::Examples {
            workspace_id,
            examples,
        } => {
            if examples.is_empty() {
                println!("No worked example is kept for {workspace_id}.");
            }
            let wall_ms = crate::store::wall_now_ms();
            for listed in examples {
                print_listed(listed, wall_ms);
            }
        }
        Outcome::ExampleRetired {
            workspace_id,
            example_id,
            retired,
        } => {
            if *retired {
                println!("Retired example {example_id}: it is offered no more.");
            } else {
                println!(
                    "No worked example {example_id} is kept for {workspace_id}; nothing changed."
                );
            }
        }
        Outcome::ExampleShown {
            session_id,
            example_id,
            shown,
        } => {
            if *shown {
                println!("Example {example_id} is recorded as offered to {session_id}.");
            } else {
                println!(
                    "Example {example_id} was not recorded: it is gone, or {session_id} was offered it before."
                );
            }
        }
        _ => {}
    }
}
