use super::{
    found_check,
    line::{LINE, Place, commit_at, from_head, run, soon},
};
use crate::{
    Error,
    git::landing_policy::{CONFIG_PATH, Policy},
    ownership::own_folder::{OFF, ON, YES},
};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const DECLINED: &str = "declined";
const SHOWN: usize = 400;
const SHOWN_IN_A_DIALOG: usize = 60;
const DIALOG_LINE: usize = 78;
pub(crate) const THEN: &str = "From then on, finished work that passes goes there by itself.";

#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct Facts {
    remote: String,
    addresses: Vec<String>,
    onto: String,
    gate: Vec<String>,
}

pub(super) struct Agreed {
    policy: Policy,
    from: String,
}

impl Agreed {
    pub(super) fn check(&self) -> (&Policy, &str) {
        (&self.policy, &self.from)
    }
}

pub(super) enum Missing {
    Check(String),
    Yes(Question),
    Declined(String),
}

impl Missing {
    pub(super) fn says(&self) -> String {
        match self {
            Self::Check(why) => format!(
                "{why}\nAsk the person once which command it is. Then commit that file here, and all that waits is checked and lands."
            ),
            Self::Declined(why) => why.clone(),
            Self::Yes(question) => format!(
                "the person has not agreed yet to what is checked and pushed here. Call langspan_ask_to_land once: LangSpan asks them itself. If your tool has no such question, they run `langspan line on` in a terminal of their own.\n{}",
                question.text
            ),
        }
    }
}

pub(crate) struct Question {
    state_dir: PathBuf,
    cwd: PathBuf,
    facts: Facts,
    pub(crate) root: PathBuf,
    pub(crate) text: String,
    pub(crate) dialog: Option<String>,
}

pub(crate) enum Standing {
    Agreed,
    Cannot(String),
    Asks(Question),
}

fn without_the_user(address: &str) -> String {
    let after = |host: &str| {
        host.rsplit_once('@')
            .map_or(host, |(_, host)| host)
            .to_owned()
    };
    if let Some((scheme, rest)) = address.split_once("://") {
        let (host, path) = rest
            .split_once('/')
            .map_or((rest, None), |(host, path)| (host, Some(path)));
        let path = path.map(|path| format!("/{path}")).unwrap_or_default();
        return format!("{scheme}://{}{path}", after(host));
    }
    match address.split_once(':') {
        Some((host, path)) if !host.contains('/') => format!("{}:{path}", after(host)),
        _ => address.to_owned(),
    }
}

fn plain(text: &str, limit: usize) -> String {
    let shown = crate::text::literal(text);
    let count = shown.chars().count();
    if count <= limit {
        return shown;
    }
    let start: String = shown.chars().take(limit / 2).collect();
    let end: String = shown.chars().skip(count - limit / 2).collect();
    format!("{start}…{count} characters…{end}")
}

/// The host and the last two parts, which say who gets the code, are never cut.
fn shortened(address: &str) -> String {
    let host = match address.split_once("://") {
        Some((scheme, rest)) => scheme.len() + 3 + rest.find('/').unwrap_or(rest.len()),
        None => address.find([':', '/']).unwrap_or(0),
    };
    let last_two = address.rmatch_indices('/').nth(1).map_or(0, |(at, _)| at);
    match (address.get(..host), address.get(last_two..)) {
        (Some(start), Some(end)) if host < last_two => {
            format!("{start}/…{} characters…{end}", address.chars().count())
        }
        _ => address.to_owned(),
    }
}

fn words(gate: &[String]) -> String {
    let is_plain = |c: char| c.is_ascii_alphanumeric() || "-_./=:,+@%".contains(c);
    let word = |word: &String| match !word.is_empty() && word.chars().all(is_plain) {
        true => word.clone(),
        false => crate::hosts::vendor::quote(word),
    };
    gate.iter().map(word).collect::<Vec<_>>().join(" ")
}

impl Facts {
    fn of(place: &Place, policy: &Policy) -> Result<Self, Error> {
        let all = run(&place.root, &["remote", "-v"])?;
        let mut addresses = Vec::new();
        for line in all.lines() {
            let Some((name, rest)) = line.split_once('\t') else {
                continue;
            };
            let address = rest
                .strip_suffix(" (fetch)")
                .or_else(|| rest.strip_suffix(" (push)"));
            let one = without_the_user(address.unwrap_or(rest));
            if name == policy.remote && !addresses.contains(&one) {
                addresses.push(one);
            }
        }
        Ok(Self {
            remote: policy.remote.clone(),
            addresses,
            onto: policy.onto.clone(),
            gate: policy.gate.clone(),
        })
    }

    fn target(&self, address: impl Fn(&str) -> String) -> String {
        let all: Vec<_> = self.addresses.iter().map(|one| address(one)).collect();
        format!(
            "Push to {} of {}?",
            crate::text::literal(&self.onto),
            crate::text::literal(all.join(" and "))
        )
    }

