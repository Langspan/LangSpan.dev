use super::attribution::Reading;
use super::commit::MAX_DIFF_BYTES;
use super::commit_mine::{
    changed_files, checkout_paths, git_bounded, git_in, no_operation_under_way, plan, stage,
};
use super::journal::entries_and_unread;
use super::status_mine::{current_head, private_name};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

const COMMAND_LIMIT: Duration = Duration::from_secs(30 * 60);

struct Stop {
    #[cfg(unix)]
    signals: crate::process::exit_signals::ExitSignals,
}

impl Stop {
    fn install() -> Result<Self, crate::Error> {
        #[cfg(unix)]
        {
            return Ok(Self {
                signals: crate::process::exit_signals::ExitSignals::install().map_err(|error| {
                    crate::Error::from(format!("cannot handle termination: {error}"))
                })?,
            });
        }
        #[cfg(not(unix))]
        Ok(Self {})
    }

    fn requested(&self) -> bool {
        #[cfg(unix)]
        {
            self.signals.requested()
        }
        #[cfg(not(unix))]
        {
            let _ = self;
            false
        }
    }

    fn code(&self) -> u8 {
        #[cfg(unix)]
        {
            let signal = self.signals.signal().unwrap_or(signal_hook::consts::SIGINT);
            u8::try_from(128u32.saturating_add(u32::try_from(signal).unwrap_or(0))).unwrap_or(1)
        }
        #[cfg(not(unix))]
        {
            let _ = self;
            1
        }
    }
}

enum Waited {
    Exited(std::process::ExitStatus),
    Interrupted,
}

struct Scratch {
    index: PathBuf,
    tree: Option<PathBuf>,
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.index);
        if let Some(tree) = &self.tree {
            let _ = std::fs::remove_dir_all(tree);
        }
    }
}

pub fn check_mine(
    state_dir: &Path,
    root: &Path,
    session_id: &str,
    command: &[String],
) -> Result<u8, crate::Error> {
    if command.is_empty() {
        return Err(
            "a command is required: langspan check --mine [--session ID] [--root DIR] -- COMMAND..."
                .into(),
        );
    }
    let stop = Stop::install()?;
    let deadline = Instant::now() + Duration::from_secs(60);
    let (root, git_dir) = checkout_paths(root, deadline)?;
    no_operation_under_way(&git_dir)?;
    let head = current_head(&root, deadline).map_err(|_| {
        crate::Error::from("this repository has no commit yet; make the first commit directly")
    })?;
    let (entries, _) = entries_and_unread(state_dir, &root);
    let named = BTreeSet::new();
    let files = changed_files(&root, &head, &named, deadline)?;
    let planned = plan(
        session_id,
        &root,
        files,
        &entries,
        Reading {
            head: Some(&head),
            deadline,
            made: None,
            named: None,
            versions: Some(state_dir),
        },
    );
    let name = private_name();
    let tree = scratch_tree(&name);
    let mut scratch = Scratch {
        index: git_dir.join(format!("{name}.index")),
        tree: None,
    };
    materialize(
        &root,
        &git_dir,
        &head,
        &planned.staged,
        &mut scratch,
        &tree,
        deadline,
    )?;
    run_in(&tree, command, &stop)
}

fn materialize(
    root: &Path,
    git_dir: &Path,
    head: &str,
    staged: &[(super::commit_diff::FileDiff, super::commit_mine::Choice)],
    scratch: &mut Scratch,
    tree: &Path,
    deadline: Instant,
) -> Result<(), crate::Error> {
    git_in(root, &["read-tree", head], Some(&scratch.index), deadline)?;
    stage(root, git_dir, staged, Some(&scratch.index), deadline)?;
    create_private(tree)?;
    scratch.tree = Some(tree.to_path_buf());
    let prefix = checkout_prefix(tree)?;
    git_bounded(
        root,
        &[
            "-c",
            "core.safecrlf=false",
            "checkout-index",
            "--all",
            prefix.as_str(),
        ],
        Some(&scratch.index),
        deadline,
        MAX_DIFF_BYTES,
    )?;
    let _ = std::fs::remove_file(&scratch.index);
    Ok(())
}

fn scratch_tree(name: &str) -> PathBuf {
    match crate::text::test_setting::var_os("LANGSPAN_TEST_CHECK_MINE_TREE") {
        Some(path) if !path.is_empty() => PathBuf::from(path),
        _ => std::env::temp_dir().join(name),
    }
}

fn create_private(path: &Path) -> Result<(), crate::Error> {
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder
        .create(path)
        .map_err(|error| format!("cannot create a temporary tree: {error}"))?;
    Ok(())
}

fn checkout_prefix(dir: &Path) -> Result<String, crate::Error> {
    let text = dir.to_str().ok_or("temporary directory is not UTF-8")?;
    let sep = std::path::MAIN_SEPARATOR;
    if text.ends_with(sep) {
        Ok(format!("--prefix={text}"))
    } else {
        Ok(format!("--prefix={text}{sep}"))
    }
}

fn run_in(tree: &Path, command: &[String], stop: &Stop) -> Result<u8, crate::Error> {
    let (program, args) = command.split_first().ok_or(
        "a command is required: langspan check --mine [--session ID] [--root DIR] -- COMMAND...",
    )?;
    if stop.requested() {
        return Ok(stop.code());
    }
    let (mut child, group) =
        crate::process::group::GroupCommand::configured(Path::new(program), |child_cmd| {
            child_cmd
                .args(args)
                .current_dir(tree)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::inherit())
                .stderr(std::process::Stdio::inherit())
                .env_remove("GIT_DIR")
                .env_remove("GIT_WORK_TREE")
                .env_remove("GIT_INDEX_FILE");
        })
        .spawn()
        .map_err(|error| format!("cannot run {program}: {error}"))?;
    wait_for(&mut child, &group, Instant::now(), COMMAND_LIMIT, stop)
}

fn wait_for(
    child: &mut std::process::Child,
    group: &crate::process::group::ProcessGroup,
    started: Instant,
    limit: Duration,
    stop: &Stop,
) -> Result<u8, crate::Error> {
    let deadline = started + limit;
    let status = crate::process::bounded::poll_until(deadline, Duration::from_millis(20), || {
        if stop.requested() {
            return Ok(Some(Waited::Interrupted));
        }
        Ok(child.try_wait()?.map(Waited::Exited))
    })
    .map_err(|error| format!("cannot wait for the command: {error}"))?;
    match status {
        Some(Waited::Interrupted) | None if stop.requested() => {
            end_group(child, group);
            Ok(stop.code())
        }
        Some(Waited::Exited(status)) => {
            end_group(child, group);
            Ok(command_code(status))
        }
        Some(Waited::Interrupted) | None => {
            end_group(child, group);
            Err("the command did not finish within 30 minutes".into())
        }
    }
}

fn end_group(child: &mut std::process::Child, group: &crate::process::group::ProcessGroup) {
    let _ = group.kill();
    let _ = child.wait();
}

fn command_code(status: std::process::ExitStatus) -> u8 {
    if let Some(code) = status.code() {
        return u8::try_from(code).unwrap_or(1);
    }
    signaled(status)
}

#[cfg(unix)]
fn signaled(status: std::process::ExitStatus) -> u8 {
    let signal = std::os::unix::process::ExitStatusExt::signal(&status).unwrap_or(0);
    u8::try_from(128u32.saturating_add(u32::try_from(signal).unwrap_or(0))).unwrap_or(1)
}

#[cfg(not(unix))]
fn signaled(_status: std::process::ExitStatus) -> u8 {
    1
}
