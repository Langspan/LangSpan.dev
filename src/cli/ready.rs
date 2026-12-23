//! Puts right what a tool still needs: asks once, does what LangSpan can do,
//! and takes the person to what only they can do.
use crate::install::user_install::detect::UserHome;
use std::path::Path;

/// What Codex still needs before it runs LangSpan's hooks.
pub(super) enum Codex {
    Ready,
    #[cfg(unix)]
    Ask(Box<unix::Asked>),
    #[cfg(unix)]
    Note(String),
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
            Self::Note(note) => println!("Codex hooks:\n  {note}"),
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
        if let Self::Ask(asked) = self {
            return asked.settle(digest);
        }
        let _ = digest;
        Ok(true)
    }
}

/// Asks a numbered question; no answer, or none of the choices, is `None`.
#[cfg(unix)]
fn chosen(choices: &[&str]) -> Result<Option<usize>, crate::Error> {
    use std::io::{BufRead, Read, Write};
    let mut text = String::new();
    for (n, choice) in choices.iter().enumerate() {
        text.push_str(&format!("  {}. {choice}\n", n + 1));
    }
    let mut out = std::io::stderr();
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
    use std::io::IsTerminal;
    use std::path::{Path, PathBuf};
    use std::time::{Duration, Instant};

    /// The Codex to ask, where, and the hooks the person was shown.
    pub(in crate::cli) struct Asked {
        program: PathBuf,
        cwd: PathBuf,
        pub(super) set: HookSet,
    }

    fn codex() -> Option<PathBuf> {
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

    const UNKNOWN: &str =
        "Codex reported no LangSpan hooks waiting for approval; review them in Codex with /hooks.";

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
            Ok(Review::Approved(count)) => Codex::Note(approved(count)),
            Ok(Review::Unknown) => Codex::Note(UNKNOWN.into()),
            Err(error) => Codex::Note(format!(
                "Codex did not answer about LangSpan's hooks: {error} Review them in Codex with /hooks."
            )),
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
                Ok(Approval::Nothing(Review::Approved(count))) => println!("{}", approved(count)),
                Ok(Approval::Nothing(_)) => println!("{UNKNOWN}"),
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
            if std::io::stdin().is_terminal() {
                println!(
                    "\nApprove the Codex hooks shown above (set {})?",
                    self.set.digest()
                );
                self.ask("Yes, approve", "Not now")?;
            } else {
                println!("{}", self.set.how_to_approve());
            }
            Ok(true)
        }

        /// Asks until the hooks are approved (true) or the person leaves them.
        fn ask(&mut self, yes: &str, no: &str) -> Result<bool, Error> {
            loop {
                match chosen(&[yes, "Show me in Codex", no])? {
                    Some(1) => {
                        if self.approve() {
                            return Ok(true);
                        }
                    }
                    Some(2) => {
                        println!(
                            "Opening Codex. If it doesn't show the hooks, type /hooks. Leave Codex to come back here."
                        );
                        codex_app::open(&self.program, Some(&self.set), &self.cwd)?;
                        if matches!(self.review(), Ok(Review::Approved(_))) {
                            println!("Codex has approved LangSpan's hooks.");
                            return Ok(true);
                        }
                    }
                    _ => return Ok(false),
                }
                if let Some(now) = self.set.reread()? {
                    self.set = now;
                }
                println!("\n{}\n", self.set.describe());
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
            for (host, need) in unmet.0 {
                let others = hosts.iter().find(|(id, _)| Some(id.as_str()) != host);
                let without = match (host, others) {
                    (Some(host), Some((lead, _))) if hosts[0].0 == host => format!(
                        "Start without {}, led by {}",
                        display_name(host),
                        display_name(lead)
                    ),
                    (Some(host), Some(_)) => format!("Start without {}", display_name(host)),
                    _ => "Don't start".into(),
                };
                if put_right(need, launch, &without, &mut tried)? {
                    continue;
                }
                hosts.retain(|(id, _)| Some(id.as_str()) != host);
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
        match need.fix {
            Fix::Run(command) if tried.insert(command.clone()) => {
                if chosen(&["Yes, run it and start", without])? != Some(1) {
                    return Ok(false);
                }
                run(launch.exe, &command)?;
                Ok(true)
            }
            Fix::Codex(Some(set)) => {
                let program = codex().ok_or("codex is not on PATH.")?;
                println!("{}\n", set.describe());
                let mut asked = Asked {
                    program,
                    cwd: launch.root.to_owned(),
                    set,
                };
                asked.ask("Yes, approve and start", without)
            }
            Fix::Codex(None) => {
                if chosen(&["Show me in Codex", without])? != Some(1) {
                    return Ok(false);
                }
                let program = codex().ok_or("codex is not on PATH.")?;
                codex_app::open(&program, None, launch.root)?;
                Ok(true)
            }
            Fix::Run(_) | Fix::Person => {
                Ok(chosen(&["I've done it, check again", without])? == Some(1))
            }
        }
    }

    /// Runs the `langspan` command that was shown, with this program.
    fn run(exe: &Path, command: &str) -> Result<(), Error> {
        let words = command.strip_prefix("langspan ").unwrap_or(command);
        let status = crate::process::terminal::hand_over("/bin/sh", |shell| {
            shell.arg("-c").arg(format!("exec \"$0\" {words}")).arg(exe);
        })?;
        if !status.success() {
            println!("`{command}` did not finish ({status}).");
        }
        Ok(())
    }
}
