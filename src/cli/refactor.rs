//! `langspan refactor rename`, `refactor add-parameter`, `refactor move`
//! and `refactor recipe`: the operations in `langspan::refactor`, with
//! their plan printed for a person.

use langspan::cli::options::no_unused_options;
use langspan::refactor::{
    AddParameter, Addition, Move, Names, On, Relocation, Rename, Report, add_parameter,
    move_definition, rename, run_recipe,
};
use std::collections::BTreeMap;
use std::path::Path;

/// `refactor OPERATION WORKSPACE` (`words`), run and printed; its exit code.
pub(crate) fn refactor(
    state_dir: &Path,
    words: &[&str],
    symbols: &[String],
    apply: bool,
    options: &mut BTreeMap<String, String>,
    json: bool,
) -> Result<u8, langspan::Error> {
    let [
        _,
        op @ ("rename" | "add-parameter" | "move" | "recipe"),
        workspace,
    ] = words
    else {
        return Err("use `refactor rename WORKSPACE`, `refactor add-parameter WORKSPACE`, `refactor move WORKSPACE` or `refactor recipe WORKSPACE`".into());
    };
    let session = options.remove("--session");
    let request_id = options.remove("--request-id");
    let (session, request_id) = (session.as_deref(), request_id.as_deref());
    if *op == "recipe" {
        let on = On {
            workspace,
            session,
            request_id,
            apply,
        };
        return refactor_recipe(state_dir, &on, options, json);
    }
    let (report, title) = match *op {
        "rename" => {
            let from = symbols
                .first()
                .ok_or("--symbol NAME is required: the definition to rename")?;
            let to = options
                .remove("--to")
                .ok_or("--to NAME is required: the definition's new name")?;
            no_unused_options(options)?;
            let report = rename(
                state_dir,
                &Rename {
                    workspace,
                    names: Names { from, to: &to },
                    session,
                    request_id,
                    apply,
                },
            )?;
            (report, format!("Rename {from} to {to}"))
        }
        "add-parameter" => {
            let symbol = symbols
                .first()
                .ok_or("--symbol NAME is required: the function to add a parameter to")?;
            let parameter = options.remove("--parameter").ok_or(
                "--parameter TEXT is required: the parameter as the definition writes it, for example 'retries: u32'",
            )?;
            let default = options.remove("--default").ok_or(
                "--default TEXT is required: the argument every call passes for it, for example 3",
            )?;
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
                    session,
                    request_id,
                    apply,
                },
            )?;
            (
                report,
                format!("Add parameter {parameter} to {symbol}, passing {default} in each call"),
            )
        }
        _ => {
            let symbol = symbols
                .first()
                .ok_or("--symbol NAME is required: the definition to move")?;
            let destination = options.remove("--to").ok_or(
                "--to FILE is required: the file it moves to, beside its own, for example src/transfer.rs",
            )?;
            no_unused_options(options)?;
            let report = move_definition(
                state_dir,
                &Move {
                    workspace,
                    relocation: Relocation {
                        symbol,
                        destination: &destination,
                    },
                    session,
                    request_id,
                    apply,
                },
            )?;
            (report, format!("Move {symbol} to {destination}"))
        }
    };
    show(&report, &title, apply, session, json)
}

fn refactor_recipe(
    state_dir: &Path,
    on: &On<'_>,
    options: &mut BTreeMap<String, String>,
    json: bool,
) -> Result<u8, langspan::Error> {
    let name = options
        .remove("--name")
        .ok_or("--name NAME is required: the recipe, recipes/NAME.json in the state directory")?;
    no_unused_options(options)?;
    if on.apply && on.session.is_none() {
        return Err("--apply needs --session ID: the session the change is journaled as (SOURCE.HOST, as `langspan status` shows it)".into());
    }
    let report = run_recipe(state_dir, &name, on)?;
    let total = report.operations.len();
    let code = u8::from(on.apply && report.applied < total);
    if json {
        println!("{}", serde_json::to_string(&report)?);
        return Ok(code);
    }
    println!("Recipe {name}: {total} step(s).");
    for (number, step) in report.steps.iter().enumerate() {
        let plan = &step.plan;
        let title = match plan.parameter.as_ref() {
            Some(added) => format!("add parameter {} to {}", added.text, plan.from),
            None => format!("{} to {}", plan.from, plan.to),
        };
        let title = format!("Step {} of {total}, {title}", number + 1);
        show(step, &title, on.apply, on.session, false)?;
    }
    if on.apply {
        println!("Applied {} of {total} step(s).", report.applied);
    } else if total > 1 {
        println!("Steps 2 to {total} are planned when --apply has written the step before each.");
    }
    Ok(code)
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
