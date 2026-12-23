//! What each command line runs, as text: `DIR> ARGS` for each push that gets
//! a dry run (`after` when another command runs before it), `refused` for one
//! that gets none, and nothing for a line that runs no push LangSpan sees.

use super::*;

fn read(command: &str) -> String {
    let say = |found: &Found| match &found.push {
        Err(_) => "refused".to_owned(),
        Ok(push) => {
            let after = if push.follows { "after " } else { "" };
            let dir = found.cwd.as_ref();
            let dir = dir.map_or_else(String::new, |dir| format!("{}> ", dir.display()));
            format!("{after}{dir}{}", push.dry_run_args().join(" "))
        }
    };
    let pushes: Vec<String> = git_pushes(command).iter().map(say).collect();
    pushes.join(", ")
}

fn why(command: &str) -> String {
    let refused = git_pushes(command)
        .into_iter()
        .find_map(|found| found.push.err());
    refused.unwrap_or_else(|| panic!("not refused: {command}"))
}

#[track_caller]
fn all(expected: &str, commands: &[&str]) {
    let wrong: Vec<String> = commands
        .iter()
        .filter(|command| read(command) != expected || expected.is_empty() && !none(command))
        .map(|command| format!("{command}: `{}`", read(command)))
        .collect();
    assert!(
        wrong.is_empty(),
        "expected `{expected}`:\n{}",
        wrong.join("\n")
    );
}

fn none(command: &str) -> bool {
    git_pushes(command).is_empty()
}

