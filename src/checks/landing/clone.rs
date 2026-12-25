use super::line::{run, soon};
use super::share::share_unchanged_files;
use crate::{
    Error,
    git::{
        self,
        agents::{Agents, STARTED, STARTED_REFS},
    },
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

const LISTED: usize = 64 << 20;

pub(super) fn fed(at: &Path, args: &[&str], input: String) -> Result<String, Error> {
    let (status, output) = git::run_with_input(at, args, &[], input, soon(), LISTED)?;
    if !status.success() {
        return Err(format!("git {} failed", args.join(" ")).into());
    }
    Ok(String::from_utf8(output)?.trim_end().to_owned())
}

type Files = Vec<(PathBuf, bool)>;

fn settings(at: &Path) -> Result<(Files, BTreeMap<String, String>), Error> {
    let ask = ["config", "--list", "--show-scope", "--show-origin", "-z"];
    let said = run(at, &ask)?;
    let (mut parts, mut files) = (said.split('\0'), Vec::new());
    let mut all = BTreeMap::new();
    while let (Some(scope), Some(origin), Some(one)) = (parts.next(), parts.next(), parts.next()) {
        let (key, value) = one.split_once('\n').unwrap_or((one, "true"));
        all.insert(key.to_owned(), value.to_owned());
        let file = origin.strip_prefix("file:").map(|file| at.join(file));
        let file = file.map(|file| (file, matches!(scope, "local" | "worktree")));
        files.extend(file.filter(|one| !files.contains(one)));
    }
    Ok((files, all))
}

fn include_settings(person: &Path, at: &Path, common: &Path) -> Result<bool, Error> {
    let quoted = |path: &Path| -> Result<String, Error> {
        let path = path.to_str().ok_or("the path is not UTF-8")?;
        Ok(serde_json::to_string(path)?)
    };
    let (theirs, set) = settings(person)?;
    let large = common.join(set.get("lfs.storage").map_or("lfs", String::as_str));
    let mut ours = format!("[lfs]\n\tstorage = {}\n", quoted(&large)?);
    ours += "[core]\n\tsplitIndex = false\n";
    if !set.contains_key("core.hookspath") {
        ours += &format!("\thooksPath = {}\n", quoted(&common.join("hooks"))?);
    }
    let (mut before, mut after) = (Vec::new(), vec![common.join("config")]);
    let file = at.join(".git/langspan-settings");
    let own = at.join(".git/config");
    let read_only_here = ["[", "\trepositoryformatversion", "\tbare", "\tobjectformat"];
    let made = fs::read_to_string(&own)?;
    let made = made
        .lines()
        .filter(|line| read_only_here.iter().any(|one| line.starts_with(one)));
    let later_settings_win = ["[include]", "\tpath = langspan-settings"];
    let config: Vec<_> = later_settings_win.into_iter().chain(made).collect();
    fs::write(own, config.join("\n") + "\n")?;
    loop {
        let mut text = String::from("[include]\n");
        for one in before.iter().chain(&after) {
            text += &format!("\tpath = {}\n", quoted(one)?);
        }
        fs::write(&file, text + &ours)?;
        let (here, _) = settings(at)?;
        let is_new = |one: &&(PathBuf, bool)| {
            !here.iter().any(|(file, _)| *file == one.0)
                && !before.iter().chain(&after).any(|file| *file == one.0)
        };
        let Some((file, is_the_repositorys)) = theirs.iter().find(is_new) else {
            return Ok(set.keys().any(|key| key.ends_with(".promisor")));
        };
        let to = if *is_the_repositorys {
            &mut after
        } else {
            &mut before
        };
        to.push(file.clone());
    }
}

fn copy_refs(person: &Path, git: &Path) -> Result<(String, BTreeSet<String>), Error> {
    let format =
        "--format=%(objectname) %(objecttype) %(*objectname) %(*objecttype) %(symref) %(refname)";
    let kinds = ["refs/heads", "refs/remotes", "refs/tags"];
    let all = run(
        person,
        &[&["for-each-ref", format], kinds.as_slice()].concat(),
    )?;
    let (mut packed, mut commits) = ("# pack-refs with: sorted \n".to_owned(), BTreeSet::new());
    for one in all.lines() {
        let parts: Vec<_> = one.splitn(6, ' ').collect();
        let [id, kind, below, below_is, stands_for, name] = *parts else {
            continue;
        };
        if !stands_for.is_empty() {
            if name.starts_with("refs/remotes/") && name.ends_with("/HEAD") {
                let at = git.join(name);
                fs::create_dir_all(at.parent().unwrap_or(git))?;
                fs::write(at, format!("ref: {stands_for}\n"))?;
            }
            continue;
        }
        packed += &format!("{id} {name}\n");
        let commit = [(kind, id), (below_is, below)].into_iter();
        commits.extend(
            commit
                .filter(|one| one.0 == "commit")
                .map(|one| one.1.to_owned()),
        );
    }
    fs::write(git.join("packed-refs"), &packed)?;
    Ok((packed, commits))
}

pub(super) fn make(
    (person, common): (&Path, &Path),
    at: &Path,
    folder: &Path,
    (tip, tree): (&str, &str),
) -> Result<Agents, Error> {
    let git = at.join(".git");
    let text = |path: &Path| -> Result<String, Error> {
        Ok(path.to_str().ok_or("the path is not UTF-8")?.to_owned())
    };
    let is_sha256 = tip.len() == 64;
    let format = match is_sha256 {
        true => "--object-format=sha256",
        false => "--object-format=sha1",
    };
    let name = text(at)?;
    let files = ["-c", "init.defaultRefFormat=files"];
    let init = ["init", "--quiet", "--template=", format, &name];
    run(person, &[files.as_slice(), &init].concat())?;
    fs::create_dir_all(git.join("info"))?;
    for file in [
        "info/exclude",
        "info/attributes",
        "info/sparse-checkout",
        "shallow",
    ] {
        if common.join(file).exists() {
            fs::copy(common.join(file), git.join(file))?;
        }
    }
    let objects = format!("{}\n", text(&common.join("objects"))?);
    fs::write(git.join("objects/info/alternates"), objects)?;
    let is_partial = include_settings(person, at, common)?;
    let (refs, mut all) = copy_refs(person, &git)?;
    all.insert(tip.to_owned());
    let parents: String = all.iter().map(|one| format!("parent {one}\n")).collect();
    let who = "LangSpan <langspan@localhost> 0 +0000";
    let all = format!(
        "tree {tree}\n{parents}author {who}\ncommitter {who}\n\nwhat an agent's folder started with\n"
    );
    let how = ["hash-object", "-t", "commit", "-w", "--stdin"];
    let started = fed(person, &how, all)?;
    let agents = Agents::make(folder, common, tip, soon())?;
    fs::write(agents.ours.join(STARTED), &started)?;
    fs::write(agents.ours.join(STARTED_REFS), refs)?;
    run(
        person,
        &[
            "update-ref",
            &format!("{}/{STARTED}", agents.held()),
            &started,
        ],
    )?;
    share_unchanged_files(person, at, tip)?;
    let checkout = ["-c", "checkout.workers=8", "checkout", "--quiet", "--force"];
    let checkout = [checkout.as_slice(), &["--detach", tip]].concat();
    if !is_partial {
        run(at, &checkout)?;
        return Ok(agents);
    }
    let (status, said) = git::network(at, &checkout, soon())?;
    if !status.success() {
        return Err(format!("Git could not make the folder: {said}").into());
    }
    Ok(agents)
}

pub(super) fn clear_away(folder: &PathBuf) -> Result<(), Error> {
    if folder.symlink_metadata().is_ok() {
        fs::remove_dir_all(folder)?;
    }
    Ok(())
}
