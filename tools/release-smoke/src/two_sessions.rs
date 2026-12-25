use crate::packaged::{QUICK, READY, SLOW, private_dir, write};
use crate::proc::{self, Background};
use std::fs;
use std::path::Path;
use std::process::Command;

const FILE: &str = "src/session.rs";

pub struct Seen {
    pub first: String,
    pub second: String,
    pub afterwards: String,
    pub left: Vec<String>,
}

pub fn verdict(seen: &Seen) -> Result<String, String> {
    let admitted = |answer: &str| answer.contains(r#""coverage":"admitted""#);
    let failure = if !admitted(&seen.first) {
        "the first session's edit was not admitted"
    } else if !seen.second.contains(r#""permissionDecision":"deny""#) {
        "the second session's edit of the held file was not refused"
    } else if !seen.second.contains("LangSpan coordination conflict") {
        "the refusal came without the conflict notice"
    } else if !admitted(&seen.afterwards) {
        "the second session's edit was not admitted once the first was done"
    } else if !seen.left.is_empty() {
        "something was left behind"
    } else {
        return Ok("refused while the first session held the file, admitted afterwards".into());
    };
    let Seen {
        first,
        second,
        afterwards,
        left,
    } = seen;
    Err(format!(
        "{failure}:\n1. {first}\n2. {second}\n3. {afterwards}\nleft behind: {left:?}"
    ))
}

pub fn run(dir: &Path, command: impl Fn(&Path) -> Command) -> Result<Seen, String> {
    let (state, work) = (dir.join("state"), dir.join("work"));
    private_dir(dir)?;
    private_dir(&state)?;
    fs::create_dir_all(work.join("src")).map_err(|error| error.to_string())?;
    let rest = "\n".repeat(20) + "ten\n";
    write(&work.join(FILE), &format!("one{rest}"))?;
    let mut init = Command::new("git");
    proc::run(init.args(["init", "--quiet"]).arg(&work), QUICK)?.require_success()?;
    let langspan = || {
        let mut langspan = command(&work);
        langspan
            .env("LANGSPAN_STATE_DIR", &state)
            .env("LANGSPAN_AUTOSTART", "off");
        langspan
    };
    let mut coordinator = Background::start(
        langspan().arg("daemon").arg("--state-dir").arg(&state),
        READY,
        SLOW,
    )?;
    let call = |session: &str, phase: &str, id: &str, old: &str, new: &str| {
        let event = dir.join("event.json");
        write(
            &event,
            &format!(
                r#"{{"session_id":"{session}","transcript_path":"/dev/null","cwd":"{0}","permission_mode":"default","hook_event_name":"{phase}","tool_name":"Edit","tool_input":{{"file_path":"{0}/{FILE}","old_string":"{old}","new_string":"{new}","replace_all":false}},"tool_use_id":"{id}"}}"#,
                work.display()
            ),
        )?;
        let mut hook = langspan();
        hook.args(["hook", "claude-code"])
            .args(["--budget-ms", "4000"]);
        let event = fs::File::open(&event).map_err(|error| error.to_string())?;
        let ran = proc::run_with(&mut hook, event.into(), QUICK)?;
        ran.require_success()?;
        Ok::<_, String>(ran.text())
    };
    let first = call("alice", "PreToolUse", "a1", "one", "two")?;
    let second = call("bob", "PreToolUse", "b1", "one", "three")?;
    write(&work.join(FILE), &format!("two{rest}"))?;
    call("alice", "PostToolUse", "a1", "one", "two")?;
    let afterwards = call("bob", "PreToolUse", "b2", "ten", "eleven")?;
    coordinator.stop(QUICK)?;
    let mut left = running(&state)?;
    fs::remove_dir_all(dir).map_err(|error| error.to_string())?;
    left.extend(dir.exists().then(|| dir.display().to_string()));
    Ok(Seen {
        first,
        second,
        afterwards,
        left,
    })
}

pub(crate) fn running(state: &Path) -> Result<Vec<String>, String> {
    let mut ps = Command::new("ps");
    let listed = proc::run(ps.args(["-ax", "-o", "pid=,command="]), QUICK)?;
    listed.require_success()?;
    let state = state.to_string_lossy();
    Ok(listed
        .stdout
        .lines()
        .filter(|line| line.contains(&*state))
        .map(str::to_owned)
        .collect())
}
