//! Recipes (roadmap B20, issue #36): a named list of refactor steps that
//! the owner keeps in the state directory's `recipes/`, never read from a
//! repository. `NAME.json` holds a JSON array of steps, each the fields of
//! the MCP tool `langspan_refactor`: `operation` (`rename`,
//! `add_parameter` or `move`), `symbol`, and `to`, `parameter` and
//! `default` as the operation needs.
//!
//! A dry run plans the first step only: a later step's plan depends on the
//! files the steps before it write. With `apply`, the steps run in order,
//! each its own admitted change of the session; a step after the first
//! waits, within a bound, for the index to see the step before it. The run
//! stops at the first step that is not applied, and says which were.

use super::{
    AddParameter, Addition, Move, Names, Relocation, Rename, Report, add_parameter,
    move_definition, plan::waits_for_index, rename,
};
use std::{
    fs,
    path::Path,
    time::{Duration, Instant},
};

/// Steps in one recipe, at most.
const MAX_STEPS: usize = 16;
/// The longest recipe file read.
const MAX_BYTES: u64 = 64 * 1024;
/// How long a step waits for the index to see the step before it.
const CATCH_UP: Duration = Duration::from_secs(20);

/// One refactor, as the MCP tool takes it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Step {
    pub operation: StepKind,
    pub symbol: String,
    #[serde(default)]
    pub to: Option<String>,
    #[serde(default)]
    pub parameter: Option<String>,
    #[serde(default)]
    pub default: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StepKind {
    Rename,
    AddParameter,
    Move,
}

/// Where a step runs, as whom, and whether it writes; as `Rename`'s.
pub struct On<'a> {
    pub workspace: &'a str,
    pub session: Option<&'a str>,
    pub request_id: Option<&'a str>,
    pub apply: bool,
}

impl Step {
    /// Plan the step, and with `apply` write it.
    pub(crate) fn run(&self, state_dir: &Path, on: &On) -> Result<Report, crate::Error> {
        fn needs<'a>(field: &'a Option<String>, name: &str) -> Result<&'a str, crate::Error> {
            field
                .as_deref()
                .ok_or_else(|| format!("this operation needs {name}").into())
        }
        let (workspace, session, request_id, apply) =
            (on.workspace, on.session, on.request_id, on.apply);
        let symbol = self.symbol.as_str();
        match self.operation {
            StepKind::Rename => {
                let to = needs(&self.to, "to: the new name")?;
                let names = Names { from: symbol, to };
                let request = Rename {
                    workspace,
                    names,
                    session,
                    request_id,
                    apply,
                };
                rename(state_dir, &request)
            }
            StepKind::AddParameter => {
                let addition = Addition {
                    symbol,
                    parameter: needs(&self.parameter, "parameter: the parameter's text")?,
                    default: needs(&self.default, "default: the argument each call passes")?,
                };
                let request = AddParameter {
                    workspace,
                    addition,
                    session,
                    request_id,
                    apply,
                };
                add_parameter(state_dir, &request)
            }
            StepKind::Move => {
                let destination = needs(&self.to, "to: the file it moves to")?;
                let relocation = Relocation {
                    symbol,
                    destination,
                };
                let request = Move {
                    workspace,
                    relocation,
                    session,
                    request_id,
                    apply,
                };
                move_definition(state_dir, &request)
            }
        }
    }
}

/// A recipe run: each step planned, in order, and how many were written.
#[derive(Debug, serde::Serialize)]
pub struct RecipeReport {
    pub recipe: String,
    /// The operation of every step, in order.
    pub operations: Vec<StepKind>,
    /// The steps planned: the first alone in a dry run; with apply, each
    /// one run, the last of them the one that stopped it, if any.
    pub steps: Vec<Report>,
    /// Steps written, in order from the first.
    pub applied: usize,
}

/// Run recipe `name` from `state_dir`'s `recipes/`. `Err`: the recipe or
/// a step could not be read or asked for; a refusal is a step's
/// `plan.refused`.
pub fn run(state_dir: &Path, name: &str, on: &On) -> Result<RecipeReport, crate::Error> {
    let steps = load(state_dir, name)?;
    let base = on.request_id.map_or_else(super::unique, str::to_owned);
    let mut report = RecipeReport {
        recipe: name.into(),
        operations: steps.iter().map(|step| step.operation).collect(),
        steps: Vec::new(),
        applied: 0,
    };
    for (number, step) in steps.iter().enumerate() {
        let request_id = format!("{base}-{}", number + 1);
        let at = On {
            request_id: Some(&request_id),
            ..*on
        };
        let deadline = Instant::now() + CATCH_UP;
        let planned = loop {
            let planned = step.run(state_dir, &at)?;
            let behind = planned.plan.refused.as_deref().is_some_and(waits_for_index);
            if number == 0 || planned.applied || !behind || Instant::now() >= deadline {
                break planned;
            }
            std::thread::sleep(Duration::from_millis(200));
        };
        let applied = planned.applied;
        report.steps.push(planned);
        if !applied {
            break;
        }
        report.applied += 1;
    }
    Ok(report)
}

