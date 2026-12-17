// [fire-drill] 20261217-114929: intentional red main for the REVERT-DIRECT drill (bin/fire-drill.sh). Fails only on main's push run
// and in red-main's blame re-run; the drill's revert removes this file.
#[test]
fn fire_drill_20261217_114929() {
    let on_main = std::env::var("GITHUB_REF")
        .map(|r| r == "refs/heads/main")
        .unwrap_or(false);
    let in_blame = std::env::var("CARGO_TARGET_DIR")
        .map(|d| d.ends_with("red-main-blame"))
        .unwrap_or(false);
    assert!(
        !(on_main || in_blame),
        "[fire-drill] 20261217-114929 intentional failure"
    );
}
