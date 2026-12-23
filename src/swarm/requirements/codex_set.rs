//! The exact set of Codex hooks a person is shown and says yes to.
use super::codex::{Hook, hooks_in, recorded};
use crate::ids::sha256;
use crate::install::{self, Vendor, user_install::detect};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const PROMPTS_OFF: &str = "--prompt-summary off";
const SHOWN: &str = "the files you name, look at and change, with line numbers and names from the code, which edits were refused, the results of checks, and the start of a shell command that changed a file. They send what they see to their own model provider.";
const SAVED: &str = "All of that is saved on this computer, and for up to a week copies of files being changed, so that LangSpan can tell whose lines are whose. Secrets it recognizes are removed from prompt lines and commands, not from the file copies. LangSpan sends nothing to another computer unless you turn that on.";
const CAN_DO: &str = "They can make an edit wait or refuse it while another agent changes the same code, hold a commit that would take another agent's work, and stop a push that should go through landing. When Codex stops, they run the automatic check, if you turned one on.";
const SANDBOX: &str = "They run outside Codex's sandbox: like any program you start yourself, they can reach all your files, not only the ones Codex may change.";

/// The hooks one yes covers: this program's own, for one state directory, in
/// the person's Codex hooks file. A project's hooks are never in it, as a
/// repository can bring those.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HookSet {
    pub(crate) home: Option<PathBuf>,
    pub(super) config_dir: PathBuf,
    pub(super) file: PathBuf,
    pub(super) executable: PathBuf,
    pub(crate) state_dir: PathBuf,
    pub(super) hooks: Vec<Hook>,
    command: String,
}

impl HookSet {
    pub(crate) fn of(
        settings: &Value,
        home: &detect::UserHome,
        executable: &Path,
        state_dir: &Path,
    ) -> Option<Self> {
        let files = home.files(Vendor::Codex);
        let set = Self {
            home: home.explicit().then(|| home.home.clone()),
            config_dir: files.config_dir,
            file: files.hooks,
            executable: executable.to_owned(),
            state_dir: state_dir.to_owned(),
            hooks: Vec::new(),
            command: format!(
                "langspan setup --hosts codex --yes{}",
                detect::scope(home, state_dir)
            ),
        };
        let set = Self::from(settings, set);
        (!set.hooks.is_empty()).then_some(set)
    }

    fn from(settings: &Value, mut set: Self) -> Self {
        set.hooks = hooks_in(settings, |hook| own(hook, &set.executable, &set.state_dir));
        set
    }

    pub(crate) fn unreviewed(&self) -> bool {
        let file = install::resolved(&self.file);
        let recorded = recorded(&self.config_dir.join("config.toml")).unwrap_or_default();
        self.hooks.iter().any(|hook| {
            recorded.get(&format!("{}:{}", file.display(), hook.suffix)) != Some(&hook.hash)
        })
    }

    pub(crate) fn reread(&self) -> Result<Option<Self>, crate::Error> {
        let settings = install::read(&self.file)?.unwrap_or_default();
        let now = Self::from(&settings, self.clone());
        Ok((now != *self).then_some(now))
    }

    pub(crate) fn digest(&self) -> String {
        let mut parts: Vec<&str> = self.hooks.iter().map(|hook| hook.hash.as_str()).collect();
        parts.sort_unstable();
        let named = json!([install::resolved(&self.file).to_string_lossy(), parts]);
        let mut hex = sha256::hex(&sha256::digest(named.to_string().as_bytes()));
        hex.truncate(16);
        hex
    }

    pub(crate) fn describe(&self) -> String {
        let count = self.hooks.len();
        let shares = !(self.hooks.iter()).all(|hook| hook.command.contains(PROMPTS_OFF));
        let prompts = match shares {
            true => "one short line of each prompt, ",
            false => "",
        };
        let mut text = format!(
            "Codex hasn't approved LangSpan's hooks yet. These {count} hooks run LangSpan while Codex works:\n\n- They read your prompts, edits, commands and what the commands print.\n- The other agents in the same repository are shown {prompts}{SHOWN}\n- {SAVED}\n- {CAN_DO}\n- {SANDBOX}\n\nYour other hooks stay as they are.\n\nIn {}:",
            plain(&self.file.to_string_lossy())
        );
        let mut commands: BTreeMap<&str, Vec<String>> = BTreeMap::new();
        for hook in &self.hooks {
            let on = (hook.matcher.as_deref()).map_or(String::new(), |m| format!(" on {m}"));
            let line = format!("{}{on}, {}", hook.event, hook.settings.join(", "));
            commands.entry(&hook.command).or_default().push(line);
        }
        for (command, events) in commands {
            for event in events {
                text.push_str(&format!("\n  {}", plain(&event)));
            }
            text.push_str(&format!("\n    run: {}", plain(command)));
        }
        text.push_str(&format!("\nThis set: {}", self.digest()));
        text
    }

