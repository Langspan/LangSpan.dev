//! `langspan refactor rename`, `refactor add-parameter` and `refactor
//! move`: the operations in `langspan::refactor`, with their plan printed
//! for a person.

use langspan::cli::options::no_unused_options;
use langspan::refactor::{
    AddParameter, Addition, Move, Names, Relocation, Rename, Report, add_parameter,
    move_definition, rename,
};
use std::collections::BTreeMap;

/// `refactor OPERATION WORKSPACE` (`words`), run and printed; its exit code.
pub(crate) fn refactor(
    state_dir: &std::path::Path,
    words: &[&str],
    symbols: &[String],
    apply: bool,
    options: &mut BTreeMap<String, String>,
    json: bool,
) -> Result<u8, langspan::Error> {
    let run = match words {
        [_, "rename", _] => refactor_rename,
        [_, "add-parameter", _] => refactor_add_parameter,
        [_, "move", _] => refactor_move,
        _ => {
            return Err("use `refactor rename WORKSPACE`, `refactor add-parameter WORKSPACE` or `refactor move WORKSPACE`".into());
        }
    };
    let workspace = words.get(2).copied().unwrap_or_default();
    run(state_dir, workspace, symbols, apply, options, json)
}

fn refactor_rename(
    state_dir: &std::path::Path,
    workspace: &str,
    symbols: &[String],
    apply: bool,
    options: &mut BTreeMap<String, String>,
    json: bool,
) -> Result<u8, langspan::Error> {
    let from = symbols
        .first()
        .ok_or("--symbol NAME is required: the definition to rename")?;
    let to = options
        .remove("--to")
        .ok_or("--to NAME is required: the definition's new name")?;
    let session = options.remove("--session");
    let request_id = options.remove("--request-id");
    no_unused_options(options)?;
    let report = rename(
        state_dir,
        &Rename {
            workspace,
            names: Names { from, to: &to },
            session: session.as_deref(),
            request_id: request_id.as_deref(),
            apply,
        },
    )?;
    let title = format!("Rename {from} to {to}");
    show(&report, &title, apply, session.as_deref(), json)
}

fn refactor_add_parameter(
    state_dir: &std::path::Path,
    workspace: &str,
    symbols: &[String],
    apply: bool,
    options: &mut BTreeMap<String, String>,
    json: bool,
) -> Result<u8, langspan::Error> {
    let symbol = symbols
        .first()
        .ok_or("--symbol NAME is required: the function to add a parameter to")?;
    let parameter = options.remove("--parameter").ok_or(
        "--parameter TEXT is required: the parameter as the definition writes it, for example 'retries: u32'",
    )?;
    let default = options.remove("--default").ok_or(
        "--default TEXT is required: the argument every call passes for it, for example 3",
    )?;
    let session = options.remove("--session");
    let request_id = options.remove("--request-id");
    no_unused_options(options)?;
    let report = add_parameter(
        state_dir,
        &AddParameter {
            workspace,
            addition: Addition {
                symbol,
                parameter: &parameter,
                default: &default,
            },
            session: session.as_deref(),
            request_id: request_id.as_deref(),
            apply,
        },
    )?;
    let title = format!("Add parameter {parameter} to {symbol}, passing {default} in each call");
    show(&report, &title, apply, session.as_deref(), json)
}

fn refactor_move(
    state_dir: &std::path::Path,
    workspace: &str,
    symbols: &[String],
    apply: bool,
    options: &mut BTreeMap<String, String>,
    json: bool,
) -> Result<u8, langspan::Error> {
    let symbol = symbols
        .first()
        .ok_or("--symbol NAME is required: the definition to move")?;
    let destination = options.remove("--to").ok_or(
        "--to FILE is required: the file it moves to, beside its own, for example src/transfer.rs",
    )?;
    let session = options.remove("--session");
    let request_id = options.remove("--request-id");
    no_unused_options(options)?;
    let report = move_definition(
        state_dir,
        &Move {
            workspace,
            relocation: Relocation {
                symbol,
                destination: &destination,
            },
            session: session.as_deref(),
            request_id: request_id.as_deref(),
            apply,
        },
    )?;
    let title = format!("Move {symbol} to {destination}");
    show(&report, &title, apply, session.as_deref(), json)
}

/// Print `report`; exit code 1 when `apply` wrote nothing.
fn show(
    report: &Report,
    title: &str,
    apply: bool,
    session: Option<&str>,
    json: bool,
) -> Result<u8, langspan::Error> {
    let code = u8::from(apply && !report.applied);
    if json {
        println!("{}", serde_json::to_string(report)?);
        return Ok(code);
    }
    let plan = &report.plan;
    let sites: usize = plan.files.iter().map(|file| file.lines.len()).sum();
    let place = plan
        .definition
        .as_ref()
        .map(|place| format!(" (defined at {}:{})", place.path, place.line))
        .unwrap_or_default();
    println!(
        "{title}{place}: {sites} line(s) in {} file(s).",
        plan.files.len()
    );
    print!("{}", report.diff);
    if !plan.unresolved.is_empty() {
        println!(
            "Not changed ({}), repository text shown as data:",
            plan.unresolved.len()
        );
        for mention in &plan.unresolved {
            println!(
                "  {}:{}: {}",
                mention.path,
                mention.line,
                mention.why.text()
            );
        }
    }
    match (&plan.refused, apply, report.applied) {
        (_, true, true) => println!(
            "Applied: {} file(s) written as one change of {}.",
            plan.files.len(),
            session.unwrap_or_default()
        ),
        (Some(why), true, _) => println!("Nothing was changed: {why}."),
        (Some(why), false, _) => {
            println!("Dry run: nothing was changed. --apply would change nothing: {why}.");
        }
        (None, _, _) => println!(
            "Dry run: nothing was changed. Add --apply --session ID to write it as that session's change."
        ),
    }
    Ok(code)
}
