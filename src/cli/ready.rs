//! Puts right what a tool still needs: asks once, does what LangSpan can do,
//! and takes the person to what only they can do.
use crate::install::user_install::detect::UserHome;
use std::path::Path;

/// What Codex still needs before it runs LangSpan's hooks.
pub(super) enum Codex {
    Ready,
    #[cfg(unix)]
    Ask(Box<unix::Asked>),
    /// Nothing to ask, and why; true when Codex trusts the hooks.
    #[cfg(unix)]
    Note(String, bool),
}

impl Codex {
    /// Checks the hooks as they are, or `planned`, the file setup will write.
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

    pub(super) fn show(&self) {
        #[cfg(unix)]
        match self {
            Self::Ready => {}
            Self::Ask(asked) => println!("\nCodex hooks:\n{}\n", asked.set.describe()),
            Self::Note(note, _) => println!("Codex hooks:\n  {note}"),
        }
    }

    /// The digest of the hooks that wait for a yes.
    pub(super) fn waiting(&self) -> Option<String> {
        #[cfg(unix)]
        if let Self::Ask(asked) = self {
            return Some(asked.set.digest());
        }
        None
    }

    /// Passes on the yes given as `digest`, else asks on a terminal, else says
    /// how to give it. False when `digest` names another set.
    pub(super) fn settle(self, digest: Option<&str>) -> Result<bool, crate::Error> {
        #[cfg(unix)]
        match self {
            Self::Ask(asked) => return asked.settle(digest),
            Self::Note(_, trusted) => return Ok(trusted || digest.is_none()),
            Self::Ready => {}
        }
        let _ = digest;
        Ok(true)
    }
}

/// Whether what is printed is read, and answered, by a person at a terminal.
pub(super) fn on_a_terminal() -> bool {
    use std::io::IsTerminal;
    std::io::stdin().is_terminal() && std::io::stdout().is_terminal()
}

/// A yes to Codex's hooks needs the Codex that takes it.
pub(super) fn needs_codex(digest: Option<&str>) -> Result<(), crate::Error> {
    #[cfg(unix)]
    if digest.is_some() && unix::codex().is_none() {
        return Err("codex is not on PATH, so its hooks can't be approved. Nothing was changed. Install Codex or put it on PATH, then run this again.".into());
    }
    let _ = digest;
    Ok(())
}

/// Asks a numbered question; no answer, or none of the choices, is `None`.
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
pub(super) use unix::start;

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
        Fix, Requirement, Unmet,
        codex_set::{HookSet, plain},
    };
    use crate::{Error, hosts::display_name, swarm::Launched};
    use std::collections::BTreeSet;
    use std::path::{Path, PathBuf};
    use std::time::{Duration, Instant};

    /// The Codex to ask, where, and the hooks the person was shown.
    pub(in crate::cli) struct Asked {
        program: PathBuf,
        cwd: PathBuf,
        pub(super) set: HookSet,
    }

    pub(super) fn codex() -> Option<PathBuf> {
        crate::tmux::resolve_program("codex", std::env::var_os("PATH").as_deref())
    }

    fn deadline() -> Instant {
        Instant::now() + Duration::from_secs(10)
    }

    fn approved(count: usize) -> String {
        format!(
            "Codex already trusts LangSpan's hooks ({count}), though doctor's local trust check still differs; review them in Codex with /hooks if needed."
        )
    }

    /// Why nothing can be approved here, when Codex says so.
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
            return Codex::Ready;
        };
        let written = planned.is_none();
        let settings = planned.or_else(|| {
            install::read(&home.files(Vendor::Codex).hooks)
                .ok()
                .flatten()
        });
        let Some(set) = settings
            .and_then(|settings| HookSet::of(&settings, home, executable, state_dir))
            .filter(HookSet::unreviewed)
        else {
            return Codex::Ready;
        };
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
                Codex::Note(unsettled(review), trusted)
            }
            Err(error) => Codex::Note(
                format!(
                    "Codex did not answer about LangSpan's hooks: {error} Review them in Codex with /hooks."
                ),
                false,
            ),
        }
    }

    impl Asked {
        fn review(&self) -> Result<Review, Error> {
            codex_app::review(&self.program, &self.set, &self.cwd, deadline())
        }

        /// Passes on a yes to the set as shown; true once nothing is left to ask.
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
                    println!(
                        "--trust-codex-hooks {} names another set of hooks, so nothing was approved. {}",
                        plain(digest),
                        self.set.how_to_approve()
                    );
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

    /// Starts a swarm. On a terminal it first offers to put right what is
    /// missing, or to start without the tool that needs it; elsewhere it says how.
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
                eprintln!("{unmet}\n");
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

    /// Offers to meet one requirement; false when the person goes without it.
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
                println!("{}\n", set.describe());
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
                    crate::tmux::resolve_program(program, std::env::var_os("PATH").as_deref())
                        .ok_or_else(|| format!("{program} is not on PATH."))?;
                crate::process::terminal::hand_over(program, |command| {
                    command.current_dir(cwd);
                })?;
                return Ok(true);
            }
            Fix::Person => ("", String::new()),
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

    /// Runs the command that was shown; `langspan` is this program.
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
