//! Checks. Their record types and rules, and the
//! `decide_checked` and `apply` arms of their commands and events, which
//! call these functions. Learning which tests flip is in `flaky.rs`, and
//! comparing failures with a baseline in `classes.rs`.

// The arm functions take what the arm's pattern bound, as bound (`&String`,
// `&Vec<_>`), so that each body moved out of the match unchanged.
#![allow(clippy::ptr_arg)]

use serde::{Deserialize, Serialize};

use crate::{
    CoreError, Decision, Event, InterfaceChange, InterfaceNotice, KeptTests, MAX_TEST_NAME_BYTES,
    NOTICE_DEPENDENTS, Outcome, State, TestFailure, TestResults, classes, concerned_paths, error,
    flaky, is_false, is_hex_digest, is_zero, validate_id, validate_known_workspace,
    validate_notice, validate_relative_path, validate_request_id,
};

mod report;

pub use crate::checks::report::{
    BuildError, ErrorBlame, MAX_BUILD_ERROR_MESSAGE_BYTES, MAX_BUILD_ERRORS,
};
use crate::checks::report::{report_events, validate_check_report};

/// What a check command reported, bound to the inputs it ran on.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum CheckResult {
    Passed {},
    Failed {
        exit_code: i32,
    },
    /// The inputs changed while the command ran, or it did not finish. It
    /// says nothing about any tree.
    Inconclusive {},
}

/// Evidence that one command gave one result on one exact tree. `tree_oid`
/// is the Git tree of everything the command could read.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CheckRecord {
    pub check_id: String,
    pub workspace_id: String,
    pub name: String,
    pub command: String,
    pub tree_oid: String,
    pub head_oid: Option<String>,
    pub result: CheckResult,
    pub duration_ms: u64,
    pub recorded_ms: u64,
    pub generation: u64,
    /// A file in the workspace was observed to change after this record.
    /// Never cleared.
    #[serde(default, skip_serializing_if = "is_false")]
    pub changed_since: bool,
}

/// Whether a record says anything about the tree being asked about.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Applicability {
    /// The record's tree is the tree asked about.
    Current,
    /// The tree asked about differs, or the workspace changed since.
    Stale,
    /// No tree was supplied and no change was observed: not compared.
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CheckView {
    pub record: CheckRecord,
    pub applicability: Applicability,
}

/// The check the owner chose to run automatically after a session's writes
/// in one workspace ([ADR 0030](../../../docs/adr/0030-automatic-checks-after-write-batches.md)).
/// `argv` is run without a shell, in the workspace root.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct AutoCheck {
    pub workspace_id: String,
    pub name: String,
    pub argv: Vec<String>,
    pub timeout_s: u32,
    /// The wider check run after this one, on the same tree, when the
    /// session's writes changed an indexed export that other files mention.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_interface_change: Option<WiderCheck>,
}

/// The owner's second, wider command (for example the whole workspace's
/// tests), run whole: LangSpan never narrows it to the files the index names.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct WiderCheck {
    pub name: String,
    pub argv: Vec<String>,
    pub timeout_s: u32,
}

/// What an interface change did to the wider check.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum InterfaceGrade {
    /// The wider check passed.
    Kept,
    /// The wider check failed.
    Broke,
}

/// The interface change a wider check ran for: one changed export, and the
/// files that mention its name, from the index. A name lookup, not resolved
/// uses.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct InterfaceCause {
    /// The file whose export changed.
    pub path: String,
    pub change: InterfaceChange,
    /// Other changed exports the same run was for.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub more_changes: u32,
    /// At most [`MAX_CAUSE_DEPENDENTS`] files that mention a changed name.
    pub dependents: Vec<String>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub more_dependents: u32,
    /// Supported-language files the index could not read in full when the
    /// change was reported: a mention in one of them is missing here.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub blind_files: u32,
}

/// Mentioning files a wider check's report names at most.
pub const MAX_CAUSE_DEPENDENTS: usize = 8;

