#![cfg(unix)]
//! Issue #488: an interface notice names a change this checkout made. A
//! change that arrives with another commit (merge, fast-forward, checkout),
//! or that touches a name only unmerged local work defines, raises none.
//!
//! These run the real observer, a real Git repository and the real index in
//! process: Git and the scan are what is being verified, so no mock stands in.

use langspan::graph::{Index, Notice, ScanView};
use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

mod support;
use support::git;

struct World {
    root: PathBuf,
    index: Index,
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(self.root.parent().unwrap());
    }
}

const API: &str = "pub fn upload(path: &str) -> bool {\n    !path.is_empty()\n}\n\npub fn gate(user: &str) -> bool {\n    user == \"admin\"\n}\n";
const GONE: &str = "pub fn retire() {}\n\npub fn leave(now: bool) {}\n";

impl World {
    fn new(name: &str) -> Self {
        let base = fs::canonicalize(std::env::temp_dir())
            .unwrap()
            .join(format!("ls-arrival-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let root = base.join("work");
        fs::create_dir_all(root.join("src")).unwrap();
        git(&root, &["init", "--quiet", "-b", "main"]);
        git(&root, &["config", "commit.gpgsign", "false"]);
        fs::write(root.join("src/api.rs"), API).unwrap();
        fs::write(root.join("src/gone.rs"), GONE).unwrap();
        git(&root, &["add", "--all"]);
        git(&root, &["commit", "--quiet", "-m", "base"]);
        let index = Index::open(&base.join("graph.sqlite3")).unwrap();
        let mut world = Self { root, index };
        assert!(world.pass().is_empty(), "the first pass is a baseline");
        world
    }

    /// One scan of the checkout and one index pass over it.
    fn pass(&mut self) -> Vec<Notice> {
        let far = Instant::now() + Duration::from_secs(30);
        let snapshot = langspan::git::observer::scan(&self.root, far).unwrap();
        self.index
            .update("w", &self.root, 0, &ScanView::of(&snapshot), 1, far)
            .unwrap()
    }

    fn write(&self, path: &str, text: &str) {
        fs::write(self.root.join(path), text).unwrap();
    }

    /// Commit `text` at `path` on a branch off `main`, then come back to
    /// `main` with the work tree as it was.
    fn upstream(&self, path: &str, text: Option<&str>) {
        git(&self.root, &["checkout", "--quiet", "-b", "up"]);
        match text {
            Some(text) => self.write(path, text),
            None => {
                git(&self.root, &["rm", "--quiet", path]);
            }
        }
        git(&self.root, &["add", "--all"]);
        git(&self.root, &["commit", "--quiet", "-m", "upstream"]);
        git(&self.root, &["checkout", "--quiet", "main"]);
    }

    fn merge(&self) {
        git(&self.root, &["merge", "--quiet", "--no-edit", "up"]);
    }
}

fn names(notices: &[Notice]) -> Vec<String> {
    notices
        .iter()
        .flat_map(|notice| {
            notice
                .changes
                .iter()
                .map(|change| format!("{} {} {}", notice.path, change.change, change.name))
        })
        .collect()
}

fn is_dir(path: &Path) -> bool {
    path.is_dir()
}

#[test]
fn a_signature_change_that_arrives_by_merge_raises_no_notice() {
    let mut world = World::new("merge-signature");
    world.upstream(
        "src/api.rs",
        Some(&API.replace("gate(user: &str)", "gate(user: &str, role: u8)")),
    );
    world.merge();
    assert_eq!(names(&world.pass()), Vec::<String>::new());
}

#[test]
fn a_file_deleted_by_a_merge_raises_no_notice() {
    let mut world = World::new("merge-delete");
    world.upstream("src/gone.rs", None);
    world.merge();
    assert!(!is_dir(&world.root.join("src/gone.rs")));
    assert_eq!(names(&world.pass()), Vec::<String>::new());
}

#[test]
fn the_same_changes_made_in_the_working_tree_still_raise_notices() {
    let mut world = World::new("local-edit");
    world.write(
        "src/api.rs",
        &API.replace("gate(user: &str)", "gate(user: &str, role: u8)"),
    );
    fs::remove_file(world.root.join("src/gone.rs")).unwrap();
    let told = names(&world.pass());
    assert!(
        told.contains(&"src/api.rs signature_changed gate".to_owned()),
        "{told:?}"
    );
    assert!(
        told.contains(&"src/gone.rs removed retire".to_owned()),
        "{told:?}"
    );
}

#[test]
fn a_name_only_local_work_defines_raises_no_notice_when_it_is_renamed_or_removed() {
    let mut world = World::new("own-names");
    let with_new = format!("{API}\npub fn draft(x: u8) -> u8 {{\n    x\n}}\n");
    world.write("src/api.rs", &with_new);
    // The addition is history only: it holds no changes anyone is told.
    let added = world.pass();
    assert!(
        names(&added).iter().all(|told| told.contains(" added ")),
        "{:?}",
        names(&added)
    );
    // The rename of a name nobody else can call yet.
    world.write("src/api.rs", &with_new.replace("draft", "sketch"));
    assert_eq!(names(&world.pass()), Vec::<String>::new());
    // Its removal.
    world.write("src/api.rs", API);
    assert_eq!(names(&world.pass()), Vec::<String>::new());
}

#[test]
fn removing_a_name_that_head_has_is_still_told_beside_an_unreleased_one() {
    let mut world = World::new("released-names");
    let with_new = format!("{API}\npub fn draft(x: u8) -> u8 {{\n    x\n}}\n");
    world.write("src/api.rs", &with_new);
    world.pass();
    world.write(
        "src/api.rs",
        "pub fn upload(path: &str) -> bool {\n    !path.is_empty()\n}\n",
    );
    let told = names(&world.pass());
    assert_eq!(told, vec!["src/api.rs removed gate".to_owned()]);
}
