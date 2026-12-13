use super::{Host, Joins, Lead};
use crate::tmux;
use langspan_core::CLAUDE_CODE_HOST;
use std::path::Path;

pub(super) static GROK: Host = Host {
    id: "grok",
    records_as: CLAUDE_CODE_HOST,
    binary: "grok",
    member_prefix: "grok-",
    session_prefix: "claude-code.",
    verified_versions: &[],
    joins: Joins::AtLaunch,
    preflight: |binary, state, _, _, env, _| {
        let program = tmux::resolve_program(binary, env.tmux.path.as_deref());
        if program.is_some() {
            grok_hooks(state, env.home.as_deref())?;
        }
        Ok(program)
    },
    argv: |program, _, _| vec![program.into()],
    lead: Lead {
        argv: &[],
        notice: "LangSpan can't remove a Grok Build lead's edit and shell tools: no Grok setting that removes them is verified. LangSpan's hooks refuse the lead's edits and named shell writes of files the repository keeps, naming a worker to hand them to; other shell commands can still change files.",
    },
};

fn grok_hooks(state: &Path, home: Option<&Path>) -> Result<(), crate::Error> {
    use crate::install::{self, Vendor, grok, user_install::detect};

    let home = detect::UserHome::new(home.map(Path::to_owned))?;
    let dir = grok::home(&home.home, home.env_path("GROK_HOME"));
    let file = dir.as_deref().map(grok::hooks_path);
    let settings = match &file {
        Some(file) => install::read(file)?.unwrap_or_default(),
        None => serde_json::Value::Null,
    };
    let ours = |entry: &serde_json::Value| {
        grok::registration(entry).is_some_and(|hook| {
            install::same_directory(&hook.state_dir, state)
                && hook
                    .executable
                    .metadata()
                    .is_ok_and(|m| crate::fs::local::is_executable(&m))
        })
    };
    if file.is_some()
        && install::missing_events(Vendor::ClaudeCode, &settings, ours)
            .into_iter()
            .all(|event| !grok::supports_event(event))
    {
        return Ok(());
    }
    let install = detect::install_command(Vendor::ClaudeCode, &home, state);
    Err(match file {
        Some(file) => format!("Grok Build's native LangSpan hooks in {} don't send every supported event to this coordinator, so a Grok agent would not be coordinated in a swarm. Run `{install}` first.", file.display()),
        None => format!("Grok Build's home (~/.grok or GROK_HOME) is missing, so LangSpan has not installed its native Grok hooks. Start `grok` once, then run `{install}`."),
    }
    .into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grok_needs_its_native_hook_file_for_this_coordinator() {
        use crate::install::{Presence, UserRegistration, grok};
        let home = std::env::temp_dir().join(format!("ls-grok-hooks-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let state = home.join("state");
        std::fs::create_dir_all(&state).unwrap();
        let fix = "langspan install --hosts claude-code --apply";
        let refused = grok_hooks(&state, Some(&home)).unwrap_err().to_string();
        assert!(
            refused.contains(fix) && refused.contains(".grok"),
            "{refused}"
        );
        let file = grok::hooks_path(&home.join(".grok"));
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        let refused = grok_hooks(&state, Some(&home)).unwrap_err().to_string();
        assert!(
            refused.contains(fix) && refused.contains(&file.display().to_string()),
            "{refused}"
        );
        let registration = |state_dir: &Path| UserRegistration {
            executable: std::env::current_exe().unwrap(),
            state_dir: state_dir.to_owned(),
            share_prompt: true,
            presence: Presence::default(),
            outline_reads: false,
            usage: false,
        };
        let write = |state_dir: &Path| {
            let hooks = grok::plan(None, Some(&registration(state_dir))).unwrap();
            std::fs::write(&file, serde_json::to_vec(&hooks).unwrap()).unwrap();
            hooks
        };
        write(&home.join("elsewhere"));
        assert!(grok_hooks(&state, Some(&home)).is_err());
        let mut hooks = write(&state);
        grok_hooks(&state, Some(&home)).unwrap();
        hooks
            .get_mut("hooks")
            .and_then(serde_json::Value::as_object_mut)
            .unwrap()
            .retain(|event, _| event == "SessionStart");
        std::fs::write(&file, serde_json::to_vec(&hooks).unwrap()).unwrap();
        let refused = grok_hooks(&state, Some(&home)).unwrap_err().to_string();
        assert!(refused.contains(fix), "{refused}");
        std::fs::remove_dir_all(home).unwrap();
    }
}
