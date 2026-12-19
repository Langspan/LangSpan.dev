#[test]
fn bare_langspan_lands_in_the_interface_after_the_guide() {
    let base = Base::scratch();
    let home = base.join("home");
    let shown = inline_run(
        &home,
        &base,
        &[],
        &[
            ("Say what you want built", "test goal\r\r"),
            ("◆ Connected", ""),
            (INTERFACE, QUIT),
        ],
    );
    assert!(home.join(".claude/settings.json").is_file(), "{shown}");
    let (guide, interface) = shown.split_once("◆ Connected").expect(&shown);
    assert!(!guide.contains("More actions"), "{shown}");
    assert!(interface.contains("LangSpan"), "{shown}");
    assert!(interface.contains(INTERFACE), "{shown}");
    assert!(interface.contains("No agents yet"), "{shown}");
    fs::remove_dir_all(base).unwrap();
}