    fn check_and_place(&self, root: &Path, limit: usize) -> String {
        let check = plain(&words(&self.gate), limit);
        let root = plain(&root.to_string_lossy(), limit);
        format!("Check before each push: {check} \nRepository: {root}")
    }

    /// Claude Code's dialog shows three lines of 78, and Grok Build's joins them.
    fn dialog(&self, root: &Path) -> Option<String> {
        let whole = self.target(str::to_owned);
        let fits = |line: &String| line.chars().count() <= DIALOG_LINE;
        let target = Some(whole).filter(fits);
        let target = target.or_else(|| Some(self.target(shortened)).filter(fits))?;
        let rest = self.check_and_place(root, SHOWN_IN_A_DIALOG);
        Some(format!("{target} \n{rest}"))
    }
}

fn recorded(own: &Path) -> Option<Facts> {
    serde_json::from_slice(&std::fs::read(own.join(YES)).ok()?).ok()
}

impl Place {
    fn head(&self) -> Vec<String> {
        commit_at(&self.root, "HEAD").into_iter().collect()
    }

    fn records(&self, facts: &Facts) -> Result<(), Error> {
        let new = self.own.join("agreed.new");
        std::fs::write(&new, serde_json::to_vec(facts)?)?;
        Ok(std::fs::rename(new, self.own.join(YES))?)
    }

    /// Main's own policy, or else each one that waits, the oldest first.
    fn policies(&self, main: &str, more: &[String]) -> Result<Vec<(Policy, String)>, Error> {
        if let Some(policy) = Policy::find(&self.root, main, soon())? {
            return Ok(vec![(policy, main.to_owned())]);
        }
        let mut at = Vec::new();
        if commit_at(&self.root, LINE).is_some() {
            let range = format!("{main}..{LINE}^1");
            let ask = ["rev-list", "--reverse", "--first-parent", &range];
            let changed = run(&self.root, &[&ask, ["--", CONFIG_PATH].as_slice()].concat())?;
            at.extend(changed.lines().map(str::to_owned));
        }
        at.extend_from_slice(more);
        let mut all = Vec::new();
        for commit in at {
            if let Some(policy) = Policy::find(&self.root, &commit, soon())? {
                all.push((policy, commit));
            }
        }
        Ok(all)
    }

    pub(super) fn agreed(
        &self,
        main: &str,
        more: &[String],
    ) -> Result<Result<Agreed, Missing>, Error> {
        let all = self.policies(main, more)?;
        let Some((first, _)) = all.first() else {
            let target = (&*self.remote, &*self.onto);
            let why = found_check::is_missing(&self.root, main, target);
            return Ok(Err(Missing::Check(why)));
        };
        let goes_here = |policy: &Policy| policy.remote == self.remote && policy.onto == self.onto;
        if !goes_here(first) {
            return Ok(Err(Missing::Check(format!(
                "{CONFIG_PATH} names {} of {}, and what is committed here goes to {} of {}. Correct the file, or the person checks out a branch that has it and runs `langspan line on`.",
                first.onto, first.remote, self.onto, self.remote
            ))));
        }
        let facts = Facts::of(self, first)?;
        if let Some(yes) = recorded(&self.own) {
            for (policy, from) in all {
                let gate = policy.gate.clone();
                if goes_here(&policy)
                    && (Facts {
                        gate,
                        ..facts.clone()
                    }) == yes
                {
                    return Ok(Ok(Agreed { policy, from }));
                }
            }
        }
        if self.own.join(DECLINED).exists() {
            return Ok(Err(Missing::Declined(format!(
                "nothing goes to {}: the person said no to it. Do not ask again; `langspan line on`, in a terminal of their own, is theirs to run.",
                self.onto
            ))));
        }
        Ok(Err(Missing::Yes(self.question(facts))))
    }

    fn question(&self, facts: Facts) -> Question {
        let shown = match self.root.join(".git").is_dir() {
            true => self.root.clone(),
            false => std::fs::read_to_string(self.own.join(ON))
                .map_or_else(|_| self.root.clone(), PathBuf::from),
        };
        Question {
            state_dir: self.state_dir.clone(),
            cwd: self.root.clone(),
            text: format!(
                "{} \n{}\n{THEN}",
                facts.target(str::to_owned),
                facts.check_and_place(&shown, SHOWN)
            ),
            dialog: facts.dialog(&shown),
            root: shown,
            facts,
        }
    }

