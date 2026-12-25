//! No current study supports a measured figure, so the README states none.
//! `gate-checks claims` is the subject here, so these tests run it as a child
//! process on the real README and on copies with a figure added.

use crate::support;
use std::fs;
use std::path::Path;

/// Runs the check on a copy of the README after `edit`, and returns its exit
/// code and stderr.
fn run(edit: impl Fn(String) -> String) -> (i32, String) {
    let dir = support::scratch_dir("ls-claims");
    fs::create_dir_all(&dir).expect("create directory");
    let text = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("README.md"))
        .expect("repository README");
    fs::write(dir.join("README.md"), edit(text)).expect("write copy");
    let out = support::gate_checks_command("claims")
        .arg(&dir)
        .output()
        .expect("gate-checks claims runs");
    fs::remove_dir_all(&dir).expect("remove copy");
    (
        out.status.code().expect("exit code"),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn the_real_readme_states_no_figure() {
    assert_eq!(run(|text| text), (0, String::new()));
}

#[test]
fn a_figure_in_the_readme_fails_naming_it() {
    for (added, named) in [
        ("It passed 3 of 4 builds.", "3 of 4"),
        ("It is 2 to 3 times faster.", "2 to 3 times"),
        ("It used 1.5 times the tokens.", "1.5 times"),
        ("It ran 40 trials.", "40 trials"),
    ] {
        let (code, stderr) = run(|text| {
            assert!(text.contains("## FAQ"), "README has no FAQ");
            text.replacen("## FAQ", &format!("{added}\n\n## FAQ"), 1)
        });
        assert_eq!(code, 1, "{added}: {stderr}");
        assert!(stderr.contains(named), "{added}: {stderr}");
    }
}
