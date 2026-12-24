use super::{
    gate::{self, Config},
    line::{run, soon},
};
use crate::{
    Error,
    git::{self, landing_policy::CONFIG_PATH},
};
use std::{
    fs,
    path::{Path, PathBuf},
};

const FOUND: &str = "found-check.json";
const INSTALLED: &str = "node_modules";
const LOCK: &str = "package-lock.json";
const NPM_INSTALLS_FIRST: [&str; 3] = ["sh", "-c", "npm ci && npm test"];

fn text_at(root: &Path, main: &str, file: &str) -> Option<String> {
    run(root, &["cat-file", "blob", &format!("{main}:{file}")]).ok()
}

pub(super) fn has(root: &Path, commit: &str, file: &str) -> bool {
    run(root, &["cat-file", "-e", &format!("{commit}:{file}")]).is_ok()
}

fn npm(text: &str, has_lock: bool) -> Option<Vec<&'static str>> {
    let package: serde_json::Value = serde_json::from_str(text).ok()?;
    let test = package.pointer("/scripts/test")?.as_str()?;
    let needs = ["dependencies", "devDependencies"];
    let needs = needs.iter().any(|kind| package.get(kind).is_some());
    match (test.contains("no test specified"), has_lock, needs) {
        (true, ..) | (_, false, true) => None,
        (_, true, _) => Some(NPM_INSTALLS_FIRST.into()),
        _ => Some(vec!["npm", "test"]),
    }
}

fn found(root: &Path, main: &str) -> Vec<(&'static str, &'static str, Vec<&'static str>)> {
    let text = |file| text_at(root, main, file);
    let mut all = Vec::new();
    if text("Cargo.toml").is_some() {
        all.push(("Cargo.toml", "cargo test", vec!["cargo", "test"]));
    }
    let package = text("package.json");
    if let Some(argv) = package.and_then(|package| npm(&package, has(root, main, LOCK))) {
        all.push(("package.json", "npm test", argv));
    }
    if text("go.mod").is_some() {
        all.push(("go.mod", "go test ./...", vec!["go", "test", "./..."]));
    }
    let pytest = |file, mark| text(file).is_some_and(|text| text.contains(mark));
    for (file, mark) in [("pytest.ini", ""), ("pyproject.toml", "[tool.pytest")] {
        if pytest(file, mark) {
            all.push((file, "python3 -m pytest", vec!["python3", "-m", "pytest"]));
            break;
        }
    }
    let make = text("Makefile").unwrap_or_default();
    if make.lines().any(|line| line.starts_with("test:")) {
        all.push(("Makefile", "make test", vec!["make", "test"]));
    }
    all
}

/// The default branch is asked from the remote, as the clone may be older than its name.
pub(super) fn default_target(root: &Path) -> Result<(String, String), Error> {
    let remotes = run(root, &["remote"])?;
    let mut remotes = remotes.lines();
    let remote = remotes
        .clone()
        .find(|one| *one == "origin")
        .or(remotes.next());
    let remote = remote.ok_or("this repository has no remote to land on")?;
    let ask = ["ls-remote", "--symref", remote, "HEAD"];
    let (_, said) = git::run_network_output(root, &ask, soon(), 8192)?;
    let said = String::from_utf8_lossy(&said);
    let onto = said.lines().find_map(|line| {
        let name = line.strip_prefix("ref: refs/heads/")?;
        Some(name.split('\t').next()?.to_owned())
    });
    let onto = onto.ok_or_else(|| format!("{remote} does not say which branch is its main one"))?;
    Ok((remote.into(), onto))
}

fn file_for(remote: &str, onto: &str, gate: &[&str]) -> String {
    let mut file = serde_json::json!({"version": 1, "onto": onto, "gate": gate});
    if remote != "origin"
        && let Some(file) = file.as_object_mut()
    {
        file.insert("remote".into(), remote.into());
    }
    file.to_string()
}

pub(super) fn look(
    root: &Path,
    own: &Path,
    main: &str,
    (remote, onto): (&str, &str),
) -> Result<String, Error> {
    if has(root, main, CONFIG_PATH) {
        return Ok(String::new());
    }
    let all = found(root, main);
    let Some((from, called, argv)) = all.first() else {
        let example = file_for(remote, onto, &["sh", "check.sh"]);
        return Err(format!("LangSpan found no check for this project, and nothing lands unchecked. Write the command that tests it as a list of words into {CONFIG_PATH}, commit it to {onto}, and try again:\n{example}").into());
    };
    let file = file_for(remote, onto, argv);
    fs::write(own.join(FOUND), &file)?;
    let others: Vec<_> = all
        .iter()
        .skip(1)
        .map(|(_, called, _)| format!("`{called}`"))
        .collect();
    let others = match others.is_empty() {
        true => String::new(),
        false => format!(" Not taken: {}.", others.join(", ")),
    };
    Ok(format!(
        "\nEach piece is checked with `{called}`, found by {from}.{others} To change that, commit {CONFIG_PATH} to {onto}: {file}"
    ))
}

pub(super) fn check_of(root: &Path, own: &Path, main: &str) -> Result<Config, Error> {
    match fs::read(own.join(FOUND)) {
        Ok(found) if !has(root, main, CONFIG_PATH) => gate::parse(&found),
        _ => gate::read(root, main, soon()),
    }
}

pub(super) struct Packages {
    kept: PathBuf,
    lock: Option<Vec<u8>>,
}

impl Packages {
    pub(super) fn put_back(own: &Path, dir: &Path, argv: &mut Vec<String>) -> Self {
        let ours = argv.as_slice() == NPM_INSTALLS_FIRST;
        let lock = ours.then(|| fs::read(dir.join(LOCK)).ok()).flatten();
        let this = Self {
            kept: own.join(INSTALLED),
            lock,
        };
        let there = dir.join(INSTALLED);
        let same = this.lock.is_some() && fs::read(this.kept.join(LOCK)).ok() == this.lock;
        if same && !there.exists() && fs::rename(this.kept.join(INSTALLED), there).is_ok() {
            *argv = vec!["npm".into(), "test".into()];
        }
        let _ = fs::remove_dir_all(&this.kept);
        this
    }

    pub(super) fn keep(self, dir: &Path) -> Result<(), Error> {
        let (Some(lock), true) = (self.lock, dir.join(INSTALLED).is_dir()) else {
            return Ok(());
        };
        fs::create_dir_all(&self.kept)?;
        fs::rename(dir.join(INSTALLED), self.kept.join(INSTALLED))?;
        Ok(fs::write(self.kept.join(LOCK), lock)?)
    }
}
