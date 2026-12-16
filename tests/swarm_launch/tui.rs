use super::*;

const LIMIT: Duration = Duration::from_secs(20);
const BINARY: &str = env!("CARGO_BIN_EXE_langspan");

fn standins(f: &Fixture) {
    fs::create_dir(f.home().join(".claude")).unwrap();
    fs::write(f.home().join(".claude.json"), "{}").unwrap();
    fs::create_dir(f.home().join(".grok")).unwrap();
    for (host, version) in [("claude", "2.1.337 (Claude Code)"), ("grok", "grok 1.0")] {
        support::write_executable(
            f.base.join("bin").join(host),
            format!(
                r#"#!/bin/sh
if [ "$1" = --version ]; then echo '{version}'; exit; fi
id=12345678-abcd-4000-8123-000000000001
while [ "$#" -gt 0 ]; do
    if [ "$1" = --session-id ]; then id=$2; shift; fi
    shift
done
sed "s/@SESSION@/$id/" "{base}/session-start.json" | sh -c "$(cat "{base}/{host}-start.cmd")"
while read -r request; do
    case "$request" in
        hold|contend|retry)
            "{BINARY}" admit "claude-code.$id" README.md --ttl-ms 60000 --request-id "$request" > "{base}/$request.tmp"
            echo "$?" >> "{base}/$request.tmp"
            mv "{base}/$request.tmp" "{base}/$request";;
    esac
done
"#,
                base = f.base.display()
            ),
        );
    }
}

#[test]
fn inline_swarm_prevents_a_conflict_and_explains_it() {
    assert!(require_tmux());
    let f = Fixture::with_state("home/.local/state/langspan");
    standins(&f);
    let driver = f.base.join("drive");
    support::write_executable(
        &driver,
        format!(
            r#"#!/bin/sh
before=$(stty -g) || exit 1
env -i HOME="{base}/home" PATH="{base}/bin:/usr/bin:/bin" TMUX_TMPDIR="{base}/t" TERM=xterm-256color LANGSPAN_AUTOSTART=off "{BINARY}" --home "{base}/home"
rc=$?
after=$(stty -g) || exit 1
echo "TUI exited $rc"
[ "$before" = "$after" ] && echo "Terminal modes restored"
read -r line
"#,
            base = f.base.display()
        ),
    );
    let recorder = f.base.join("recorder");
    let terminal =
        |args: &[&str]| f.tmux_text(&[&["-S", recorder.to_str().unwrap()][..], args].concat());
    terminal(&[
        "new-session",
        "-d",
        "-x",
        "180",
        "-y",
        "44",
        "-c",
        f.root().to_str().unwrap(),
        driver.to_str().unwrap(),
    ]);
    let screen = |needles: &[&str]| {
        support::wait_for(&needles.join(", "), LIMIT, || {
            let shown = terminal(&["capture-pane", "-p", "-J", "-S", "-100"]);
            if needles.iter().all(|needle| shown.contains(needle)) {
                Ok(())
            } else {
                Err(shown)
            }
        })
    };
    let send = |keys: &[&str]| terminal(&[&["send-keys"][..], keys].concat());

    screen(&["1. Yes, connect them"]);
    send(&["1"]);
    screen(&["Connected Claude Code and Grok Build"]);
    for (path, host) in [
        (".claude/settings.json", "claude"),
        (".grok/hooks/langspan.json", "grok"),
    ] {
        let settings: Value =
            serde_json::from_slice(&fs::read(f.home().join(path)).unwrap()).unwrap();
        let hook = settings["hooks"]["SessionStart"][0]["hooks"][0]["command"]
            .as_str()
            .unwrap();
        fs::write(f.base.join(format!("{host}-start.cmd")), hook).unwrap();
    }
    send(&["/swarm add dark mode", "Enter"]);
    screen(&["Swarm started", "⎿  add dark mode"]);
    let swarm = support::wait_for("both launched members to join", LIMIT, || {
        let live = f.live();
        live.as_ref()
            .filter(|s| {
                s.members.len() == 2
                    && s.members
                        .iter()
                        .all(|m| m.state == SwarmMemberState::Joined)
            })
            .cloned()
            .ok_or_else(|| format!("{live:?}"))
    });
    let holder = swarm.members.iter().find(|m| m.reservation.lead).unwrap();
    let waiter = swarm.members.iter().find(|m| !m.reservation.lead).unwrap();
    let label = |member: &langspan_core::SwarmMember| {
        member
            .reservation
            .session_id
            .split_once('.')
            .unwrap()
            .1
            .chars()
            .take(8)
            .collect::<String>()
    };
    let holder_label = label(holder);
    let waiter_label = label(waiter);
    let admit = |member: &langspan_core::SwarmMember, request: &str| {
        let pane = &member.pane.as_ref().unwrap().pane_id;
        f.tmux_text(&["send-keys", "-t", pane, request, "Enter"]);
        support::wait_for(request, LIMIT, || {
            fs::read_to_string(f.base.join(request)).map_err(|e| e.to_string())
        })
    };
    let held = admit(holder, "hold");
    assert!(
        held.starts_with("Admission ") && held.ends_with("0\n"),
        "{held}"
    );
    for request in ["contend", "retry"] {
        let denied = admit(waiter, request);
        assert!(
            denied.contains(&format!(
                "{} holds [\"README.md\"]",
                holder.reservation.session_id
            )) && !denied.ends_with("\n0\n"),
            "{denied}"
        );
    }
    screen(&[
        &format!("● {holder_label} README.md"),
        &format!("◐ {waiter_label} waiting"),
        "1 conflict prevented",
    ]);
    let Outcome::StateSummary { summary, .. } = f.call(
        "waiting",
        Command::StateSummary {
            root: None,
            from_ms: 0,
        },
    ) else {
        panic!("expected state summary")
    };
    assert_eq!((summary.waiting, summary.collisions_avoided_today), (1, 1));

    let (code, brief, err) = support::cli(
        &f.state(),
        &[
            "brief",
            &waiter.reservation.session_id,
            "--request-id",
            "reference-brief",
        ],
    );
    assert_eq!(code, 0, "{err}");
    let peer = brief
        .lines()
        .find(|line| line.contains("README.md"))
        .expect("the waiting agent's brief names the held file");
    let why = format!("/why {waiter_label}");
    send(&[&why, "Enter"]);
    screen(&[&format!("> {why}"), peer.trim()]);
    send(&["q"]);
    screen(&["TUI exited 0", "Terminal modes restored"]);
    assert_eq!(
        terminal(&["display-message", "-p", "#{alternate_on}"]).trim(),
        "0"
    );
}