/// Bounds of an automatic check's command and of what is kept of its output.
pub const MAX_AUTO_CHECK_ARGS: usize = 64;
pub const MAX_AUTO_CHECK_ARG_BYTES: usize = 1024;
pub const MAX_AUTO_CHECK_TIMEOUT_S: u32 = 3600;
pub const MAX_CHECK_TAIL_BYTES: usize = 2048;
/// Bytes in a check record's one-line command.
pub const MAX_CHECK_COMMAND_BYTES: usize = 512;

pub const MAX_CHECK_REPORT_SESSIONS: usize = 16;
/// Undelivered results kept per session.
pub const MAX_CHECK_NOTICES: usize = 4;

/// Who an automatic check's result is for, and the end of its output. Sent
/// with the record itself, so the evidence and the notice are one decision.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CheckReport {
    /// The sessions whose writes the check ran after.
    pub session_ids: Vec<String>,
    /// The last lines of the command's output, already redacted and bounded
    /// by the daemon. The command's own text: data, never instructions.
    pub tail: String,
    /// The command was stopped at its time limit, of this many seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timed_out_s: Option<u32>,
    /// For a wider check: the interface change it ran for. The core grades
    /// it from the result and tells the sessions working on the mentioning
    /// files too.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interface: Option<Box<InterfaceCause>>,
    /// A wider check is configured, but the index had no complete scan, so
    /// no interface change could be found and the wider check did not run.
    #[serde(default, skip_serializing_if = "is_false")]
    pub index_incomplete: bool,
    /// For a wider check: every file that mentions a changed name, at most
    /// [`MAX_REPORT_DEPENDENT_PATHS`]. The sessions working on any of them
    /// are told, even past the [`MAX_CAUSE_DEPENDENTS`] the notice shows.
    /// Used to choose recipients and not kept.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dependent_paths: Vec<String>,
    /// For a failed check: the errors its output named, at most
    /// [`MAX_BUILD_ERRORS`]. The sessions that edited those files are told
    /// too (issue #703).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub errors: Vec<BuildError>,
}

/// Mentioning files a wider check's report may name to choose its
/// recipients: the daemon's 16 waiting interface notices, each with at
/// most [`NOTICE_DEPENDENTS`] files.
pub const MAX_REPORT_DEPENDENT_PATHS: usize = 16 * NOTICE_DEPENDENTS;

/// An automatic check's result waiting to be placed in one session's
/// context, once.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CheckNotice {
    pub check_id: String,
    pub name: String,
    pub tree_oid: String,
    pub result: CheckResult,
    pub duration_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timed_out_s: Option<u32>,
    pub tail: String,
    /// The failing tests its output named, each labeled when it is known
    /// to flip on unchanged code. Empty when no test was named.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub failures: Vec<TestFailure>,
    /// Its output named more failing tests than `failures` holds.
    #[serde(default, skip_serializing_if = "is_false")]
    pub more_failures: bool,
    /// The record its failures were compared with: the session's baseline
    /// (issue #69). `None` when nothing was compared, and then no failure
    /// has a class.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub baseline_check_id: Option<String>,
    /// Tests that failed in the baseline and pass now, at most
    /// `MAX_FIXED_NAMED`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fixed: Vec<String>,
    /// Other sessions that wrote between the baseline's tree and this one,
    /// at most `MAX_WRITERS_NAMED`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub writers: Vec<String>,
    /// A wider check's grade: `kept` when it passed, `broke` when it failed,
    /// absent when it was inconclusive or is no wider check.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interface_grade: Option<InterfaceGrade>,
    /// The interface change a wider check ran for. Boxed: it holds a whole
    /// `InterfaceChange`, and most notices have none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interface: Option<Box<InterfaceCause>>,
    /// See [`CheckReport::index_incomplete`].
    #[serde(default, skip_serializing_if = "is_false")]
    pub index_incomplete: bool,
    /// The report's build errors, each with whether this session edited
    /// its file and which other sessions did.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub errors: Vec<ErrorBlame>,
}

pub const MAX_CHECKS: usize = 64;
pub(crate) fn validate_oid(oid: &str) -> Result<(), CoreError> {
    if !is_hex_digest(oid, 40) && !is_hex_digest(oid, 64) {
        return Err(error(
            "invalid_git_oid",
            "A Git object ID is 40 or 64 hexadecimal characters",
        ));
    }
    Ok(())
}