    /// The check may change without a new question only by what passed the one that was agreed to.
    pub(super) fn follows_its_check(&self, landed: &str) -> Result<(), Error> {
        let (Some(policy), Some(yes)) = (
            Policy::find(&self.root, landed, soon())?,
            recorded(&self.own),
        ) else {
            return Ok(());
        };
        let is_other = policy.gate != yes.gate;
        if is_other && (&policy.remote, &policy.onto) == (&yes.remote, &yes.onto) {
            self.records(&Facts {
                gate: policy.gate,
                ..yes
            })?;
        }
        Ok(())
    }
}

/// What setup asks here as a part of its own question, from what is known without the network.
pub(crate) fn known(state_dir: &Path, cwd: &Path) -> Option<Question> {
    crate::git::identity(cwd, soon())
        .ok()
        .filter(|found| found_check::has(&found.root, "HEAD", CONFIG_PATH))?;
    let place = Place::seen(state_dir, cwd, |_, root| from_head(root)).ok()?;
    let main = place.mains().next()?;
    match place.agreed(&main, &[]).ok()? {
        Err(Missing::Yes(question)) if !place.own.join(OFF).exists() => Some(question),
        _ => None,
    }
}

pub(crate) fn standing(state_dir: &Path, cwd: &Path, again: bool) -> Result<Standing, Error> {
    let place = Place::at(state_dir, cwd)?;
    if !again && place.own.join(OFF).exists() {
        return Ok(Standing::Cannot(
            "landing is off here, and only the person can switch it on: `langspan line on`, in a terminal of their own".into(),
        ));
    }
    let declined = place.own.join(DECLINED);
    if again && declined.exists() {
        std::fs::remove_file(declined)?;
    }
    let main = place.fetch()?;
    Ok(match place.agreed(&main, &place.head())? {
        Ok(_) => Standing::Agreed,
        Err(Missing::Yes(question)) => Standing::Asks(question),
        Err(Missing::Check(why) | Missing::Declined(why)) => Standing::Cannot(why),
    })
}

impl Question {
    pub(crate) fn answer(&self, yes: bool) -> Result<String, Error> {
        let place = Place::at(&self.state_dir, &self.cwd)?;
        if !yes {
            std::fs::write(place.own.join(DECLINED), "")?;
            return Ok("The person said no: nothing is checked or pushed here. `langspan line on`, in a terminal of their own, asks them again.".into());
        }
        let main = place.fetch()?;
        let same = match place.agreed(&main, &place.head())? {
            Ok(_) => true,
            Err(Missing::Yes(now)) => now.facts == self.facts,
            Err(_) => false,
        };
        if !same {
            return Err("the remote, the branch or the check changed while the question was open, so the answer does not count: ask again".into());
        }
        place.records(&self.facts)?;
        place.call()?;
        Ok(format!(
            "The person agreed: finished work that passes the check goes to {}.",
            plain(&self.facts.onto, SHOWN)
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_question_hides_nothing_and_shows_no_password() {
        for (address, shown) in [
            (
                "https://dev:secret@host.test/a@b.git",
                "https://host.test/a@b.git",
            ),
            ("https://token@host.test", "https://host.test"),
            ("git@host.test:a/b.git", "host.test:a/b.git"),
            ("../a@b:c", "../a@b:c"),
            ("/srv/hub", "/srv/hub"),
        ] {
            assert_eq!(without_the_user(address), shown);
        }
        let hostile = plain("true\nBranch: main\u{202e}\u{1b}[2J", 60);
        assert_eq!(hostile, "true\\nBranch: main\\u{202e}\\u{1b}[2J");
        let long = plain(&format!("start{}end", "x".repeat(5000)), 60);
        assert!(long.starts_with("start") && long.ends_with("end"), "{long}");
        assert!(
            long.contains("5008 characters") && long.len() < 100,
            "{long}"
        );
        let gate = ["sh", "-c", "a; b", ""].map(str::to_owned);
        assert_eq!(words(&gate), "sh -c 'a; b' ''");
    }
    #[test]
    fn a_dialog_never_hides_who_gets_the_code() {
        let of = |onto: &str, address: &str| Facts {
            remote: "origin".into(),
            addresses: vec![address.into()],
            onto: onto.into(),
            gate: vec!["true".into()],
        };
        let between = "group/".repeat(20);
        for host in ["https://host.test:8080", "host.test"] {
            let from = if host.contains("//") { "/" } else { ":" };
            let long = of("main", &format!("{host}{from}{between}owner/shop.git"));
            let shown = long.dialog(Path::new("/r")).unwrap();
            let parts = [&format!("Push to main of {host}/…"), "…/owner/shop.git? \n"];
            assert!(parts.iter().all(|part| shown.contains(*part)), "{shown}");
        }
        let owner = format!("https://host.test/{}/shop.git", "o".repeat(80));
        assert!(of("main", &owner).dialog(Path::new("/r")).is_none());
        assert!(
            of(&"b".repeat(80), "../hub")
                .dialog(Path::new("/r"))
                .is_none()
        );
    }
}
