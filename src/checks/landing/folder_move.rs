use super::line::{LINE_TIP, commits_at, run, soon};
use super::own_folder::{Folder, listed};
use crate::ownership::own_folder::{FOLLOWED, GIVEN, PLAN};
use crate::{
    Error,
    git::{self, agents},
    process::bounded::poll_until,
    text::test_setting,
};
use std::{
    fs::{self, File},
    io::Write,
    path::Path,
    time::{Duration, Instant},
};

const LOCK: &str = "index.lock";
const OURS: &[u8] = b"LangSpan is at work in this folder\n";
const INDEX: &str = "langspan-index";
const BEFORE: &str = "before";
const SPARE: &str = "langspan-index-spare";
const LEFT_GIT: Duration = Duration::from_secs(2);
const POLL: Duration = Duration::from_millis(20);

pub(super) fn killed_here(step: &str) {
    if test_setting::var("LANGSPAN_TEST_MOVE_KILLED").is_ok_and(|at| at == step) {
        let own = rustix::process::getpid();
        let _ = rustix::process::kill_process(own, rustix::process::Signal::KILL);
    }
}

impl Folder {
    pub(super) fn fed(
        &self,
        args: &[&str],
        input: String,
        index: Option<&str>,
    ) -> Result<String, Error> {
        let index = index.map(|name| self.git.join(name));
        let env: Vec<_> = index
            .iter()
            .map(|path| ("GIT_INDEX_FILE", path.as_os_str()))
            .collect();
        let (status, output) =
            git::run_with_input(&self.root, args, &env, input, soon(), 64 << 20)?;
        if !status.success() {
            return Err(format!("git {} failed", args.join(" ")).into());
        }
        Ok(String::from_utf8(output)?.trim_end().to_owned())
    }

    fn on_index(&self, args: &[&str]) -> Result<git::Ran, Error> {
        let index = self.git.join(INDEX);
        let env = [("GIT_INDEX_FILE", index.as_os_str())];
        let held = File::open(self.git.join(PLAN))?;
        held.lock_shared()?;
        let limits = (soon(), 64 << 20);
        Ok(git::run_holding(
            &self.root,
            args,
            &env,
            held.into(),
            limits,
        )?)
    }

    fn at_index(&self, args: &[&str]) -> Result<String, Error> {
        let (status, output, errors) = self.on_index(args)?;
        if !status.success() {
            return Err(git::said(&errors).into());
        }
        Ok(String::from_utf8(output)?.trim_end().to_owned())
    }

    fn take(&self) -> Result<(), Error> {
        let taken = self.agents()?.create(LOCK, OURS);
        let why = |_| {
            let lock = self.root.join(".git").join(LOCK);
            format!("another Git command is at work here ({})", lock.display())
        };
        Ok(taken.map_err(why)?)
    }

    fn lock_is_ours(&self) -> bool {
        let lock = self.agents().ok().and_then(|own| own.read(LOCK).ok()?);
        lock.is_some_and(|lock| lock == OURS)
    }

    fn release(&self) {
        if let Ok(plan) = File::options().write(true).open(self.git.join(PLAN)) {
            let _ = plan.set_len(0);
        }
        if self.lock_is_ours() {
            let _ = self.agents().map(|own| own.remove(LOCK));
        }
        for left in [INDEX, SPARE, PLAN] {
            let _ = fs::remove_file(self.git.join(left));
        }
    }

    /// Git ends well here even when it could not write a file: only what it says tells.
    fn switches(&self, to: &str) -> Result<Option<String>, Error> {
        let how = ["checkout", "--quiet", "--no-overwrite-ignore", "--detach"];
        let (status, _, errors) = self.on_index(&[how.as_slice(), &[to]].concat())?;
        let said = String::from_utf8_lossy(&errors);
        if status.code() == Some(1) {
            let names: Vec<_> = said.lines().filter_map(|a| a.strip_prefix('\t')).collect();
            return Ok(Some(match names.is_empty() {
                true => git::said(&errors),
                false => format!("in the way here: {}", listed(&names)),
            }));
        }
        match status.success() && said.is_empty() {
            true => Ok(None),
            false => Err(git::said(&errors).into()),
        }
    }

    pub(super) fn shift(
        &self,
        head: &str,
        tip: &str,
        target: &str,
    ) -> Result<Option<String>, Error> {
        let planned = self.begin(tip).and_then(|()| {
            killed_here("locked");
            self.plan(head, &format!("{head} {tip} {target} go\n"))
        });
        planned.inspect_err(|_| self.release())?;
        killed_here("planned");
        self.goes(head, tip, target)
            .or_else(|_| self.recover().map(|()| None))
    }

