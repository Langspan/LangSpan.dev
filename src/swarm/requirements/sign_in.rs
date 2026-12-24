//! Whether a tool is signed in, asked of the tool itself: LangSpan reads no
//! credential, and only looks for the words that say nobody is signed in.
use super::{Fix, Requirement};
use crate::process::{
    bounded::{self, BoundedOutput},
    group::GroupCommand,
};
use std::path::Path;
use std::time::{Duration, Instant};

/// Antigravity asks its server before it answers.
const ANSWERS: Duration = Duration::from_secs(10);
const OUTPUT_LIMIT: usize = 4096;

pub(in crate::swarm) struct SignIn {
    pub(in crate::swarm) ask: &'static [&'static str],
    pub(in crate::swarm) says: &'static str,
    pub(in crate::swarm) with: &'static str,
    /// It opens the browser and ends by itself: a terminal has nothing to
    /// show or to ask.
    pub(in crate::swarm) browser: bool,
}

impl SignIn {
    /// A sign-in is missing only when the tool says so. No answer, or one
    /// this build cannot read, is no finding: the swarm then shows a member
    /// that does not join.
    pub(in crate::swarm) fn missing(
        &self,
        tool: &str,
        program: &Path,
        home: Option<&Path>,
        cwd: &Path,
    ) -> Option<Requirement> {
        let command = GroupCommand::configured(program, |command| {
            command.args(self.ask).current_dir(cwd);
            if let Some(home) = home {
                command.env("HOME", home);
            }
        });
        let answer = bounded::probe(
            command,
            Instant::now() + ANSWERS,
            OUTPUT_LIMIT,
            OUTPUT_LIMIT,
        );
        let BoundedOutput::Exited { stdout, stderr, .. } = answer.ok()? else {
            return None;
        };
        let says = |bytes: &[u8]| String::from_utf8_lossy(bytes).contains(self.says);
        let program = crate::install::quote(&program.to_string_lossy());
        (says(&stdout) || says(&stderr)).then(|| Requirement {
            why: format!("{} is not signed in.", crate::hosts::display_name(tool)),
            fix: Fix::SignIn {
                command: format!("{program} {}", self.with).trim_end().to_owned(),
                browser: self.browser,
                cwd: cwd.to_owned(),
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asked(script: &'static str, browser: bool) -> Option<Requirement> {
        let ask: &'static [&'static str] = Box::leak(Box::new(["-c", script]));
        let sign_in = SignIn {
            ask,
            says: "Not logged in",
            with: "login",
            browser,
        };
        sign_in.missing("codex", Path::new("/bin/sh"), None, Path::new("/"))
    }

    #[test]
    fn only_the_tools_own_words_make_a_sign_in_missing() {
        for script in [
            "echo Logged in using ChatGPT",
            "echo unknown subcommand >&2; exit 2",
            "exit 1",
        ] {
            assert_eq!(asked(script, true), None, "{script}");
        }
        for script in ["echo Not logged in; exit 1", "echo Not logged in >&2"] {
            let need = asked(script, true).unwrap();
            assert_eq!(need.why, "Codex is not signed in.");
            let item = need.item("codex", &|_| unreachable!()).unwrap();
            assert_eq!(item["after_yes"], false);
            assert_eq!(item["command"], "'/bin/sh' login");
            assert_eq!(item["open"], item["command"]);
        }
        let item = asked("echo Not logged in", false).unwrap();
        let item = item.item("codex", &|_| unreachable!()).unwrap();
        let window = item["open"].as_str().unwrap_or_default();
        assert_eq!(window.contains("do script"), cfg!(target_os = "macos"));
    }
}
