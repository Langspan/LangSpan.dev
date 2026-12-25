use super::{
    found_check,
    line::{LINE_TIP, Place, commit_at, from_head, run, soon},
};
use crate::{
    Error,
    git::landing_policy::{CONFIG_PATH, Policy},
    ownership::own_folder::{ON, YES, has_agreed, is_off, own_place},
    text::literal,
};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const DECLINED: &str = "declined";
const DIALOG_LINE: usize = 78;
pub(crate) const THEN: &str = "From then on, finished work that passes goes there by itself.";
const REFUSED: &str = "LangSpan pushes only to a path, `https://HOST/PATH`, `ssh://USER@HOST/PATH` or `USER@HOST:PATH`";

#[derive(PartialEq, Serialize, Deserialize)]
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

pub(super) enum Missing {
    Says(String),
    Yes(Box<Question>, &'static str),
}

impl Missing {
    pub(super) fn says(&self) -> String {
        match self {
            Self::Says(why) => why.clone(),
            Self::Yes(question, why) => format!(
                "{why}. Call langspan_ask_to_land once: LangSpan asks the person itself. If your tool has no such question, they run `langspan line on` in a terminal of their own.\n{}",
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

/// The address without what is secret in it, if LangSpan can tell every part of it.
fn told_apart(address: &str) -> Option<String> {
    let has = |text: &str, more: &str| {
        let is_plain = |c: char| c.is_ascii_alphanumeric() || more.contains(c);
        !text.is_empty() && !text.starts_with('-') && text.chars().all(is_plain)
    };
    let is_host = |host: &str| has(host, ".-_");
    let is_user = |user: &str| has(user, ".-_+");
    let is_path = |path: &str| {
        !path.is_empty() && !path.contains(|c: char| c.is_whitespace() || "?#\\".contains(c))
    };
    if address.is_empty() || address.starts_with('-') || address.contains(char::is_control) {
        return None;
    }
    if let Some((scheme, rest)) = address.split_once("://") {
        if scheme == "file" {
            return rest.starts_with('/').then(|| address.to_owned());
        }
        let (place, path) = rest.split_once('/').filter(|(_, path)| is_path(path))?;
        let (user, server) = place.split_once('@').unwrap_or(("", place));
        let (host, port) = server.split_once(':').unwrap_or((server, "1"));
        let is_server = is_host(host) && has(port, "") && port.parse::<u16>().is_ok();
        let name = user.split_once(':').map_or(user, |(name, _)| name);
        return match scheme {
            "http" | "https" if is_server && !user.contains(['?', '#', '\\']) => {
                Some(format!("{scheme}://{server}/{path}"))
            }
            "ssh" if is_server && !place.contains('%') && name.is_empty() == user.is_empty() => {
                let user = is_user(name).then(|| format!("{name}@"));
                (user.is_some() || name.is_empty())
                    .then(|| format!("ssh://{}{server}/{path}", user.unwrap_or_default()))
            }
            _ => None,
        };
    }
    match address.split_once(':') {
        Some((place, path)) if !place.contains('/') => {
            let (user, host) = place.split_once('@').unwrap_or(("git", place));
            let is_known =
                is_user(user) && is_host(host) && is_path(path) && !path.starts_with(':');
            is_known.then(|| address.to_owned())
        }
        _ => Some(address.to_owned()),
    }
}

pub(super) fn main_checkout(root: &Path, common_dir: &Path) -> PathBuf {
    let is_git = common_dir.ends_with(".git");
    let checkout = common_dir.parent().filter(|_| is_git);
    checkout.unwrap_or(root).to_owned()
}

fn is_path(address: &str) -> bool {
    let before = address.split_once(':').map(|(before, _)| before);
    before.is_none_or(|before| before.contains('/'))
}

fn absolute(checkout: &Path, address: String) -> String {
    if !is_path(&address) || address.starts_with(['/', '-']) || address.is_empty() {
        return address;
    }
    let path = checkout.join(&address);
    let path = path.canonicalize().unwrap_or(path);
    path.to_str().map_or(address, str::to_owned)
}

fn server_and_path(address: &str) -> (String, &str) {
    let (server, path) = match address.split_once("://") {
        Some((_, rest)) => rest.split_once('/').unwrap_or((rest, "")),
        None if is_path(address) => ("", address),
        None => address.split_once(':').unwrap_or(("", address)),
    };
    let server = server.rsplit_once('@').map_or(server, |(_, server)| server);
    let path = path.trim_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    (server.to_ascii_lowercase(), path)
}

/// Where Git goes, read once: LangSpan pushes to this very address.
fn target(root: &Path, remote: &str) -> Result<(Vec<String>, String), Error> {
    let ask = ["config", "-z", "--get-regexp", r"^(remote|url)\."];
    let config = run(root, &ask)?;
    let config: Vec<_> = config
        .split_terminator('\0')
        .map(|one| one.split_once('\n').unwrap_or((one, "")))
        .collect();
    let of = |name: &str| {
        let name = format!("remote.{remote}.{name}");
        let mut all = Vec::new();
        for (_, value) in config.iter().filter(|(key, _)| *key == name) {
            match value.is_empty() {
                true => all.clear(),
                false => all.push(*value),
            }
        }
        all
    };
    let rewritten = |address: &str, rule: &str| {
        let bases = config.iter().filter_map(|(key, from)| {
            let base = key.strip_prefix("url.")?.strip_suffix(rule)?;
            Some((from, format!("{base}{}", address.strip_prefix(from)?)))
        });
        let longest = bases.reduce(|one, other| {
            if other.0.len() > one.0.len() {
                other
            } else {
                one
            }
        });
        longest.map(|(_, address)| address)
    };
    let fetched =
        |address: &str| rewritten(address, ".insteadof").unwrap_or_else(|| address.to_owned());
    let (urls, pushed) = (of("url"), of("pushurl"));
    let whole = |address| absolute(root, address);
    let fetch: Vec<_> = urls.iter().map(|one| whole(fetched(one))).collect();
    let push: Vec<_> = match pushed.is_empty() {
        true => urls
            .iter()
            .map(|one| rewritten(one, ".pushinsteadof").unwrap_or_else(|| fetched(one)))
            .map(whole)
            .collect(),
        false => pushed.iter().map(|one| whole(fetched(one))).collect(),
    };
    let (Some(first), false) = (push.first(), fetch.is_empty()) else {
        return Err(format!("the remote {} has no address", literal(remote)).into());
    };
    let mut shown = Vec::new();
    for address in fetch.iter().chain(&push) {
        let one = told_apart(address).ok_or_else(|| {
            format!(
                "the address of {} is of an unusual form. {REFUSED}",
                literal(remote)
            )
        })?;
        if !shown.contains(&one) {
            shown.push(one);
        }
    }
    let is_changed_by = |address: &String| {
        let is_a_name = format!("remote.{address}.");
        [".insteadof", ".pushinsteadof"]
            .iter()
            .any(|rule| rewritten(address, rule).is_some())
            || config.iter().any(|(key, _)| key.starts_with(&is_a_name))
            || !address.contains('/')
                && ["remotes", "branches"].iter().any(|old| {
                    let named = format!("{old}/{address}");
                    let file = run(root, &["rev-parse", "--git-path", &named]);
                    file.is_err() || file.is_ok_and(|file| root.join(file).exists())
                })
    };
    if push.iter().any(is_changed_by) {
        return Err(format!(
            "Git's configuration sends the address of {} on to another one",
            literal(remote)
        )
        .into());
    }
    let mut all = fetch.iter().chain(&push).map(|one| server_and_path(one));
    if all.any(|one| one != server_and_path(first)) {
        return Err(format!(
            "{} is fetched from one repository and pushed to another: {}",
            literal(remote),
            literal(shown.join(" and "))
        )
        .into());
    }
    let first = first.clone();
    Ok((shown, first))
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
    fn of(root: &Path, policy: &Policy) -> Result<(Self, String), Error> {
        let (addresses, target) = target(root, &policy.remote)?;
        let facts = Self {
            remote: policy.remote.clone(),
            addresses,
            onto: policy.onto.clone(),
            gate: policy.gate.clone(),
        };
        Ok((facts, target))
    }

    fn lines(&self, root: &Path) -> [String; 3] {
        let to = literal(self.addresses.join(" and "));
        [
            format!("Push to {} of {to}?", literal(&self.onto)),
            format!("Check before each push: {}", literal(words(&self.gate))),
            format!("Repository: {}", literal(root.display())),
        ]
    }

    /// Claude Code's dialog shows three lines of 78, and Grok Build's joins them.
    fn dialog(&self, root: &Path) -> Option<String> {
        let lines = self.lines(root);
        let is_seen = |line: &String| line.is_ascii() && line.len() <= DIALOG_LINE;
        lines.iter().all(is_seen).then(|| lines.join(" \n"))
    }

    fn are_agreed(&self, own: &Path) -> bool {
        !own.join(DECLINED).exists() && recorded(own).as_ref() == Some(self)
    }
}

fn recorded(own: &Path) -> Option<Facts> {
    serde_json::from_slice(&std::fs::read(own.join(YES)).ok()?).ok()
}

pub(super) fn agrees(state_dir: &Path, root: &Path, policy: &Policy) -> bool {
    let is_agreed = || {
        let common = crate::git::identity(root, soon())?.common_dir;
        let own = own_place(&std::path::absolute(state_dir)?, &common);
        let facts = Facts::of(&main_checkout(root, &common), policy)?.0;
        Ok::<_, Error>(facts.are_agreed(&own))
    };
    is_agreed().unwrap_or(false)
}

impl Agreed {
    pub(super) fn check(&self) -> (&Policy, &str) {
        (&self.policy, &self.from)
    }

    pub(super) fn still(&self, place: &Place) -> Result<String, Error> {
        let (facts, target) = Facts::of(&place.checkout, &self.policy)?;
        if !facts.are_agreed(&place.own) {
            return Err(
                "the person's yes or the address changed during the check: nothing is pushed"
                    .into(),
            );
        }
        Ok(target)
    }
}

impl Place {
    pub(super) fn goes_nowhere(&self) -> Option<String> {
        let target = target(&self.checkout, &self.remote);
        target.err().map(|why| why.to_string())
    }

    fn found(
        &self,
        main: &str,
        waiting: &[&str],
    ) -> Result<Result<(Agreed, Facts), String>, Error> {
        let read = |from: String| {
            let policy = Policy::find(&self.root, &from, soon())?;
            Ok::<_, Error>(policy.map(|policy| Agreed { policy, from }))
        };
        let mut found = read(main.to_owned());
        for from in waiting
            .iter()
            .filter_map(|name| commit_at(&self.root, name))
        {
            if matches!(found, Ok(Some(_))) {
                break;
            }
            found = read(from);
            if found.is_err() {
                break;
            }
        }
        let found = match found {
            Ok(found) => found,
            Err(why) => {
                return Ok(Err(format!(
                    "{why}. Commit a corrected file here; the newest one counts"
                )));
            }
        };
        let Some(found) = found else {
            let why = found_check::is_missing(&self.root, main, (&self.remote, &self.onto));
            return Ok(Err(format!(
                "{why}\nAsk the person once which command it is. Then commit that file here and call langspan_ask_to_land; after the person's yes, all that waits is checked and lands."
            )));
        };
        let Policy { remote, onto, .. } = &found.policy;
        if (remote, onto) != (&self.remote, &self.onto) {
            return Ok(Err(format!(
                "{CONFIG_PATH} names {onto} of {remote}, and what is committed here goes to {} of {}. Correct the file, or the person checks out a branch that has it and runs `langspan line on`.",
                self.onto, self.remote
            )));
        }
        Ok(match Facts::of(&self.checkout, &found.policy) {
            Ok((facts, _)) => Ok((found, facts)),
            Err(why) => Err(format!("nothing goes to {}: {why}", self.onto)),
        })
    }

    pub(super) fn agreed(
        &self,
        main: &str,
        waiting: &[&str],
    ) -> Result<Result<Agreed, Missing>, Error> {
        let (found, facts) = match self.found(main, waiting)? {
            Ok(found) => found,
            Err(why) => return Ok(Err(Missing::Says(why))),
        };
        if facts.are_agreed(&self.own) {
            return Ok(Ok(found));
        }
        if self.own.join(DECLINED).exists() {
            return Ok(Err(Missing::Says(format!(
                "nothing goes to {}: the person said no to it. Do not ask again; `langspan line on`, in a terminal of their own, is theirs to run.",
                self.onto
            ))));
        }
        let why = match recorded(&self.own) {
            None => "the person has not agreed yet to what is checked and pushed here",
            Some(yes) if yes.gate != facts.gate => {
                "the check is not the one the person agreed to, so nothing more lands"
            }
            Some(_) => {
                "the branch or the address is not the one the person agreed to, so nothing more lands"
            }
        };
        Ok(Err(Missing::Yes(Box::new(self.question(facts)), why)))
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
            text: format!("{} \n{THEN}", facts.lines(&shown).join(" \n")),
            dialog: facts.dialog(&shown),
            root: shown,
            facts,
        }
    }
}

const WAITING: [&str; 2] = [LINE_TIP, "HEAD"];

fn agreement(state_dir: &Path, cwd: &Path) -> Option<Result<Agreed, Missing>> {
    crate::git::identity(cwd, soon())
        .ok()
        .filter(|found| found_check::has(&found.root, "HEAD", CONFIG_PATH))?;
    let place = Place::seen(state_dir, cwd, |_, root| from_head(root)).ok()?;
    let main = place.mains().next()?;
    (!is_off(state_dir, &place.own)).then(|| place.agreed(&main, &[]).ok())?
}

pub(crate) fn known(state_dir: &Path, cwd: &Path) -> Option<Question> {
    match agreement(state_dir, cwd)? {
        Err(Missing::Yes(question, _)) => Some(*question),
        _ => None,
    }
}

pub(crate) fn hand_in(state_dir: &Path, cwd: &Path) -> Option<String> {
    if let Some(Ok(agreed)) = agreement(state_dir, cwd) {
        let onto = literal(&agreed.policy.onto);
        return Some(format!("It is checked and goes to {onto}."));
    }
    let found = crate::git::identity(cwd, soon()).ok()?;
    let own = own_place(&std::path::absolute(state_dir).ok()?, &found.common_dir);
    let may_ask = has_agreed(state_dir)
        && !is_off(state_dir, &own)
        && !own.join(DECLINED).exists()
        && !run(&found.root, &["remote"]).ok()?.is_empty();
    may_ask.then(|| "Nothing is checked or pushed here yet: the first answer says what to ask the person, once.".into())
}

pub(crate) fn standing(state_dir: &Path, cwd: &Path, again: bool) -> Result<Standing, Error> {
    let place = Place::at(state_dir, cwd)?;
    if !again && is_off(state_dir, &place.own) {
        return Ok(Standing::Cannot(
            "landing is off here, and only the person can switch it on: `langspan line on`, in a terminal of their own".into(),
        ));
    }
    let main = place.fetch()?;
    if again && place.own.join(DECLINED).exists() {
        return Ok(match place.found(&main, &WAITING)? {
            Ok((_, facts)) => Standing::Asks(place.question(facts)),
            Err(why) => Standing::Cannot(why),
        });
    }
    Ok(match place.agreed(&main, &WAITING)? {
        Ok(_) => Standing::Agreed,
        Err(Missing::Yes(question, _)) => Standing::Asks(*question),
        Err(Missing::Says(why)) => Standing::Cannot(why),
    })
}

impl Question {
    pub(crate) fn answer(&self, yes: bool) -> Result<String, Error> {
        let place = Place::at(&self.state_dir, &self.cwd)?;
        let (agreed, declined) = (place.own.join(YES), place.own.join(DECLINED));
        if !yes {
            std::fs::write(declined, "")?;
            if agreed.exists() {
                std::fs::remove_file(agreed)?;
            }
            return Ok("The person said no: nothing is checked or pushed here. `langspan line on`, in a terminal of their own, asks them again.".into());
        }
        let main = place.fetch()?;
        let now = place.found(&main, &WAITING)?;
        if !now.is_ok_and(|(_, facts)| facts == self.facts) {
            return Err("the remote, the branch or the check changed while the question was open, so the answer does not count: ask again".into());
        }
        let new = place.own.join("agreed.new");
        std::fs::write(&new, serde_json::to_vec(&self.facts)?)?;
        std::fs::rename(new, agreed)?;
        if declined.exists() {
            std::fs::remove_file(declined)?;
        }
        let _lock = place.lock()?;
        place.call()?;
        Ok(format!(
            "The person agreed: finished work that passes the check goes to {}.",
            literal(&self.facts.onto)
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_repository_is_known_however_git_signs_in() {
        let shop = server_and_path("https://dev@host.test/you/shop.git");
        for same in [
            "git@HOST.test:you/shop",
            "ssh://git@host.test/you/shop.git/",
        ] {
            assert_eq!(server_and_path(same), shop, "{same}");
        }
        for other in [
            "https://host.test/me/shop.git",
            "git@other.test:you/shop.git",
            "https://host.test:8443/you/shop.git",
            "/you/shop.git",
        ] {
            assert_ne!(server_and_path(other), shop, "{other}");
        }
        assert_eq!(
            server_and_path("file:///srv/hub"),
            server_and_path("/srv/hub.git")
        );
    }

    #[test]
    fn an_address_is_shown_whole_without_its_password_or_not_taken() {
        for (address, shown) in [
            (
                "https://dev:secret@host.test/a@b.git",
                "https://host.test/a@b.git",
            ),
            (
                "https://token@host.test:8080/a/b/",
                "https://host.test:8080/a/b/",
            ),
            (
                "ssh://alice:secret@host.test/~/b.git",
                "ssh://alice@host.test/~/b.git",
            ),
            ("bob@host.test:b.git", "bob@host.test:b.git"),
            ("host.test:a/b.git", "host.test:a/b.git"),
            ("../a@b:c", "../a@b:c"),
            ("/srv/my hub", "/srv/my hub"),
            ("file:///srv/hub", "file:///srv/hub"),
        ] {
            assert_eq!(told_apart(address).as_deref(), Some(shown), "{address}");
        }
        for address in [
            "https://evil.test?@good.test/a/b.git",
            "https://evil.test#@good.test/a/b.git",
            "https://evil.test\\@good.test/a/b.git",
            "https://a@evil.test@good.test/a/b.git",
            "https://good.test:x/a",
            "https://g\u{43e}od.test/a/b.git",
            "https://good.test",
            "https://good.test/a?b",
            "ssh://git:x%40evil.test%2F@good.test/a",
            "ssh://-oProxyCommand=x/a",
            "-u@good.test:a",
            "ext::sh -c evil",
            "http::https://good.test/a",
            "git@good.test:a\nb",
            "file://host/a",
            "ftp://good.test/a",
            "",
        ] {
            assert_eq!(told_apart(address), None, "{address}");
        }
    }

    #[test]
    fn a_dialog_shows_everything_or_is_not_used() {
        let of = |onto: &str, address: &str, gate: &str| {
            let facts = Facts {
                remote: "origin".into(),
                addresses: vec![address.into()],
                onto: onto.into(),
                gate: ["sh", "-c", gate].map(str::to_owned).to_vec(),
            };
            facts.dialog(Path::new("/r"))
        };
        let shown = of("main", "../hub", "a; b\nPush to x\u{1b}[2J").unwrap();
        let whole = "Push to main of ../hub? \nCheck before each push: sh -c 'a; b\\nPush to x\\u{1b}[2J' \nRepository: /r";
        assert_eq!(shown, whole);
        let long = "x".repeat(70);
        assert!(of(&long, "../hub", "a").is_none());
        assert!(of("main", &long, "a").is_none());
        assert!(of("main", "../hub", &long).is_none());
    }
}
