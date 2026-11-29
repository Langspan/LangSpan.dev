//! `langspan refactor rename`: the operation in `langspan::refactor`, with
//! its plan printed for a person.

use langspan::cli::options::no_unused_options;
use langspan::refactor::{Names, Rename, rename};
use std::collections::BTreeMap;

pub(crate) fn refactor_rename(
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
    let code = u8::from(apply && !report.applied);
    if json {
        println!("{}", serde_json::to_string(&report)?);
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
        "Rename {from} to {to}{place}: {sites} line(s) in {} file(s).",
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
            session.as_deref().unwrap_or_default()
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
