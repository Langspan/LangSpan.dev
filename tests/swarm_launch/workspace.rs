use super::*;

fn cli(fixture: &Fixture) -> Process {
    let mut cmd = Process::new(env!("CARGO_BIN_EXE_langspan"));
    cmd.env("LANGSPAN_TEST_TOOL_DIRS", "");
    support::in_home(&mut cmd, &fixture.home())
        .current_dir(fixture.root())
        .env("PATH", fixture.path())
        .env("LANGSPAN_AUTOSTART", "off")
        .env_remove("TMUX")
        .env_remove("TMUX_PANE")
        .env_remove("LANGSPAN_SWARM")
        .env("TMUX_TMPDIR", fixture.base.join("t"))
        .arg("--state-dir")
        .arg(fixture.state());
    cmd
}

#[test]
fn a_cli_goal_starts_both_workers_on_the_leads_assignments() {
    if !require_tmux() {
        return;
    }
    let f = Fixture::new();
    f.install_hooks();
    for member in ["claude-2", "codex-3"] {
        fs::write(f.root().join(format!("{member}.work")), "pending\n").unwrap();
    }
    support::git_fixed_date(&f.root(), &["add", "claude-2.work", "codex-3.work"]);
    support::git_fixed_date(&f.root(), &["commit", "-qm", "worker inputs"]);
    codex_host::install(&f.base.join("bin"));
    let install = cli(&f)
        .args([
            "hooks",
            "install",
            "codex",
            "--workspace",
            &f.workspace(),
            "--root",
            f.root().to_str().unwrap(),
            "--apply",
        ])
        .output()
        .unwrap();
    assert!(install.status.success(), "{install:?}");
    let program = f.base.join("bin/claude");
    support::write_executable(
        f.base.join("bin/assign"),
        support::stand_in::script("assign", &[]),
    );
    let worker = f.root().join("begin-assignment");
    let binary = env!("CARGO_BIN_EXE_langspan");
    support::write_executable(
        f.base.join("bin/langspan"),
        "#!/bin/sh\necho 'langspan 0.63.0: unknown option --wait' >&2\nexit 2\n",
    );
    support::write_executable(
        &worker,
        r#"#!/bin/sh
command=$(printf '%s\n' "$2" | cut -d '`' -f 2)
case "$command" in *' brief SESSION --wait') ;; *) exit 1;; esac
printf '%s\n' "$1" > "$LANGSPAN_SWARM_MEMBER.ready"
sh -c "${command% SESSION --wait} \"\$1\" --wait" sh "$1" > "$LANGSPAN_SWARM_MEMBER.brief" 2>&1 || exit 2
grep -F "update $LANGSPAN_SWARM_MEMBER" "$LANGSPAN_SWARM_MEMBER.brief" || exit 3
printf 'started %s\n' "$1" > "$LANGSPAN_SWARM_MEMBER.work"
"#,
    );
    let script = format!(
        r#"#!/bin/sh
[ "$1" = --version ] && {{ echo '2.1.337 (Claude Code)'; exit 0; }}
[ "$1" = --session-id ] || exit 1
session=$2
for prompt in "$@"; do :; done
sed "s/@SESSION@/$session/" "{base}/session-start.json" | sh -c "$(cat '{base}/session-start.cmd')" || exit 1
case "$LANGSPAN_SWARM_MEMBER" in
claude-1)
  [ "$prompt" = 'split the work' ] || exit 1
  case " $* " in *" --tools Bash,Glob,Grep,Read,Edit,Write "*) ;; *) exit 1;; esac
  [ "$LANGSPAN_SWARM_WORKING_LEAD" = "$LANGSPAN_SWARM" ] || exit 1
  "{binary}" admit "claude-code.$session" README.md --request-id direct || exit 1
  printf 'lead started\n' > README.md
  assign "{workspace}" "claude-code.$session" || exit 2;;
*) ./begin-assignment "claude-code.$session" "$prompt";;
esac
read -r line"#,
        base = f.base.display(),
        workspace = f.workspace()
    );
    support::write_executable(program, script);
    let started = cli(&f)
        .args([
            "swarm",
            "start",
            "--lead",
            "claude-code",
            "--with",
            "claude-code,codex",
            "--goal",
            "split the work",
            "--json",
        ])
        .output()
        .unwrap();
    assert!(started.status.success(), "{started:?}");
    for member in ["claude-2", "codex-3"] {
        support::wait_for(member, Duration::from_secs(15), || {
            let id = fs::read_to_string(f.root().join(format!("{member}.ready")))
                .map_err(|e| e.to_string())?;
            let work = fs::read_to_string(f.root().join(format!("{member}.work")))
                .map_err(|e| e.to_string())?;
            (work == format!("started {id}"))
                .then_some(())
                .ok_or_else(|| {
                    fs::read_to_string(f.root().join(format!("{member}.brief"))).unwrap_or(work)
                })
        });
    }
    assert_eq!(
        fs::read_to_string(f.root().join("README.md")).unwrap(),
        "lead started\n"
    );
}