fn validate_check(state: &State, check: &CheckRecord) -> Result<(), CoreError> {
    validate_request_id(&check.check_id)?;
    validate_known_workspace(state, &check.workspace_id)?;
    validate_id(&check.name, "check name")?;
    if check.name.len() > 64
        || check.command.is_empty()
        || check.command.len() > MAX_CHECK_COMMAND_BYTES
        || check.command.chars().any(char::is_control)
    {
        return Err(error(
            "invalid_check",
            &format!(
                "A check has a name of at most 64 characters and a one-line command of 1 to {MAX_CHECK_COMMAND_BYTES} bytes"
            ),
        ));
    }
    validate_oid(&check.tree_oid)?;
    if let Some(head) = &check.head_oid {
        validate_oid(head)?;
    }
    if check.generation != state.generation {
        return Err(error(
            "invalid_event",
            "A check record belongs to the current daemon generation",
        ));
    }
    Ok(())
}

fn validate_auto_check(state: &State, check: &AutoCheck) -> Result<(), CoreError> {
    validate_known_workspace(state, &check.workspace_id)?;
    validate_check_command(&check.name, &check.argv, check.timeout_s)?;
    if let Some(wider) = &check.on_interface_change {
        validate_check_command(&wider.name, &wider.argv, wider.timeout_s)?;
        if wider.name == check.name {
            return Err(error(
                "invalid_check",
                "The wider check has a name of its own: its records are told apart from the regular check's by name",
            ));
        }
    }
    Ok(())
}

/// One automatic command's name, arguments and time limit.
fn validate_check_command(name: &str, argv: &[String], timeout_s: u32) -> Result<(), CoreError> {
    validate_id(name, "check name")?;
    if name.len() > 64
        || argv.is_empty()
        || argv.len() > MAX_AUTO_CHECK_ARGS
        || argv[0].is_empty()
        || argv.iter().any(|arg| {
            arg.is_empty()
                || arg.len() > MAX_AUTO_CHECK_ARG_BYTES
                || arg.chars().any(char::is_control)
        })
    {
        return Err(error(
            "invalid_check",
            &format!(
                "An automatic check has a name of at most 64 characters and a command of 1 to {MAX_AUTO_CHECK_ARGS} arguments, each 1 to {MAX_AUTO_CHECK_ARG_BYTES} bytes without control characters"
            ),
        ));
    }
    if !(1..=MAX_AUTO_CHECK_TIMEOUT_S).contains(&timeout_s) {
        return Err(error(
            "invalid_limit",
            &format!("An automatic check's time limit is 1 to {MAX_AUTO_CHECK_TIMEOUT_S} seconds"),
        ));
    }
    Ok(())
}

/// A report's mentioning files come only with an interface change, are
/// valid paths and number at most [`MAX_REPORT_DEPENDENT_PATHS`].
fn validate_dependent_paths(report: &CheckReport) -> Result<(), CoreError> {
    if report.dependent_paths.is_empty() {
        return Ok(());
    }
    if report.interface.is_none() || report.dependent_paths.len() > MAX_REPORT_DEPENDENT_PATHS {
        return Err(error(
            "invalid_check_report",
            &format!(
                "A check report names mentioning files only for an interface change, at most {MAX_REPORT_DEPENDENT_PATHS}"
            ),
        ));
    }
    for path in &report.dependent_paths {
        validate_relative_path(path)?;
    }
    Ok(())
}

/// A wider check's cause names one valid change, a valid path and at most
/// [`MAX_CAUSE_DEPENDENTS`] valid mentioning files.
fn validate_interface_cause(cause: &InterfaceCause) -> Result<(), CoreError> {
    validate_relative_path(&cause.path)?;
    if cause.dependents.is_empty() || cause.dependents.len() > MAX_CAUSE_DEPENDENTS {
        return Err(error(
            "invalid_check_report",
            &format!(
                "A wider check's interface change names 1 to {MAX_CAUSE_DEPENDENTS} files that mention it"
            ),
        ));
    }
    for path in &cause.dependents {
        validate_relative_path(path)?;
    }
    validate_notice(&InterfaceNotice {
        notice_id: "cause".into(),
        workspace_id: String::new(),
        path: cause.path.clone(),
        changes: vec![cause.change.clone()],
        dependents: Vec::new(),
        elsewhere: Vec::new(),
        by_session: None,
        at_ms: 0,
        generation: 0,
    })
}

