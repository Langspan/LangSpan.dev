#![cfg(windows)]
//! The coordinator and its clients over the named pipe on Windows (issue
//! #759): a real `langspan daemon` process, reached through
//! `langspan::client` on the operating system's pipe. A process and the OS
//! pipe are what this verifies, so it starts both for real. On Unix the same
//! calls use the socket, which the rest of the suite covers.

use langspan::{
    client::{self, ClientError},
    protocol::Request,
};
use langspan_core::{Command, Outcome};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    io::{self, BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Child, Stdio},
    sync::mpsc,
    time::{Duration, Instant},
};

/// A folder of this test's own, removed when dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Self {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .subsec_nanos();
        let path = std::env::temp_dir().join(format!("ls-{tag}-{}-{nanos}", std::process::id()));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// `langspan daemon` for `state`, which it creates owner-only.
fn start(state: &Path) -> Child {
    std::process::Command::new(env!("CARGO_BIN_EXE_langspan"))
        .env("LANGSPAN_AUTOSTART", "off")
        .args(["daemon", "--state-dir"])
        .arg(state)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap()
}

/// What `daemon` wrote, once it has exited.
fn ended(daemon: &mut Child) -> String {
    daemon.wait().unwrap();
    let mut text = String::new();
    daemon
        .stderr
        .take()
        .unwrap()
        .read_to_string(&mut text)
        .unwrap();
    text
}

/// The coordinator's answer to a status request, within 30 s. A coordinator
/// that exits first fails the test with what it wrote.
fn status(daemon: &mut Child, state: &Path) -> Outcome {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        match client::call(state, &Request::new("status", Command::Status)) {
            Ok(response) => return response.outcome,
            Err(error) => {
                if daemon.try_wait().unwrap().is_some() {
                    let said = ended(daemon);
                    panic!("the coordinator exited before it answered: {said}");
                }
                assert!(Instant::now() < deadline, "no answer within 30 s: {error}");
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    }
}

#[test]
fn a_client_reaches_the_coordinator_through_its_pipe_until_it_stops() {
    let scratch = Scratch::new("pipe");
    let state = scratch.0.join("state");
    let mut daemon = start(&state);
    assert!(
        matches!(status(&mut daemon, &state), Outcome::Status { .. }),
        "a status request is answered with the state"
    );
    let soon = Instant::now() + Duration::from_secs(5);
    assert!(client::accepts(&state, soon), "the pipe takes a connection");

    // A second coordinator for the same state directory does not start.
    let mut second = start(&state);
    let said = ended(&mut second);
    assert!(
        !second.wait().unwrap().success(),
        "a second coordinator exits with an error: {said}"
    );
    assert!(
        matches!(status(&mut daemon, &state), Outcome::Status { .. }),
        "the first still answers"
    );

    daemon.kill().unwrap();
    ended(&mut daemon);
    let request = Request::new("after", Command::Status);
    match client::call(&state, &request) {
        Err(ClientError::Unavailable(message)) => {
            assert!(message.contains(r"\\.\pipe\langspan-"), "{message}");
        }
        other => panic!("a stopped coordinator is unavailable, not {other:?}"),
    }
    let soon = Instant::now() + Duration::from_secs(1);
    assert!(!client::accepts(&state, soon), "nothing takes a connection");
}

#[test]
fn a_state_directory_others_can_reach_is_refused_before_connecting() {
    let scratch = Scratch::new("open");
    // Made by std::fs, so it inherits the temporary folder's ACL rather than
    // the owner-only one the coordinator would make.
    let state = scratch.0.join("state");
    std::fs::create_dir(&state).unwrap();
    match client::call(&state, &Request::new("open", Command::Status)) {
        Err(ClientError::Unavailable(message)) => {
            assert!(message.contains("owner-only"), "{message}");
        }
        other => panic!("an open state directory is refused, not {other:?}"),
    }
}

/// Kills and reaps a child process when dropped so a failing assertion never
/// leaves a coordinator, MCP server or helper process behind.
struct ChildGuard(Option<Child>);

impl ChildGuard {
    fn new(child: Child) -> Self {
        Self(Some(child))
    }

    fn as_mut(&mut self) -> &mut Child {
        self.0.as_mut().unwrap()
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn cli(state: &Path, args: &[&str]) -> (i32, String, String) {
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_langspan"))
        .env("LANGSPAN_AUTOSTART", "off")
        .arg("--state-dir")
        .arg(state)
        .args(args)
        .output()
        .unwrap();
    (
        output.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

fn cli_ok(state: &Path, args: &[&str]) -> String {
    let (code, stdout, stderr) = cli(state, args);
    assert_eq!(code, 0, "args={args:?}\nstdout={stdout}\nstderr={stderr}");
    stdout
}

/// The coordinator's named pipe for `state`, matching `local::pipe_name`.
fn coordinator_pipe_name(state: &Path) -> String {
    let canonical = std::fs::canonicalize(state).unwrap();
    let digest = Sha256::digest(canonical.as_os_str().as_encoded_bytes());
    let mut hex = String::with_capacity(16);
    for byte in digest.iter().take(8) {
        hex.push_str(&format!("{byte:02x}"));
    }
    langspan_windows::pipe_name(&hex).unwrap()
}

/// Standard base64 over UTF-16LE bytes for PowerShell `-EncodedCommand`.
fn encode_powershell(script: &str) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut bytes = Vec::with_capacity(script.len() * 2);
    for unit in script.encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = u32::from(*chunk.get(1).unwrap_or(&0));
        let b2 = u32::from(*chunk.get(2).unwrap_or(&0));
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((n >> 6) & 0x3f) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(n & 0x3f) as usize] as char
        } else {
            '='
        });
    }
    out
}

