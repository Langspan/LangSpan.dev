use super::*;
use crate::git::{observer::memo::tests::quick, test_support::git};
use std::{fs, path::PathBuf};

fn repository(name: &str) -> (PathBuf, PathBuf) {
    let base = std::env::temp_dir().join(format!("ls-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    let root = base.join("r");
    fs::create_dir_all(&root).unwrap();
    let root = fs::canonicalize(root).unwrap();
    git(&root, &["init", "-q"]);
    (base, root)
}

#[test]
fn a_quiet_checkout_is_only_glanced_at_until_git_is_asked_all_the_same() {
    let (base, root) = repository("glance");
    fs::write(root.join("a.rs"), "fn a() {}\n").unwrap();
    for arguments in [&["add", "."][..], &["commit", "-qm", "x"]] {
        git(&root, arguments);
    }
    fs::write(root.join("new.rs"), "fn new() {}\n").unwrap();
    let mut kept = Kept::new(quick(base.join("index"), None));
    let scan = |kept: &mut Kept, ask| {
        std::thread::sleep(Duration::from_millis(15));
        kept.scan(&root, ask).unwrap()
    };
    for _ in 0..10 {
        scan(&mut kept, false);
    }
    let last = scan(&mut kept, false);
    fs::write(root.join(".git/info/exclude"), "new.rs\n").unwrap();
    assert!(
        Arc::ptr_eq(&scan(&mut kept, false), &last),
        "Git was asked though nothing a glance shows had moved"
    );
    fs::write(root.join("a.rs"), "fn b() {}\n").unwrap();
    let edited = scan(&mut kept, false);
    assert!(edited.files["a.rs"].dirty, "an edit is seen at once");
    assert!(
        edited.files.contains_key("new.rs"),
        "Git was asked about an edit"
    );
    assert!(!scan(&mut kept, true).files.contains_key("new.rs"));
    fs::remove_dir_all(&base).unwrap();
}

#[test]
fn a_first_map_reads_on_without_asking_git_again() {
    let (base, root) = repository("reads-on");
    for file in 0..30 {
        fs::write(
            root.join(format!("f{file}.rs")),
            format!("fn f{file}() {{}}\n"),
        )
        .unwrap();
    }
    git(&root, &["add", "."]);
    git(&root, &["commit", "-qm", "x"]);
    fs::write(root.join("new.rs"), "fn new() {}\n").unwrap();
    let mut kept = Kept::new(quick(base.join("index"), Some(Duration::ZERO)));
    kept.scan(&root, false).unwrap();
    kept.scan(&root, false).unwrap();
    let exclude = root.join(".git/info/exclude");
    fs::write(&exclude, "new.rs\n").unwrap();
    let mut left = 30;
    while left > 0 {
        let part = kept.scan(&root, false).unwrap();
        assert!(part.coverage.omitted < left, "each scan gets further");
        left = part.coverage.omitted;
    }
    fs::write(&exclude, "").unwrap();
    let whole = observer::scan(&root, Instant::now() + PATIENCE).unwrap();
    let read = kept.scan(&root, false).unwrap();
    assert_eq!(*read, whole, "Git is asked for the listing once");

    fs::write(root.join("f7.rs"), "fn edited() {}\n").unwrap();
    assert!(kept.scan(&root, false).unwrap().files["f7.rs"].dirty);
    fs::remove_dir_all(&base).unwrap();
}