pub(super) fn assign(args: &[String]) -> i32 {
    let [workspace, lead] = args else {
        panic!("expected workspace and lead")
    };
    let state = PathBuf::from(std::env::var_os("LANGSPAN_STATE_DIR").unwrap());
    let roster = Request::new(
        "read",
        Command::SwarmGet {
            workspace_id: workspace.as_str().into(),
            swarm_id: Some(std::env::var("LANGSPAN_SWARM").unwrap()),
        },
    );
    let workers = support::wait_for(
        "workers in the lead's roster",
        Duration::from_secs(15),
        || {
            let Outcome::Swarm { swarm } = langspan::ipc::client::call(&state, &roster)
                .unwrap()
                .outcome
            else {
                panic!("missing roster")
            };
            let workers: Vec<_> = swarm
                .members
                .into_iter()
                .filter(|m| !m.reservation.lead && m.state == SwarmMemberState::Joined)
                .collect();
            (workers.len() == 2)
                .then_some(workers)
                .ok_or("waiting for the two joins".to_owned())
        },
    );
    for member in workers {
        let name = member.reservation.name;
        let (code, out, err) = support::cli(
            &state,
            &[
                "message",
                workspace,
                &format!("update {name}"),
                "--to",
                &member.reservation.session_id,
                "--from",
                lead,
                "--request-id",
                &format!("assign-{name}"),
            ],
        );
        assert_eq!(code, 0, "{out} {err}");
    }
    0
}

#[test]
fn workspace_resolution_uses_the_test_call_budget() {
    if !require_tmux() {
        return;
    }
    let fixture = Fixture::new();
    fixture.install_hooks();
    let out = cli(&fixture)
        .env("LANGSPAN_TEST_SWARM_CALL_MS", "1")
        .env("GIT_CEILING_DIRECTORIES", "/asks-git-for-the-checkout")
        .args(["--json", "swarm", "start", "--lead", "claude-code"])
        .output()
        .unwrap();
    assert!(!out.status.success(), "{out:?}");
    assert_eq!(
        String::from_utf8_lossy(&out.stderr),
        "{\"level\":\"error\",\"message\":\"Git operation deadline elapsed\"}\n"
    );
}

#[test]
fn conflicting_project_workspaces_refuse_before_start() {
    if !require_tmux() {
        return;
    }
    let fixture = Fixture::new();
    let cli = || cli(&fixture);
    for (host, id) in [("claude-code", "team-a"), ("codex", "team-b")] {
        let out = cli()
            .args([
                "hooks",
                "install",
                host,
                "--workspace",
                id,
                "--root",
                ".",
                "--apply",
            ])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
    }
    let out = cli()
        .args(["swarm", "start", "--lead", "claude-code", "--json"])
        .output()
        .unwrap();
    let error = String::from_utf8_lossy(&out.stderr).to_lowercase();
    assert!(!out.status.success(), "{out:?}");
    for expected in ["claude", "codex", "team-a", "team-b"] {
        assert!(error.contains(expected), "{error}");
    }
    assert!(!fixture.tmux(&["list-sessions"]).status.success());
}

fn install_agy(f: &Fixture) {
    let out = cli(f)
        .args([
            "hooks",
            "install",
            "antigravity",
            "--workspace",
            "agy-team",
            "--root",
            ".",
            "--apply",
        ])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
}

fn fake_agy(f: &Fixture, version: &str) {
    let path = f.base.join("bin/agy");
    support::write_executable(
        &path,
        format!(
            "#!/bin/sh\nif [ \"$1\" = --version ]; then echo 'agy {version}'; exit 0; fi\n[ \"$1\" = models ] && exit\nprintf '%s\\n' \"$PWD\" \"$@\" > \"$LANGSPAN_SWARM_MEMBER.argv.tmp\" && mv \"$LANGSPAN_SWARM_MEMBER.argv.tmp\" \"$LANGSPAN_SWARM_MEMBER.argv\"\nexec sleep 60\n"
        ),
    );
}

pub(super) fn agy_launch(lead: &str, version: &str, warnings: &[&str]) {
    if !require_tmux() {
        return;
    }
    let f = Fixture::new();
    install_agy(&f);
    fake_agy(&f, version);
    let mut cmd = cli(&f);
    cmd.args(["swarm", "start", "--lead", lead, "--json"]);
    let member = if lead == "claude-code" {
        f.install_hooks();
        cmd.args(["--with", "antigravity"]);
        "agy-2"
    } else {
        "agy-1"
    };
    let out = cmd.output().unwrap();
    assert!(out.status.success(), "{out:?}");
    let launch: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(launch["workspace_id"], "agy-team");
    assert_eq!(
        launch["notices"].as_array().cloned().unwrap_or_default(),
        warnings
    );
    let record = f.root().join(format!("{member}.argv"));
    support::wait_until("agy recorded argv", Duration::from_secs(10), || {
        record.exists()
    });
    assert_eq!(
        fs::read_to_string(record).unwrap(),
        format!(
            "{}\n-i\nYou are in a LangSpan swarm. Wait for a message from the lead.\n",
            f.root().display()
        )
    );
}

