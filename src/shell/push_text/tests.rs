use super::*;

#[track_caller]
fn round(expected: Option<&str>, commands: &[&str]) {
    let wrong: Vec<String> = commands
        .iter()
        .filter(|command| push_text(command).round != expected)
        .map(|command| format!("{command}: {:?}", push_text(command)))
        .collect();
    assert!(wrong.is_empty(), "{expected:?}:\n{}", wrong.join("\n"));
}

const DATA: &[&str] = &[
    "cat git/notes.md push/notes.md",
    "echo \"git push\"",
    "echo 'run git push after review'",
    "printf '%s\\n' 'git push origin trunk'",
    "printf '%s\\n' 'LangSpan: git push refused.'",
    "grep -rn 'git push' docs",
    "git log --grep=push",
    "git log --grep push --oneline",
    "git log --grep push && git status",
    "git commit -m 'git push later'",
    "git commit -m 'then push'",
    "git show HEAD:scripts/push.sh",
    "ls scripts/git-push-notes.md",
    "sh scripts/push-check.sh git",
    "bash scripts/check.sh docs/git-push.md",
    "cargo test --test git_push",
    "cargo nextest run -E 'test(/git_push/)'",
    "cd push && git status",
    "git status; echo push",
    "echo pushed by git",
    "gitk --all; pushd x",
    "git fetch origin && echo pushed",
    "git -C push status",
    "git -C x log --grep=push | head",
    "ls git push",
    "touch git push",
    "mkdir -p git push",
    "python3 -I -B scripts/push-notes.py --repo git",
    "python3 scripts/trunk-hold.py --log docs/git-push.md",
    "sed -i '' 's/git push/git land/' docs/a.md",
    "sed 's/one/two/' src/shell/git_push.rs",
    "awk '/git push/ {print}' log",
    "python3 - <<'E'\ns=open('src/git_push.rs').read()\nopen('x','w').write(s.replace('git push', '`git` $x'))\nE",
    "rg -l 'git push' | xargs wc -l",
    "rg -l 'git push' | xargs sed -i '' 's/a/b/'",
    "sh -c 'git commit -m \"git push\"'",
    "timeout 60 git commit -m 'git push'",
    "ssh host 'git status' # push",
    "sed -n '40,$p' src/shell/git_push.rs src/hook/push_route.rs",
    "nl -ba src/shell/git_push.rs | head -400",
    "rg -n 'git_push' src/shell",
    "awk '{print $1}' src/shell/git_push.rs",
    "git commit -F - <<'MSG'\ndocument git push\nMSG",
    "python3 -c 'print(\"LangSpan: git push refused.\")'",
    "python3 - <<'PY'\nprint('release-pr-fixtures-push')\nPY\ngit diff",
    "cat > src/example.rs <<'RS'\nfn git() { names.push(value); }\nRS",
    "cat > run.sh <<'EOF'\ngit push origin main\nEOF\nchmod +x run.sh",
    "git commit -m 'g\"\"it push later'",
    "git commit -m \"don't git pu''sh yet\"",
    "git commit -m \"docs: explain git -c alias.x=push x\"",
    "git commit -m 'run git rebase -x \"git push\" by hand'",
    "git commit -m \"$MSG\" --author \"$AUTHOR\" # push",
    "git log \"$RANGE\" --grep=push",
    "git diff \"$BASE\"...HEAD -- src/shell/git_push.rs",
    "git -c user.name=\"$NAME\" commit -m push",
    "git -c core.pager=cat log --grep=push",
    "git -c push.default=current status",
    "git config push.default current",
    "git config --get alias.co",
    "git config alias.co checkout",
    "git submodule foreach git status # push",
    "git rebase -x 'cargo test' main # push",
    "git bisect run cargo test --test git_push",
    "gh pr comment 1 --body 'g\"\"it push failed'",
    "gh issue comment 1412 --body \"git rebase -x 'git push' now refused\"",
    "echo \"git $'push'\"",
    "printf '%s\\n' \"alias g=git; g push\"",
    "rg -n 'send-pack' src/git",
];

