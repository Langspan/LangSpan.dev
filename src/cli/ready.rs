//! Puts right what a tool still needs: asks once, does what LangSpan can do,
//! and takes the person to what only they can do.
use crate::install::user_install::detect::UserHome;
#[cfg(unix)]
use crate::swarm::requirements::codex_set::HookSet;
use std::path::Path;

pub(super) enum Codex {
    #[cfg(unix)]
    Ready(Option<HookSet>),
    #[cfg(not(unix))]
    Ready,
    #[cfg(unix)]
    Ask(Box<unix::Asked>),
    #[cfg(unix)]
    Note(String, bool, Box<HookSet>),
}

impl Codex {
    pub(super) fn check(
        home: &UserHome,
        state_dir: &Path,
        executable: &Path,
        planned: Option<serde_json::Value>,
    ) -> Self {
        #[cfg(unix)]
        {
            unix::check(home, state_dir, executable, planned)
        }
        #[cfg(not(unix))]
        {
            let _ = (home, state_dir, executable, planned);
            Self::Ready
        }
    }

    /// Why a yes to `digest` is none to these hooks; approved ones count too.
    pub(super) fn refuses(&self, digest: &str) -> Option<String> {
        #[cfg(unix)]
        {
            let (set, asks) = match self {
                Self::Ask(asked) => (&asked.set, true),
                Self::Ready(Some(set)) => (set, false),
                Self::Note(_, _, set) => (&**set, false),
                Self::Ready(None) => return None,
            };
            (set.digest() != digest).then(|| unix::another_set(digest, set, asks))
        }
        #[cfg(not(unix))]
        {
            let _ = digest;
            None
        }
    }

    pub(super) fn show(&self) {
        #[cfg(unix)]
        match self {
            Self::Ready(_) => {}
            Self::Ask(asked) => println!("\nCodex hooks:\n{}\n", asked.set.describe()),
            Self::Note(note, ..) => println!("Codex hooks:\n  {note}"),
        }
    }

    pub(super) fn waiting(&self) -> Option<String> {
        #[cfg(unix)]
        if let Self::Ask(asked) = self {
            return Some(asked.set.digest());
        }
        None
    }

    pub(super) fn settle(self, digest: Option<&str>) -> Result<bool, crate::Error> {
        #[cfg(unix)]
        match self {
            Self::Ask(asked) => return asked.settle(digest),
            Self::Note(_, trusted, _) => return Ok(trusted || digest.is_none()),
            Self::Ready(_) => {}
        }
        let _ = digest;
        Ok(true)
    }
}

pub(super) fn on_a_terminal() -> bool {
    use std::io::IsTerminal;
    std::io::stdin().is_terminal() && std::io::stdout().is_terminal()
}

pub(super) fn needs_codex(digest: Option<&str>) -> Result<(), crate::Error> {
    #[cfg(unix)]
    if digest.is_some() && unix::codex().is_none() {
        return Err("codex is not on PATH, so its hooks can't be approved. Nothing was changed. Install Codex or put it on PATH, then run this again.".into());
    }
    let _ = digest;
    Ok(())
}

#[cfg(unix)]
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

#[cfg(unix)]
pub(super) use unix::{agreement, start};

#[cfg(not(unix))]
pub(super) fn start(
    launch: &crate::swarm::launch::Launch,
    _asks: bool,
    _json: bool,
) -> Result<crate::swarm::Launched, crate::Error> {
    crate::swarm::launch::start(launch)
}

#[cfg(unix)]
mod unix {
    use super::{Codex, chosen};
    use crate::install::{self, Vendor, user_install::detect::UserHome};
    use crate::swarm::launch::{self, Launch};
    use crate::swarm::requirements::codex_app::{self, Approval, Review};
    use crate::swarm::requirements::{
        Fix, Requirement, Unmet, browse,
        codex_set::{HookSet, plain},
    };
    use crate::{Error, hosts::display_name, swarm::Launched};
    use std::collections::BTreeSet;
    use std::path::{Path, PathBuf};
    use std::time::{Duration, Instant};

    pub(in crate::cli) struct Asked {
        program: PathBuf,
        cwd: PathBuf,
        pub(super) set: HookSet,
    }

    pub(super) fn codex() -> Option<PathBuf> {
        crate::tmux::resolve_program("codex", crate::tmux::search_path().as_deref())
    }

    /// How long Codex may take to answer about its hooks.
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

