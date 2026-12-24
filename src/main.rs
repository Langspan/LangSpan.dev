#[path = "cli/check.rs"]
mod check;
#[path = "cli/flags.rs"]
mod flags;
#[path = "cli/help.rs"]
mod help;
#[path = "cli/hook.rs"]
mod hook;
#[path = "cli/land.rs"]
mod land;
#[path = "cli/local.rs"]
mod local;
#[path = "cli/refactor.rs"]
mod refactor;
#[path = "cli/report.rs"]
mod report;
#[path = "cli/request.rs"]
mod request;
#[path = "cli/run.rs"]
mod run;
#[path = "cli/serve.rs"]
mod serve;
#[path = "cli/wake.rs"]
mod wake;

use run::run;
use std::ffi::{OsStr, OsString};
use std::process::ExitCode;

fn main() -> ExitCode {
    #[cfg(unix)]
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("__swarm-pane")) {
        let error = langspan::tmux::wait_for_start(std::env::args_os().skip(2));
        log_line(&format!(
            "LangSpan cancelled this pane's startup: {error}. Run langspan swarm stop before restarting."
        ));
        return ExitCode::FAILURE;
    }
    let Ok(input) = std::env::args_os()
        .skip(1)
        .map(OsString::into_string)
        .collect::<Result<Vec<_>, _>>()
    else {
        error_line("arguments must be valid UTF-8", std::env::args_os().skip(1)).log();
        return ExitCode::FAILURE;
    };
    #[cfg(debug_assertions)]
    if let Some(copy) = tested_copy() {
        let built = env!("CARGO_MANIFEST_DIR");
        error_line(&format!("this program was built from {built}, and the tests of {copy} started it: give each copy of the project a build folder of its own"), &input).log();
        return ExitCode::FAILURE;
    }
    if input.first().map(String::as_str) == Some("hook") {
        return hook::hook(input);
    }
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            error_line(&error.to_string(), &input).log();
            return ExitCode::FAILURE;
        }
    };
    let error = match runtime.block_on(run(input.clone())) {
        Ok(code) => return ExitCode::from(code),
        Err(error) => error.to_string(),
    };
    error_line(&error, &input).log();
    ExitCode::FAILURE
}

/// A command's error for stderr: plain text for a person at a terminal,
/// one JSON line for a program or with --json (issue #291).
/// The other copy of this project whose tests started this program, when both
/// are here. Cargo names the one it tests to every program below it.
#[cfg(debug_assertions)]
fn tested_copy() -> Option<String> {
    let named = |name: &str| std::env::var(name).ok();
    let built = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let same = named("CARGO_PKG_NAME").is_some_and(|name| name == env!("CARGO_PKG_NAME"));
    let tested = named("CARGO_MANIFEST_DIR").filter(|_| same)?;
    (std::path::Path::new(&tested) != built && built.exists()).then_some(tested)
}

fn error_line(message: &str, input: impl IntoIterator<Item = impl AsRef<OsStr>>) -> ErrorLine {
    use std::io::IsTerminal;
    error_text(
        message,
        std::io::stderr().is_terminal() && !input.into_iter().any(|word| word.as_ref() == "--json"),
    )
}

fn log_line(line: &dyn std::fmt::Display) {
    let _ = langspan::text::write_log_line(&mut std::io::stderr().lock(), line);
}

#[derive(Debug, PartialEq)]
enum ErrorLine {
    Plain(String),
    Json(serde_json::Value),
}

impl ErrorLine {
    fn log(&self) {
        match self {
            ErrorLine::Plain(text) => log_line(text),
            ErrorLine::Json(record) => log_line(record),
        }
    }
}

fn error_text(message: &str, plain: bool) -> ErrorLine {
    if plain {
        ErrorLine::Plain(format!("langspan: {message}"))
    } else {
        ErrorLine::Json(serde_json::json!({"level":"error","message":message}))
    }
}

#[cfg(test)]
mod time_tests {
    #[test]
    fn an_error_is_plain_text_for_a_person_and_json_for_a_program() {
        assert_eq!(
            super::error_text("no \"x\" here; do y", true),
            super::ErrorLine::Plain("langspan: no \"x\" here; do y".into())
        );
        let super::ErrorLine::Json(record) = super::error_text("no \"x\" here; do y", false) else {
            panic!("a program's error is not JSON");
        };
        assert_eq!(
            serde_json::to_string(&record).unwrap(),
            r#"{"level":"error","message":"no \"x\" here; do y"}"#
        );
    }
}