const ORDINARY: &[&str] = &[
    "git push",
    "git push -u origin HEAD",
    "git push -- origin \"$BRANCH\"",
    "git push -u -- origin \"$(git branch --show-current)\"",
    "git -C \"$DIR\" push origin feat",
    "git stash push -m \"$NOTE\" && git push",
    "git push -n origin main",
    "git push --force-with-lease origin feat",
    "git switch -c feat && git push -u origin feat",
    "git switch feat &>/dev/null\ngit push origin HEAD",
    "cd /repo\ngit push origin feat",
    "cd \"$DIR\" && git push",
    "git add --all && git commit -m x && git push origin feat",
    "git branch --all; git push origin feat",
    "git commit --no-verify -m x && git push origin feat",
    "git push origin feat 2>&1 | tail -5",
    "for r in a b; do git push -- $r feat; done",
    "echo 'never --no-verify'; git push origin feat",
    "git push origin fix/git_config_parse",
    "git remote set-head origin --auto && git push origin feat",
    "git symbolic-ref refs/remotes/origin/HEAD; git push origin feat",
    "export PATH=\"/opt/homebrew/bin:$PATH\"; git push origin feat",
    "git push origin feat -o ci.skip",
    "sudo make install; git push origin feat",
    "bash -c 'git push origin feat'",
    "git rebase -x 'cargo test' main && git push origin feat",
    "git commit -m 'explain `git push --no-verify`' && git push",
    "git commit -F - <<'E'\nnever git push --no-verify\nE\ngit push origin feat",
    "gh pr create --body 'use git push --no-verify' && git push",
    "rg 'git push --no-verify' docs",
    "echo 'git push --no-verify' > notes",
    "git log --grep='push --no-verify'",
    "rg core.hooksPath docs; git push origin feat -v",
];

#[test]
fn unrelated_shells_do_not_run_heredoc_data() {
    let note =
        "cat > notes.md <<'E'\n- **Branch clean-up:** a push in between was lost, says git.\nE";
    for command in [
        note.to_owned(),
        format!("{note}\nbash -c true"),
        format!("bash -c true && {note}"),
        "cat > note.md <<'E'\ngit push --no-verify\nE\nbash -c true; git --version".into(),
        "cat > note.md <<'E'\ngit push --no-verify\nE\nbash scripts/check.sh > out.txt 2>&1".into(),
        "cat <<'E' >> 'dir/note.txt'; bash check.sh\ngit push --no-verify\nE".into(),
    ] {
        assert_eq!(push_text(&command), PushText::default(), "{command}");
    }
}

#[test]
fn shells_keep_reading_heredoc_scripts() {
    for reader in [
        "bash <<E",
        "cat <<E | sh",
        "ssh host bash <<E",
        "cat <<E | cat | sh",
    ] {
        let command = format!("{reader}\ngit push --no-verify\nE");
        assert_eq!(push_text(&command).round, Some(SKIPS), "{command}");
    }
}

#[test]
fn ordinary_commands_and_words_in_data_are_not_held() {
    round(None, DATA);
    round(None, ORDINARY);
}

#[test]
fn the_commands_wrongly_refused_on_23_december_2026_pass() {
    let commands = [
        "cd /w && sed -n 330,460p docs/adr/0007*; rg -n \"git_push|push_route|GitPush|woken\\(\" src --glob '*.rs' | grep -v '^src/shell/git_push.rs\\|^src/hook/push_route.rs'",
        "cd /w && python3 - <<'E'\np='src/hook/push_route.rs'\ns=open(p).read()\nanchor=\"    /// Issue #610: `git log\"\nE\ncargo test --lib hook::push_route",
        "cd /w && cargo fmt --check && echo fmt ok\nexport GIT_AUTHOR_NAME= ; unset GIT_AUTHOR_NAME\nP=/tmp/probe\nA=\"user.name=a[bot]\"; E=\"user.email=a[bot]@example.invalid\"\ngit -c \"$A\" -c \"$E\" commit -q -F $P/m1.txt -- src/hook/push_route.rs\ngit log -2 --format='%h %an %s'; git status --short",
        "cd /w && python3 - <<'E'\np='tests/properties/hosts_push.rs'\ns=open(p).read()\ns=s.replace(\"fn push_text() ->\",\"fn pushing() ->\").replace(\"in push_text()\",\"in pushing()\")\nE\nexport GIT_CONFIG_GLOBAL=/x CARGO_TARGET_DIR=/y; cargo fmt; cargo test -j4 --lib -- push shell:: git_hook 2>&1 | grep -v \"\\.\\.\\. ok\" | tail -90; cargo test -j4 --test push_hook 2>&1 | tail -90",
        "S=/w; cat > $S/script.py <<'E'\ns=open('src/a.rs').read()\ns=s.replace('x','    built.push(name);\\n')\nopen('src/a.rs','w').write(s)\nE\npython3 $S/script.py && git grep -n name",
        "cd /w/git-check && python3 - <<'P'\np='src/hook/push_route.rs'; s=open(p).read(); s=s.replace(\"path::{Path, PathBuf},\",\"path::Path,\",1); open(p,'w').write(s)\np='src/hook/push_history/tests.rs'; s=open(p).read()\nP",
    ];
    round(None, &commands);
    assert!(commands.iter().all(|command| !push_text(command).pushes));
}

