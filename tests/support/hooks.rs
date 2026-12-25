use std::io::Write;

/// Runs one `langspan hook VENDOR --state-dir STATE EXTRA` for the repository
/// at ROOT, registered as WORKSPACE, with autostart off, a 4 s budget unless
/// EXTRA sets one, and `event` as JSON on stdin, and returns its exit status,
/// stdout and stderr.
pub fn hook_call(
    state_dir: &std::path::Path,
    vendor: &str,
    workspace: &str,
    root: &std::path::Path,
    extra: &[&str],
    event: &serde_json::Value,
) -> std::process::Output {
    let mut event = event.clone();
    if event.get("cwd").is_none() && event.get("workspacePaths").is_none() {
        event["cwd"] = root.to_str().unwrap().into();
    }
    hook_output(
        &mut hook_command(state_dir, vendor, workspace, root, extra),
        &event,
    )
}

/// Makes ROOT a repository and registers it as WORKSPACE, as far as neither is so yet.
pub fn a_workspace(state_dir: &std::path::Path, workspace: &str, root: &std::path::Path) {
    let Ok(root) = root.canonicalize() else {
        return;
    };
    if !root.ancestors().any(|dir| dir.join(".git").exists()) {
        super::git(&root, &["init", "--quiet", "--initial-branch=main"]);
    }
    let command = langspan_core::Command::WorkspaceRegister {
        workspace_id: workspace.into(),
        root: root.to_str().unwrap().into(),
    };
    let place = std::hash::BuildHasher::hash_one(
        &std::hash::BuildHasherDefault::<std::hash::DefaultHasher>::default(),
        &root,
    );
    let request = langspan::protocol::Request::new(format!("a-{workspace}-{place}"), command);
    let _ = langspan::ipc::client::call(state_dir, &request);
}

/// Puts the hooks that `langspan install` writes for HOST into the project
/// ROOT alone, for a test that starts the real tool with the person's own home.
pub fn hooks_of_the_install(state_dir: &std::path::Path, host: &str, root: &std::path::Path) {
    let home = state_dir.with_file_name("install-home");
    let mut install = std::process::Command::new(env!("CARGO_BIN_EXE_langspan"));
    super::in_home(&mut install, &home)
        .env("LANGSPAN_AUTOSTART", "off")
        .args(["install", "--hosts", host, "--apply", "--home"])
        .arg(&home)
        .arg("--state-dir")
        .arg(state_dir);
    assert!(install.output().unwrap().status.success());
    let (from, to) = match host {
        "antigravity" => (".gemini/config/hooks.json", ".agents/hooks.json"),
        _ => (".claude/settings.json", ".claude/settings.local.json"),
    };
    let to = root.join(to);
    std::fs::create_dir_all(to.parent().unwrap()).unwrap();
    std::fs::copy(home.join(from), to).unwrap();
}

/// The command [`hook_call`] runs, for a test that changes its environment
/// before [`hook_output`] runs it.
pub fn hook_command(
    state_dir: &std::path::Path,
    vendor: &str,
    workspace: &str,
    root: &std::path::Path,
    extra: &[&str],
) -> std::process::Command {
    let max_budget_ms = langspan::hook::MAX_BUDGET.as_millis().to_string();
    a_workspace(state_dir, workspace, root);
    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_langspan"));
    super::no_real_host(&mut command)
        .env("LANGSPAN_AUTOSTART", "off")
        .env_remove("CLAUDE_CODE_SESSION_ATTENDED")
        .args(["hook", vendor, "--state-dir"])
        .arg(state_dir)
        .args(extra);
    if !extra.contains(&"--budget-ms") {
        command.args(["--budget-ms", &max_budget_ms]);
    }
    command
}

/// Runs a hook `command` with `event` as JSON on stdin and returns its exit
/// status, stdout and stderr.
pub fn hook_output(
    command: &mut std::process::Command,
    event: &serde_json::Value,
) -> std::process::Output {
    let mut child = command
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(event.to_string().as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

/// `told` hears each request to this coordinator and gives the reply to it.
#[cfg(unix)]
pub fn relayed(state: &std::path::Path, told: impl Fn(&str, String) -> String + Send + 'static) {
    use std::io::{BufRead as _, BufReader, Write as _};
    use std::os::unix::{fs::PermissionsExt as _, net::UnixListener, net::UnixStream};
    let (socket, real) = (state.join("daemon.sock"), state.join("real.sock"));
    std::fs::rename(&socket, &real).unwrap();
    let relay = UnixListener::bind(&socket).unwrap();
    std::fs::set_permissions(&socket, std::fs::Permissions::from_mode(0o600)).unwrap();
    let frame = |stream: &UnixStream| {
        let mut line = String::new();
        BufReader::new(stream).read_line(&mut line).unwrap();
        line
    };
    std::thread::spawn(move || {
        for stream in relay.incoming() {
            let mut stream = stream.unwrap();
            let asked = frame(&stream);
            if asked.is_empty() {
                continue;
            }
            let mut daemon = UnixStream::connect(&real).unwrap();
            daemon.write_all(asked.as_bytes()).unwrap();
            let reply = told(&asked, frame(&daemon));
            stream.write_all(reply.as_bytes()).unwrap();
        }
    });
}
