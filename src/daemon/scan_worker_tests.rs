use super::*;
use crate::git::{observer::memo::tests::quick_in, test_support::git};
use std::fs;

#[test]
fn a_quiet_checkout_is_only_glanced_at_and_git_is_asked_again_in_a_minute() {
    let base = std::env::temp_dir().join(format!("ls-glance-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    let root = base.join("r");
    fs::create_dir_all(&root).unwrap();
    let root = fs::canonicalize(root).unwrap();
    fs::write(root.join("a.rs"), "fn a() {}\n").unwrap();
    for arguments in [&["init", "-q"][..], &["add", "."], &["commit", "-qm", "x"]] {
        git(&root, arguments);
    }
    fs::write(root.join("new.rs"), "fn new() {}\n").unwrap();
    let mut kept = Kept::new(quick_in(base.join("state")));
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

    fs::write(root.join("a.rs"), "fn b() {}\n").unwrap();
    assert!(
        scan(&mut kept).files["a.rs"].dirty,
        "an edit is seen at once"
    );
    fs::remove_dir_all(&base).unwrap();
}
