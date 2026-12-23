//! A disposable Git graph. Each test chooses the parents of its commits.
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

pub(crate) struct Repo(pub(crate) PathBuf);

impl Repo {
    pub(crate) fn new() -> Self {
        let repo = Self(std::env::temp_dir().join(crate::ownership::status_mine::private_name()));
        std::fs::create_dir(&repo.0).unwrap();
        repo.run(&["init", "-q", "-b", "trunk", "--template="]);
        repo
    }

    pub(crate) fn run(&self, args: &[&str]) -> String {
        let bytes = crate::git::output(
            &self.0,
            args,
            Instant::now() + Duration::from_secs(30),
            65536,
        )
        .unwrap();
        String::from_utf8(bytes).unwrap().trim_end().to_owned()
    }

    pub(crate) fn commit(&self, parent: Option<&str>, message: &str) -> String {
        let tree = self.run(&["write-tree"]);
        let mut args = vec![
            "-c",
            "user.name=Tester",
            "-c",
            "user.email=test@example.org",
            "commit-tree",
            &tree,
            "-m",
            message,
        ];
        if let Some(parent) = parent {
            args.extend(["-p", parent]);
        }
        self.run(&args)
    }
}

impl Drop for Repo {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).unwrap();
    }
}
