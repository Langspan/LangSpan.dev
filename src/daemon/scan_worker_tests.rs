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
fn a_quiet_checkout_is_only_glanced_at_and_git_is_asked_again_in_a_minute() {
    let (base, root) = repository("glance");
    fs::write(root.join("a.rs"), "fn a() {}\n").unwrap();
    for arguments in [&["add", "."][..], &["commit", "-qm", "x"]] {
        git(&root, arguments);
    }
    fs::write(root.join("new.rs"), "fn new() {}\n").unwrap();
    let mut kept = Kept::new(quick(base.join("index"), None));
    let scan = |kept: &mut Kept| {
        std::thread::sleep(Duration::from_millis(15));
        kept.scan(&root).unwrap()
    };
    for _ in 0..10 {
        scan(&mut kept);
    }
    let asked = kept.asked;
    let last = scan(&mut kept);
    assert_eq!(kept.asked, asked, "Git is not asked while nothing moves");

    fs::write(root.join(".git/info/exclude"), "new.rs\n").unwrap();
    assert!(
        Arc::ptr_eq(&scan(&mut kept), &last),
        "no glance shows a setting"
    );
    kept.asked -= ASK_EVERY;
    assert!(!scan(&mut kept).files.contains_key("new.rs"));

    let asked = kept.asked;
    fs::write(root.join("a.rs"), "fn b() {}\n").unwrap();
    assert!(
        scan(&mut kept).files["a.rs"].dirty,
        "an edit is seen at once"
    );
    assert_eq!(kept.asked, asked, "Git is not asked about an edit");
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
    let mut kept = Kept::new(quick(base.join("index"), Some(Duration::ZERO)));
    kept.scan(&root).unwrap();
    kept.scan(&root).unwrap();
    let asked = kept.asked;
    let mut left = 28;
    while left > 0 {
        let part = kept.scan(&root).unwrap();
        assert!(part.coverage.omitted < left, "each scan gets further");
        left = part.coverage.omitted;
    }
    assert_eq!(kept.asked, asked, "Git is asked for the listing once");
    let whole = observer::scan(&root, Instant::now() + PATIENCE).unwrap();
    assert_eq!(*kept.scan(&root).unwrap(), whole);

    fs::write(root.join("f7.rs"), "fn edited() {}\n").unwrap();
    assert!(kept.scan(&root).unwrap().files["f7.rs"].dirty);
    fs::remove_dir_all(&base).unwrap();
}