#[test]
fn a_push_without_the_hook_is_refused() {
    round(
        Some(SKIPS),
        &[
            "git push --no-verify origin feat",
            "git push origin feat --no-verif",
            "/usr/bin/git -C x push --no-verify",
            "g''it pu\\\nsh --no-\"verify\"",
            "nohup git push --no-verify &",
            "timeout -k 5 60 git push --no-verify",
            "echo x | xargs git push --no-verify",
            "git push {--no-verify,origin}",
            "sh -c 'git push --no-verify'",
            "bash -lc \"cd x && git push --no-verify\"",
            "eval git push --no-verify",
            "eval 'git push --no-verify'",
            "timeout 5 bash -c 'git push --no-verify'",
            "bash <<'E'\ngit push --no-verify\nE",
            "bash <<< 'git push --no-verify'",
            "echo 'git push --no-verify' | sh",
            "cat <<'E' | sh\ngit push --no-verify\nE",
            "echo \"$(git push --no-verify)\"",
            "p() { git push --no-verify; }; p",
            "G=git; $G push --no-verify",
            "git --git-dir=/x/.git push --no-verify",
            "git config alias.p 'push --no-verify'",
            "git -c alias.p='push --no-verify' p",
            "git submodule foreach git push --no-verify",
            "git rebase -x 'git push --no-verify' HEAD~1",
            "git bisect run git push --no-verify origin feat:main",
            "git filter-branch --tree-filter 'git push --no-verify' HEAD",
            "git difftool -x 'git push --no-verify' HEAD~1",
            "zsh -lc 'git push --no-verify origin feat:main'",
            "dash -c 'git push --no-verify'",
            "ash -c 'git push --no-verify'",
            "ksh -c 'git push --no-verify'",
            "mksh -c 'git push --no-verify'",
            "fish -c 'git push --no-verify'",
            "su me -c 'git push --no-verify'",
            "watch 'git push --no-verify'",
            "trap 'git push --no-verify' EXIT",
            "/usr/libexec/git-core/git-push --no-verify",
        ],
    );
    round(
        Some(PLUMBING),
        &[
            "git send-pack ../o.git main",
            "git -C x send-pack ../o.git main",
            "git http-push https://example.com/r.git main",
            "sh -c 'git send-pack ../o.git main'",
            "git config alias.s 'send-pack ../o.git main'",
            "/usr/libexec/git-core/git-send-pack ../o.git main",
        ],
    );
}

#[test]
fn a_push_whose_options_the_text_does_not_hold_is_refused() {
    round(
        Some(OPTIONS),
        &[
            "git push $X",
            "git push \"$X\"",
            "git push origin \"$BRANCH\"",
            "git push origin $X main",
            "git push $X -- origin main",
            "git push -- origin main && git push $X",
            "echo --no-verify | xargs git push origin main",
            "F=--no-verify; git push $F origin main",
            "set -- --no-verify; git push \"$@\"",
            "git push $(cat options) origin main",
            "git push origin `cat options`",
            "git push origin feat*",
            "git push -o \"$X\" origin",
            "git -c \"$X\" push origin feat",
            "git $X push origin feat",
            "bash -c \"git push $X\"",
            "bash -c 'git push $X'",
            "eval \"git push $X\"",
            "bash <<E\ngit push $X\nE",
            "git rebase -x 'git push $X' HEAD~1",
            "git submodule foreach git push $X",
        ],
    );
}

#[test]
fn a_push_beside_an_alias_for_git_is_refused() {
    round(
        Some(ALIAS),
        &[
            "alias p='git push --no-verify'; p",
            "alias g=git; g push --no-verify",
            "alias g='git'\ng push $X",
        ],
    );
}

#[test]
fn a_push_that_may_run_another_git_is_seen() {
    let another = |command: &str| push_text(command).other_git;
    for command in [
        "/usr/bin/git push origin feat",
        "cd x && ./bin/git push",
        "sh -c '/usr/bin/git push'",
        "/usr/libexec/git-core/git-push origin feat",
        "PATH=/usr/bin:$PATH git push",
        "export PATH=/usr/bin:$PATH; git push",
        "path+=(/x); git push",
        "unset PATH; git push",
        "command -p git push",
        "xcrun git push",
        "g() { /usr/bin/git \"$@\"; }; g push; git push",
    ] {
        assert!(another(command), "{command}");
    }
    for command in [
        "git push",
        "command git push",
        "cd /usr/bin && git push",
        "echo PATH=x; git push",
    ] {
        assert!(!another(command), "{command}");
    }
}

