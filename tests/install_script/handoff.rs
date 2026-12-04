use super::*;

#[test]
fn only_a_foreground_interactive_install_opens_the_guide() {
    for mode in ["direct", "pipe", "opt-out", "ci", "background", "quiet"] {
        let fixture = Fixture::new(&format!("handoff-{mode}"));
        // The first installation must work even when langspan is absent from PATH.
        let bin = fixture.base.join("home/.local/bin/langspan");
        fs::remove_file(&bin).unwrap();
        let path = format!("{}:/usr/bin:/bin", fixture.base.join("stubs").display());
        let install = fixture.command("Linux", "x86_64", &[], &path);
        let mut run = Command::new("python3");
        run.env_clear();
        for (name, value) in install.get_envs() {
            run.env(name, value.unwrap());
        }
        let output = run
            .env("CHECK_GUIDE_INPUT", "1")
            .args(["-I", "-B"])
            .arg(repo("tests/install_script/terminal.py"))
            .arg(mode)
            .arg(repo("scripts/install.sh"))
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(output.status.success(), "{mode}: {output:?}");
        assert!(bin.is_file(), "{mode}: installation did not finish");
        let ran = fixture.base.join("home/ran");
        if matches!(mode, "direct" | "pipe") {
            assert_eq!(
                fs::read_to_string(ran).unwrap(),
                "setup --interactive\n",
                "{mode}: {stdout}"
            );
            assert!(stdout.contains("guide received q"), "{mode}: {stdout}");
        } else {
            assert!(!ran.exists(), "{mode}: {stdout}");
        }
    }
}
