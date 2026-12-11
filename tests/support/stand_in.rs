use std::ffi::OsString;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::Command;

pub const ROLE: &str = "LANGSPAN_STAND_IN";

pub const FIXTURE: &str = "stand_in";

fn harness() -> Vec<String> {
    [
        "--ignored",
        "--exact",
        FIXTURE,
        "--nocapture",
        "--test-threads=1",
        "-q",
        "--",
    ]
    .map(str::to_owned)
    .to_vec()
}

pub fn script(role: &str, env: &[(&str, &str)]) -> String {
    let quote = langspan::install::quote;
    let mut text = String::from("#!/bin/sh\n");
    for (key, value) in env.iter().chain([(ROLE, role)].iter()) {
        text.push_str(&format!("{key}={}\nexport {key}\n", quote(value)));
    }
    let exe = std::env::current_exe().unwrap();
    let mut line = vec![quote(exe.to_str().unwrap())];
    line.extend(harness().iter().map(|arg| quote(arg)));
    text.push_str(&format!(
        "exec {} \"$@\" 3>&1 1>/dev/null\n",
        line.join(" ")
    ));
    text
}

pub fn session(role: &str, command: &Command, clear_env: bool) -> Command {
    let mut outer = Command::new(std::env::current_exe().unwrap());
    if clear_env {
        outer.env_clear();
    }
    for (key, value) in command.get_envs() {
        match value {
            Some(value) => outer.env(key, value),
            None => outer.env_remove(key),
        };
    }
    if let Some(directory) = command.get_current_dir() {
        outer.current_dir(directory);
    }
    outer
        .env(ROLE, role)
        .args(harness())
        .arg(command.get_program())
        .args(command.get_args());
    outer
}

pub fn output() -> std::fs::File {
    std::fs::OpenOptions::new()
        .append(true)
        .open("/dev/fd/3")
        .expect("the stand-in's protocol descriptor")
}

pub fn serve(fake: impl FnOnce(&str, Vec<String>) -> i32) {
    let Ok(role) = std::env::var(ROLE) else {
        return;
    };
    let args: Vec<OsString> = std::env::args_os()
        .skip_while(|arg| arg != "--")
        .skip(1)
        .collect();
    let code = match role.as_str() {
        "session" | "session-quiet" | "session-background" => lead(&role, &args),
        _ => fake(
            &role,
            args.into_iter()
                .map(|arg| arg.into_string().unwrap())
                .collect(),
        ),
    };
    std::process::exit(code)
}

fn lead(role: &str, args: &[OsString]) -> i32 {
    rustix::process::setsid().unwrap();
    rustix::process::ioctl_tiocsctty(std::io::stdin()).unwrap();
    if role != "session-quiet" {
        rustix::stdio::dup2_stdout(std::io::stdin()).unwrap();
    }
    let (program, rest) = args.split_first().expect("a program to lead");
    let mut command = Command::new(program);
    command.args(rest).env_remove(ROLE);
    if role == "session-background" {
        let status = command.process_group(0).status().unwrap();
        return status.code().unwrap_or(1);
    }
    let error = command.exec();
    panic!("exec {}: {error}", Path::new(program).display())
}