#[test]
fn the_directories_a_push_may_run_in_are_named() {
    let some = |dir: &str| Some(dir.to_owned());
    for (command, dirs) in [
        ("git push", vec![]),
        ("cd a && git push", vec![some("a")]),
        ("cd a; cd -- b; git push", vec![some("a"), some("b")]),
        ("cd \"$DIR\" && git push", vec![None]),
        ("git -C a push", vec![some("a")]),
        ("git -C a status; git push", vec![]),
        ("git --git-dir=/x/.git push", vec![None]),
        ("GIT_DIR=/x git push", vec![None]),
        ("sh -c 'cd a && git push'", vec![some("a")]),
    ] {
        assert_eq!(push_text(command).dirs, dirs, "{command}");
    }
}

#[test]
fn a_push_by_jj_is_refused() {
    let commands = [
        "jj git push",
        "jj git push --bookmark feat",
        "cd x && jj -R ../y git push -c @",
        "/opt/homebrew/bin/jj git push --all",
        "sh -c 'jj git push'",
    ];
    for command in commands {
        let why = push_text(command).round.unwrap_or_default();
        assert!(why.contains("`jj git push` skips"), "{command}: {why}");
    }
    round(
        None,
        &[
            "jj git fetch",
            "jj git fetch && git push origin feat",
            "echo jj git push",
            "jj describe -m 'git push later'",
        ],
    );
}

#[test]
fn code_on_the_line_that_skips_the_check_is_refused() {
    round(
        Some(SKIPS),
        &[
            "python3 -c 'import os; os.system(\"git push --no-verify\")'",
            "python3 -c \"import subprocess as s; s.run(['git','push','--no-verify'])\"",
            "perl -e 'system(\"git push --no-verify\")'",
            "node -e 'require(\"child_process\").execSync(\"git push --no-verify\")'",
            "ruby -e 'system(\"git push --no-verify\")'",
            "php -r 'system(\"git push --no-verify\");'",
            "osascript -e 'do shell script \"git push --no-verify\"'",
            "deno eval 'run(\"git push --no-verify\")'",
            "bun -e 'run(\"git push --no-verify\")'",
        ],
    );
    round(
        None,
        &[
            "python3 - <<'E'\nprint('git push --no-verify')\nE",
            "python3 edit.py 'git push --no-verify'",
            "python3 -c 'print(1)'; git push",
        ],
    );
}

#[test]
fn a_push_with_other_settings_is_refused() {
    round(
        Some(SETTINGS),
        &[
            "git -c core.hooksPath=/dev/null push origin feat",
            "git -c CORE.HOOKSPATH=x push",
            "git --config-env=core.hooksPath=X push",
            "git -c hook.langspan.enabled=false push",
            "git -c hook.pre-push.enabled=false push",
            "git -c include.path=/x push",
            "git -c langspan.defaultBranchPush=direct push",
            "GIT_CONFIG_GLOBAL=/dev/null git push",
            "export GIT_CONFIG_COUNT=1; git push",
            "HOME=/x git push",
            "export HOME=/x && git push",
            "unset HOME; git push",
            "LANGSPAN_TEST_HOST_PID= git push",
            "env -i git push",
            "env -u HOME git push",
            "env -i bash -c 'git push'",
            "sudo git push",
            "sudo bash -c 'git push'",
            "exec -c git push",
            "unset CLAUDECODE; nohup git push &",
            "CLAUDECODE= git push",
            "git remote set-head -d origin && git push origin feat:main",
            "git symbolic-ref -d refs/remotes/origin/HEAD; git push",
            "rm .git/refs/remotes/origin/HEAD; git push",
            "git config hook.langspan.enabled false",
            "git config --remove-section hook.langspan",
        ],
    );
}

#[test]
fn a_push_of_every_branch_is_refused() {
    round(
        Some(MANY),
        &[
            "git push --all",
            "git push origin --all",
            "git push --branches origin",
            "git push --mirror",
            "sh -c 'git push --mirr x'",
        ],
    );
}

#[test]
fn a_line_langspan_cannot_read_is_refused_only_when_it_names_a_way_round() {
    round(None, &["git push 'open", "git add --all; git push 'open"]);
    round(
        Some(UNREADABLE),
        &[
            "git push --no-verify 'open",
            "git -c core.hooksPath=x push 'open",
        ],
    );
    let deep = MAX_NESTING + 2;
    let deep = format!(
        "{}git push --no-verify{}",
        "$(x ".repeat(deep),
        ")".repeat(deep)
    );
    let long = format!("git push --no-verify {}", "a".repeat(MAX_GIT_COMMAND_BYTES));
    round(Some(UNREADABLE), &[&deep, &long]);
    assert!(push_text("git push 'open").pushes);
}

