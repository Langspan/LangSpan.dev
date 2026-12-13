use super::*;

#[test]
fn push_mentions_are_data() {
    let wrong: Vec<_> = [
        "git commit -F - <<'MSG'\ndocument git push\nMSG",
        "printf '%s\\n' 'LangSpan: git push refused.'",
        "python3 -c 'print(\"LangSpan: git push refused.\")'",
        "python3 - <<'PY'\nprint('release-pr-fixtures-push')\nPY\ngit diff",
        "cat > src/example.rs <<'RS'\nfn git() { names.push(value); }\nRS",
        "awk '{print $1}' src/shell/git_push.rs",
        "sed -n '1,12p' src/shell/git_push.rs",
    ]
    .into_iter()
    .filter(|command| git_push(command) != Ok(None))
    .collect();
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn push_in_command_position_reaches_routing() {
    for command in ["git push origin main", "git -C x push"] {
        assert!(matches!(git_push(command), Ok(Some(_))), "{command}");
    }
    assert!(git_push("env A=b git push").is_err());
}

#[test]
fn printed_text_passed_to_a_shell_still_reaches_routing() {
    for command in [
        "python3 -c 'print(\"git push\")' | sh",
        "awk '{print $1}' git_push.rs | sh",
        "python3 - <<'PY'\nprint('push')\nPY\ngit push",
    ] {
        assert!(git_push(command).is_err(), "{command}");
    }
}