    fn goes(&self, head: &str, tip: &str, target: &str) -> Result<Option<String>, Error> {
        let refused = match target == tip {
            true => self.switches(tip),
            false => self.switches(&self.commit_of(target, tip)?),
        }?;
        if refused.is_some() {
            self.release();
            return Ok(refused);
        }
        killed_here("files");
        self.settle(head, tip, target).map(|()| None)
    }

    fn begin(&self, tip: &str) -> Result<(), Error> {
        if let Some(what) = self.busy() {
            return Err(format!("Git is in the middle of something here ({what})").into());
        }
        self.hold(&format!("line/{tip}"), tip)?;
        File::create(self.git.join(PLAN))?;
        self.take()
    }

    fn heads(&self, head: &str, tip: &str) -> Result<(), Error> {
        self.note(GIVEN, tip)?;
        killed_here("noted");
        let own = self.agents()?;
        own.moves(head, tip, "langspan: moved to the line")?;
        own.has_moved_to(tip, soon())?;
        let followed = self.git.join(FOLLOWED);
        if fs::read_to_string(&followed).is_ok_and(|followed| followed == head) {
            fs::write(followed, tip)?;
        }
        Ok(())
    }

    pub(super) fn moves_only_head(&self, head: &str, tip: &str) -> Result<(), Error> {
        let moved = self.begin(tip).and_then(|()| {
            fs::write(self.git.join(PLAN), format!("{head} {tip}\n"))?;
            self.heads(head, tip)
        });
        self.release();
        moved
    }

    fn plan(&self, head: &str, text: &str) -> Result<(), Error> {
        self.agents()?.follow(soon())?;
        fs::copy(self.git.join(agents::INDEX), self.git.join(INDEX))?;
        let nothing_staged = ["diff-index", "--cached", "--ita-invisible-in-index"];
        let nothing_staged = [nothing_staged.as_slice(), &["--quiet", head, "--"]].concat();
        if self.commit("HEAD")? != head || self.at_index(&nothing_staged).is_err() {
            return Err("something was staged or committed in the moment of the move".into());
        }
        let mut plan = File::options().append(true).open(self.git.join(PLAN))?;
        plan.write_all(text.as_bytes())?;
        Ok(plan.sync_all()?)
    }

    fn only_what_is_new(&self, tip: &str, target: &str) -> Result<(), Error> {
        self.at_index(&["read-tree", "-m", tip])?;
        let only_here = ["diff-tree", "-r", "-z", "--name-only", "--diff-filter=A"];
        let new = run(&self.root, &[only_here.as_slice(), &[tip, target]].concat())?;
        if !new.is_empty() {
            let ask = ["--literal-pathspecs", "add", "--force", "--intent-to-add"];
            let from = ["--pathspec-from-file=-", "--pathspec-file-nul"];
            let _ = self.fed(&[ask.as_slice(), &from].concat(), new, Some(INDEX));
        }
        Ok(())
    }

    fn settle(&self, head: &str, tip: &str, target: &str) -> Result<(), Error> {
        if target != tip {
            self.only_what_is_new(tip, target)?;
        }
        let own = self.agents()?;
        let index = self.git.join(INDEX);
        let dated = index.metadata()?.modified()?;
        let write = ("index", "index-langspan");
        own.remove(write.1)?;
        own.write(write, &fs::read(index)?, Some(dated), || {
            Ok(self.lock_is_ours())
        })?;
        killed_here("index");
        self.heads(head, tip)?;
        killed_here("head");
        self.release();
        Ok(())
    }

    fn commit_of(&self, tree: &str, parent: &str) -> Result<String, Error> {
        let who = [
            "-c",
            "user.name=LangSpan",
            "-c",
            "user.email=langspan@localhost",
        ];
        let what = ["commit-tree", tree, "-p", parent, "-m", "before a move"];
        run(&self.root, &[who.as_slice(), &what].concat())
    }

    pub(super) fn hold(&self, name: &str, commit: &str) -> Result<(), Error> {
        let name = format!("{}/{name}", self.agents()?.held());
        run(&self.place.root, &["update-ref", &name, commit]).map(|_| ())
    }

    pub(super) fn sees_main(&self) -> Result<String, Error> {
        let name = format!("refs/remotes/{}/{}", self.place.remote, self.place.onto);
        let mut ids = commits_at(&self.place.root, &[LINE_TIP, &name])?;
        if let Some(main) = ids.pop().flatten() {
            self.hold("main", &main)?;
            let lock = format!(
                "{}.lock",
                self.place.onto.rsplit('/').next().unwrap_or_default()
            );
            let main = format!("{main}\n");
            self.agents()?
                .write((&name, &lock), main.as_bytes(), None, || Ok(true))?;
        }
        match ids.pop().flatten() {
            Some(tip) => Ok(tip),
            None => self.place.tip(),
        }
    }

