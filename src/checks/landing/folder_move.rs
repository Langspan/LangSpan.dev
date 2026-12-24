use super::line::{commit_at, run, soon};
use super::own_folder::{BASE, BEFORE, Folder};
use crate::ownership::own_folder::{GIVEN, PLAN};
use crate::{Error, git, process::bounded::poll_until, text::test_setting};
use std::{
    fs::{self, File},
    io::Write,
    os::unix::fs::MetadataExt,
    path::PathBuf,
    time::{Duration, Instant},
};

const INDEX: &str = "langspan-index";
const SPARE: &str = "langspan-index-spare";
const LEFT_GIT: Duration = Duration::from_secs(2);
const POLL: Duration = Duration::from_millis(20);

fn killed_here(step: &str) {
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

    fn at_index(&self, args: &[&str]) -> Result<String, Error> {
        let index = self.git.join(INDEX);
        let env = [("GIT_INDEX_FILE", index.as_os_str())];
        let (status, output, errors) =
            git::run_with_errors(&self.root, args, &env, soon(), 64 << 20)?;
        if !status.success() {
            return Err(git::said(&errors).into());
        }
        Ok(String::from_utf8(output)?.trim_end().to_owned())
    }

    pub(super) fn moves(&self) -> bool {
        self.git.join(PLAN).exists()
    }

    fn lock(&self) -> PathBuf {
        self.git.join("index.lock")
    }

    fn take(&self) -> Result<(), Error> {
        let taken = fs::hard_link(self.git.join(PLAN), self.lock());
        let why = |_| {
            format!(
                "another Git command is at work here ({})",
                self.lock().display()
            )
        };
        Ok(taken.map_err(why)?)
    }

    fn lock_is_ours(&self) -> bool {
        let file = |path: PathBuf| fs::metadata(path).ok().map(|file| (file.dev(), file.ino()));
        let lock = file(self.lock());
        lock.is_some() && lock == file(self.git.join(PLAN))
    }

    fn release(&self) {
        if let Ok(plan) = File::options().write(true).open(self.git.join(PLAN)) {
            let _ = plan.set_len(0);
        }
        if self.lock_is_ours() {
            let _ = fs::remove_file(self.lock());
        }
        for left in [INDEX, SPARE, PLAN] {
            let _ = fs::remove_file(self.git.join(left));
        }
    }

    pub(super) fn shift(
        &self,
        head: &str,
        tip: &str,
        target: impl FnOnce(&str) -> Result<String, Error>,
    ) -> Result<(), Error> {
        if let Some(what) = self.busy() {
            return Err(format!("Git is in the middle of something here ({what})").into());
        }
        File::create(self.git.join(PLAN))?;
        let planned = self.take().and_then(|()| {
            killed_here("locked");
            self.plan(head, tip, target)
        });
        let (work, target) = planned.inspect_err(|_| self.release())?;
        killed_here("planned");
        let refused = self.at_index(&["read-tree", "-n", "-m", "-u", &work, &target]);
        refused.inspect_err(|_| self.release())?;
        if self
            .at_index(&["read-tree", "-m", "-u", &work, &target])
            .is_err()
        {
            return self.recover();
        }
        killed_here("files");
        self.settle(head, tip, &target)
    }

    fn plan(
        &self,
        head: &str,
        tip: &str,
        target: impl FnOnce(&str) -> Result<String, Error>,
    ) -> Result<(String, String), Error> {
        fs::copy(self.git.join("index"), self.git.join(INDEX))?;
        let staged = [
            "diff-index",
            "--cached",
            "--ita-invisible-in-index",
            "--quiet",
        ];
        if self
            .at_index(&[staged.as_slice(), &[head, "--"]].concat())
            .is_err()
        {
            return Err(
                "something is staged. Commit it or unstage it, then run `langspan line follow`"
                    .into(),
            );
        }
        self.at_index(&["add", "--update", "--", ":/"])?;
        let work = self.at_index(&["write-tree"])?;
        let target = target(&work)?;
        self.keep(&work, head)?;
        let mut plan = File::options().append(true).open(self.git.join(PLAN))?;
        plan.write_all(format!("{head} {tip} {work} {target} go\n").as_bytes())?;
        plan.sync_all()?;
        Ok((work, target))
    }

    fn settle(&self, head: &str, tip: &str, target: &str) -> Result<(), Error> {
        self.at_index(&["read-tree", "-m", tip])?;
        let only_here = ["diff-tree", "-r", "-z", "--name-only", "--diff-filter=A"];
        let new = run(&self.root, &[only_here.as_slice(), &[tip, target]].concat())?;
        if !new.is_empty() {
            let ask = ["--literal-pathspecs", "add", "--force", "--intent-to-add"];
            let from = ["--pathspec-from-file=-", "--pathspec-file-nul"];
            let _ = self.fed(&[ask.as_slice(), &from].concat(), new, Some(INDEX));
        }
        self.note(GIVEN, tip)?;
        fs::rename(self.git.join(INDEX), self.git.join("index"))?;
        killed_here("index");
        let moves = format!("option no-deref\nupdate HEAD {tip} {head}\nupdate {BASE} {tip}\n");
        let ask = ["update-ref", "-m", "langspan: moved to the line", "--stdin"];
        self.fed(&ask, moves, None)?;
        killed_here("head");
        self.release();
        Ok(())
    }

    fn keep(&self, tree: &str, parent: &str) -> Result<(), Error> {
        let who = [
            "-c",
            "user.name=LangSpan",
            "-c",
            "user.email=langspan@localhost",
        ];
        let what = ["commit-tree", tree, "-p", parent, "-m", "before a move"];
        let kept = run(&self.root, &[who.as_slice(), &what].concat())?;
        run(&self.root, &["update-ref", BEFORE, &kept]).map(|_| ())
    }

    pub(super) fn recover(&self) -> Result<(), Error> {
        let plan = self.git.join(PLAN);
        if !plan.exists() {
            return Ok(());
        }
        let text = fs::read_to_string(&plan)?;
        let now = self.commit("HEAD")?;
        let words: Vec<_> = text.split_whitespace().collect();
        let [head, tip, work, target, "go"] = *words else {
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
        let left = self.git.join(INDEX).with_extension("lock");
        poll_until(Instant::now() + LEFT_GIT, POLL, || {
            Ok((!left.exists()).then_some(()))
        })?;
        for left in [left, self.git.join(INDEX)] {
            let _ = fs::remove_file(left);
        }
        let (disk, theirs) = self.on_disk(work, target)?;
        let (target, clash) = self.merge(work, target, &theirs)?;
        let before = commit_at(&self.root, BEFORE).unwrap_or(now);
        self.keep(&disk, &before)?;
        self.at_index(&["read-tree", "-m", "-u", &disk, &target])?;
        self.settle(head, tip, &target)?;
        if clash.is_empty() {
            return Ok(());
        }
        let files = clash.join(", ");
        Err(format!("a move that was cut off is finished now, and both sides are in {files}: repair that first. The files as they were: {BEFORE}").into())
    }

    fn on_disk(&self, work: &str, target: &str) -> Result<(String, String), Error> {
        self.at_index(&["read-tree", work])?;
        let changed = ["diff-tree", "-r", "-z", "--name-only", work, target];
        let changed = run(&self.root, &changed)?;
        let look = ["update-index", "-z", "--add", "--remove", "--stdin"];
        self.fed(&look, changed, Some(INDEX))?;
        let disk = self.at_index(&["write-tree"])?;
        fs::copy(self.git.join(INDEX), self.git.join(SPARE))?;
        let empty = self.fed(&["hash-object", "--stdin"], String::new(), None)?;
        let moved = run(
            &self.root,
            &["diff-tree", "-r", "-z", "--raw", "--no-abbrev", work, &disk],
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