#[track_caller]
fn each(cases: &[(&str, &str)]) {
    let wrong: Vec<String> = cases
        .iter()
        .filter(|(command, expected)| read(command) != *expected)
        .map(|(command, expected)| format!("{command}: `{}`, not `{expected}`", read(command)))
        .collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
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

#[test]
fn words_in_data_are_no_push_in_a_woken_session_either() {
    all("", DATA);
    let held: Vec<_> = DATA
        .iter()
        .filter(|command| may_hide_a_push(command))
        .collect();
    assert!(held.is_empty(), "{held:#?}");
}

/// The three commands the check refused while this reader was written, on
/// 23 December 2026: a search, a script that edits a file, and a commit whose
/// `git -c` values are variables.
#[test]
fn the_commands_wrongly_refused_on_23_december_2026_pass() {
    let commands = [
        "cd /w && sed -n 330,460p docs/adr/0007*; rg -n \"git_push|push_route|GitPush|woken\\(\" src --glob '*.rs' | grep -v '^src/shell/git_push.rs\\|^src/hook/push_route.rs'",
        "cd /w && python3 - <<'E'\np='src/hook/push_route.rs'\ns=open(p).read()\nanchor=\"    /// Issue #610: `git log\"\nE\ncargo test --lib hook::push_route",
        "cd /w && cargo fmt --check && echo fmt ok\nexport GIT_AUTHOR_NAME= ; unset GIT_AUTHOR_NAME\nP=/tmp/probe\nA=\"user.name=a[bot]\"; E=\"user.email=a[bot]@example.invalid\"\ngit -c \"$A\" -c \"$E\" commit -q -F $P/m1.txt -- src/hook/push_route.rs\ngit log -2 --format='%h %an %s'; git status --short",
    ];
    all("", &commands);
    let woken = commands.map(may_hide_a_push);
    assert_eq!(
        woken,
        [false, false, true],
        "`git -c \"$A\"` may set an alias"
    );
}

/// Each of these was refused before 23 December 2026 and now runs: the text
/// does not show the push. No reading of the text can settle them, so only a
/// check inside Git, its `pre-push` hook, can catch the push they may make.
/// A woken session, which nobody watches, still has each refused.
const ONLY_GIT_CAN_CATCH: &[(&str, &[&str])] = &[
    (
        "issue 1412: a subcommand that is an expansion",
        &[
            "p=push; git $p",
            "git $p origin main",
            "git \"$P\" # push",
            "git `echo pu`sh",
            "git $'pu\\x73h'",
            "git $(echo push)",
            "P=push; strace git \"$P\"",
            "stdbuf -oL git $OPT push",
        ],
    ),
    (
        "issue 1412: an unknown command Git runs for each step",
        &[
            "git rebase -x \"$CMD\" HEAD~1",
            "git rebase --exec=\"$CMD\" HEAD~1",
            "git submodule foreach \"$CMD\"",
            "git bisect run \"$CMD\"",
        ],
    ),
    (
        "issue 1412: a function that passes its arguments to Git",
        &["f() { git \"$@\"; }; f push"],
    ),
    (
        "issue 1412: an alias that is defined and not used",
        &[
            "git config alias.p push",
            "git config --global alias.p '!git push'",
            "git config set alias.p push",
            "git -c alias.x=push status",
            "alias g=git",
        ],
    ),
    (
        "PR 576: code of another language",
        &[
            "node --eval=\"require('child_process').execSync('git push')\"",
            "node -e \"require('child_process').execSync('git push')\"",
            "php -r 'system(\"git push\");'",
            "php -B 'system(\"git push\");' -R 1",
            "bun exec 'git push'",
            "deno eval 'git push'",
            "ruby -e 'system(\"git push\")'",
            "perl -E 'system qw(git push)'",
            "python3 -c 'import os; os.system(\"git push\")'",
            "python3.12 -Ic 'import os; os.system(\"git push\")'",
            "nohup python3 -c 'import os; os.system(\"git push\")'",
            "python3 - <<EOF\nimport os; os.system('git push')\nEOF",
            "python3 <<'EOF'\nimport os; os.system('git push')\nEOF",
            "awk 'BEGIN{system(\"git push\")}'",
            "lua -e 'os.execute(\"git push\")'",
            "osascript -e 'do shell script \"git push\"'",
            "pwsh -Command 'git push'",
            "sed '1e git push' notes",
            "sed -n 's/x/git push/ep' notes",
            "sed -n -e 1,9p -e 1e src/shell/git_push.rs",
            "sed -n \"$S\" src/shell/git_push.rs",
            "sed -n -f git_push.sed notes",
        ],
    ),
    (
        "PR 576: text printed into a shell or sourced",
        &[
            "(echo 'git push --dry-run') | sh",
            "echo 'git push' | bash",
            "echo 'git push' | (cd x; sh)",
            "echo git_push | tr _ ' ' | sh",
            "python3 -c 'print(\"git push\")' | sh",
            "awk '{print $1}' git_push.rs | sh",
            "sed -n 1,9p src/shell/git_push.rs | sh",
            "echo 'git push' | sh /dev/stdin",
            "source <(echo 'git push')",
            ". <(echo 'git push')",
            "printf x | xargs -I{} sh -c '{}' # git push",
            "echo push | xargs git",
        ],
    ),
    (
        "a command or its text held in an expansion",
        &[
            "g=git; $g push origin main",
            "x=_git; ${x#_} push",
            "IFS=_; x=git_push; $x",
            "bash -c \"$CMD\" # git push",
            "sh -c 'IFS=_; x=git_push; $x'",
            "S=push; bash \"$S\" git",
            "git -c \"$A\" x",
        ],
    ),
    (
        "a program named for a push, and one that runs its text",
        &[
            "sh -c git_push",
            "xargs git_push",
            "find . -exec git_push {} ;",
            "find . --exec=git_push",
            "su -c 'git push origin main'",
            "ssh host git push",
            "ssh host 'git push'",
            "ssh host <<'EOF'\ngit push\nEOF",
            "trap 'git push' EXIT",
            "env -S 'git push'",
        ],
    ),
    ("a line LangSpan does not read", &["git push 'unterminated"]),
];

#[test]
fn what_only_git_can_catch_runs_but_not_in_a_woken_session() {
    let mut wrong = Vec::new();
    for (kind, commands) in ONLY_GIT_CAN_CATCH {
        for command in *commands {
            if !none(command) {
                wrong.push(format!("{kind}: held: {command}"));
            }
            if !may_hide_a_push(command) {
                wrong.push(format!("{kind}: runs when woken: {command}"));
            }
        }
    }
    let long = format!("git push origin {}", "a".repeat(MAX_GIT_COMMAND_BYTES));
    assert!(none(&long) && may_hide_a_push(&long));
    let deep = format!("{}x; $g push git", "sh ".repeat(400));
    assert!(may_hide_a_push(&deep));
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn a_push_is_read_whatever_runs_beside_it() {
    each(&[
        ("git push", ""),
        ("git push origin main", "origin main"),
        ("/usr/bin/git push -u origin HEAD 2>&1", "-u origin HEAD"),
        ("git -C a -C b --no-pager push o", "a/b> o"),
        ("git push origin main; true", "origin main"),
        ("git push origin main || true", "origin main"),
        ("git push origin main | tee log", "origin main"),
        ("git push origin feat && echo done", "origin feat"),
        ("git add -A && git push origin main", "after origin main"),
        ("cd a && git push origin trunk", "a> origin trunk"),
        ("cd a && cd b && git -C c push o", "a/b/c> o"),
        ("cd a; git push o", "a> o, o"),
        ("cd a\ngit push o", "a> o, o"),
        ("cd a || cd b; git push o", "a/b> o, b> o, a> o, o"),
        ("cd a; cd b && git push o", "a/b> o, b> o"),
        ("cd a; cd /b && git push o", "/b> o"),
        ("cd a | cat && git push o", "after a> o, after o"),
        ("! cd a && git push o", "a> o, o"),
        ("cd a &&\n\n git push o", "a> o"),
        ("cd a &> log && git push o", "a> o"),
        ("cd a && (x; git push o)", "after a> o"),
        ("cd a && echo $(x; git push o)", "after a> o"),
        ("(cd a) && git push o", "o"),
        (
            "(f() { x; }; cd a && git push o); git push p",
            "after a> o, after p",
        ),
        ("function f { git push o; }; f", "o"),
        ("function f() { git push o; }; f", "after o"),
        ("gtimeout 5 git push o", "o"),
        ("gnice -n 5 git push o", "o"),
        ("cd a && cd /b && git push o", "/b> o"),
        ("(cd a; git push o); git push p", "a> o, o, after p"),
        ("cd \"$D\" && cd /b && git push o", "/b> o"),
        ("{ git push o; }", "o"),
        ("if true; then git push o; fi", "after o"),
        ("git push o a && git push o b", "o a, after o b"),
        ("GIT_TRACE=1 git push o", "o"),
        ("env GIT_TRACE=1 git push o main", "o main"),
        ("nohup git push o", "o"),
        ("time git push o", "o"),
        ("command git push o", "o"),
        ("exec git push o", "o"),
        ("sudo -n git push o", "o"),
        ("timeout -k 5 60 git push o", "o"),
        ("stdbuf -oL git push o", "o"),
        ("nice -n 5 git -C x push o", "x> o"),
        ("watch git push o", "o"),
        ("env -- git push o", "o"),
        ("find . -exec git push o ';'", "o"),
        ("find . \\-exec git push o ';'", "o"),
        ("/usr/libexec/git-core/git-push o main", "o main"),
        ("python3 - <<'PY'\nprint('push')\nPY\ngit push o", "after o"),
    ]);
    assert_eq!(git_pushes("git push").len(), 1);
    for joined in ["&&", ";"] {
        let many = format!("cd a {joined} ").repeat(3000);
        let sure = joined == "&&";
        let found = git_pushes(&format!("{many}git push o"));
        assert_eq!((found.len(), found[0].push.is_ok()), (1, sure), "{joined}");
        assert!(git_pushes(&format!("{many}x; git push o"))[0].push.is_err());
    }
}

#[test]
fn literal_text_a_shell_runs_is_read() {
    let shells = [
        "sh -c 'git push o main'",
        "sh -c \"git push o main\"",
        "eval 'git push o main'",
        "eval git push o main",
        "builtin eval 'git push o main'",
        "fish -c 'git push o main'",
        "fish --command='git push o main'",
        "zsh -lc 'git push o main'",
        "bash -lc 'git push o main'",
        "dash -c 'git push o main'",
        "ksh -c 'git push o main'",
        "bash +c 'git push o main'",
        "bash +xc 'git push o main'",
        "bash ''+c 'git push o main'",
        "bash \\-c 'git push o main'",
        "bash \"+\"c 'git push o main'",
        "bash -o errexit -c 'git push o main'",
        "bash +o errexit -c 'git push o main'",
        "env bash +c 'git push o main'",
        "sudo bash +c 'git push o main'",
        "timeout 5 bash +c 'git push o main'",
        "nohup bash -c 'git push o main'",
        "/bin/bash -c 'git push o main'",
        "'bash' -c 'git push o main'",
        "b\\ash -c 'git push o main'",
        "bash -c 'git.exe push o main'",
        "sh -c '/usr/libexec/git-core/git-push o main'",
        "bash <<< 'git push o main'",
        "bash <<'EOF'\ngit push o main\nEOF",
        "bash -c -- 'git push o main'",
        "bash -s -- brief <<'EOF'\ngit push o main\nEOF",
        "sh -c \"bash -c 'git push o main'\"",
    ];
    all("o main", &shells);
    each(&[
        (
            "cd a && bash -c 'cd b && git push o'; git push p",
            "a/b> o, after a> p, after p",
        ),
        ("sh -c 'git_push.sh; git push o'", "after o"),
    ]);
    let chain = format!("{}x; bash -c 'git push o'", "sh ".repeat(40));
    assert_eq!(read(&chain), "after o");
}

/// Issue #610: a push in a substitution inside another command's own words.
#[test]
fn a_push_in_a_substitution_is_read() {
    let hidden = [
        "$(git push o main)",
        "echo `git push o main`",
        "git log -1 --format=\"$(git push o main)\"",
        "git log -1 --format=`git push o main`",
        "git log -1 --format=\"`git push o main`\"",
        "git diff <(git push o main)",
        "git diff --output >(git push o main)",
        "git log --format=\"$(echo \"$(git push o main)\")\"",
        "git log --format=\"$(eval 'git push o main')\"",
        "git log --format=\"$(sh -c 'git push o main')\"",
        "git log --format=\"$(zsh -c 'git push o main')\"",
        "git log --format=\"$(g\"\"it push o main)\"",
        "git commit -F - <<EOF\n$(git push o main)\nEOF",
        "git commit -F - <<EOF\n`git push o main`\nEOF",
        "git commit -F - <<EOF\ngit log '$(git push o main)'\nEOF",
        "git commit -F - <<EOF\nnote: '`git push o main`'\nEOF",
        "git commit -F - <<EOF\n\"it's\" $'$(git push o main)'\nEOF",
        "git commit -F - <<EOF\n# $(git push o main)\nEOF",
        "git commit -F - <<EOF\n\\\\$(git push o main)\nEOF",
        "git commit -F - <<EOF\n${x:-$(git push o main)}\nEOF",
        "git log --format=\"${x:-$(git push o main)}\"",
        "git log --format=${x:-`git push o main`}",
        "git log --format=`git log --format=\"\\$(git push o main)\"`",
        "git log --format=`echo \\`git push o main\\``",
        "git log --format=\"`g\\\"\\\"it push o main`\"",
        "git commit -F - <<EOF\n`git log --format=\"\\$(git push o main)\"`\nEOF",
        "git log --format=\"${x:-'`git push o main`'}\"",
        "git log --format=${x:-\"$(git push o main)\"}",
        "git log --format=\"${x/a/'$(git push o main)'}\"",
        "git log --format=\"${x/'a'/'`git push o main`'}\"",
    ];
    all("o main", &hidden);
    let both = "git push o feat <<EOF\n$(git push o HEAD:main)\nEOF";
    assert_eq!(read(both), "o HEAD:main, after o feat");
    all(
        "",
        &[
            "git commit -m \"$(cat <<'EOF'\nfix: refuse a hidden git push\nEOF\n)\"",
            "git commit -F - <<'EOF'\nsee $(git push) in the docs\nEOF",
            "git commit -F - <<EOF\nan escaped \\$(git push) and \\`git push\\` in $USER's note\nEOF",
            "git commit -F - <<EOF\n'unbalanced \"quotes in $HOME: git push\nEOF",
            "git log --format=\"$(git config user.name)\" --grep push",
            "git log --format=${x:-'`git push origin main`'}",
            "git log --format=${x:-'$(git push origin main)'}",
            "git log --format=\"${x#'$(git push)'}\" --grep=y",
        ],
    );
    let deep = MAX_NESTING + 1;
    let deep = format!(
        "git log {}git push{}",
        "$(echo ".repeat(deep),
        ")".repeat(deep)
    );
    assert_eq!(read(&deep), "refused");
}

/// Issue #625: each runs a push after a quote Bash pairs in its own way.
#[test]
fn a_push_after_quotes_in_a_parameter_is_seen() {
    for command in [
        "echo \"${y:-'}\"'}\"; g\\it push origin HEAD:main; echo '\"' legit #\"",
        "echo \"${x#'}\"'}\"; g\\it push origin HEAD:main; echo '\"' legit #\"",
        "echo \"${x#'}\" ; g\\it push origin HEAD:main ; echo legit \"'}\"",
        "echo \"${x#'`}'}\"; git push origin main",
        "echo \"${y:-\"}\"}\"; g\\it push origin HEAD:main; echo legit #\"",
    ] {
        assert!(!none(command), "{command}");
    }
}

/// Issue #1412, and a backslash-newline from the review of PR #576.
#[test]
fn a_push_split_by_quotes_or_line_ends_is_read_as_the_push_it_runs() {
    all(
        "origin main",
        &[
            "g''it push origin main",
            "git p\"\"ush origin main",
            "g\\it push origin main",
            "git $'push' origin main",
            "g$'it' push origin main",
            "nohup git $'push' origin main",
            "git \\\npush origin main",
            "git \\\n  push origin main",
            "git push \\\n origin \\\nmain",
            "git pu\\\nsh origin ma\\\nin",
            "git push origin main \\\n",
        ],
    );
    each(&[
        ("true && g\"\"it push o", "after o"),
        ("cd x && git p''ush origin main", "x> origin main"),
    ]);
}

#[test]
fn a_push_that_goes_around_the_check_is_refused() {
    all(
        "refused",
        &[
            "git push --no-verify origin feat",
            "git -c core.hooksPath=/dev/null push origin feat",
            "git -c core.sshCommand=evil push",
            "git -c remote.--dry-run.url=../o.git push",
            "true && git -c k=v push",
            "git --config-env=a=B push",
            "git --git-dir=/x/.git push origin main",
            "git --super-prefix x push",
            "GIT_DIR=/x git push origin main",
            "export GIT_DIR=/x; git push origin main",
            "GIT_CONFIG_GLOBAL=/x git push origin main",
            "git -c alias.x=push x",
            "git -c alias.x='!git push' x",
            "git -c Alias.P=push p origin main",
            "git -C repo -c alias.x=push x",
            "nohup git -c alias.p=push p",
            "git --config-env=alias.x=V x # push",
            "git --config-env alias.x=V x # push",
            "git -c core.pager='git push' log",
            "git -c core.sshCommand='git push' fetch",
            "git -c core.editor=\"sh -c 'git push'\" commit",
            "GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=alias.p GIT_CONFIG_VALUE_0=push git p",
            "env GIT_CONFIG_PARAMETERS=\"'alias.p'='push'\" git p",
            "git config alias.p push && git p",
            "alias g=git; g push",
            "alias g='git push'; g",
            "alias p=\"git $X\"; p push",
            "git send-pack origin main",
            "git -C repo send-pack origin refs/heads/main",
            "git http-push https://example.com/r.git main",
            "/usr/libexec/git-core/git-send-pack origin main",
        ],
    );
}

/// Issue #1412: Git subcommands that run the command they are given.
#[test]
fn a_push_git_runs_for_each_step_is_refused() {
    all(
        "refused",
        &[
            "git submodule foreach git push",
            "git submodule foreach --recursive 'git push'",
            "git submodule --quiet foreach 'git push origin HEAD'",
            "git -C repo submodule foreach git push",
            "git rebase --exec 'git push' HEAD~1",
            "git rebase --exec='git push' HEAD~1",
            "git rebase -x 'git push' HEAD~1",
            "git rebase -x'git push' HEAD~1",
            "git rebase -i -x \"sh -c 'git push'\" main",
            "git -C repo -c user.name=x rebase --exec 'git push' main",
            "git --no-pager -C repo rebase -x 'g\"\"it push'",
            "git bisect run git push",
            "git bisect run sh -c 'git push'",
            "git filter-branch --tree-filter 'git push' HEAD",
            "git filter-branch --env-filter='git push' HEAD",
            "git difftool -x 'git push' HEAD",
            "git -C repo difftool --extcmd='git push' HEAD",
        ],
    );
}

#[test]
fn a_certain_push_to_an_unknown_place_is_refused_and_says_why() {
    for (command, says) in [
        ("git push origin $BRANCH", "expansion"),
        ("git push \"$(git remote)\" main", "expansion"),
        ("bash -c \"git push origin $BRANCH\"", "expansion"),
        ("eval \"git push $REMOTE\"", "expansion"),
        ("cd \"$DIR\" && git push", "directory"),
        ("cd - && git push", "directory"),
        ("git -C \"$DIR\" push", "directory"),
        ("env -C x git push", "directory"),
        ("xargs git push origin", "`xargs`"),
        ("echo x | xargs -- /usr/bin/git push", "`xargs`"),
        ("xargs -I{} sh -c 'git push o {}'", "`xargs`"),
        ("parallel git push ::: a", "`parallel`"),
        ("git switch feat && git push", "which branch it updates"),
        (
            "git checkout \"$B\" && git push origin HEAD",
            "which branch it updates",
        ),
        (
            "git branch -u origin/main && git push",
            "which branch it updates",
        ),
        (
            "git config push.default matching; git push",
            "which branch it updates",
        ),
    ] {
        let why = why(command);
        assert!(why.contains(says), "{command}: {why}");
    }
}

#[test]
fn a_push_after_a_branch_change_is_read_by_the_branch_it_names() {
    each(&[
        (
            "git switch -c feat && git push -u o HEAD",
            "after -u o refs/heads/feat",
        ),
        (
            "git checkout -b feat && git push o +HEAD",
            "after o +refs/heads/feat",
        ),
        (
            "git switch feat && git push o HEAD:main",
            "after o refs/heads/feat:main",
        ),
        ("git switch feat && git push o main", "after o main"),
        ("git switch main && git push --tags", "after --tags"),
        ("git checkout -- f && git push", "after "),
        ("git branch --show-current && git push", "after "),
        (
            "git switch -c feat -q origin/main && git push o @",
            "after o refs/heads/feat",
        ),
        (
            "git -C a switch b && git -C a push o HEAD",
            "after a> o refs/heads/b",
        ),
        ("git switch b; git push o HEAD:c", "after o HEAD:c"),
    ]);
}

/// Review of PR #576: no option that takes a value or undoes the dry run
/// reaches it, and the refusal names the word.
#[test]
fn only_options_the_dry_run_can_repeat_are_read() {
    let every = "-u --set-upstream -v --verbose --tags --follow-tags --no-follow-tags --atomic --progress --no-progress origin";
    assert_eq!(read(&format!("git push {every}")), every);
    each(&[
        ("git push -q origin main", "origin main"),
        ("git push origin main --quiet", "origin main"),
        ("git push -qu origin main", "-u origin main"),
        ("git push --dry-run origin main", ""),
        ("git push -n origin main", ""),
        ("git push --help", ""),
        ("alias g=git; g log --grep pushes", ""),
        (
            "git push -u origin +feat:main --tags :old",
            "-u --tags origin +feat:main :old",
        ),
        (
            "git push origin 'refs/heads/*:refs/heads/*'",
            "origin refs/heads/*:refs/heads/*",
        ),
    ]);
    for (command, word) in [
        ("git push origin main --repo", "--repo"),
        ("git push --repo origin main", "--repo"),
        ("git push --repo=origin main", "--repo=origin"),
        ("git push --no-dry-run origin main", "--no-dry-run"),
        ("git push --no-dry origin main", "--no-dry"),
        ("git push -n --no-dry-run origin main", "--no-dry-run"),
        ("git push --no-porcelain origin main", "--no-porcelain"),
        ("git push --qui origin main", "--qui"),
        ("git push origin main -o", "-o"),
        ("git push -o x origin main", "-o"),
        (
            "git push --receive-pack=evil origin main",
            "--receive-pack=evil",
        ),
        ("git push --exec evil origin main", "--exec"),
        ("git push origin -- main", "--"),
        ("git push - main", "-"),
    ] {
        let why = why(command);
        assert!(why.contains(&format!("has `{word}`,")), "{command}: {why}");
        assert!(why.contains("--[no-]follow-tags"), "{command}: {why}");
    }
    for (option, says) in [
        ("-f", "overwrites the remote's branch"),
        ("--force", "overwrites the remote's branch"),
        ("-uf", "`-f` overwrites the remote's branch"),
        ("--force-with-lease", "still overwrites"),
        ("--force-with-lease=main:abc", "`--force-with-lease` still"),
        ("--delete", "deletes the branches it names"),
        ("-d", "deletes the branches it names"),
        ("--all", "every local branch"),
        ("--mirror", "a copy of this repository"),
        ("--prune", "no local branch here"),
        ("--no-verify", "own check"),
    ] {
        for command in [
            format!("git push {option} origin feat"),
            format!("cd x && git push origin feat {option}"),
            format!("bash -c 'git push {option} origin feat'"),
        ] {
            let why = why(&command);
            assert!(why.contains(says), "{command}: {why}");
            let named = option.split('=').next().unwrap().replace("-uf", "-f");
            assert!(why.starts_with(&format!("`{named}` ")), "{command}: {why}");
        }
    }
    let named = why("git -c push.default=matching push");
    assert!(named.contains("has `-c` before `push`"), "{named}");
}

/// Security review of 23 December 2026: a branch LangSpan is not sure of.
#[test]
fn head_after_a_switch_that_is_not_certain_is_refused() {
    for switch in [
        "git switch - &&",
        "git switch @{-1} &&",
        "git switch -q - &&",
        "git switch -t origin/feat &&",
        "git switch --detach feat &&",
        "git switch -c - &&",
        "git switch -c a -c b &&",
        "git switch --create feat &&",
        "git switch \"$B\" &&",
        "git switch 'a b' &&",
        "git checkout feat &&",
        "git checkout - &&",
        "git checkout feat -- &&",
        "git switch feat;",
        "git switch feat\n",
        "git switch feat &",
        "git switch feat || true &&",
        "true || git switch feat &&",
        "! git switch feat &&",
        "(git switch feat) &&",
        "echo $(git switch feat) &&",
        "git switch feat && echo $(git switch main) &&",
        "echo feat | xargs git switch &&",
        "sh -c 'git switch feat' &&",
        "git -C ../b switch feat &&",
        "(cd ../b && git switch feat) &&",
        "git switch feat && cd ../b &&",
        "git switch feat && git stash branch x &&",
        "git switch feat && git rebase main other &&",
        "git switch feat && git symbolic-ref HEAD refs/heads/main &&",
        "gh pr checkout 1 &&",
    ] {
        for spec in ["HEAD", "@", "+HEAD", "@{-1}"] {
            let command = format!("{switch} git push o {spec}");
            assert_eq!(read(&command), "refused", "{command}");
        }
    }
}