/// The recipe's steps. Its name is a file name of letters, digits, `-` and
/// `_`; the file is a regular file, not a symbolic link, of at most 64 KiB.
fn load(state_dir: &Path, name: &str) -> Result<Vec<Step>, crate::Error> {
    let named = !name.is_empty()
        && name.len() <= 64
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if !named {
        return Err(format!(
            "{name:?} is not a recipe name: use letters, digits, - and _, at most 64"
        )
        .into());
    }
    let path = state_dir.join("recipes").join(format!("{name}.json"));
    let regular = fs::symlink_metadata(&path)
        .ok()
        .filter(|meta| meta.is_file() && meta.len() <= MAX_BYTES);
    let Some(_) = regular else {
        return Err(format!(
            "no recipe {name}: write its steps as a JSON array to {}, a regular file of at most 64 KiB",
            path.display()
        )
        .into());
    };
    parse(&fs::read(&path)?).map_err(|why| format!("{}: {why}", path.display()).into())
}

/// A recipe file's steps: a JSON array of 1 to `MAX_STEPS` steps.
fn parse(bytes: &[u8]) -> Result<Vec<Step>, crate::Error> {
    let steps: Vec<Step> = serde_json::from_slice(bytes).map_err(|error| {
        format!("not a JSON array of steps ({error}); each step is {{\"operation\": \"rename\", \"symbol\": \"old\", \"to\": \"new\"}} or the like")
    })?;
    if steps.is_empty() || steps.len() > MAX_STEPS {
        return Err(format!("a recipe has 1 to {MAX_STEPS} steps, not {}", steps.len()).into());
    }
    Ok(steps)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_recipe_is_an_array_of_one_to_sixteen_known_steps() {
        let steps = parse(br#"[{"operation": "rename", "symbol": "upload", "to": "put_file"},
            {"operation": "add_parameter", "symbol": "put_file", "parameter": "retries: u32", "default": "3"},
            {"operation": "move", "symbol": "put_file", "to": "src/transfer.rs"}]"#)
        .unwrap();
        let operations: Vec<StepKind> = steps.iter().map(|step| step.operation).collect();
        assert_eq!(
            operations,
            [StepKind::Rename, StepKind::AddParameter, StepKind::Move]
        );
        assert_eq!(steps[1].parameter.as_deref(), Some("retries: u32"));
        let error = |bytes: &[u8]| parse(bytes).unwrap_err().to_string();
        assert!(error(b"[]").contains("1 to 16 steps, not 0"));
        let many = format!(
            "[{}]",
            vec![r#"{"operation":"rename","symbol":"a","to":"b"}"#; 17].join(",")
        );
        assert!(error(many.as_bytes()).contains("not 17"));
        for bad in [
            &br#"{"operation": "rename"}"#[..],
            br#"[{"operation": "delete", "symbol": "a"}]"#,
            br#"[{"operation": "rename", "symbol": "a", "run": "rm -rf /"}]"#,
            b"not json",
        ] {
            assert!(error(bad).starts_with("not a JSON array of steps"));
        }
    }

    /// The state directory's files are what is read: a temporary one.
    #[cfg(unix)]
    #[test]
    fn a_recipe_is_read_only_from_the_state_directory_by_a_plain_name() {
        let state = std::env::temp_dir().join(format!(
            "ls-recipe-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let recipes = state.join("recipes");
        fs::create_dir_all(&recipes).unwrap();
        fs::write(
            recipes.join("tidy.json"),
            r#"[{"operation": "rename", "symbol": "a", "to": "b"}]"#,
        )
        .unwrap();
        assert_eq!(load(&state, "tidy").unwrap().len(), 1);
        for name in ["../tidy", "tidy.json", "", "a/b"] {
            let error = load(&state, name).unwrap_err().to_string();
            assert!(error.contains("is not a recipe name"), "{name}: {error}");
        }
        assert!(
            load(&state, "missing")
                .unwrap_err()
                .to_string()
                .starts_with("no recipe missing: write its steps")
        );
        std::os::unix::fs::symlink(recipes.join("tidy.json"), recipes.join("link.json")).unwrap();
        assert!(
            load(&state, "link")
                .unwrap_err()
                .to_string()
                .starts_with("no recipe link")
        );
        fs::write(recipes.join("big.json"), vec![b' '; 64 * 1024 + 1]).unwrap();
        assert!(
            load(&state, "big")
                .unwrap_err()
                .to_string()
                .starts_with("no recipe big")
        );
        fs::remove_dir_all(&state).unwrap();
    }
}