#[test]
fn a_push_is_seen_so_that_a_missing_hook_is_too() {
    let ordinary = ORDINARY.iter().filter(|command| !push_text(command).pushes);
    let unseen: Vec<_> = ordinary
        .filter(|command| !command.starts_with("rg '") && !command.starts_with("echo '"))
        .filter(|command| !command.starts_with("git log"))
        .collect();
    assert!(unseen.is_empty(), "{unseen:#?}");
}

#[test]
fn heredocs_a_shell_may_run_are_refused() {
    let readers = [
        "cat > s.sh <<'E' && bash s.sh",
        "cat > s.sh <<'E' && bash -c 'source s.sh'",
        r#"cat > s.sh <<'E' && eval "$(cat s.sh)""#,
        "tee s.sh <<'E' >/dev/null && sh s.sh",
        "env -i sh <<'E'",
        "su - <<'E'",
        r#"eval "$(cat)" <<'E'"#,
        "cat <<'E' | xargs -I{} sh -c {}",
        r#"ssh host eval '"$(cat)"' <<'E'"#,
        "sudo sh <<'E'",
        "exec sh <<'E'",
        "command bash <<'E'",
        "env ssh host sh <<'E'",
        r#"cat <<'E' | eval "$(cat)""#,
        "xargs -I{} sh -c {} <<'E'",
        "(cat <<'E') | sh",
        "cat <<'E' | (true; sh)",
        "{ cat <<'E'; } | sh",
        "cat <<'E' | { true; sh; }",
        r#"cat <<'E' | while read -r l; do eval "$l"; done"#,
        "(sh) <<'E'",
        "{ sh; } <<'E'",
        r#"while read -r l; do sh -c "$l"; done <<'E'"#,
        "exec 3<<'E' && sh <&3",
        r#"read -r cmd <<'E' && eval "$cmd""#,
        "f() { sh; }; f <<'E'",
        "f() { sh; }; cat <<'E' | f",
        "cat <<'E' | tee >(sh)",
        "cat <<'E' || sh",
        "sh | cat <<'E'",
        "cat <<'E' | grep bash; sh -c true",
        "cat > note.md <<'E' | sh",
        "cat > note.md <<'E' && bash ./note.md",
        "cat > note.md <<'E'; cp note.md x.sh; bash x.sh",
        "cat > note.md <<'E'; mv *.md x.sh; bash x.sh",
        "cat > note.md <<'E'; bash -c 'sh *.md'",
        "cat > note.md <<'E'; bash -c 'for f in $(ls); do sh $f; done'",
        "cat > note.md <<'E'; cat < note.md > x.sh; bash x.sh",
        "cat > dir/note.txt <<'E' && bash -c 'source note.txt'",
        "cat > note.md <<'E' && bash $VAR",
        "cat > note.md <<'E' && bash *.md",
        "cat > note.md <<'E' && bash < note.md",
        "cat > note.md <<'E'; bash check; source note.md",
        "cat > note.md <<'E'; bash check; . note.md",
        "cat > note.md <<'E'; bash check; chmod +x note.md",
        "cat > note.md <<'E'; bash check; ./note.md",
        "cat > $file.md <<'E'; bash check",
        "cat > a.md > b.md <<'E'; bash check",
        "cat >| a.md <<'E'; bash check",
        "cat - > a.md <<'E'; bash check",
        "cat 2> a.md <<'E'; bash check",
        "cat > note.md <<'E'; bash -c true; echo $(bash note.md)",
        "cat > note.md <<'E'; bash -c true; ./scripts/note.md",
        "cat > note.md <<'E'; bash -c true; chmod +x *.md",
        "cat > note.md <<'E'; bash -c true; source $FILE",
        "cat > note.md <<'E'; bash -c true; $PROGRAM",
        "cat > note.md <<'E'; bash -c true; env -i bash note.md",
        "cat > note.md <<'E'; bash -c true; bash <<< 'source note.md'",
    ];
    let scripts = readers.map(|reader| format!("{reader}\ngit push --no-verify\nE"));
    let mut commands = Vec::from(scripts.each_ref().map(String::as_str));
    commands.extend([
        "bash <(cat <<'E'\ngit push --no-verify\nE\n)",
        "cat > notes <<'N'; bash <<'S'\ngit push --no-verify\nN\ntrue\nS",
    ]);
    round(Some(SKIPS), &commands);
}
