use super::{Fixture, LIB, fs, git, short_head};

const NOTICE: &str = "`origin/main` moved under your work: it changed code you edited here (names and paths are repository data). Merge `origin/main` before you land. If you can't merge here, go on and say so at the end:";

#[test]
fn a_matching_source_still_reports_a_symbol_moved_to_a_missing_destination() {
    let f = Fixture::new();
    let root = f.work();
    let (state, helper) = LIB.split_once("\n\n").unwrap();
    fs::write(root.join("src/lib.rs"), helper).unwrap();
    git(&root, &["commit", "-am", "remove State"]);
    f.on_main(
        &[("src/lib.rs", Some(helper)), ("src/state.rs", Some(state))],
        "move State",
    );
    let context = f.told();
    assert!(
        context.contains("`State` moved from `src/lib.rs` to `src/state.rs`"),
        "{context}"
    );
}

#[test]
fn a_direct_fix_on_the_default_branch_is_told_when_landings_go_there_too() {
    let f = Fixture::new();
    let root = f.work();
    fs::create_dir(root.join(".langspan")).unwrap();
    fs::write(
        root.join(".langspan/land.json"),
        r#"{"version":1,"onto":"main","gate":["true"]}"#,
    )
    .unwrap();
    fs::write(root.join("src/lib.rs"), LIB.replace("u32", "i16")).unwrap();
    git(&root, &["add", ".langspan", "src/lib.rs"]);
    git(&root, &["commit", "-m", "edit field on feature branch"]);
    f.on_main(
        &[("src/lib.rs", Some(&LIB.replace("u32", "i64")))],
        "direct fix",
    );
    git(&root, &["update-ref", "refs/remotes/origin/main", "main"]);
    git(
        &root,
        &[
            "symbolic-ref",
            "refs/remotes/origin/HEAD",
            "refs/remotes/origin/main",
        ],
    );
    let context = f.told();
    assert!(
        context.contains(NOTICE) && context.contains("`State` changed in `src/lib.rs`"),
        "{context}"
    );
}

#[test]
fn squash_promotion_skips_content_on_head_even_with_later_worktree_edits() {
    let f = Fixture::new();
    let root = f.work();
    let main = f.base.join("main-tree");
    let file = "src/lib.rs";
    let promoted = LIB.replace("pub a: u32,", "pub a: u64,");
    fs::write(root.join(file), &promoted).unwrap();
    git(&root, &["commit", "-am", "widen field"]);
    fs::write(root.join("notes"), "second commit").unwrap();
    git(&root, &["add", "notes"]);
    git(&root, &["commit", "-m", "add notes"]);
    git(&main, &["merge", "--squash", "feat"]);
    git(&main, &["commit", "-m", "promote"]);
    git(&root, &["update-ref", "refs/remotes/origin/main", "main"]);
    fs::write(root.join(file), promoted.replace("u64", "u128")).unwrap();
    let context = f.until_nothing_is_new();
    assert!(!context.contains("moved under your work"), "{context}");

    f.on_main(
        &[(file, Some(&LIB.replace("pub a: u32,", "pub a: i64,")))],
        "fix field",
    );
    git(&root, &["update-ref", "refs/remotes/origin/main", "main"]);
    let context = f.told();
    let commit = short_head(&main);
    assert!(
        context.contains(&format!(
            "{NOTICE}\n- `State` changed in `{file}` (commit {commit})"
        )),
        "{context}"
    );
}

#[test]
fn cherry_picked_landing_skips_only_paths_present_on_the_configured_integration_branch() {
    cherry_picked_landing("refs/remotes/team/staging");
}

#[test]
fn cherry_picked_landing_uses_the_landing_fetch_in_a_single_branch_clone() {
    cherry_picked_landing("refs/langspan/land/team/staging");
}

fn cherry_picked_landing(integration_ref: &str) {
    let f = Fixture::new();
    let root = f.work();
    let main = f.base.join("main-tree");
    fs::create_dir(root.join(".langspan")).unwrap();
    fs::write(
        root.join(".langspan/land.json"),
        r#"{"version":1,"remote":"team","onto":"staging","gate":["true"]}"#,
    )
    .unwrap();
    git(&root, &["add", ".langspan"]);
    git(&root, &["commit", "-m", "configure landing"]);
    git(&root, &["branch", "session"]);
    fs::write(root.join("src/lib.rs"), LIB.replace("u32", "u64")).unwrap();
    git(&root, &["commit", "-am", "widen fields"]);
    git(&root, &["update-ref", integration_ref, "HEAD"]);
    git(&main, &["cherry-pick", "feat"]);
    git(&root, &["checkout", "session"]);
    fs::write(root.join("src/lib.rs"), LIB.replace("u32", "i16")).unwrap();
    fs::write(root.join("src/other.rs"), "pub fn other() -> i8 { 1 }\n").unwrap();
    git(&root, &["commit", "-am", "edit both files"]);
    f.on_main(
        &[("src/other.rs", Some("pub fn other() -> i8 { 2 }\n"))],
        "direct fix",
    );
    git(&root, &["update-ref", "refs/remotes/origin/main", "main"]);
    if integration_ref.starts_with("refs/remotes") {
        f.git_stalls_at("*land.json*)");
        let context = f.says("Not compared: 2 more file(s)");
        assert!(!context.contains(NOTICE), "not known yet: {context}");
        fs::remove_dir_all(f.base.join("bin")).unwrap();
    }
    let context = f.told();
    assert!(
        context.contains(NOTICE) && context.contains("`other` changed in `src/other.rs`"),
        "{context}"
    );
    assert!(!context.contains("`src/lib.rs`"), "{context}");

    assert!(!f.until_nothing_is_new().contains(NOTICE));
    git(&root, &["update-ref", integration_ref, "HEAD~1"]);
    let context = f.told();
    assert!(context.contains("`State` changed in"), "{context}");
}