    pub(crate) fn command(&self) -> String {
        format!("{} --trust-codex-hooks {}", self.command, self.digest())
    }

    pub(crate) fn how_to_read(&self) -> String {
        format!(
            "Run `{}` to read what it adds and what its hooks do; then approve them.",
            self.command.replace(" --yes", "")
        )
    }

    pub(crate) fn how_to_approve(&self) -> String {
        format!(
            "To approve exactly these hooks, run:\n  {}\nOr open Codex and review them with /hooks.",
            self.command()
        )
    }
}

pub(crate) fn plain(text: &str) -> String {
    text.chars()
        .flat_map(|ch| match ch {
            '\\' | '\'' | '"' => vec![ch],
            _ => ch.escape_debug().collect(),
        })
        .collect()
}

pub(super) fn own(hook: &Value, executable: &Path, state_dir: &Path) -> bool {
    install::parse_user_hook(Vendor::Codex, hook).is_some_and(|found| {
        install::same_directory(&found.executable, executable)
            && install::same_directory(&found.state_dir, state_dir)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hook(executable: &str, state_dir: &str) -> Value {
        let registration = install::UserRegistration {
            executable: executable.into(),
            state_dir: state_dir.into(),
            share_prompt: true,
            presence: Default::default(),
            outline_reads: false,
            usage: false,
        };
        json!({"type": "command", "command": registration.command_for(Vendor::Codex)})
    }

    fn set(hooks: Value) -> Option<HookSet> {
        let settings = json!({"hooks": {"PreToolUse": [{"matcher": "Bash", "hooks": hooks}]}});
        let home = detect::UserHome::new(Some("/nowhere".into())).unwrap();
        HookSet::of(
            &settings,
            &home,
            Path::new("/bin/ls-a"),
            Path::new("/state-a"),
        )
    }

    #[test]
    fn a_set_holds_only_this_programs_hooks_for_this_state_directory() {
        let ours = hook("/bin/ls-a", "/state-a");
        let program = hook("/bin/ls-b", "/state-a");
        let state = hook("/bin/ls-a", "/state-b");
        let theirs = json!({"type": "command", "command": "python3 mine.py"});
        assert!(install::is_user_managed_for(Vendor::Codex, &program));
        let found = set(json!([program, ours, state, theirs])).unwrap();
        assert_eq!(found.hooks.len(), 1);
        assert_eq!(found.hooks[0].command, ours["command"]);
        assert_eq!(found.hooks[0].suffix, "pre_tool_use:0:1");
        assert_eq!(set(json!([program, state, theirs])), None);
    }

    #[test]
    fn the_digest_follows_every_part_that_codex_reviews() {
        let ours = hook("/bin/ls-a", "/state-a");
        let digest = set(json!([ours])).unwrap().digest();
        assert_eq!(set(json!([ours])).unwrap().digest(), digest);
        let mut slower = ours.clone();
        slower["timeout"] = 30.into();
        assert_ne!(set(json!([slower])).unwrap().digest(), digest);
        assert_ne!(set(json!([ours, ours])).unwrap().digest(), digest);
        let shown = set(json!([ours])).unwrap().describe();
        assert!(
            shown.contains("PreToolUse on Bash, time limit 600 s"),
            "{shown}"
        );
        let mut extra = ours.clone();
        extra["statusMessage"] = "hello".into();
        let extra = set(json!([extra])).unwrap().describe();
        assert!(extra.contains("statusMessage \"hello\""), "{extra}");
        assert!(shown.contains(ours["command"].as_str().unwrap()), "{shown}");
        assert!(shown.ends_with(&digest), "{shown}");
    }

    #[test]
    fn control_characters_in_a_hook_are_shown_and_not_sent_to_the_terminal() {
        assert_eq!(plain("a\u{1b}[2J\n'b'"), "a\\u{1b}[2J\\n'b'");
    }
}
