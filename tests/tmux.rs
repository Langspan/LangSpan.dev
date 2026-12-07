#![cfg(unix)]
//! Real-tmux integration tests for `langspan::tmux` (ADR 0063, slice 2 P3).
//!
//! Unix only: native Windows has no tmux (ADR 0055). Every test that starts
//! tmux isolates it with `TMUX_TMPDIR` in a temporary directory, `TMUX` unset
//! (or set to an isolated owner server), and a unique `-L` socket cleaned up
//! by a `Drop` guard that runs `kill-server` and verifies no server remains.

mod support;

use langspan::tmux::{
    CALL_TIMEOUT, OptionScope, PRIVATE_OPTIONS, PaneSpec, SWARM_PANE_OPTION, Target, Tmux, TmuxEnv,
    TmuxError, TmuxVersion, install_command_for, install_command_for_os_release, parse_version,
    private_socket_name,
};
use std::{
    ffi::OsString,
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};

static NEXT_ID: AtomicU64 = AtomicU64::new(0);

fn unique_tag(prefix: &str) -> String {
    format!(
        "{prefix}-{}-{}",
        std::process::id(),
        NEXT_ID.fetch_add(1, Ordering::Relaxed)
    )
}

/// Checks whether `tmux` 3.2+ is installed. Fails when
/// `LANGSPAN_REQUIRE_TOOLS=1` (as CI sets); skips otherwise.
fn require_tmux() -> bool {
    check_tmux_available(
        "tmux",
        std::env::var_os("LANGSPAN_REQUIRE_TOOLS").is_some_and(|v| v == "1"),
    )
}

fn check_tmux_available(program: &str, required: bool) -> bool {
    let version = Command::new(program)
        .arg("-V")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .ok()
        .filter(|out| out.status.success())
        .and_then(|out| parse_version(&String::from_utf8_lossy(&out.stdout)).ok())
        .filter(TmuxVersion::is_supported);
    if version.is_some() {
        return true;
    }
    if required {
        panic!(
            "LANGSPAN_REQUIRE_TOOLS=1 needs {program} 3.2 or later to run this test; install it, or unset the variable to skip"
        );
    }
    eprintln!("skipped: {program} 3.2 or later is not available on this machine");
    false
}

/// Owns a temporary directory (`TMUX_TMPDIR`, fake `HOME`, workspace) and a
/// list of `-L` socket names. On drop, kills every listed server and removes
/// the temporary directory.
struct TmuxSandbox {
    root: PathBuf,
    tmux_tmpdir: PathBuf,
    home: PathBuf,
    state_dir: PathBuf,
    sockets: Vec<String>,
}

impl TmuxSandbox {
    fn new(prefix: &str) -> Self {
        // Keep TMUX_TMPDIR short so macOS's 104-byte Unix socket path limit is
        // never exceeded (std::env::temp_dir() on macOS is already ~57 bytes).
        let base = if cfg!(target_os = "macos") {
            PathBuf::from("/tmp")
        } else {
            std::env::temp_dir()
        };
        let root = base.join(unique_tag(prefix));
        let tmux_tmpdir = root.join("t");
        let home = root.join("h");
        let state_dir = root.join("s");
        fs::create_dir_all(&tmux_tmpdir).unwrap();
        fs::create_dir_all(&home).unwrap();
        fs::create_dir_all(&state_dir).unwrap();
        let bin = root.join("bin");
        fs::create_dir(&bin).unwrap();
        if let Some(tmux) =
            langspan::tmux::resolve_program("tmux", std::env::var_os("PATH").as_deref())
        {
            std::os::unix::fs::symlink(tmux, bin.join("tmux")).unwrap();
        }
        Self {
            root,
            tmux_tmpdir,
            home,
            state_dir,
            sockets: Vec::new(),
        }
    }

    fn track_socket(&mut self, socket: impl Into<String>) -> String {
        let socket = socket.into();
        self.sockets.push(socket.clone());
        socket
    }

    fn base_env(&self) -> TmuxEnv {
        TmuxEnv {
            tmux: None,
            tmux_pane: None,
            tmux_tmpdir: Some(self.tmux_tmpdir.clone()),
            home: Some(self.home.clone()),
            path: Some(support::launch_path(&self.root.join("bin"))),
        }
    }

    /// Runs `tmux -L <socket> <args>` directly against this sandbox's
    /// `TMUX_TMPDIR`, with `TMUX` unset.
    fn raw_tmux(&self, socket: &str, args: &[&str]) -> std::process::Output {
        Command::new("tmux")
            .env("PATH", support::launch_path(&self.root.join("bin")))
            .arg("-L")
            .arg(socket)
            .args(args)
            .env_remove("TMUX")
            .env_remove("TMUX_PANE")
            .env("TMUX_TMPDIR", &self.tmux_tmpdir)
            .env("HOME", &self.home)
            .stdin(Stdio::null())
            .output()
            .unwrap()
    }

    /// Returns whether a tmux server is still reachable on `socket`.
    fn server_alive(&self, socket: &str) -> bool {
        self.raw_tmux(socket, &["list-sessions"]).status.success()
    }