#[test]
fn agy_member_uses_fixed_prompt() {
    agy_launch("claude-code", "1.5.25", &[super::lead::CLAUDE_LEAD]);
}

#[test]
fn only_a_user_group_with_the_projects_name_stops_a_launch() {
    if !require_tmux() {
        return;
    }
    let f = Fixture::new();
    fake_agy(&f, "1.5.25");
    install_agy(&f);
    let output = Process::new(env!("CARGO_BIN_EXE_langspan"))
        .env("LANGSPAN_AUTOSTART", "off")
        .args(["install", "--hosts", "antigravity", "--apply", "--home"])
        .arg(f.home())
        .arg("--state-dir")
        .arg(f.state())
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let path = f.home().join(".gemini/config/hooks.json");
    let installed = fs::read_to_string(&path).unwrap();
    let start = || {
        cli(&f)
            .args(["swarm", "start", "--lead", "antigravity", "--json"])
            .output()
            .unwrap()
    };
    let shadow = installed.replace("\"langspan\":", "\"langspan-project\":");
    fs::write(&path, shadow).unwrap();
    let refused = start();
    let stderr = String::from_utf8_lossy(&refused.stderr);
    assert!(
        !refused.status.success()
            && stderr.contains("Rename the user-level `langspan-project` group")
            && stderr.contains("--workspace 'agy-team'"),
        "{stderr}"
    );
    assert!(!f.tmux(&["list-sessions"]).status.success());

    fs::write(&path, installed).unwrap();
    let started = start();
    assert!(started.status.success(), "{started:?}");
    let result: Value = serde_json::from_slice(&started.stdout).unwrap();
    assert_eq!(
        result["notices"],
        serde_json::json!([super::lead::AGY_LEAD])
    );
}

#[test]
fn shadowed_agy_project_group_refuses_before_opening_a_pane() {
    if !require_tmux() {
        return;
    }
    let f = Fixture::new();
    fake_agy(&f, "1.5.25");
    install_agy(&f);
    let file = f.root().join(".agents/hooks.json");
    let settings: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    let group = settings.as_object().unwrap().values().next().unwrap();
    fs::write(file, serde_json::json!({"langspan": group}).to_string()).unwrap();
    let out = Process::new(env!("CARGO_BIN_EXE_langspan"))
        .env("LANGSPAN_AUTOSTART", "off")
        .args(["install", "--hosts", "antigravity", "--home"])
        .arg(f.home())
        .args(["--apply", "--state-dir"])
        .arg(f.base.join("other"))
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let out = cli(&f)
        .args(["swarm", "start", "--lead", "antigravity", "--json"])
        .output()
        .unwrap();
    assert!(
        !out.status.success(),
        "swarm started with shadowed workspace hooks"
    );
    let error = String::from_utf8_lossy(&out.stderr);
    assert!(
        error.contains("langspan hooks install antigravity --workspace 'agy-team'")
            && error.contains("--apply"),
        "{error}"
    );
    assert!(!f.tmux(&["list-sessions"]).status.success());
}

#[test]
fn agy_lead_uses_fixed_prompt_and_warns_on_unverified_version() {
    agy_launch(
        "antigravity",
        "1.5.26",
        &[
            "not verified with Antigravity 1.5.26",
            super::lead::AGY_LEAD,
        ],
    );
}

#[test]
fn agy_preflight_refuses_missing_program_and_missing_disabled_or_partial_hooks() {
    if !require_tmux() {
        return;
    }
    let f = Fixture::new();
    let refuse = |reason: &str| {
        let out = cli(&f)
            .args(["swarm", "start", "--lead", "antigravity"])
            .output()
            .unwrap();
        assert!(
            !out.status.success() && String::from_utf8_lossy(&out.stderr).contains(reason),
            "{out:?}"
        );
        assert!(f.live().is_none());
        assert!(!f.tmux(&["list-sessions"]).status.success());
    };
    refuse("agy is not on PATH");
    fake_agy(&f, "1.5.25");
    refuse(".agents/hooks.json");
    install_agy(&f);
    let file = f.root().join(".agents/hooks.json");
    let mut hooks: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    hooks["langspan-project"]["enabled"] = false.into();
    fs::write(&file, hooks.to_string()).unwrap();
    refuse(".agents/hooks.json");
    hooks["langspan-project"]["enabled"] = true.into();
    hooks["langspan-project"]
        .as_object_mut()
        .unwrap()
        .remove("PreInvocation");
    fs::write(file, hooks.to_string()).unwrap();
    refuse(".agents/hooks.json");
}
