//! Puts right what a tool still needs: asks once, does what LangSpan can do,
//! and takes the person to what only they can do.
use crate::cli::codex_hooks::set::HookSet;
use crate::install::user_install::detect::UserHome;
use std::path::Path;

pub(super) enum Codex {
    Ready(Option<HookSet>),
    Ask(Box<unix::Asked>),
    Note(String, bool, Box<HookSet>),
}

impl Codex {
    pub(super) fn check(
        home: &UserHome,
        state_dir: &Path,
        executable: &Path,
        planned: Option<serde_json::Value>,
    ) -> Self {
        unix::check(home, state_dir, executable, planned)
    }

    /// Why a yes to `digest` is none to these hooks; approved ones count too.
    pub(super) fn refuses(&self, digest: &str) -> Option<String> {
        let (set, asks) = match self {
            Self::Ask(asked) => (&asked.set, true),
            Self::Ready(Some(set)) => (set, false),
            Self::Note(_, _, set) => (&**set, false),
            Self::Ready(None) => return None,
        };
        (set.digest() != digest).then(|| unix::another_set(digest, set, asks))
    }

    pub(super) fn show(&self) {
        match self {
            Self::Ready(_) => {}
            Self::Ask(asked) => println!("\nCodex hooks:\n{}\n", asked.set.describe()),
            Self::Note(note, ..) => println!("Codex hooks:\n  {note}"),
        }
    }

    pub(super) fn waiting(&self) -> Option<String> {
        if let Self::Ask(asked) = self {
            return Some(asked.set.digest());
        }
        None
    }

    pub(super) fn settle(self, digest: Option<&str>) -> Result<bool, crate::Error> {
        match self {
            Self::Ask(asked) => return asked.settle(digest),
            Self::Note(_, trusted, _) => return Ok(trusted || digest.is_none()),
            Self::Ready(_) => {}
        }
        Ok(true)
    }
}

pub(super) fn on_a_terminal() -> bool {
    use std::io::IsTerminal;
    std::io::stdin().is_terminal() && std::io::stdout().is_terminal()
}

pub(super) fn needs_codex(digest: Option<&str>) -> Result<(), crate::Error> {
    if digest.is_some() && unix::codex().is_none() {
        return Err("codex is not on PATH, so its hooks can't be approved. Nothing was changed. Install Codex or put it on PATH, then run this again.".into());
    }
    let _ = digest;
    Ok(())
}

fn chosen(choices: &[&str]) -> Result<Option<usize>, crate::Error> {
    use std::io::{BufRead, Read, Write};
    let mut text = String::new();
    for (n, choice) in choices.iter().enumerate() {
        text.push_str(&format!("  {}. {choice}\n", n + 1));
    }
    let mut out = std::io::stdout();
    out.write_all(format!("{text}Choose 1 to {}: ", choices.len()).as_bytes())?;
    out.flush()?;
    let mut answer = String::new();
    std::io::stdin().lock().take(256).read_line(&mut answer)?;
    if !answer.ends_with('\n') {
        out.write_all(b"\n")?;
        return Ok(None);
    }
    let number = answer.trim().parse().ok();
    Ok(number.filter(|n| (1..=choices.len()).contains(n)))
}

mod unix {
    use super::{Codex, chosen};
    use crate::Error;
    use crate::cli::codex_hooks::{
        app::{self, Approval, Review},
        set::{HookSet, plain},
    };
    use crate::install::{self, Vendor, user_install::detect::UserHome};
    use std::path::{Path, PathBuf};
    use std::time::{Duration, Instant};

    pub(in crate::cli) struct Asked {
        program: PathBuf,
        cwd: PathBuf,
        pub(super) set: HookSet,
    }

    /// Codex on `PATH`, then where a Mac's installers put programs: a terminal
    /// that was open when Codex was installed still has the `PATH` of before.
    pub(super) fn codex() -> Option<PathBuf> {
        let dirs = "/opt/homebrew/bin:/usr/local/bin".to_owned();
        #[cfg(debug_assertions)]
        let dirs = crate::text::test_setting::var("LANGSPAN_TEST_TOOL_DIRS").unwrap_or(dirs);
        let path = std::env::var_os("PATH").unwrap_or_default();
        std::env::split_paths(&path)
            .chain(std::env::split_paths(&dirs))
            .filter(|dir| !dir.as_os_str().is_empty())
            .map(|dir| dir.join("codex"))
            .find(|file| (file.metadata()).is_ok_and(|meta| crate::fs::local::is_executable(&meta)))
            .and_then(|file| std::path::absolute(file).ok())
    }