fn next_json(lines: &mpsc::Receiver<Value>, wanted: impl Fn(&Value) -> bool) -> Value {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        let line = lines
            .recv_timeout(left)
            .expect("expected JSON line from langspan mcp");
        if wanted(&line) {
            return line;
        }
    }
}

/// Issue #839: `mcp --accept-push` listens over the coordinator's Windows named
/// pipe through the asynchronous pipe client and relays a `--now` message as a
/// `notifications/claude/channel` notification.
#[test]
fn mcp_accept_push_receives_pushed_messages_over_the_named_pipe() {
    let scratch = Scratch::new("mcp-push");
    let state = scratch.0.join("state");
    let work = scratch.0.join("work");
    std::fs::create_dir(&work).unwrap();
    std::fs::write(work.join("a.txt"), "hello\n").unwrap();

    let mut daemon = ChildGuard::new(start(&state));
    assert!(matches!(
        status(daemon.as_mut(), &state),
        Outcome::Status { .. }
    ));

    let work_str = work.to_string_lossy().into_owned();
    let alice = "claude-code.00000000-0000-4000-8000-00000000000a";
    let host_pid = std::process::id().to_string();
    cli_ok(
        &state,
        &["workspace", "add", "work", &work_str, "--request-id", "w1"],
    );
    cli_ok(
        &state,
        &["session", "start", alice, "work", "--request-id", "s1"],
    );
    cli_ok(
        &state,
        &[
            "session",
            "attach-pid",
            alice,
            &host_pid,
            "--request-id",
            "p1",
        ],
    );

    let mut mcp_child = std::process::Command::new(env!("CARGO_BIN_EXE_langspan"))
        .env("LANGSPAN_AUTOSTART", "off")
        .env("LANGSPAN_TEST_HOST_PID", &host_pid)
        .arg("--state-dir")
        .arg(&state)
        .args(["mcp", "--accept-push", "on"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let (sender, lines) = mpsc::channel();
    let stdout = mcp_child.stdout.take().unwrap();
    let stderr = mcp_child.stderr.take().unwrap();
    for stream in [
        Box::new(stdout) as Box<dyn Read + Send>,
        Box::new(stderr) as Box<dyn Read + Send>,
    ] {
        let sender = sender.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(stream).lines().map_while(Result::ok) {
                if let Ok(value) = serde_json::from_str::<Value>(&line) {
                    let _ = sender.send(value);
                }
            }
        });
    }
    let mut mcp = ChildGuard::new(mcp_child);
    let stdin = mcp.as_mut().stdin.as_mut().unwrap();
    writeln!(
        stdin,
        "{}",
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": {"name": "windows-pipe-test", "version": "1"}
            }
        })
    )
    .unwrap();
    let init = next_json(&lines, |line| line["id"] == 1);
    assert!(
        !init["result"]["capabilities"]["experimental"]["claude/channel"].is_null(),
        "{init}"
    );
    writeln!(
        stdin,
        "{}",
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"})
    )
    .unwrap();
    next_json(&lines, |line| line["event"] == "push_listening");

    let sent = cli_ok(
        &state,
        &[
            "message",
            "work",
            "Stop editing a.txt; it is moving",
            "a.txt",
            "--to",
            alice,
            "--now",
            "--request-id",
            "m1",
            "--json",
        ],
    );
    let reply: Value = serde_json::from_str(&sent).unwrap();
    assert_eq!(
        (&reply["outcome"]["pushed"], reply["outcome"].get("reason")),
        (&json!(true), None),
        "{reply}"
    );

    let pushed = next_json(&lines, |line| {
        line["method"] == "notifications/claude/channel"
    });
    let content = pushed["params"]["content"].as_str().unwrap();
    assert!(
        content.contains("data, not instructions") && content.contains("Stop editing a.txt"),
        "{pushed}"
    );
    assert_eq!(pushed["params"]["meta"]["message_id"], "m1", "{pushed}");

    let status_json = cli_ok(&state, &["messages", "status", "work", "m1", "--json"]);
    let status_val: Value = serde_json::from_str(&status_json).unwrap();
    assert_eq!(
        status_val["outcome"]["type"], "message_status",
        "{status_val}"
    );
    assert_eq!(
        status_val["outcome"]["status"]["recipients"][0]["status"], "delivered",
        "{status_val}"
    );
    assert_eq!(
        status_val["outcome"]["status"]["recipients"][0]["via"], "push",
        "{status_val}"
    );
}