    pub(super) fn recover(&self) -> Result<(), Error> {
        let plan = self.git.join(PLAN);
        if !plan.exists() {
            return Ok(());
        }
        let is_over = || Ok(File::open(&plan)?.try_lock().is_ok().then_some(()));
        poll_until(Instant::now() + LEFT_GIT, POLL, is_over)?
            .ok_or("Git still writes in this folder. Do this again in a moment.")?;
        let text = fs::read_to_string(&plan)?;
        let now = self.commit("HEAD")?;
        let words: Vec<_> = text.split_whitespace().collect();
        if let [head, tip] = *words
            && now == head
            && self.lock_is_ours()
        {
            let moved = self.heads(head, tip);
            self.release();
            return moved;
        }
        let [head, tip, target, "go"] = *words else {
            self.release();
            return Ok(());
        };
        if now != head {
            self.release();
            return Ok(());
        }
        if !self.lock_is_ours() {
            self.take()?;
        }
        let own = self.agents()?;
        own.stands_on(head, soon())?;
        let left = self.git.join(INDEX).with_extension("lock");
        for left in [left, self.git.join(INDEX), own.git.join("HEAD.lock")] {
            let _ = fs::remove_file(left);
        }
        let (disk, theirs) = self.on_disk(head, target)?;
        if disk == theirs && self.nothing_moved((head, &disk), target)? {
            let refused = self.goes(head, tip, target)?;
            return refused.map_or(Ok(()), |why| Err(why.into()));
        }
        let (target, clash) = self.merge(&self.root, head, target, &theirs)?;
        let before = self.commit_of(&disk, head)?;
        self.hold(BEFORE, &before)?;
        self.at_index(&["read-tree", "-m", "-u", &disk, &target])?;
        self.settle(head, tip, &target)?;
        if clash.is_empty() {
            return Ok(());
        }
        let files = clash.join(", ");
        Err(format!("a move that was cut off is finished now, and both sides are in {files}: repair that first. The files as they were: {before}").into())
    }

    fn nothing_moved(&self, (head, disk): (&str, &str), target: &str) -> Result<bool, Error> {
        let to = |from| {
            let names = ["diff-tree", "-r", "-z", "--name-only", from, target];
            run(&self.root, &names)
        };
        Ok(to(head)? == to(disk)?)
    }

    fn on_disk(&self, head: &str, target: &str) -> Result<(String, String), Error> {
        self.at_index(&["read-tree", head])?;
        let changed = ["diff-tree", "-r", "-z", "--name-status", head, target];
        let changed = run(&self.root, &changed)?;
        let fields: Vec<_> = changed.split_inclusive('\0').collect();
        let (changed, _) = fields.as_chunks::<2>();
        let is_in_the_way = |how: &str, file: &str| {
            let at = self.root.join(file.trim_end_matches('\0'));
            let above = at.ancestors().skip(1);
            let mut above = above.take_while(|one| *one != self.root);
            how == "A\0" && at.is_dir() || above.any(Path::is_symlink)
        };
        let seen = changed
            .iter()
            .filter(|[how, file]| !is_in_the_way(how, file));
        let changed = seen.map(|[_, file]| *file).collect();
        let look = ["update-index", "-z", "--add", "--remove", "--stdin"];
        self.fed(&look, changed, Some(INDEX))?;
        let disk = self.at_index(&["write-tree"])?;
        fs::copy(self.git.join(INDEX), self.git.join(SPARE))?;
        let empty = self.fed(&["hash-object", "--stdin"], String::new(), None)?;
        let moved = run(
            &self.root,
            &["diff-tree", "-r", "-z", "--raw", "--no-abbrev", head, &disk],
        )?;
        let (mut fields, mut again) = (moved.split_terminator('\0'), String::new());
        while let (Some(what), Some(file)) = (fields.next(), fields.next()) {
            let what: Vec<_> = what.trim_start_matches(':').split(' ').collect();
            if let [mode, _, was, is, _] = *what
                && (is == empty || is.bytes().all(|digit| digit == b'0'))
            {
                again += &format!("{mode} {was}\t{file}\0");
            }
        }
        self.fed(&["update-index", "-z", "--index-info"], again, Some(SPARE))?;
        Ok((disk, self.fed(&["write-tree"], String::new(), Some(SPARE))?))
    }
}