    fn kill_and_assert_gone(&self, socket: &str) {
        let _ = self.raw_tmux(socket, &["kill-server"]);
        let deadline = Instant::now() + Duration::from_secs(3);
        while self.server_alive(socket) {
            assert!(
                Instant::now() < deadline,
                "tmux server on socket {socket} did not exit after kill-server"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Lists all socket files currently present under `TMUX_TMPDIR`.
    fn socket_files(&self) -> Vec<PathBuf> {
        let mut found = Vec::new();
        if let Ok(entries) = fs::read_dir(&self.tmux_tmpdir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    if let Ok(inner) = fs::read_dir(&path) {
                        for child in inner.flatten() {
                            found.push(child.path());
                        }
                    }
                } else {
                    found.push(path);
                }
            }
        }
        found.sort();
        found
    }
}

impl Drop for TmuxSandbox {
    fn drop(&mut self) {
        for socket in &self.sockets {
            let _ = Command::new("tmux")
                .env("PATH", support::launch_path(&self.root.join("bin")))
                .arg("-L")
                .arg(socket)
                .arg("kill-server")
                .env_remove("TMUX")
                .env_remove("TMUX_PANE")
                .env("TMUX_TMPDIR", &self.tmux_tmpdir)
                .env("HOME", &self.home)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn wait_for_non_empty_file(path: &Path) -> String {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Ok(text) = fs::read_to_string(path)
            && !text.is_empty()
        {
            return text;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for non-empty file {}",
            path.display()
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn parse_option_lines(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter(|line| !line.is_empty())
        .map(|line| match line.split_once(' ') {
            Some((key, value)) => (key.to_owned(), value.to_owned()),
            None => (line.to_owned(), String::new()),
        })
        .collect()
}

#[test]
#[should_panic(expected = "LANGSPAN_REQUIRE_TOOLS=1 needs no-such-tmux-binary-xyz 3.2 or later")]
fn missing_tmux_fails_when_tools_are_required() {
    check_tmux_available("no-such-tmux-binary-xyz", true);
}

#[test]
fn missing_tmux_skips_when_tools_are_optional() {
    assert!(!check_tmux_available("no-such-tmux-binary-xyz", false));
}

#[test]
fn version_parse_handles_releases_next_openbsd_and_rejects_old_or_malformed() {
    assert_eq!(CALL_TIMEOUT, Duration::from_secs(3));

    for (raw, expected) in [
        ("tmux 3.8\n", TmuxVersion::Release { major: 3, minor: 8 }),
        ("tmux 3.8", TmuxVersion::Release { major: 3, minor: 8 }),
        ("3.2a", TmuxVersion::Release { major: 3, minor: 2 }),
        ("tmux 3.2a", TmuxVersion::Release { major: 3, minor: 2 }),
        ("next-3.4", TmuxVersion::Release { major: 3, minor: 4 }),
        (
            "tmux next-3.4\n",
            TmuxVersion::Release { major: 3, minor: 4 },
        ),
        ("openbsd-7.4", TmuxVersion::OpenBsd { major: 7, minor: 4 }),
        (
            "tmux openbsd-7.4\n",
            TmuxVersion::OpenBsd { major: 7, minor: 4 },
        ),
    ] {
        let parsed = parse_version(raw).unwrap_or_else(|e| panic!("{raw:?}: {e}"));
        assert_eq!(parsed, expected, "{raw:?}");
        assert!(parsed.is_supported(), "{raw:?} should be supported");
    }

    for old in [
        "tmux 3.1c",
        "tmux 3.0a",
        "tmux 2.9a",
        "next-3.1",
        "tmux openbsd-6.9",
    ] {
        let parsed = parse_version(old).unwrap_or_else(|e| panic!("{old:?}: {e}"));
        assert!(
            !parsed.is_supported(),
            "{old:?} should be below minimum 3.2"
        );
    }

    for malformed in ["", "tmux", "tmux master", "tmux 3", "not-tmux"] {
        assert!(
            parse_version(malformed).is_err(),
            "{malformed:?} should fail to parse"
        );
    }
}

#[test]
fn install_command_table_matches_os_release_samples() {
    assert_eq!(install_command_for("macos", None), "brew install tmux");
    assert_eq!(
        install_command_for("macos", Some("ID=ubuntu\n")),
        "brew install tmux"
    );

    let cases: &[(&str, Option<&str>, &str)] = &[
        (
            "debian",
            Some("PRETTY_NAME=\"Debian GNU/Linux 12 (bookworm)\"\nID=debian\n"),
            "sudo apt install tmux",
        ),
        (
            "ubuntu_and_wsl",
            Some("NAME=\"Ubuntu\"\nID=ubuntu\nID_LIKE=debian\nVERSION_ID=\"24.04\"\n"),
            "sudo apt install tmux",
        ),
        (
            "ubuntu_derivative_id_like",
            Some("ID=linuxmint\nID_LIKE=\"ubuntu debian\"\n"),
            "sudo apt install tmux",
        ),
        (
            "fedora",
            Some("NAME=\"Fedora Linux\"\nID=fedora\nVERSION_ID=41\n"),
            "sudo dnf install tmux",
        ),
        (
            "fedora_derivative_id_like",
            Some("ID=rocky\nID_LIKE=\"rhel centos fedora\"\n"),
            "sudo dnf install tmux",
        ),
        (
            "arch",
            Some("NAME=\"Arch Linux\"\nID=arch\n"),
            "sudo pacman -S tmux",
        ),
        (
            "arch_derivative_id_like",
            Some("ID=endeavouros\nID_LIKE=arch\n"),
            "sudo pacman -S tmux",
        ),
        (
            "comments_ignored",
            Some("# ID=ubuntu\nVERSION_ID=1\nID=alpine\n"),
            "https://github.com/tmux/tmux/wiki/Installing",
        ),
        (
            "unknown_distro",
            Some("ID=nixos\n"),
            "https://github.com/tmux/tmux/wiki/Installing",
        ),
        (
            "missing_os_release",
            None,
            "https://github.com/tmux/tmux/wiki/Installing",
        ),
    ];

    for (label, sample, expected) in cases {
        assert_eq!(
            install_command_for_os_release(*sample),
            *expected,
            "case {label}"
        );
        assert_eq!(
            install_command_for("linux", *sample),
            *expected,
            "linux case {label}"
        );
    }
}

#[test]
fn four_member_panes_tile_below_120_columns_and_keep_control_above_at_120() {
    if !require_tmux() {
        return;
    }
    let mut sandbox = TmuxSandbox::new("ltn");
    let socket = sandbox.track_socket(private_socket_name(&sandbox.state_dir));
    let tmux = Tmux::detect_with_env(&sandbox.state_dir, &sandbox.base_env()).unwrap();
    let pane = PaneSpec {
        cwd: sandbox.root.clone(),
        title: "member".into(),
        argv: vec!["sleep".into(), "60".into()],
        env: Vec::new(),
    };
    let swarm = "snarrow";
    let control = tmux
        .open_swarm_window(swarm, &sandbox.state_dir, (119, 45), &pane)
        .unwrap();
    for _ in 0..4 {
        tmux.split_pane(&control.pane_id, swarm, &sandbox.state_dir, &pane)
            .unwrap();
        tmux.apply_swarm_layout(&control.window_id).unwrap();
    }
    let run = |args: &[&str]| {
        let result = sandbox.raw_tmux(&socket, args);
        assert!(result.status.success(), "{result:?}");
        String::from_utf8(result.stdout).unwrap()
    };
    let geometry = || {
        run(&[
            "display-message",
            "-p",
            "-t",
            &control.pane_id,
            "#{window_layout}",
        ])
    };
    for (width, expected_layout) in [("119", "tiled"), ("120", "main-horizontal")] {
        run(&["resize-window", "-t", &control.window_id, "-x", width]);
        tmux.apply_swarm_layout(&control.window_id).unwrap();
        let observed = geometry();
        run(&["select-layout", "-t", &control.window_id, expected_layout]);
        assert_eq!(
            observed,
            geometry(),
            "{width} columns need {expected_layout}"
        );
    }
    sandbox.kill_and_assert_gone(&socket);
}

#[test]
fn private_mode_pins_options_ignores_home_config_passes_argv_and_env_and_tags_panes() {
    if !require_tmux() {
        return;
    }

    let mut sandbox = TmuxSandbox::new("ltp");

    // Put sentinel options in both ~/.tmux.conf and ~/.config/tmux/tmux.conf.
    // Private mode passes `-f /dev/null`, so neither file may take effect.
    fs::write(
        sandbox.home.join(".tmux.conf"),
        "set-option -g @langspan_sentinel_conf from_dot_tmux_conf\nset-option -g status on\nset-option -g mouse off\n",
    )
    .unwrap();
    let xdg_tmux = sandbox.home.join(".config/tmux");
    fs::create_dir_all(&xdg_tmux).unwrap();
    fs::write(
        xdg_tmux.join("tmux.conf"),
        "set-option -g @langspan_sentinel_xdg from_xdg_tmux_conf\n",
    )
    .unwrap();

    let expected_socket = private_socket_name(&sandbox.state_dir);
    assert!(
        expected_socket.starts_with("langspan-"),
        "{expected_socket}"
    );
    assert_eq!(expected_socket.len(), "langspan-".len() + 8);
    sandbox.track_socket(expected_socket.clone());

    let tmux = Tmux::detect_with_env(&sandbox.state_dir, &sandbox.base_env()).unwrap();
    assert_eq!(
        tmux.target(),
        &Target::Private {
            socket_name: expected_socket.clone()
        }
    );

    // Path containing spaces and semicolons (including a trailing semicolon arg)
    // to prove argv execution bypasses any shell and survives tmux's `;` parser.
    let tricky_dir = sandbox.root.join("repo with spaces;and;$()#{pane_id};");
    fs::create_dir_all(&tricky_dir).unwrap();
    let argv_out = tricky_dir.join("argv.txt");
    let env_out = tricky_dir.join("env.txt");
    let helper_script = tricky_dir.join("record;args.sh");
    fs::write(
        &helper_script,
        "#!/bin/sh\nprintf '%s|%s|%s\n' \"$1\" \"$2\" \"$3\" > argv.txt.tmp && mv argv.txt.tmp argv.txt\nprintf 'LANGSPAN_SWARM=%s\\nLANGSPAN_STATE_DIR=%s\\nPATH=%s\\nLANGSPAN_EXTRA_TEST=%s\\n' \"$LANGSPAN_SWARM\" \"$LANGSPAN_STATE_DIR\" \"$PATH\" \"$LANGSPAN_EXTRA_TEST\" > env.txt.tmp && mv env.txt.tmp env.txt\nexec sleep 30\n",
    )
    .unwrap();
    fs::set_permissions(&helper_script, fs::Permissions::from_mode(0o755)).unwrap();

    let swarm_id = "s1234abcd";
    let control = PaneSpec {
        cwd: tricky_dir.clone(),
        title: "control".into(),
        argv: vec![
            helper_script.as_os_str().to_owned(),
            OsString::from("arg with spaces;mid"),
            OsString::from("trailing;"),
            OsString::from(";"),
        ],
        env: vec![
            (
                "LANGSPAN_EXTRA_TEST".into(),
                OsString::from("value with spaces"),
            ),
            ("LANGSPAN_SWARM".into(), OsString::from("stale")),
        ],
    };

    let created = tmux
        .open_swarm_window(swarm_id, &sandbox.state_dir, (120, 40), &control)
        .unwrap();
    assert!(created.pane_id.starts_with('%'), "{created:?}");
    assert!(created.window_id.starts_with('@'), "{created:?}");
    assert!(created.pid > 0, "{created:?}");

    // 1. Verify argv with spaces and `;` (middle, trailing, and bare `;`) arrived intact.
    let recorded_argv = wait_for_non_empty_file(&argv_out);
    assert_eq!(
        recorded_argv.trim_end_matches('\n'),
        "arg with spaces;mid|trailing;|;"
    );

    // 2. Verify `-e` vars are visible inside the pane.
    let recorded_env = wait_for_non_empty_file(&env_out);
    let abs_state = std::path::absolute(&sandbox.state_dir).unwrap();
    assert!(
        recorded_env
            .lines()
            .any(|line| line == format!("LANGSPAN_SWARM={swarm_id}")),
        "missing LANGSPAN_SWARM in:\n{recorded_env}"
    );
    assert!(
        recorded_env
            .lines()
            .any(|line| line == format!("LANGSPAN_STATE_DIR={}", abs_state.display())),
        "missing LANGSPAN_STATE_DIR in:\n{recorded_env}"
    );
    assert!(
        recorded_env.lines().any(|line| line.starts_with("PATH=")),
        "missing PATH in:\n{recorded_env}"
    );
    assert!(
        recorded_env
            .lines()
            .any(|line| line == "LANGSPAN_EXTRA_TEST=value with spaces"),
        "missing extra -e var in:\n{recorded_env}"
    );

    // 3. Verify pane carries @langspan-swarm pane-locally.
    assert_eq!(
        tmux.pane_swarm_tag(&created.pane_id).unwrap().as_deref(),
        Some(swarm_id)
    );
    // Split a second pane and check its tag and layout.
    let worker = PaneSpec {
        cwd: tricky_dir.clone(),
        title: "claude-1".into(),
        argv: vec![OsString::from("sleep"), OsString::from("30")],
        env: Vec::new(),
    };
    let worker_pane = tmux
        .split_pane(&created.pane_id, swarm_id, &sandbox.state_dir, &worker)
        .unwrap();
    assert_eq!(
        tmux.pane_swarm_tag(&worker_pane.pane_id)
            .unwrap()
            .as_deref(),
        Some(swarm_id)
    );
    tmux.apply_swarm_layout(&created.window_id).unwrap();

    // 4. Verify home config sentinels were NOT applied.
    let options = sandbox.raw_tmux(&expected_socket, &["show-options", "-g"]);
    assert!(options.status.success());
    let options = String::from_utf8(options.stdout).unwrap();
    for sentinel in ["@langspan_sentinel_conf", "@langspan_sentinel_xdg"] {
        assert!(
            !options.contains(sentinel),
            "sentinel {sentinel} from fake HOME tmux.conf was applied"
        );
    }

    // 5. Verify pinned PRIVATE_OPTIONS match show-options (-s, -g, -gw) and
    //    differ from a bare `-f /dev/null` server ONLY by PRIVATE_OPTIONS.
    let baseline_socket = sandbox.track_socket(unique_tag("bare"));
    let bare = Command::new("tmux")
        .env("PATH", support::launch_path(&sandbox.root.join("bin")))
        .args([
            "-L",
            &baseline_socket,
            "-f",
            "/dev/null",
            "new-session",
            "-d",
            "-s",
            "bare",
            "--",
            "sleep",
            "30",
        ])
        .env_remove("TMUX")
        .env_remove("TMUX_PANE")
        .env("TMUX_TMPDIR", &sandbox.tmux_tmpdir)
        .env("HOME", &sandbox.home)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(bare.status.success(), "{bare:?}");

    for (flag, scope) in [
        ("-s", OptionScope::Server),
        ("-g", OptionScope::GlobalSession),
        ("-gw", OptionScope::GlobalWindow),
    ] {
        let actual_out = sandbox.raw_tmux(&expected_socket, &["show-options", flag]);
        assert!(actual_out.status.success());
        let bare_out = sandbox.raw_tmux(&baseline_socket, &["show-options", flag]);
        assert!(bare_out.status.success());

        let actual_map: std::collections::BTreeMap<_, _> =
            parse_option_lines(&String::from_utf8_lossy(&actual_out.stdout))
                .into_iter()
                .collect();
        let bare_map: std::collections::BTreeMap<_, _> =
            parse_option_lines(&String::from_utf8_lossy(&bare_out.stdout))
                .into_iter()
                .collect();

        // Check every pinned option in this scope has its exact value via `-v`.
        let pinned_names: std::collections::BTreeSet<&str> = PRIVATE_OPTIONS
            .iter()
            .filter(|opt| opt.scope == scope)
            .map(|opt| opt.name)
            .collect();
        for opt in PRIVATE_OPTIONS.iter().filter(|opt| opt.scope == scope) {
            let val = sandbox.raw_tmux(&expected_socket, &["show-options", flag, "-v", opt.name]);
            assert!(val.status.success(), "missing option {}: {val:?}", opt.name);
            assert_eq!(
                String::from_utf8_lossy(&val.stdout).trim_end_matches('\n'),
                opt.value,
                "option {} value mismatch",
                opt.name
            );
        }
        // No unpinned global/server/window option may differ from the bare server.
        for (key, value) in &actual_map {
            if !pinned_names.contains(key.as_str()) {
                assert_eq!(
                    bare_map.get(key),
                    Some(value),
                    "unexpected unpinned option change in {flag}: {key} = {value:?} (bare: {:?})",
                    bare_map.get(key)
                );
            }
        }
    }

    // 6. Verify focus_swarm_pane, set_private_title, and kill_swarm_pane tag checks.
    assert!(
        !tmux
            .focus_swarm_pane(&worker_pane.pane_id, "s00000000")
            .unwrap()
    );
    assert!(
        tmux.focus_swarm_pane(&worker_pane.pane_id, swarm_id)
            .unwrap()
    );
    tmux.set_private_title(&created.window_id, "LangSpan - claude-1 waiting")
        .unwrap();
    let title_out = sandbox.raw_tmux(
        &expected_socket,
        &[
            "display-message",
            "-p",
            "-t",
            &created.window_id,
            "#{@langspan_title}",
        ],
    );
    assert!(title_out.status.success());
    assert_eq!(
        String::from_utf8_lossy(&title_out.stdout).trim_end_matches('\n'),
        "LangSpan - claude-1 waiting"
    );
    assert!(
        !tmux
            .kill_swarm_pane(&worker_pane.pane_id, "s00000000")
            .unwrap()
    );
    assert!(
        tmux.kill_swarm_pane(&worker_pane.pane_id, swarm_id)
            .unwrap()
    );

    // 7. Kill the private server through the adapter and assert no server remains.
    tmux.kill_server().unwrap();
    let deadline = Instant::now() + Duration::from_secs(3);
    while sandbox.server_alive(&expected_socket) {
        assert!(
            Instant::now() < deadline,
            "private server remained alive after kill_server"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    sandbox.kill_and_assert_gone(&baseline_socket);
}

#[test]
fn one_argument_pane_runs_the_literal_executable_in_its_working_directory() {
    if !require_tmux() {
        return;
    }
    let mut sandbox = TmuxSandbox::new("lts");
    let socket = sandbox.track_socket(unique_tag("single"));
    let executable = sandbox.root.join("helper with spaces=$()");
    fs::write(&executable, "#!/bin/sh\nprintf ready > result\n").unwrap();
    fs::set_permissions(&executable, fs::Permissions::from_mode(0o755)).unwrap();
    let tmux = Tmux::private_with_env(socket, sandbox.base_env());
    let pane = PaneSpec {
        cwd: sandbox.root.clone(),
        title: "control".into(),
        argv: vec![executable.into_os_string()],
        env: Vec::new(),
    };
    tmux.open_swarm_window("sa", &sandbox.state_dir, (80, 24), &pane)
        .unwrap();
    assert_eq!(
        wait_for_non_empty_file(&sandbox.root.join("result")),
        "ready"
    );
}

#[test]
fn released_pane_execs_literal_arguments_in_its_original_terminal() {
    use std::os::unix::ffi::{OsStrExt, OsStringExt};
    if !require_tmux() {
        return;
    }
    let mut sandbox = TmuxSandbox::new("ltg");
    let socket = sandbox.track_socket(unique_tag("gate"));
    let tmux = Tmux::private_with_env(&socket, sandbox.base_env());
    let host = sandbox.root.join("host with spaces;");
    fs::write(
        &host,
        r#"#!/bin/sh
test -t 0 && test -t 1 && test -t 2 || exit 2
IFS= read -r line || exit 3
printf '%s\0' "$$" "$TMUX_PANE" "$EXTRA" "$line" "$@" > part
mv part observed
printf done > finished
"#,
    )
    .unwrap();
    fs::set_permissions(&host, fs::Permissions::from_mode(0o755)).unwrap();
    let args = [
        "".into(),
        "arg with spaces;".into(),
        "$(exit 1)".into(),
        ";".into(),
        OsString::from_vec(vec![0xff]),
    ];
    let mut argv = vec![
        env!("CARGO_BIN_EXE_langspan").into(),
        "__swarm-pane".into(),
        "tmux".into(),
        "attempt".into(),
        host.into(),
    ];
    argv.extend_from_slice(&args);
    let spec = PaneSpec {
        argv,
        env: vec![("EXTRA".into(), "literal $value".into())],
        cwd: sandbox.root.clone(),
        title: "agent".into(),
    };
    let pane = tmux
        .open_swarm_window("sa", &sandbox.state_dir, (80, 24), &spec)
        .unwrap();
    let permit = format!("langspan-start-attempt-{}-{}", pane.pane_id, pane.pid);
    for command in [
        vec![
            "set-option",
            "-pt",
            &pane.pane_id,
            "@langspan-start",
            &permit,
        ],
        vec!["send-keys", "-t", &pane.pane_id, "owner input", "Enter"],
    ] {
        let out = sandbox.raw_tmux(&socket, &command);
        assert!(out.status.success(), "{out:?}");
    }
    assert_eq!(
        wait_for_non_empty_file(&sandbox.root.join("finished")),
        "done"
    );
    let mut fields: Vec<OsString> = vec![
        pane.pid.to_string().into(),
        pane.pane_id.into(),
        "literal $value".into(),
        "owner input".into(),
    ];
    fields.extend(args);
    let expected: Vec<u8> = fields
        .iter()
        .flat_map(|s| s.as_bytes().iter().copied().chain([0]))
        .collect();
    assert_eq!(fs::read(sandbox.root.join("observed")).unwrap(), expected);
}

#[test]
fn program_from_a_relative_search_directory_stays_absolute_for_the_pane() {
    let cwd = std::env::current_dir().unwrap();
    let relative_bin: PathBuf = cwd
        .ancestors()
        .skip(1)
        .map(|_| "..")
        .chain(["bin"])
        .collect();
    let sh = langspan::tmux::resolve_program("sh", Some(relative_bin.as_os_str())).unwrap();
    assert!(sh.is_absolute(), "{sh:?}");
}

#[test]
fn enclosing_mode_opens_one_window_without_touching_owner_config_options_or_keys() {
    if !require_tmux() {
        return;
    }

    let mut sandbox = TmuxSandbox::new("lte");
    let owner_socket = sandbox.track_socket(unique_tag("own"));

    // Create an owner config file with custom sentinel options and key binding.
    let owner_conf = sandbox.root.join("owner.tmux.conf");
    let owner_conf_bytes = concat!(
        "set-option -s escape-time 42\n",
        "set-option -g mouse off\n",
        "set-option -g status on\n",
        "set-option -g @owner_sentinel untouched\n",
        "bind-key -T root F9 display-message owner-sentinel-key\n",
    );
    fs::write(&owner_conf, owner_conf_bytes).unwrap();

    // Start the owner server with that config file.
    let started = Command::new("tmux")
        .env("PATH", support::launch_path(&sandbox.root.join("bin")))
        .args([
            "-L",
            &owner_socket,
            "-f",
            owner_conf.to_str().unwrap(),
            "new-session",
            "-d",
            "-s",
            "owner-session",
            "-P",
            "-F",
            "#{socket_path} #{pid} #{session_id} #{pane_id}",
            "--",
            "sleep",
            "60",
        ])
        .env_remove("TMUX")
        .env_remove("TMUX_PANE")
        .env("TMUX_TMPDIR", &sandbox.tmux_tmpdir)
        .env("HOME", &sandbox.home)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(
        started.status.success(),
        "failed to start owner tmux: {}",
        String::from_utf8_lossy(&started.stderr)
    );
    let parts: Vec<String> = String::from_utf8(started.stdout)
        .unwrap()
        .split_whitespace()
        .map(str::to_owned)
        .collect();
    assert_eq!(parts.len(), 4, "{parts:?}");
    let (socket_path, server_pid, session_id, owner_pane_id) =
        (&parts[0], &parts[1], &parts[2], &parts[3]);

    // Snapshot owner state BEFORE LangSpan touches anything.
    let before_keys = sandbox.raw_tmux(&owner_socket, &["list-keys"]).stdout;
    let before_g = sandbox
        .raw_tmux(&owner_socket, &["show-options", "-g"])
        .stdout;
    let before_gw = sandbox
        .raw_tmux(&owner_socket, &["show-options", "-gw"])
        .stdout;
    let before_s = sandbox
        .raw_tmux(&owner_socket, &["show-options", "-s"])
        .stdout;
    assert!(String::from_utf8_lossy(&before_keys).contains("owner-sentinel-key"));
    assert!(String::from_utf8_lossy(&before_g).contains("@owner_sentinel"));
    assert!(String::from_utf8_lossy(&before_gw).contains("automatic-rename"));
    assert!(String::from_utf8_lossy(&before_s).contains("escape-time 42"));
    let before_windows: Vec<String> = String::from_utf8(
        sandbox
            .raw_tmux(
                &owner_socket,
                &["list-windows", "-t", session_id, "-F", "#{window_id}"],
            )
            .stdout,
    )
    .unwrap()
    .lines()
    .map(str::to_owned)
    .collect();
    assert_eq!(before_windows.len(), 1);
    let before_sockets = sandbox.socket_files();

    // Detect inside the owner's tmux using TMUX and TMUX_PANE.
    let mut env = sandbox.base_env();
    env.tmux = Some(OsString::from(format!("{socket_path},{server_pid},0")));
    env.tmux_pane = Some(OsString::from(owner_pane_id));

    let tmux = Tmux::detect_with_env(&sandbox.state_dir, &env).unwrap();
    assert_eq!(
        tmux.target(),
        &Target::Enclosing {
            session_id: session_id.clone(),
        }
    );

    // Refusal check: kill_server must be refused on Enclosing.
    assert!(matches!(
        tmux.kill_server(),
        Err(TmuxError::RefusedOnEnclosing)
    ));

    // Open the swarm window, split one agent pane, apply layout, rename window.
    let swarm_id = "sfeedface";
    let control_spec = PaneSpec {
        cwd: sandbox.root.clone(),
        title: "control".into(),
        argv: vec![OsString::from("sleep"), OsString::from("60")],
        env: Vec::new(),
    };
    let control = tmux
        .open_swarm_window(swarm_id, &sandbox.state_dir, (120, 40), &control_spec)
        .unwrap();
    let agent_spec = PaneSpec {
        cwd: sandbox.root.clone(),
        title: "claude-1".into(),
        argv: vec![OsString::from("sleep"), OsString::from("60")],
        env: Vec::new(),
    };
    let agent = tmux
        .split_pane(&control.pane_id, swarm_id, &sandbox.state_dir, &agent_spec)
        .unwrap();
    tmux.apply_swarm_layout(&control.window_id).unwrap();
    tmux.rename_window(&control.window_id, "LangSpan (waiting)")
        .unwrap();

    // Assert one new window in the owner's session and no new server socket.
    let after_windows: Vec<String> = String::from_utf8(
        sandbox
            .raw_tmux(
                &owner_socket,
                &["list-windows", "-t", session_id, "-F", "#{window_id}"],
            )
            .stdout,
    )
    .unwrap()
    .lines()
    .map(str::to_owned)
    .collect();
    assert_eq!(after_windows.len(), before_windows.len() + 1);
    assert!(after_windows.contains(&control.window_id));
    assert_eq!(
        sandbox.socket_files(),
        before_sockets,
        "enclosing mode must not start a new tmux server"
    );

    // Assert owner's pane is untagged while swarm panes carry @langspan-swarm.
    assert_eq!(tmux.pane_swarm_tag(owner_pane_id).unwrap(), None);
    assert_eq!(
        tmux.pane_swarm_tag(&control.pane_id).unwrap().as_deref(),
        Some(swarm_id)
    );
    assert_eq!(
        tmux.pane_swarm_tag(&agent.pane_id).unwrap().as_deref(),
        Some(swarm_id)
    );
    // Forged pane ID pointing at the owner's pane must NOT be killed.
    assert!(!tmux.kill_swarm_pane(owner_pane_id, swarm_id).unwrap());

    // Assert list-keys, show-options -g, show-options -gw, show-options -s are
    // byte-identical before and after, and the config file is untouched.
    assert_eq!(
        sandbox.raw_tmux(&owner_socket, &["list-keys"]).stdout,
        before_keys,
        "owner list-keys changed"
    );
    assert_eq!(
        sandbox
            .raw_tmux(&owner_socket, &["show-options", "-g"])
            .stdout,
        before_g,
        "owner show-options -g changed"
    );
    assert_eq!(
        sandbox
            .raw_tmux(&owner_socket, &["show-options", "-gw"])
            .stdout,
        before_gw,
        "owner show-options -gw changed"
    );
    assert_eq!(
        sandbox
            .raw_tmux(&owner_socket, &["show-options", "-s"])
            .stdout,
        before_s,
        "owner show-options -s changed"
    );
    assert_eq!(
        fs::read_to_string(&owner_conf).unwrap(),
        owner_conf_bytes,
        "owner config file changed"
    );

    // Clean up and assert no server left.
    sandbox.kill_and_assert_gone(&owner_socket);
}

fn tmux_stub(sandbox: &TmuxSandbox, script: &str) -> Tmux {
    let stub = sandbox.root.join("tmux");
    fs::write(&stub, format!("#!/bin/sh\n{script}\n")).unwrap();
    fs::set_permissions(&stub, fs::Permissions::from_mode(0o755)).unwrap();

    let mut env = sandbox.base_env();
    env.path = Some(support::launch_path(&sandbox.root));

    Tmux::private_with_env(unique_tag("stub"), env)
}

#[test]
fn bounded_call_cuts_off_a_sleeping_tmux_stub_at_the_timeout() {
    let sandbox = TmuxSandbox::new("ltt");
    let timeout = Duration::from_millis(250);
    let tmux = tmux_stub(&sandbox, "exec sleep 30").with_timeout(timeout);
    let started = Instant::now();
    let err = tmux.check_version().unwrap_err();
    let elapsed = started.elapsed();
    assert!(err.to_string().contains("tmux -V"), "{err}");

    assert!(
        matches!(err, TmuxError::TimedOut { .. }),
        "expected TimedOut, got {err:?}"
    );
    assert!(
        err.to_string().contains("timed out") || err.to_string().contains("did not finish"),
        "timeout error should be clear: {err}"
    );
    assert!(
        elapsed >= timeout && elapsed < Duration::from_secs(2),
        "bounded call returned after {elapsed:?}"
    );
}

#[test]
fn bounded_call_cuts_off_and_reports_stderr() {
    let sandbox = TmuxSandbox::new("ltt");
    let tmux = tmux_stub(
        &sandbox,
        "echo waiting-for-server >&2\n: > \"$HOME/stderr-written\"\nexec sleep 30",
    )
    .with_timeout(Duration::from_secs(3));
    let err = tmux.check_version().unwrap_err();
    assert!(matches!(err, TmuxError::TimedOut { .. }), "{err}");
    assert!(err.to_string().contains("tmux -V"), "{err}");
    assert!(
        sandbox.home.join("stderr-written").is_file(),
        "tmux stub did not reach the marker after writing stderr"
    );
    assert!(err.to_string().contains("waiting-for-server"), "{err}");
}

#[test]
fn bounded_call_cuts_off_the_recorded_grandchild() {
    let sandbox = TmuxSandbox::new("ltt");
    let tmux = tmux_stub(
        &sandbox,
        "sleep 30 &\necho $! > \"$HOME/grandchild.pid\"\nwait",
    )
    .with_timeout(Duration::from_secs(3));
    let err = tmux.check_version().unwrap_err();
    // The stub can't write after the cutoff kills it, so a recorded PID
    // shows the grandchild existed before the cutoff.
    let pid: u32 = fs::read_to_string(sandbox.home.join("grandchild.pid"))
        .expect("tmux stub must record its grandchild before the timeout")
        .trim()
        .parse()
        .unwrap();
    assert!(matches!(err, TmuxError::TimedOut { .. }), "{err}");
    let deadline = Instant::now() + Duration::from_secs(2);
    while Command::new("kill")
        .args(["-0", &pid.to_string()])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .expect("probe grandchild with kill -0")
        .success()
    {
        assert!(
            Instant::now() < deadline,
            "grandchild sleep {pid} survived bounded-call timeout"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn pane_tag_reads_only_the_pane_local_option() {
    if !require_tmux() {
        return;
    }

    let mut sandbox = TmuxSandbox::new("ltg");
    let socket = sandbox.track_socket(unique_tag("tag"));
    let tmux = Tmux::private_with_env(socket.clone(), sandbox.base_env());

    let spec = PaneSpec {
        cwd: sandbox.root.clone(),
        title: "control".into(),
        argv: vec![OsString::from("sleep"), OsString::from("30")],
        env: Vec::new(),
    };
    let created = tmux
        .open_swarm_window("s11111111", &sandbox.state_dir, (80, 24), &spec)
        .unwrap();
    let large_option = "x".repeat(5000);
    let set = sandbox.raw_tmux(
        &socket,
        &[
            "set-option",
            "-p",
            "-t",
            &created.pane_id,
            "@aaa",
            &large_option,
        ],
    );
    assert!(set.status.success());
    assert_eq!(
        tmux.pane_swarm_tag(&created.pane_id).unwrap().as_deref(),
        Some("s11111111")
    );

    // Open an untagged pane directly through raw tmux, and forge a global tag.
    let raw_split = sandbox.raw_tmux(
        &socket,
        &[
            "split-window",
            "-d",
            "-t",
            &created.pane_id,
            "-P",
            "-F",
            "#{pane_id}",
            "--",
            "sleep",
            "30",
        ],
    );
    assert!(raw_split.status.success());
    let untagged_pane = String::from_utf8(raw_split.stdout)
        .unwrap()
        .trim()
        .to_owned();
    let global_set = sandbox.raw_tmux(
        &socket,
        &["set-option", "-g", SWARM_PANE_OPTION, "s11111111"],
    );
    assert!(global_set.status.success());

    assert_eq!(tmux.pane_swarm_tag(&untagged_pane).unwrap(), None);
    assert!(!tmux.kill_swarm_pane(&untagged_pane, "s11111111").unwrap());
    for scope_flag in ["-t", "-wt"] {
        let set = sandbox.raw_tmux(
            &socket,
            &[
                "set-option",
                scope_flag,
                &untagged_pane,
                SWARM_PANE_OPTION,
                "inherited",
            ],
        );
        assert!(set.status.success(), "{set:?}");
        assert_eq!(tmux.pane_swarm_tag(&untagged_pane).unwrap(), None);
        assert_eq!(
            tmux.pane_swarm_tag(&created.pane_id).unwrap().as_deref(),
            Some("s11111111")
        );
    }
    tmux.kill_server().unwrap();
    sandbox.kill_and_assert_gone(&socket);
}
