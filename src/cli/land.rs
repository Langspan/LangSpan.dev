use crate::flags::number;
use langspan::cli::options::no_unused_options;
use std::collections::BTreeMap;

pub(crate) fn land_commits(
    state_dir: &std::path::Path,
    commits: &[&str],
    options: &mut BTreeMap<String, String>,
    json: bool,
) -> Result<u8, langspan::Error> {
    let root = match options.remove("--root") {
        Some(root) => std::path::PathBuf::from(root),
        None => std::env::current_dir()?,
    };
    no_unused_options(options)?;
    let commits: Vec<String> = commits.iter().map(|commit| (*commit).to_owned()).collect();
    let mut said = Vec::new();
    let mut say = |text: String| match json {
        true => said.push(text),
        false => println!("{text}"),
    };
    let landed = langspan::checks::landing::land_commits(state_dir, &root, &commits, &mut say)?;
    if json {
        println!("{}", serde_json::json!({ "landed": landed, "said": said }));
    }
    Ok(u8::from(!landed))
}

/// `catch-up`: bring the checkout's branch up to date with the integration
/// branch file by file (`langspan::checks::integrate::catch_up`), then tell the
/// sessions whose edits it merged into, or whose edits hold it back.
pub(crate) fn catch_up(
    state_dir: &std::path::Path,
    apply: bool,
    options: &mut BTreeMap<String, String>,
    json: bool,
) -> Result<u8, langspan::Error> {
    use langspan::checks::integrate::catch_up::{self, CaughtUp};
    if apply {
        return Err(
            "catch-up has no dry run and takes no --apply: it changes the checkout when run".into(),
        );
    }
    let remote = options
        .remove("--remote")
        .unwrap_or_else(|| "origin".into());
    let onto = options.remove("--onto");
    let root = match options.remove("--root") {
        Some(root) => std::path::PathBuf::from(root),
        None => std::env::current_dir()?,
    };
    let prefer = catch_up::Prefer {
        upstream: options.remove("--upstream-wins").is_some(),
    };
    let timeout_s = number(options, "--timeout-s", catch_up::DEFAULT_TIMEOUT_S)?;
    no_unused_options(options)?;
    if !(1..=catch_up::MAX_TIMEOUT_S).contains(&timeout_s) {
        return Err(format!(
            "catch-up --timeout-s takes 1 to {} seconds",
            catch_up::MAX_TIMEOUT_S
        )
        .into());
    }
    let timeout = std::time::Duration::from_secs(timeout_s);
    let caught = catch_up::catch_up(&root, &remote, onto.as_deref(), prefer, timeout)?;
    let told = catch_up::tell(state_dir, &root, &caught);
    if json {
        let mut value = serde_json::to_value(&caught)?;
        if let Some(object) = value.as_object_mut() {
            object.insert("told".into(), serde_json::json!(told.as_ref().ok()));
            let not_told = told.as_ref().err().map(ToString::to_string);
            object.insert("not_told".into(), serde_json::json!(not_told));
        }
        println!("{value}");
        return Ok(caught.exit_code());
    }
    let shown = |path: &str| -> String {
        path.chars()
            .map(|c| if c.is_control() { '?' } else { c })
            .collect()
    };
    match &caught {
        CaughtUp::UpToDate { branch, upstream } => {
            println!("{branch} already contains {upstream}; nothing was changed.")
        }
        CaughtUp::Moved {
            branch,
            upstream,
            commit,
            taken,
            merged,
        } => {
            println!(
                "Moved {branch} to {commit}, which contains {upstream}: {} file(s) taken, {} merged into uncommitted edits.",
                taken.len(),
                merged.len()
            );
            for path in merged {
                println!("  merged into an edit: {}", shown(path));
            }
        }
        CaughtUp::Waiting {
            branch,
            upstream,
            left,
            ..
        } => {
            println!(
                "{branch} was not brought up to date with {upstream}; nothing was written or moved, because of:"
            );
            for left in left {
                println!("  {}: {}", shown(&left.path), left.why.says());
            }
            println!("Run catch-up again once those are resolved.");
        }
        CaughtUp::Raced {
            branch, written, ..
        } => println!(
            "{branch} or a file it changes moved while catch-up ran, so {branch} was not moved{}. Run it again.",
            if *written {
                "; the files it changes already hold the new versions"
            } else {
                " and nothing was written"
            }
        ),
    }
    match told {
        Ok(told) if !told.is_empty() => println!(
            "Told {} session(s) editing those files: {}.",
            told.len(),
            told.join(", ")
        ),
        Ok(_) => {}
        Err(e) => println!("The sessions editing those files were not told: {e}."),
    }
    Ok(caught.exit_code())
}

pub(crate) fn line(
    state_dir: &std::path::Path,
    form: &[&str],
    options: &BTreeMap<String, String>,
) -> Result<u8, langspan::Error> {
    no_unused_options(options)?;
    let here = std::env::current_dir()?;
    langspan::checks::landing::line(state_dir, &here, form, &mut |said| println!("{said}"))
}