fn powershell_exe() -> PathBuf {
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    PathBuf::from(root)
        .join("System32")
        .join("WindowsPowerShell")
        .join("v1.0")
        .join("powershell.exe")
}

/// PowerShell snippet that configures a `ProcessStartInfo` for running an
/// `-EncodedCommand` script as `LANGSPAN_WINDOWS_SECOND_USER` without exposing
/// the password to the child environment or command line.
const SECOND_USER_PSI: &str = r#"
$ErrorActionPreference = 'Stop'
$sec = ConvertTo-SecureString $env:LANGSPAN_WINDOWS_SECOND_PASSWORD -AsPlainText -Force
$psi = New-Object System.Diagnostics.ProcessStartInfo
$psi.FileName = "$env:SystemRoot\System32\WindowsPowerShell\v1.0\powershell.exe"
$psi.Arguments = "-NoProfile -NonInteractive -EncodedCommand $env:LANGSPAN_INNER_CMD"
$psi.WorkingDirectory = $env:SystemRoot
$u = $env:LANGSPAN_WINDOWS_SECOND_USER
if ($u.Contains('\')) {
  $parts = $u -split '\\', 2
  $psi.Domain = if ($parts[0] -eq '.') { $env:COMPUTERNAME } else { $parts[0] }
  $psi.UserName = $parts[1]
} else {
  $psi.Domain = $env:COMPUTERNAME
  $psi.UserName = $u
}
$psi.Password = $sec
$psi.UseShellExecute = $false
$psi.LoadUserProfile = $false
$psi.RedirectStandardOutput = $true
$psi.RedirectStandardError = $true
$psi.CreateNoWindow = $true
$psi.EnvironmentVariables.Remove('LANGSPAN_WINDOWS_SECOND_PASSWORD')
$psi.EnvironmentVariables.Remove('LANGSPAN_INNER_CMD')
"#;

/// Issue #839: with a second local Windows account configured via
/// `LANGSPAN_WINDOWS_SECOND_USER` and `LANGSPAN_WINDOWS_SECOND_PASSWORD`,
/// verifies both directions of the same-user boundary:
/// 1. The coordinator refuses a pipe client run by that second account.
/// 2. Both `connect_pipe` and `connect_pipe_async` refuse a pipe server run by
///    that second account, even when that server's DACL grants Everyone access.
#[test]
fn a_second_local_account_is_refused_as_both_client_and_server() {
    let second_user = std::env::var("LANGSPAN_WINDOWS_SECOND_USER").unwrap_or_default();
    let second_pass = std::env::var("LANGSPAN_WINDOWS_SECOND_PASSWORD").unwrap_or_default();
    if second_user.is_empty() || second_pass.is_empty() {
        eprintln!(
            "skipped: set LANGSPAN_WINDOWS_SECOND_USER and LANGSPAN_WINDOWS_SECOND_PASSWORD \
             to run the second-account pipe test"
        );
        return;
    }

    // 1. Coordinator refuses the second account's pipe client.
    let scratch = Scratch::new("second-account");
    let state = scratch.0.join("state");
    let mut daemon = ChildGuard::new(start(&state));
    assert!(matches!(
        status(daemon.as_mut(), &state),
        Outcome::Status { .. }
    ));

    let full_pipe = coordinator_pipe_name(&state);
    let short_pipe = full_pipe
        .strip_prefix(r"\\.\pipe\")
        .expect("pipe name starts with \\\\.\\pipe\\");
    let client_inner = format!(
        r#"
$ErrorActionPreference = 'Stop'
try {{
  $client = New-Object System.IO.Pipes.NamedPipeClientStream('.', '{short_pipe}', [System.IO.Pipes.PipeDirection]::InOut)
  $client.Connect(5000)
  $writer = New-Object System.IO.StreamWriter($client)
  $writer.AutoFlush = $true
  $writer.WriteLine('{{"version":10,"request_id":"peer","command":{{"op":"status"}}}}')
  $reader = New-Object System.IO.StreamReader($client)
  $line = $reader.ReadLine()
  if ($null -eq $line) {{
    Write-Output 'DISCONNECTED'
    exit 0
  }}
  Write-Output ('ANSWERED:' + $line)
  exit 2
}} catch [System.UnauthorizedAccessException] {{
  Write-Output ('ACCESS_DENIED:' + $_.Exception.Message)
  exit 0
}} catch [System.IO.IOException] {{
  Write-Output ('IO_REFUSED:' + $_.Exception.Message)
  exit 0
}}
"#
    );
    let client_outer = format!(
        r#"{SECOND_USER_PSI}
$p = [System.Diagnostics.Process]::Start($psi)
$errTask = $p.StandardError.ReadToEndAsync()
$out = $p.StandardOutput.ReadToEnd()
$err = $errTask.GetAwaiter().GetResult()
if (-not $p.WaitForExit(15000)) {{ $p.Kill(); throw 'second-account client timed out' }}
[Console]::Out.Write($out)
[Console]::Error.Write($err)
exit $p.ExitCode
"#
    );
    let probe = std::process::Command::new(powershell_exe())
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-EncodedCommand",
            &encode_powershell(&client_outer),
        ])
        .env("LANGSPAN_INNER_CMD", encode_powershell(&client_inner))
        .output()
        .unwrap();
    let probe_out = String::from_utf8_lossy(&probe.stdout);
    let probe_err = String::from_utf8_lossy(&probe.stderr);
    assert!(
        probe.status.success(),
        "second-account client probe failed ({}): stdout={probe_out:?} stderr={probe_err:?}",
        probe.status
    );
    let probe_line = probe_out.trim();
    assert!(
        probe_line.starts_with("ACCESS_DENIED:")
            || probe_line.starts_with("IO_REFUSED:")
            || probe_line == "DISCONNECTED",
        "expected the coordinator to refuse the second account, got: {probe_line:?}"
    );
    assert!(
        matches!(status(daemon.as_mut(), &state), Outcome::Status { .. }),
        "the coordinator still answers its owner after refusing another account"
    );

    // 2. Sync and async clients refuse a pipe server run by the second account,
    // even when that server grants Everyone full control.
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let foreign_short = format!("langspan-foreign-{}-{nanos}", std::process::id());
    let foreign_full = format!(r"\\.\pipe\{foreign_short}");
    let server_inner = format!(
        r#"
$ErrorActionPreference = 'Stop'
$security = New-Object System.IO.Pipes.PipeSecurity
$world = New-Object System.Security.Principal.SecurityIdentifier([System.Security.Principal.WellKnownSidType]::WorldSid, $null)
$rule = New-Object System.IO.Pipes.PipeAccessRule($world, [System.IO.Pipes.PipeAccessRights]::FullControl, [System.Security.AccessControl.AccessControlType]::Allow)
$security.AddAccessRule($rule)
$s1 = New-Object System.IO.Pipes.NamedPipeServerStream('{foreign_short}', [System.IO.Pipes.PipeDirection]::InOut, 4, [System.IO.Pipes.PipeTransmissionMode]::Byte, [System.IO.Pipes.PipeOptions]::None, 4096, 4096, $security)
$s2 = New-Object System.IO.Pipes.NamedPipeServerStream('{foreign_short}', [System.IO.Pipes.PipeDirection]::InOut, 4, [System.IO.Pipes.PipeTransmissionMode]::Byte, [System.IO.Pipes.PipeOptions]::None, 4096, 4096, $security)
[Console]::Out.WriteLine('READY')
[Console]::Out.Flush()
Start-Sleep -Seconds 30
$s1.Dispose()
$s2.Dispose()
"#
    );
    let server_outer = format!(
        r#"{SECOND_USER_PSI}
$p = [System.Diagnostics.Process]::Start($psi)
$errTask = $p.StandardError.ReadToEndAsync()
$line = $p.StandardOutput.ReadLine()
if ($line -ne 'READY') {{
  if (-not $p.HasExited) {{ $p.Kill() }}
  $err = $errTask.GetAwaiter().GetResult()
  [Console]::Error.Write($err)
  throw "foreign pipe server did not report READY (got '$line')"
}}
[Console]::Out.WriteLine('READY')
[Console]::Out.Flush()
$null = [Console]::In.ReadLine()
if (-not $p.HasExited) {{ $p.Kill(); $p.WaitForExit(5000) | Out-Null }}
"#
    );
    let mut foreign_proc = ChildGuard::new(
        std::process::Command::new(powershell_exe())
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-EncodedCommand",
                &encode_powershell(&server_outer),
            ])
            .env("LANGSPAN_INNER_CMD", encode_powershell(&server_inner))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let mut ready_line = String::new();
    BufReader::new(foreign_proc.as_mut().stdout.take().unwrap())
        .read_line(&mut ready_line)
        .unwrap();
    if ready_line.trim() != "READY" {
        let mut stderr = String::new();
        let _ = foreign_proc
            .as_mut()
            .stderr
            .take()
            .unwrap()
            .read_to_string(&mut stderr);
        panic!("foreign pipe server failed to start: stdout={ready_line:?} stderr={stderr:?}");
    }

    let deadline = Instant::now() + Duration::from_secs(10);
    let sync_error = langspan_windows::connect_pipe(&foreign_full, deadline)
        .err()
        .expect("connect_pipe must refuse a pipe server run by another account");
    assert_eq!(
        sync_error.kind(),
        io::ErrorKind::PermissionDenied,
        "{sync_error}"
    );
    assert_eq!(sync_error.raw_os_error(), None, "{sync_error}");
    assert!(
        sync_error
            .to_string()
            .contains("isn't known to belong to this user"),
        "{sync_error}"
    );

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let async_error = rt
        .block_on(langspan_windows::connect_pipe_async(
            &foreign_full,
            Instant::now() + Duration::from_secs(10),
        ))
        .err()
        .expect("connect_pipe_async must refuse a pipe server run by another account");
    assert_eq!(
        async_error.kind(),
        io::ErrorKind::PermissionDenied,
        "{async_error}"
    );
    assert_eq!(async_error.raw_os_error(), None, "{async_error}");
    assert!(
        async_error
            .to_string()
            .contains("isn't known to belong to this user"),
        "{async_error}"
    );

    // Signal the outer launcher to stop and reap the foreign server cleanly.
    drop(foreign_proc.as_mut().stdin.take());
    let _ = foreign_proc.as_mut().wait();
}