    /// The whole of what one yes covers: the hooks, and all else setup changes.
    pub(in crate::cli) fn agreement(set: &HookSet) -> Result<String, Error> {
        let home = UserHome::new(set.home.clone())?;
        let adds = crate::cli::setup::codex_adds(&home, &set.state_dir)?;
        Ok(format!(
            "{}\n\nThe same yes also covers what setup writes and starts:\n- {}",
            set.describe(),
            adds.join("\n- ")
        ))
    }

    impl Asked {
        fn review(&self) -> Result<Review, Error> {
            codex_app::review(&self.program, &self.set, &self.cwd, deadline())
        }

        fn approve(&self) -> bool {
            match codex_app::approve(&self.program, &self.set, &self.cwd, deadline()) {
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

    pub(in crate::cli) fn start(
        launch: &Launch,
        asks: bool,
        json: bool,
    ) -> Result<Launched, Error> {
        let mut hosts = launch.hosts.to_vec();
        let mut tried = BTreeSet::new();
        loop {
            let error = match launch::start(&Launch {
                hosts: &hosts,
                ..launch.clone()
            }) {
                Ok(launched) => return Ok(launched),
                Err(error) => error,
            };
            let unmet = *error.downcast::<Unmet>()?;
            if json {
                return Err(unmet.into());
            }
            if !asks {
                for (_, need) in &unmet.0 {
                    match &need.fix {
                        Fix::Codex(set) => eprintln!(
                            "{}\n{}\n{}\n",
                            need.why,
                            agreement(set)?,
                            set.how_to_approve()
                        ),
                        _ => eprintln!("{need}\n"),
                    }
                }
                return Err("No swarm was started.".into());
            }
            for (tool, need) in unmet.0 {
                let host = hosts.iter().position(|(id, _)| id == tool);
                let others = hosts.iter().find(|(id, _)| id != tool);
                let without = match (host, others) {
                    (Some(0), Some((lead, _))) => format!(
                        "Start without {}, led by {}",
                        display_name(tool),
                        display_name(lead)
                    ),
                    (Some(_), Some(_)) => format!("Start without {}", display_name(tool)),
                    _ => "Don't start".into(),
                };
                if put_right(need, launch, &without, &mut tried)? {
                    continue;
                }
                hosts.retain(|(id, _)| id != tool);
                if host.is_none() || hosts.is_empty() {
                    return Err("No swarm was started.".into());
                }
            }
        }
    }

    fn put_right(
        need: Requirement,
        launch: &Launch,
        without: &str,
        tried: &mut BTreeSet<String>,
    ) -> Result<bool, Error> {
        println!("\n{}", need.why);
        let (yes, command) = match &need.fix {
            Fix::Run(command) => {
                println!("This command puts it right: {command}");
                ("Yes, run it and start", command.clone())
            }
            Fix::Codex(set) => {
                println!("{}\n", agreement(set)?);
                ("Yes, approve and start", set.command())
            }
            Fix::Open(program, cwd) => {
                let name = display_name(program);
                println!(
                    "LangSpan can open {name} here. It waits, and carries on when you leave {name}."
                );
                if chosen(&[&format!("Open {name}"), without])? != Some(1) {
                    return Ok(false);
                }
                let program =
                    crate::tmux::resolve_program(program, crate::tmux::search_path().as_deref())
                        .ok_or_else(|| format!("{program} is not on PATH."))?;
                crate::process::terminal::hand_over(program, |command| {
                    command.current_dir(cwd);
                })?;
                return Ok(true);
            }
            Fix::Page(page) => ("Open the page that tells how", browse(page)),
            Fix::Person | Fix::SignIn { .. } => ("", String::new()),
        };
        if command.is_empty() || !tried.insert(command.clone()) {
            return Ok(chosen(&["I've done it, check again", without])? == Some(1));
        }
        if chosen(&[yes, without])? != Some(1) {
            return Ok(false);
        }
        run(launch.exe, &command)?;
        Ok(true)
    }

    fn run(exe: &Path, command: &str) -> Result<(), Error> {
        let line = match command.strip_prefix("langspan ") {
            Some(words) => format!("exec \"$0\" {words}"),
            None => command.to_owned(),
        };
        let status = crate::process::terminal::hand_over("/bin/sh", |shell| {
            shell.arg("-c").arg(line).arg(exe);
        })?;
        if !status.success() {
            println!("`{command}` did not finish ({status}).");
        }
        Ok(())
    }
}

#[cfg(all(test, unix))]
mod tests {
    #[test]
    fn codex_has_ten_seconds_to_answer_about_its_hooks() {
        assert_eq!(super::unix::codex_answers().as_secs(), 10);
    }
}