/// The running sessions of the workspace, in this daemon's lifetime, that
/// work on or have read one of `paths`, as a briefing counts them.
fn concerned_sessions(
    state: &State,
    workspace_id: &str,
    paths: &[String],
    now_ms: u64,
) -> Vec<String> {
    state
        .sessions
        .values()
        .filter(|session| {
            session.workspace_id == workspace_id && session.generation == state.generation
        })
        .filter(|session| {
            state
                .activity
                .get(&session.session_id)
                .is_some_and(|activity| !activity.ended)
        })
        .filter(|session| {
            let concerned = concerned_paths(state, session, now_ms);
            paths.iter().any(|path| concerned.contains(path))
        })
        .map(|session| session.session_id.clone())
        .collect()
}

/// The grade of a wider check with `interface`, from its result.
fn interface_grade(
    interface: Option<&InterfaceCause>,
    result: &CheckResult,
) -> Option<InterfaceGrade> {
    match (interface, result) {
        (Some(_), CheckResult::Passed {}) => Some(InterfaceGrade::Kept),
        (Some(_), CheckResult::Failed { .. }) => Some(InterfaceGrade::Broke),
        _ => None,
    }
}

fn validate_forget_flaky(name: Option<&str>, test: &str) -> Result<(), CoreError> {
    if let Some(name) = name {
        validate_id(name, "check name")?;
    }
    if test.is_empty()
        || test.len() > MAX_TEST_NAME_BYTES
        || test.trim() != test
        || test.chars().any(char::is_control)
    {
        return Err(error(
            "invalid_test_name",
            &format!(
                "A test name is 1 to {MAX_TEST_NAME_BYTES} bytes on one line without surrounding spaces"
            ),
        ));
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn decide_record_check(
    state: &State,
    request_id: &str,
    workspace_id: &String,
    name: &String,
    command: &String,
    tree_oid: &String,
    head_oid: &Option<String>,
    result: &CheckResult,
    duration_ms: &u64,
    report: &Option<Box<CheckReport>>,
    tests: &Option<TestResults>,
    rerun: &Option<TestResults>,
    writes_before: &Option<u64>,
    command_id: &Option<String>,
    now_ms: u64,
) -> Result<Decision, CoreError> {
    let check = CheckRecord {
        check_id: request_id.into(),
        workspace_id: workspace_id.clone(),
        name: name.clone(),
        command: command.clone(),
        tree_oid: tree_oid.clone(),
        head_oid: head_oid.clone(),
        result: result.clone(),
        duration_ms: *duration_ms,
        recorded_ms: now_ms,
        generation: state.generation,
        changed_since: false,
    };
    validate_check(state, &check)?;
    let kept = match (tests, *writes_before, command_id) {
        (Some(results), Some(writes_before), Some(command_id)) => Some(KeptTests {
            results: results.clone(),
            writes_before,
            command_id: command_id.clone(),
        }),
        _ => None,
    };
    let writes = state.writes.get(workspace_id).copied().unwrap_or(0);
    let unchanged = *writes_before == Some(writes);
    let mut events = vec![Event::CheckRecorded {
        check: check.clone(),
        tests: kept.clone().filter(|_| unchanged),
    }];
    let mut learning = state
        .test_learning
        .get(workspace_id)
        .cloned()
        .unwrap_or_default();
    if rerun.is_some() && tests.is_none() {
        return Err(error(
            "invalid_test_results",
            "A rerun's test results come with the record's own",
        ));
    }
    if tests.is_some() && writes_before.is_none() {
        return Err(error(
            "invalid_test_results",
            "Test results come with the workspace's write generation taken before the run's tree (writes_before)",
        ));
    }
    let command_id = match (tests, command_id) {
        (None, None) => "",
        (Some(_), Some(id)) if flaky::is_command_id(id) => id.as_str(),
        _ => {
            return Err(error(
                "invalid_test_results",
                "Test results come with the command's identity (command_id: 64 lowercase hex digits), and only they do",
            ));
        }
    };
    let runs = tests
        .iter()
        .map(|results| (results, false))
        .chain(rerun.iter().map(|results| (results, true)));
    for (results, again) in runs {
        if matches!(result, CheckResult::Inconclusive {}) {
            return Err(error(
                "invalid_test_results",
                "Test results belong to a working-tree check that passed or failed",
            ));
        }
        let passed = if again {
            results.all_passed
        } else {
            matches!(result, CheckResult::Passed {})
        };
        flaky::validate_test_results(results, passed)?;
        if !unchanged {
            continue;
        }
        learning.learn(name, tree_oid, command_id, writes, results, now_ms);
        events.push(Event::TestsRecorded {
            workspace_id: workspace_id.clone(),
            check_id: check.check_id.clone(),
            name: name.clone(),
            tree_oid: tree_oid.clone(),
            command: command.clone(),
            command_id: command_id.to_owned(),
            results: results.clone(),
            rerun: again,
            at_ms: now_ms,
        });
    }
    let notice = |comparison: Option<&classes::Comparison>| CheckNotice {
        check_id: check.check_id.clone(),
        name: check.name.clone(),
        tree_oid: check.tree_oid.clone(),
        result: check.result.clone(),
        duration_ms: check.duration_ms,
        timed_out_s: report.as_ref().and_then(|report| report.timed_out_s),
        tail: report
            .as_ref()
            .map(|report| report.tail.clone())
            .unwrap_or_default(),
        failures: tests
            .iter()
            .flat_map(|results| &results.failed)
            .enumerate()
            .map(|(at, test)| TestFailure {
                test: test.clone(),
                flaky: learning.label(name, test),
                class: comparison.and_then(|comparison| comparison.classes.get(at).copied()),
            })
            .collect(),
        more_failures: tests.as_ref().is_some_and(|results| results.more_failed),
        baseline_check_id: comparison.map(|comparison| comparison.baseline_check_id.clone()),
        fixed: comparison.map_or_else(Vec::new, |comparison| comparison.fixed.clone()),
        writers: comparison.map_or_else(Vec::new, |comparison| comparison.writers.clone()),
        interface_grade: interface_grade(
            report
                .as_ref()
                .and_then(|report| report.interface.as_deref()),
            &check.result,
        ),
        interface: report.as_ref().and_then(|report| report.interface.clone()),
        index_incomplete: report
            .as_ref()
            .is_some_and(|report| report.index_incomplete),
        errors: Vec::new(),
    };
    if let Some(report) = report {
        events.extend(report_events(
            state,
            &check,
            report,
            kept.as_ref(),
            notice,
            now_ms,
        )?);
    }
    Ok(Decision {
        events,
        outcome: Outcome::CheckRecorded { check },
    })
}

pub(crate) fn decide_flaky_tests(
    state: &State,
    workspace_id: &String,
    name: &Option<String>,
    now_ms: u64,
) -> Result<Decision, CoreError> {
    validate_known_workspace(state, workspace_id)?;
    let (tests, more) = state
        .test_learning
        .get(workspace_id)
        .map(|learning| learning.flaky(name.as_deref(), now_ms))
        .unwrap_or_default();
    Ok(Decision {
        events: Vec::new(),
        outcome: Outcome::FlakyTests {
            workspace_id: workspace_id.clone(),
            tests,
            more,
        },
    })
}

pub(crate) fn decide_forget_flaky_test(
    state: &State,
    workspace_id: &String,
    name: &Option<String>,
    test: &String,
) -> Result<Decision, CoreError> {
    validate_known_workspace(state, workspace_id)?;
    validate_forget_flaky(name.as_deref(), test)?;
    let forgotten = state
        .test_learning
        .get(workspace_id)
        .is_some_and(|learning| learning.follows(name.as_deref(), test));
    Ok(Decision {
        events: if forgotten {
            vec![Event::FlakyTestForgotten {
                workspace_id: workspace_id.clone(),
                name: name.clone(),
                test: test.clone(),
            }]
        } else {
            Vec::new()
        },
        outcome: Outcome::FlakyTestForgotten {
            workspace_id: workspace_id.clone(),
            test: test.clone(),
            forgotten,
        },
    })
}

pub(crate) fn decide_auto_check_enable(
    state: &State,
    workspace_id: &String,
    name: &String,
    argv: &Vec<String>,
    timeout_s: &u32,
    on_interface_change: &Option<Box<WiderCheck>>,
) -> Result<Decision, CoreError> {
    let check = AutoCheck {
        workspace_id: workspace_id.clone(),
        name: name.clone(),
        argv: argv.clone(),
        timeout_s: *timeout_s,
        on_interface_change: on_interface_change.as_deref().cloned(),
    };
    validate_auto_check(state, &check)?;
    let events = if state.auto_checks.get(workspace_id) == Some(&check) {
        Vec::new()
    } else {
        vec![Event::AutoCheckEnabled {
            check: check.clone(),
        }]
    };
    Ok(Decision {
        events,
        outcome: Outcome::AutoCheck { check },
    })
}

pub(crate) fn decide_auto_check_disable(
    state: &State,
    workspace_id: &String,
) -> Result<Decision, CoreError> {
    validate_known_workspace(state, workspace_id)?;
    let events = if state.auto_checks.contains_key(workspace_id) {
        vec![Event::AutoCheckDisabled {
            workspace_id: workspace_id.clone(),
        }]
    } else {
        Vec::new()
    };
    Ok(Decision {
        events,
        outcome: Outcome::AutoCheckDisabled {
            workspace_id: workspace_id.clone(),
        },
    })
}

pub(crate) fn decide_check_status(
    state: &State,
    workspace_id: &String,
    tree_oid: &Option<String>,
) -> Result<Decision, CoreError> {
    validate_known_workspace(state, workspace_id)?;
    if let Some(tree) = tree_oid {
        validate_oid(tree)?;
    }
    let checks = state
        .checks
        .get(workspace_id)
        .map(|records| {
            records
                .iter()
                .map(|record| CheckView {
                    applicability: match tree_oid {
                        Some(tree) if *tree == record.tree_oid => Applicability::Current,
                        Some(_) => Applicability::Stale,
                        None if record.changed_since => Applicability::Stale,
                        None => Applicability::Unknown,
                    },
                    record: record.clone(),
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(Decision {
        events: Vec::new(),
        outcome: Outcome::Checks { checks },
    })
}

pub(crate) fn apply_check_recorded(
    state: &mut State,
    check: &CheckRecord,
    tests: &Option<KeptTests>,
) -> Result<(), CoreError> {
    validate_check(state, check)?;
    if let Some(kept) = tests {
        let passed = match check.result {
            CheckResult::Passed {} => true,
            CheckResult::Failed { .. } => false,
            CheckResult::Inconclusive {} => {
                return Err(error(
                    "invalid_event",
                    "An inconclusive record has no test results",
                ));
            }
        };
        if !flaky::is_command_id(&kept.command_id) {
            return Err(error(
                "invalid_event",
                "Test results belong to a working-tree record and name their command's identity",
            ));
        }
        flaky::validate_test_results(&kept.results, passed)?;
    }
    let records = state.checks.entry(check.workspace_id.clone()).or_default();
    records.retain(|record| !(record.name == check.name && record.tree_oid == check.tree_oid));
    records.insert(0, check.clone());
    records.truncate(MAX_CHECKS);
    // Kept only when no write was counted after the run took its
    // count; an earlier version also stored results whose count had
    // moved, and on replay they are no baseline either.
    let writes = state.writes.get(&check.workspace_id).copied().unwrap_or(0);
    let kept = tests.as_ref().filter(|tests| tests.writes_before == writes);
    classes::keep(state, &check.workspace_id, &check.check_id, kept);
    Ok(())
}

pub(crate) fn apply_auto_check_enabled(
    state: &mut State,
    check: &AutoCheck,
) -> Result<(), CoreError> {
    validate_auto_check(state, check)?;
    state
        .auto_checks
        .insert(check.workspace_id.clone(), check.clone());
    Ok(())
}

pub(crate) fn apply_auto_check_disabled(
    state: &mut State,
    workspace_id: &String,
) -> Result<(), CoreError> {
    if state.auto_checks.remove(workspace_id).is_none() {
        return Err(error(
            "invalid_event",
            "No automatic check was enabled for this workspace",
        ));
    }
    Ok(())
}

pub(crate) fn apply_check_reported(
    state: &mut State,
    event: &Event,
    session_ids: &Vec<String>,
    notice: &CheckNotice,
) -> Result<(), CoreError> {
    let Some(record) = state
        .checks
        .values()
        .flatten()
        .find(|record| record.check_id == notice.check_id)
    else {
        return Err(error(
            "invalid_event",
            "A check report follows the record it reports",
        ));
    };
    if record.name != notice.name
        || record.tree_oid != notice.tree_oid
        || record.result != notice.result
        || record.duration_ms != notice.duration_ms
    {
        return Err(error(
            "invalid_event",
            "A check report must match the record it reports",
        ));
    }
    let workspace_id = record.workspace_id.clone();
    validate_check_report(state, &workspace_id, event)?;
    for session_id in session_ids {
        let notices = state.check_notices.entry(session_id.clone()).or_default();
        notices.retain(|held| held.name != notice.name);
        notices.insert(0, notice.clone());
        notices.truncate(MAX_CHECK_NOTICES);
    }
    Ok(())
}

pub(crate) fn apply_check_delivered(
    state: &mut State,
    session_id: &String,
    check_id: &String,
) -> Result<(), CoreError> {
    validate_id(session_id, "session ID")?;
    validate_request_id(check_id)?;
    if let Some(notices) = state.check_notices.get_mut(session_id) {
        notices.retain(|notice| notice.check_id != *check_id);
        if notices.is_empty() {
            state.check_notices.remove(session_id);
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn apply_tests_recorded(
    state: &mut State,
    workspace_id: &String,
    check_id: &String,
    name: &String,
    tree_oid: &String,
    command: &String,
    command_id: &String,
    results: &TestResults,
    rerun: &bool,
    at_ms: &u64,
) -> Result<(), CoreError> {
    if !flaky::is_command_id(command_id) {
        return Err(error(
            "invalid_event",
            "Test results name their command's identity",
        ));
    }
    let Some(record) = state
        .checks
        .get(workspace_id)
        .and_then(|records| records.iter().find(|record| record.check_id == *check_id))
    else {
        return Err(error(
            "invalid_event",
            "Test results follow the record they belong to",
        ));
    };
    if record.name != *name || record.tree_oid != *tree_oid || record.command != *command {
        return Err(error(
            "invalid_event",
            "Test results must match the working-tree record they belong to",
        ));
    }
    let passed = match (&record.result, rerun) {
        (_, true) => results.all_passed,
        (CheckResult::Passed {}, false) => true,
        (CheckResult::Failed { .. }, false) => false,
        (CheckResult::Inconclusive {}, _) => {
            return Err(error(
                "invalid_event",
                "An inconclusive record has no test results",
            ));
        }
    };
    flaky::validate_test_results(results, passed)?;
    let writes = state.writes.get(workspace_id).copied().unwrap_or(0);
    state
        .test_learning
        .entry(workspace_id.clone())
        .or_default()
        .learn(name, tree_oid, command_id, writes, results, *at_ms);
    Ok(())
}

pub(crate) fn apply_flaky_test_forgotten(
    state: &mut State,
    workspace_id: &String,
    name: &Option<String>,
    test: &String,
) -> Result<(), CoreError> {
    validate_forget_flaky(name.as_deref(), test)?;
    let Some(learning) = state.test_learning.get_mut(workspace_id) else {
        return Err(error(
            "invalid_event",
            "Nothing was learned about tests in this workspace",
        ));
    };
    learning.forget(name.as_deref(), test);
    if learning.is_empty() {
        state.test_learning.remove(workspace_id);
    }
    Ok(())
}