    pub(super) fn codex_answers() -> Duration {
        crate::text::test_setting::at_most("LANGSPAN_TEST_CODEX_ANSWER_MS", Duration::from_secs(10))
    }

    fn deadline() -> Instant {
        Instant::now() + codex_answers()
    }

    fn approved(count: usize) -> String {
        format!(
            "Codex already trusts LangSpan's hooks ({count}), though doctor's local trust check still differs; review them in Codex with /hooks if needed."
        )
    }

    fn unsettled(review: Review) -> String {
        match review {
            Review::Approved(count) => approved(count),
            Review::Differs(events) => format!(
                "Codex reads these hooks differently from what LangSpan would show you, so nothing was approved: {}. Review them in Codex with /hooks.",
                events.join(", ")
            ),
            Review::Unknown | Review::Waiting => "Codex reported no LangSpan hooks waiting for approval; review them in Codex with /hooks.".into(),
        }
    }

    pub(super) fn check(
        home: &UserHome,
        state_dir: &Path,
        executable: &Path,
        planned: Option<serde_json::Value>,
    ) -> Codex {
        let Some(program) = codex() else {
            return Codex::Ready(None);
        };
        let written = planned.is_none();
        let settings = planned.or_else(|| {
            install::read(&home.files(Vendor::Codex).hooks)
                .ok()
                .flatten()
        });
        let Some(set) =
            settings.and_then(|settings| HookSet::of(&settings, home, executable, state_dir))
        else {
            return Codex::Ready(None);
        };
        if !set.unreviewed() {
            return Codex::Ready(Some(set));
        }
        let asked = Asked {
            program,
            cwd: home.home.clone(),
            set,
        };
        if !written {
            return Codex::Ask(Box::new(asked));
        }
        match asked.review() {
            Ok(Review::Waiting) => Codex::Ask(Box::new(asked)),
            Ok(review) => {
                let trusted = matches!(review, Review::Approved(_));
                Codex::Note(unsettled(review), trusted, Box::new(asked.set))
            }
            Err(error) => Codex::Note(
                format!(
                    "Codex did not answer about LangSpan's hooks: {error} Review them in Codex with /hooks."
                ),
                false,
                Box::new(asked.set),
            ),
        }
    }

    pub(super) fn another_set(digest: &str, set: &HookSet, asks: bool) -> String {
        let next = match asks {
            true => set.how_to_approve(),
            false => format!(
                "This set: {}. Codex has it on record already.",
                set.digest()
            ),
        };
        format!(
            "--trust-codex-hooks {} names another set of hooks, so nothing was changed or approved. {next}",
            plain(digest)
        )
    }

    impl Asked {
        fn review(&self) -> Result<Review, Error> {
            app::review(&self.program, &self.set, &self.cwd, deadline())
        }

        fn approve(&self) -> bool {
            match app::approve(&self.program, &self.set, &self.cwd, deadline()) {
                Ok(Approval::Recorded(count)) => {
                    println!("Codex now trusts LangSpan's hooks ({count}).");
                }
                Ok(Approval::Nothing(review)) => {
                    let approved = matches!(review, Review::Approved(_));
                    println!("{}", unsettled(review));
                    return approved;
                }
                Ok(Approval::Changed) => {
                    println!("The hooks changed after they were shown, so nothing was approved.");
                    return false;
                }
                Err(error) => {
                    println!("Codex did not take the approval: {error}");
                    return false;
                }
            }
            true
        }

        pub(super) fn settle(mut self, digest: Option<&str>) -> Result<bool, Error> {
            if let Some(digest) = digest {
                if digest != self.set.digest() {
                    println!("{}", another_set(digest, &self.set, true));
                    return Ok(false);
                }
                let done = self.approve();
                if !done {
                    let now = self.set.reread()?.unwrap_or(self.set);
                    println!("{}\n{}", now.describe(), now.how_to_approve());
                }
                return Ok(done);
            }
            if !super::on_a_terminal() {
                println!("{}", self.set.how_to_approve());
                return Ok(true);
            }
            loop {
                println!(
                    "\nApprove the Codex hooks shown above (set {})?",
                    self.set.digest()
                );
                if chosen(&["Yes, approve", "Not now"])? != Some(1) || self.approve() {
                    return Ok(true);
                }
                if let Some(now) = self.set.reread()? {
                    self.set = now;
                }
                println!("\n{}", self.set.describe());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn codex_has_ten_seconds_to_answer_about_its_hooks() {
        assert_eq!(super::unix::codex_answers().as_secs(), 10);
    }
}
