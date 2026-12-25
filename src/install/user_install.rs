//! User-level installation: where each host keeps its user configuration,
//! and LangSpan's MCP server entry in it.
//!
//! Hooks reuse the planning in `install`. The MCP entry is recognized by its
//! generated command and arguments in JSON (Claude Code's `~/.claude.json`, whose
//! tolerance of unknown keys is not documented, and Antigravity's MCP file)
//! and by marker comments around a LangSpan-owned table in TOML (Codex's `config.toml`). Any other
//! entry named `langspan` belongs to the user: install refuses rather than
//! replace it, and uninstall leaves it alone.

pub mod detect;
pub(crate) mod own_folders;

use crate::hosts::vendor::Vendor;
use serde_json::{Map, Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
};

pub const SERVER_NAME: &str = "langspan";
const TOML_BEGIN: &str = "# langspan-managed:mcp:v1 begin";
const TOML_END: &str = "# langspan-managed:mcp:v1 end";
const TOML_NOTE: &str = "# Written by `langspan install`; `langspan uninstall` removes this table.";

/// The files one host reads for its user-level hooks and MCP servers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostFiles {
    /// The directory whose existence means the host is in use.
    pub config_dir: PathBuf,
    pub hooks: PathBuf,
    pub mcp: PathBuf,
}

/// Locate a host's user files under `home`. `override_dir` is the host's own
/// relocation variable (`CLAUDE_CONFIG_DIR`, `CODEX_HOME`) when the caller
/// honors it; each host documents that it moves every user file.
pub fn host_files(vendor: Vendor, home: &Path, override_dir: Option<PathBuf>) -> HostFiles {
    match vendor {
        Vendor::ClaudeCode => {
            let (config_dir, mcp) = match override_dir {
                Some(dir) => (dir.clone(), dir.join(".claude.json")),
                None => (home.join(".claude"), home.join(".claude.json")),
            };
            HostFiles {
                hooks: config_dir.join("settings.json"),
                config_dir,
                mcp,
            }
        }
        Vendor::Codex => {
            let config_dir = override_dir.unwrap_or_else(|| home.join(".codex"));
            HostFiles {
                hooks: config_dir.join("hooks.json"),
                mcp: config_dir.join("config.toml"),
                config_dir,
            }
        }
        // <https://antigravity.google/docs/hooks/> and
        // <https://antigravity.google/docs/mcp/> ("Global"). Antigravity
        // documents no variable that relocates them.
        Vendor::Antigravity => {
            let config_dir = home.join(".gemini").join("config");
            HostFiles {
                hooks: config_dir.join("hooks.json"),
                mcp: config_dir.join("mcp_config.json"),
                config_dir,
            }
        }
    }
}

/// The `langspan mcp` server as a host launches it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpServer {
    pub executable: PathBuf,
    pub state_dir: PathBuf,
}

impl McpServer {
    pub fn args(&self) -> Vec<String> {
        self.args_naming(super::names_state_dir(&self.state_dir))
    }

    fn args_naming(&self, named: bool) -> Vec<String> {
        let mut args = vec!["mcp".into()];
        if named {
            args.extend([
                "--state-dir".into(),
                self.state_dir.to_string_lossy().into_owned(),
            ]);
        }
        args
    }

    /// The server `args` describe, if this or an earlier install wrote them.
    fn from_args(executable: PathBuf, args: &[String]) -> Option<(Self, bool)> {
        let args = match args {
            [rest @ .., option, on] if option == "--accept-push" && on == "on" => rest,
            _ => args,
        };
        let args = match args {
            [rest @ .., tools, hooked, option, host]
                if [tools, hooked, option] == ["--tools", "hooked", "--host"]
                    && Vendor::from_name(host).is_some() =>
            {
                rest
            }
            _ => args,
        };
        let (state_dir, args) = match args {
            [mcp, option, state_dir, rest @ ..] if mcp == "mcp" && option == "--state-dir" => {
                (Some(PathBuf::from(state_dir)), rest)
            }
            [mcp, rest @ ..] if mcp == "mcp" => (None, rest),
            _ => return None,
        };
        if !args.is_empty() {
            return None;
        }
        let named = state_dir.is_some();
        let server = Self {
            executable,
            state_dir: state_dir.or_else(super::unnamed_state_dir)?,
        };
        Some((server, named))
    }

    fn names_default(&self, named: bool) -> bool {
        named && !super::names_state_dir(&self.state_dir)
    }

    /// Claude Code's stdio entry, in the shape its documentation shows.
    pub fn claude_entry(&self) -> Value {
        json!({
            "type": "stdio",
            "command": self.executable.to_string_lossy(),
            "args": self.args(),
        })
    }

    /// Antigravity's stdio entry: `command` and `args`
    /// (<https://antigravity.google/docs/mcp/>).
    pub fn antigravity_entry(&self) -> Value {
        json!({
            "command": self.executable.to_string_lossy(),
            "args": self.args(),
        })
    }

    fn toml_args(&self, named: bool) -> String {
        let args: Vec<String> = self
            .args_naming(named)
            .iter()
            .map(|a| toml_string(a))
            .collect();
        format!("args = [{}]", args.join(", "))
    }

    fn toml_block(&self) -> String {
        format!(
            "{TOML_BEGIN}\n{TOML_NOTE}\n[mcp_servers.{SERVER_NAME}]\ncommand = {}\n{}\n{TOML_END}\n",
            toml_string(&self.executable.to_string_lossy()),
            self.toml_args(super::names_state_dir(&self.state_dir))
        )
    }
}

pub(crate) fn check_name(executable: &Path) -> Result<(), crate::Error> {
    if is_langspan_executable(&executable.to_string_lossy()) {
        return Ok(());
    }
    Err(format!(
        "the executable {} is not named `langspan`, so its entry could not be recognized later; install it under that name",
        executable.display()
    )
    .into())
}

/// An absolute path to a file named `langspan`.
fn is_langspan_executable(command: &str) -> bool {
    let path = Path::new(command);
    path.is_absolute() && path.file_name().is_some_and(|name| name == "langspan")
}

/// The server a Claude Code entry runs, if LangSpan writes it so: `type` stdio
/// (or absent), an absolute `langspan` executable and the generated arguments.
/// Other keys are the person's and change nothing about that.
pub fn parse_claude_entry(entry: &Value) -> Option<McpServer> {
    claude_entry_naming(entry).map(|(server, _)| server)
}

pub(crate) fn claude_entry_naming(entry: &Value) -> Option<(McpServer, bool)> {
    let entry = entry.as_object()?;
    if entry.get("type").is_some_and(|kind| kind != "stdio") {
        return None;
    }
    let command = entry.get("command")?.as_str()?;
    if !is_langspan_executable(command) {
        return None;
    }
    let args = entry
        .get("args")?
        .as_array()?
        .iter()
        .map(|arg| arg.as_str().map(str::to_owned))
        .collect::<Option<Vec<String>>>()?;
    McpServer::from_args(command.into(), &args)
}

/// Return an `mcpServers` configuration with LangSpan's server set
/// (install) or removed: Claude Code's `~/.claude.json`. Other servers and
/// every other key keep their place.
pub fn plan_claude(existing: Value, server: Option<&McpServer>) -> Result<Value, String> {
    plan_json(Vendor::ClaudeCode, existing, server)
}

/// The same for Antigravity's `mcp_config.json`, which holds only MCP
/// servers: a stdio entry is `command` and `args`
/// (<https://antigravity.google/docs/mcp/>). A file LangSpan creates holds
/// `{}` once its entry is removed.
pub fn plan_antigravity(
    existing: Option<Value>,
    server: Option<&McpServer>,
) -> Result<Value, String> {
    plan_json(
        Vendor::Antigravity,
        existing.unwrap_or_else(|| json!({})),
        server,
    )
}

fn plan_json(vendor: Vendor, existing: Value, server: Option<&McpServer>) -> Result<Value, String> {
    let Value::Object(mut config) = existing else {
        return Err("the MCP configuration must be a JSON object; nothing was changed".into());
    };
    let servers = match config.get_mut("mcpServers") {
        None => None,
        Some(Value::Object(servers)) => Some(servers),
        Some(_) => {
            return Err("`mcpServers` must be a JSON object; nothing was changed".into());
        }
    };
    let ours = servers
        .as_ref()
        .and_then(|servers| servers.get(SERVER_NAME))
        .map(|entry| parse_claude_entry(entry).is_some());
    match (server, ours) {
        (Some(_), Some(false)) => Err(format!(
            "`mcpServers.{SERVER_NAME}` exists and was not written by LangSpan; nothing was changed. Rename or remove that entry, then run this again"
        )),
        (Some(server), _) => {
            let entry = if vendor == Vendor::Antigravity {
                server.antigravity_entry()
            } else {
                server.claude_entry()
            };
            check_name(&server.executable).map_err(|e| e.to_string())?;
            let servers = config
                .entry("mcpServers")
                .or_insert_with(|| Value::Object(Map::new()))
                .as_object_mut()
                .ok_or("`mcpServers` must be a JSON object")?;
            let current = servers.entry(SERVER_NAME).or_insert_with(|| json!({}));
            if let (Some(current), Value::Object(ours)) = (current.as_object_mut(), entry) {
                current.extend(ours);
            }
            Ok(Value::Object(config))
        }
        (None, Some(true)) => {
            let servers = config
                .get_mut("mcpServers")
                .and_then(Value::as_object_mut)
                .ok_or("`mcpServers` must be a JSON object")?;
            servers.shift_remove(SERVER_NAME);
            if servers.is_empty() {
                config.shift_remove("mcpServers");
            }
            Ok(Value::Object(config))
        }
        (None, _) => Ok(Value::Object(config)),
    }
}

#[cfg(target_os = "macos")]
pub(crate) fn codex_read_only_profile(state: &Path) -> Result<String, crate::Error> {
    let permission = |dir: &Path| -> Result<String, crate::Error> {
        let socket = dir.join("daemon.sock");
        let key = toml_string(socket.to_str().ok_or("Codex needs a UTF-8 socket path")?);
        Ok(format!("{key} = \"allow\""))
    };
    let mut sockets = permission(&super::resolved(state))?;
    let client = permission(state)?;
    if client != sockets {
        sockets.push('\n');
        sockets.push_str(&client);
    }
    Ok(format!(
        r#"# Generated by LangSpan for codex -p langspan
default_permissions = "langspan"

[features]
network_proxy = true

[permissions.langspan]
extends = ":read-only"

[permissions.langspan.network]
enabled = true
domains = {{}}

[permissions.langspan.network.unix_sockets]
{sockets}
"#
    ))
}

fn toml_string(value: &str) -> String {
    let mut out = String::from("\"");
    for c in value.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if c.is_control() => out.push_str(&format!("\\u{:04X}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Parse one basic string in the form `toml_string` writes, returning it and
/// the rest of the line.
fn parse_toml_string(text: &str) -> Option<(String, &str)> {
    let mut chars = text.strip_prefix('"')?.char_indices();
    let mut out = String::new();
    while let Some((index, c)) = chars.next() {
        match c {
            '"' => return Some((out, &text[index + 2..])),
            '\\' => match chars.next()?.1 {
                '"' => out.push('"'),
                '\\' => out.push('\\'),
                'u' => {
                    let hex: String = (0..4)
                        .filter_map(|_| chars.next().map(|(_, c)| c))
                        .collect();
                    out.push(char::from_u32(u32::from_str_radix(&hex, 16).ok()?)?);
                }
                _ => return None,
            },
            c => out.push(c),
        }
    }
    None
}

/// Where LangSpan's block sits in a TOML file, by line index (end inclusive).
struct Block {
    begin: usize,
    end: usize,
}

fn normal(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_whitespace() && *c != '"' && *c != '\'')
        .collect()
}

fn toml_header(line: &str) -> Option<String> {
    if !line.starts_with('[') {
        return None;
    }
    let header = line.split('#').next().unwrap_or(line);
    Some(normal(
        header.trim_matches(|c| c == '[' || c == ']' || c == ' '),
    ))
}

fn names_ours(name: &str) -> bool {
    let prefix = format!("mcp_servers.{SERVER_NAME}");
    name == prefix || name.starts_with(&format!("{prefix}."))
}

const TOML_EDITED: &str = "LangSpan's block in config.toml was edited and is no longer recognized; nothing was changed. Remove the block by hand, then run this again";

fn first_appended_line(lines: &[&str], block: &Block) -> Result<usize, String> {
    let inner = block.begin + 1..block.end;
    let Some(header) = inner
        .clone()
        .find(|&i| toml_header(lines[i].trim()).is_some_and(|name| !names_ours(&name)))
    else {
        return Ok(block.end);
    };
    if (header..block.end).any(|i| toml_header(lines[i].trim()).is_some_and(|n| names_ours(&n))) {
        return Err(TOML_EDITED.into());
    }
    let mut start = header;
    while start > inner.start && {
        let line = lines[start - 1].trim();
        (line.is_empty() || line.starts_with('#')) && line != TOML_NOTE
    } {
        start -= 1;
    }
    Ok(start)
}

/// Find LangSpan's marked block and refuse a `mcp_servers.langspan` defined
/// anywhere else. The scan is line-oriented: a multi-line string that happens
/// to contain such a header causes a refusal, never a silent edit.
fn scan_toml(lines: &[&str]) -> Result<Option<Block>, String> {
    let mut block: Option<Block> = None;
    let mut open: Option<usize> = None;
    let mut table = String::new();
    for (index, raw) in lines.iter().enumerate() {
        let line = raw.trim();
        if line == TOML_BEGIN {
            if open.is_some() || block.is_some() {
                return Err("config.toml has more than one LangSpan block; nothing was changed. Remove the extra one by hand".into());
            }
            open = Some(index);
            table = format!("mcp_servers.{SERVER_NAME}");
            continue;
        }
        if line == TOML_END {
            let Some(begin) = open.take() else {
                return Err(
                    "config.toml has a LangSpan end marker without its start; nothing was changed"
                        .into(),
                );
            };
            block = Some(Block { begin, end: index });
            continue;
        }
        if let Some(name) = toml_header(line) {
            if open.is_none() && names_ours(&name) {
                return Err(format!(
                    "config.toml already has a `[mcp_servers.{SERVER_NAME}]` table that LangSpan did not write; nothing was changed. Rename or remove it, then run this again"
                ));
            }
            table = name;
            continue;
        }
        if open.is_some() || line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some((key, value)) = line.split_once('=') {
            let key = normal(key);
            let full = if table.is_empty() {
                key
            } else {
                format!("{table}.{key}")
            };
            if names_ours(&full) || (full == "mcp_servers" && value.contains(SERVER_NAME)) {
                return Err(format!(
                    "config.toml already defines `mcp_servers.{SERVER_NAME}` outside a LangSpan block; nothing was changed. Rename or remove it, then run this again"
                ));
            }
        }
    }
    if open.is_some() {
        return Err(
            "config.toml has a LangSpan start marker without its end; nothing was changed".into(),
        );
    }
    Ok(block)
}

/// The server in LangSpan's block of a Codex `config.toml`, if there is one.
pub fn parse_codex(text: &str) -> Result<Option<McpServer>, String> {
    let lines: Vec<&str> = text.lines().collect();
    let Some(block) = scan_toml(&lines)? else {
        return Ok(None);
    };
    let own = format!("mcp_servers.{SERVER_NAME}");
    let mut table = String::new();
    let mut command = None;
    let mut args = None;
    for line in &lines[block.begin..first_appended_line(&lines, &block)?] {
        if let Some(name) = toml_header(line.trim()) {
            table = name;
        } else if table != own {
            continue;
        } else if let Some(rest) = line.strip_prefix("command = ") {
            command = parse_toml_string(rest).map(|(value, _)| value);
        } else if let Some(rest) = line.strip_prefix("args = [") {
            let mut values = Vec::new();
            let mut rest = rest;
            while let Some((value, tail)) = parse_toml_string(rest) {
                values.push(value);
                rest = tail.trim_start_matches([',', ' ']);
            }
            args = Some(values);
        }
    }
    match command
        .zip(args)
        .and_then(|(command, args)| McpServer::from_args(command.into(), &args))
    {
        Some((server, _)) => Ok(Some(server)),
        None => Err(TOML_EDITED.into()),
    }
}

fn codex_args_line(text: &str) -> Option<&str> {
    let lines: Vec<&str> = text.lines().collect();
    let block = scan_toml(&lines).ok()??;
    let end = first_appended_line(&lines, &block).ok()?;
    let mut ours = lines.get(block.begin..end)?.iter();
    ours.find(|line| line.starts_with("args = [")).copied()
}

fn with_server(own: &[&str], server: &McpServer) -> String {
    let command = toml_string(&server.executable.to_string_lossy());
    let command = format!("command = {command}\n");
    let named = super::names_state_dir(&server.state_dir);
    let args = format!("{}\n", server.toml_args(named));
    let name = format!("mcp_servers.{SERVER_NAME}");
    let mut table = String::new();
    let mut out = String::new();
    for &line in own {
        table = toml_header(line.trim()).unwrap_or(table);
        out.push_str(match line {
            _ if table != name => line,
            _ if line.starts_with("command = ") => &command,
            _ if line.starts_with("args = [") => &args,
            _ => line,
        });
    }
    out
}

/// Return Codex's `config.toml` text with LangSpan's block set (install) or
/// removed. Every other line and key is kept byte for byte.
pub fn plan_codex(existing: Option<&str>, server: Option<&McpServer>) -> Result<String, String> {
    let text = existing.unwrap_or("");
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let trimmed: Vec<&str> = lines
        .iter()
        .map(|l| l.trim_end_matches(['\n', '\r']))
        .collect();
    let block = scan_toml(&trimmed)?;
    let (own, foreign) = match &block {
        Some(block) => {
            parse_codex(text)?;
            let start = first_appended_line(&trimmed, block)?;
            let part = |range| lines.get(range).unwrap_or_default();
            (part(block.begin..start), part(start..block.end).concat())
        }
        None => Default::default(),
    };
    match (block, server) {
        (Some(block), Some(server)) => Ok(format!(
            "{}{}{TOML_END}\n{foreign}{}",
            lines[..block.begin].concat(),
            with_server(own, server),
            lines[block.end + 1..].concat()
        )),
        (Some(block), None) => {
            let mut before = lines[..block.begin].concat();
            let rest = lines[block.end + 1..].concat();
            let drop_blank = before.ends_with("\n\n")
                && if foreign.is_empty() {
                    rest.is_empty()
                } else {
                    foreign.starts_with(['\n', '\r'])
                };
            if drop_blank {
                before.pop();
            }
            Ok(before + &foreign + &rest)
        }
        (None, Some(server)) => {
            let mut out = text.to_owned();
            if !out.is_empty() {
                if !out.ends_with('\n') {
                    out.push('\n');
                }
                out.push('\n');
            }
            out.push_str(&server.toml_block());
            Ok(out)
        }
        (None, None) => Ok(text.to_owned()),
    }
}

/// What a whole `uninstall` leaves (issue #292): the binary, and the state
/// directory unless `--purge` removes it.
pub(crate) struct Leftover {
    /// The state directory, when it exists.
    state_dir: Option<PathBuf>,
    purge: bool,
    script_program: Option<PathBuf>,
    folders: [PathBuf; 3],
    unfinished: Vec<PathBuf>,
}

fn listed(folders: &[PathBuf]) -> String {
    let all: Vec<_> = folders
        .iter()
        .map(|one| format!("  {}", one.display()))
        .collect();
    all.join("\n")
}

impl Leftover {
    /// Checked before anything is written. Only an uninstall of every host
    /// (no `--hosts`) names what is left, since the other hosts' hooks
    /// still use the binary and the state directory. `--purge` needs one,
    /// and removes only an empty directory or one a coordinator used.
    pub(crate) fn check(
        home: &Path,
        state_dir: &Path,
        purge: bool,
        install: bool,
        every_host: bool,
        unfinished: impl FnOnce() -> Vec<PathBuf>,
    ) -> Result<Option<Self>, crate::Error> {
        if purge && install {
            return Err("--purge is valid only for `uninstall`".into());
        }
        let whole = !install && every_host;
        if !whole && purge {
            return Err("--purge removes the state directory every host uses: run `langspan uninstall --purge` without --hosts".into());
        }
        if !whole {
            return Ok(None);
        }
        let state_dir = match std::fs::symlink_metadata(state_dir) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => return Err(format!("{}: {error}", state_dir.display()).into()),
            Ok(_) => Some(state_dir.to_path_buf()),
        };
        if purge && let Some(dir) = &state_dir {
            let ours = dir.is_dir()
                && !dir.is_symlink()
                && (dir.join("daemon.lock").is_file() || std::fs::read_dir(dir)?.next().is_none());
            if !ours {
                return Err(format!("{} is not a LangSpan state directory (it has no daemon.lock), so --purge changed nothing. Remove it yourself, or run uninstall without --purge", dir.display()).into());
            }
        }
        let unfinished = unfinished();
        if purge && !unfinished.is_empty() {
            return Err(format!(
                "Agents left work that is not on main in the folders below, so --purge changed nothing. Copy or delete it first, or run uninstall without --purge.\n{}",
                listed(&unfinished)
            )
            .into());
        }
        let script = home.join(".local/bin/langspan");
        let regular = std::fs::symlink_metadata(&script).is_ok_and(|meta| meta.is_file());
        Ok(Some(Self {
            state_dir,
            purge,
            script_program: (purge && regular).then_some(script),
            folders: FOLDERS.map(|name| home.join(name)),
            unfinished,
        }))
    }

    /// With `--purge`, removes the state directory and the install script's
    /// program once `apply`; without it, only the worker-commit grants. Returns
    /// how many removals there are and the lines to print: after `apply`,
    /// what is left and the commands that remove it.
    pub(crate) fn finish(
        &self,
        executable: &Path,
        apply: bool,
    ) -> Result<(usize, Vec<String>), crate::Error> {
        use crate::hosts::vendor::quote;
        let mut left = self.state_dir.as_deref();
        let mut lines = Vec::new();
        let purged = left.filter(|_| self.purge);
        for path in purged.into_iter().chain(self.script_program.as_deref()) {
            if !apply {
                lines.push(format!("{} would be removed.", path.display()));
                continue;
            }
            match path.is_dir() {
                true => std::fs::remove_dir_all(path),
                false => std::fs::remove_file(path),
            }
            .map_err(|error| format!("remove {}: {error}", path.display()))?;
            lines.push(format!("Removed {}.", path.display()));
        }
        let removing = lines.len();
        for folder in self.folders.iter().filter(|_| self.purge && apply) {
            let _ = std::fs::remove_dir(folder);
        }
        left = left.filter(|_| !self.purge);
        if apply && (left.is_some() || executable.exists()) {
            lines.push(match left {
                Some(_) => {
                    "Left in place: the langspan binary and its state directory. To remove them:"
                        .into()
                }
                None => "Left in place: the langspan binary. To remove it:".into(),
            });
            let is_of_npm = executable.ends_with("lib/node_modules/langspan/vendor/langspan");
            lines.push(match is_of_npm {
                true => "  npm uninstall -g langspan".into(),
                false => format!("  rm {}", quote(&executable.to_string_lossy())),
            });
            if self.unfinished.is_empty() {
                lines.extend(left.map(|dir| format!("  rm -r {}", quote(&dir.to_string_lossy()))));
            }
        }
        if !self.unfinished.is_empty() {
            lines.push(format!(
                "Agents left work that is not on main in:\n{}",
                listed(&self.unfinished)
            ));
        }
        Ok((removing, lines))
    }
}

/// Marks the `statusLine` LangSpan writes in Claude Code's user settings. The
/// host runs the command through a shell, which ignores the comment.
const STATUS_LINE_MARKER: &str = " # langspan-managed:claude-code:statusline:v1";

/// Left empty, one would still look like a tool in use.
const FOLDERS: [&str; 3] = [".grok/hooks", ".gemini/config/rules", ".gemini/config"];

/// What `install --statusline` asks for Claude Code's `statusLine`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StatusLineChoice {
    /// The default: LangSpan's line, only where none is set.
    On {
        executable: PathBuf,
        state_dir: PathBuf,
        /// Without it a repeated install leaves a missing line missing:
        /// the person turned it off or removed it.
        asked: bool,
    },
    /// `--statusline off`, and every `uninstall`: LangSpan's line removed.
    Off,
}

/// The command LangSpan's status line runs.
pub(crate) fn status_line_command(executable: &Path, state_dir: &Path) -> String {
    status_line_naming(executable, state_dir, super::names_state_dir(state_dir))
}

fn status_line_naming(executable: &Path, state_dir: &Path, named: bool) -> String {
    let quote = |path: &Path| crate::hosts::vendor::quote(&path.to_string_lossy());
    let named = match named {
        true => format!(" --state-dir {}", quote(state_dir)),
        false => String::new(),
    };
    format!(
        "{}{named} statusline{STATUS_LINE_MARKER}",
        quote(executable)
    )
}

pub(crate) fn mcp_has_removed_option(vendor: Vendor, mcp: &Path) -> bool {
    match vendor {
        Vendor::ClaudeCode | Vendor::Antigravity => super::read_mcp(vendor, mcp)
            .ok()
            .flatten()
            .and_then(|config| config.get("mcpServers")?.get(SERVER_NAME).cloned())
            .is_some_and(|entry| {
                claude_entry_naming(&entry).is_some_and(|(server, named)| {
                    entry.get("args") != Some(&json!(server.args_naming(named)))
                })
            }),
        Vendor::Codex => super::read_text(mcp).ok().flatten().is_some_and(|text| {
            parse_codex(&text).ok().flatten().is_some_and(|server| {
                let ours = codex_args_line(&text).unwrap_or_default();
                ![true, false]
                    .map(|named| server.toml_args(named))
                    .iter()
                    .any(|args| ours.starts_with(args))
            })
        }),
    }
}

pub(crate) fn mcp_names_default(vendor: Vendor, mcp: &Path) -> bool {
    match vendor {
        Vendor::ClaudeCode | Vendor::Antigravity => super::read_mcp(vendor, mcp)
            .ok()
            .flatten()
            .and_then(|config| config.get("mcpServers")?.get(SERVER_NAME).cloned())
            .and_then(|entry| claude_entry_naming(&entry))
            .is_some_and(|(server, named)| server.names_default(named)),
        Vendor::Codex => super::read_text(mcp).ok().flatten().is_some_and(|text| {
            parse_codex(&text).ok().flatten().is_some_and(|server| {
                server.names_default(true)
                    && codex_args_line(&text)
                        .is_some_and(|line| line.starts_with(&server.toml_args(true)))
            })
        }),
    }
}

/// Names what an earlier version wrote for one project into the repository
/// `at` is in. The one install does all of it.
pub(crate) fn of_one_project(at: &Path) -> Option<String> {
    let top = at.ancestors().find(|dir| dir.join(".git").exists())?;
    let files = [
        ".claude/settings.local.json",
        ".claude/settings.json",
        ".codex/hooks.json",
        ".agents/hooks.json",
    ];
    let left = files.map(|file| top.join(file)).into_iter().filter(|file| {
        fs::read_to_string(file)
            .is_ok_and(|text| text.contains("langspan-managed:") && text.contains(" --workspace "))
    });
    let hooks: Vec<_> = left.map(|file| file.display().to_string()).collect();
    let hooks = (!hooks.is_empty()).then(|| {
        format!(
            "the entries with `langspan-managed` in {}",
            hooks.join(" and ")
        )
    });
    let mcp = top.join(".agents/mcp_config.json");
    let mcp = super::read_mcp(Vendor::Antigravity, &mcp)
        .ok()
        .flatten()
        .filter(|config| {
            let entry = config.pointer("/mcpServers/langspan");
            entry.is_some_and(|entry| parse_claude_entry(entry).is_some())
        })
        .map(|_| format!("the server `langspan` in {}", mcp.display()));
    let rule = top.join(".agents/rules/langspan.md");
    let rule = fs::read_to_string(&rule)
        .is_ok_and(|text| text.contains("langspan-managed:skill:"))
        .then(|| format!("the file {}", rule.display()));
    let left: Vec<_> = [hooks, mcp, rule].into_iter().flatten().collect();
    (!left.is_empty()).then(|| {
        format!(
            "What an earlier LangSpan wrote into this project is not needed any more. Delete {}.",
            left.join(", and ")
        )
    })
}

/// Whether a `statusLine` value is the one LangSpan writes.
pub(crate) fn is_langspan_status_line(value: &Value) -> bool {
    value.get("type").and_then(Value::as_str) == Some("command")
        && value
            .get("command")
            .and_then(Value::as_str)
            .is_some_and(|command| {
                let words = command
                    .strip_suffix(STATUS_LINE_MARKER)
                    .and_then(super::words);
                let (executable, state_dir) = match words.as_deref() {
                    Some([program, _]) => (program, None),
                    Some([program, _, state_dir, _]) => (program, Some(state_dir)),
                    _ => return false,
                };
                let dir = Path::new(state_dir.map_or("", String::as_str));
                command == status_line_naming(Path::new(executable), dir, state_dir.is_some())
            })
}

pub(crate) fn not_ours(path: &Path) -> &'static str {
    match path.is_symlink() {
        true => "is a symlink",
        false => "was not written by LangSpan",
    }
}

pub(crate) fn left_alone(path: &Path, why: &str, install: bool) -> Option<String> {
    let readable = std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() <= 1 << 20);
    let bytes = readable.then(|| std::fs::read(path).ok()).flatten();
    let holds = bytes.is_some_and(|b| String::from_utf8_lossy(&b).contains("langspan-managed:"));
    let part = match (holds, install) {
        (true, _) => "; LangSpan's part in it stays until you remove it",
        (false, true) => ", without LangSpan's part",
        (false, false) => return None,
    };
    let path = path.display();
    Some(format!("{path} {why}, so it was left as it is{part}."))
}

pub(crate) fn stays_off(host: &str) -> String {
    format!(
        "{host}'s status line from LangSpan stays off; `langspan install --statusline on` sets it."
    )
}

/// Plan Claude Code's user settings: LangSpan's hooks and its status line.
pub(crate) fn plan_claude_settings(
    existing: Option<Value>,
    registration: Option<&super::UserRegistration>,
    choice: &StatusLineChoice,
) -> Result<(Value, Option<String>), crate::Error> {
    let vendor = Vendor::ClaudeCode;
    let again = existing.as_ref().is_some_and(|settings| {
        let ours = |hook: &Value| super::is_user_managed_for(vendor, hook);
        !super::managed_hooks(settings, ours).is_empty()
    });
    let planned = super::plan_user_for(vendor, existing, registration)?;
    Ok(plan_status_line(
        planned,
        choice,
        vendor.display_name(),
        again,
    )?)
}

/// Plan Claude Code's `statusLine` in its user settings, and what to tell
/// the person. A status line that is not LangSpan's is never replaced or
/// removed; every other key keeps its place.
fn plan_status_line(
    existing: Value,
    choice: &StatusLineChoice,
    host: &str,
    again: bool,
) -> Result<(Value, Option<String>), String> {
    let Value::Object(mut settings) = existing else {
        return Err("the settings must be a JSON object; nothing was changed".into());
    };
    let current = settings.get("statusLine");
    let ours = current.is_some_and(is_langspan_status_line);
    let note = match choice {
        StatusLineChoice::Off if ours => {
            let more = current
                .and_then(Value::as_object)
                .is_some_and(|line| line.len() > 2);
            settings.shift_remove("statusLine");
            more.then(|| format!("{host}'s status line from LangSpan is gone, with the options you added to it: {host} rejects a `statusLine` without a command."))
        }
        StatusLineChoice::Off => None,
        StatusLineChoice::On { .. } if current.is_some() && !ours => Some(format!(
            "{host} already has a status line (`statusLine` in its settings); it was left as it is. To add LangSpan's counts to it, call `langspan statusline` from that command."
        )),
        StatusLineChoice::On { asked: false, .. } if again && current.is_none() => {
            Some(stays_off(host))
        }
        StatusLineChoice::On {
            executable,
            state_dir,
            ..
        } => {
            let line = settings.entry("statusLine").or_insert_with(|| json!({}));
            if let Some(line) = line.as_object_mut() {
                line.insert("type".into(), "command".into());
                line.insert(
                    "command".into(),
                    status_line_command(executable, state_dir).into(),
                );
            }
            None
        }
    };
    Ok((Value::Object(settings), note))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn executable() -> PathBuf {
        PathBuf::from("/opt/bin/langspan")
    }

    fn server(state: &str) -> McpServer {
        McpServer {
            executable: executable(),
            state_dir: state.into(),
        }
    }

    #[test]
    fn an_entry_for_the_default_state_dir_names_none_and_an_old_one_is_read() {
        let home = |name: &str| (name == "HOME").then(|| std::ffi::OsString::from("/h"));
        let default = PathBuf::from("/h/.local/state/langspan");
        let current = server(&default.to_string_lossy());
        let named = crate::install::names_state_dir_in(home, &default);
        assert_eq!(current.args_naming(named), ["mcp"]);
        let unnamed = json!({
            "type": "stdio",
            "command": executable(),
            "args": current.args_naming(named),
        });
        assert_eq!(
            claude_entry_naming(&unnamed).map(|(parsed, named)| (parsed.state_dir, named)),
            crate::install::unnamed_state_dir().map(|dir| (dir, false))
        );
        let codex = current.toml_args(named);
        assert_eq!(codex, r#"args = ["mcp"]"#);
        let old = json!({
            "type": "stdio",
            "command": executable(),
            "args": ["mcp", "--state-dir", default],
        });
        let (parsed, named) = claude_entry_naming(&old).unwrap();
        assert!(named && !crate::install::names_state_dir_in(home, &parsed.state_dir));
        assert_eq!(parsed, current);
        assert_eq!(server("/s").args(), ["mcp", "--state-dir", "/s"]);
        assert!(!server("/s").names_default(true));
        let quoted = crate::hosts::vendor::quote(&executable().to_string_lossy());
        assert_eq!(
            status_line_naming(&executable(), &default, false),
            format!("{quoted} statusline{STATUS_LINE_MARKER}")
        );
        assert!(status_line_naming(&executable(), &default, true).contains("--state-dir"));
    }

    #[test]
    fn a_program_that_npm_installed_for_the_user_is_removed_with_npm() {
        let dir = std::env::temp_dir();
        let advice = |program: &str| {
            let left = Leftover::check(&dir, &dir, false, false, true, Vec::new);
            let (_, lines) = (left.unwrap().unwrap())
                .finish(Path::new(program), true)
                .unwrap();
            lines.join("\n")
        };
        let package = "node_modules/langspan/vendor/langspan";
        let global = advice(&format!("/opt/homebrew/lib/{package}"));
        assert!(
            global.contains("\n  npm uninstall -g langspan\n"),
            "{global}"
        );
        assert!(!global.contains(package), "{global}");
        let of_a_project = advice(&format!("/app/{package}"));
        assert!(of_a_project.contains("\n  rm '/app/"), "{of_a_project}");
    }

    #[test]
    fn an_edited_option_of_an_earlier_version_is_not_ours() {
        for edited in [
            &["--tools", "hooked"][..],
            &["--tools", "hooked", "--host", "cursor"],
            &["--tools", "all", "--host", "codex"],
            &["--host", "codex", "--tools", "hooked"],
            &["--accept-push", "off"],
        ] {
            let args = [&["mcp", "--state-dir", "/s"][..], edited].concat();
            let entry = json!({"command": executable(), "args": args});
            assert_eq!(parse_claude_entry(&entry), None, "{entry}");
        }
    }

    #[test]
    fn claude_entry_is_added_beside_other_servers_and_removed_exactly() {
        let original: Value = serde_json::from_str(
            r#"{"numStartups":3,"mcpServers":{"other":{"type":"stdio","command":"npx","args":["x"]}},"projects":{}}"#,
        )
        .unwrap();
        let installed = plan_claude(original.clone(), Some(&server("/s"))).unwrap();
        let keys: Vec<_> = installed.as_object().unwrap().keys().cloned().collect();
        assert_eq!(keys, ["numStartups", "mcpServers", "projects"]);
        let names: Vec<_> = installed["mcpServers"]
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect();
        assert_eq!(names, ["other", "langspan"]);
        assert_eq!(
            installed["mcpServers"]["langspan"],
            json!({"type":"stdio","command":executable(),"args":["mcp","--state-dir","/s"]})
        );
        assert_eq!(
            plan_claude(installed.clone(), Some(&server("/s"))).unwrap(),
            installed
        );
        let moved = plan_claude(installed.clone(), Some(&server("/t"))).unwrap();
        assert_eq!(moved["mcpServers"]["langspan"]["args"][2], "/t");
        assert_eq!(plan_claude(installed, None).unwrap(), original);
        let fresh = plan_claude(json!({"a":1}), Some(&server("/s"))).unwrap();
        assert_eq!(plan_claude(fresh, None).unwrap(), json!({"a":1}));
    }

    #[test]
    fn a_foreign_claude_langspan_entry_is_refused_and_kept() {
        for foreign in [
            json!({"command":"/usr/bin/other","args":["mcp","--state-dir","/s"]}),
            json!({"command":executable(),"args":["mcp","--state-dir"]}),
            json!({"command":executable(),"args":["mcp","--host","/s"]}),
            json!({"type":"http","url":"https://example.invalid"}),
            json!({"command":"langspan","args":["mcp","--state-dir","/s"]}),
        ] {
            let existing = json!({"mcpServers":{"langspan": foreign}});
            let error = plan_claude(existing.clone(), Some(&server("/s"))).unwrap_err();
            assert!(error.contains("not written by LangSpan"), "{error}");
            assert_eq!(plan_claude(existing.clone(), None).unwrap(), existing);
        }
        assert!(plan_claude(json!([]), None).is_err());
        assert!(plan_claude(json!({"mcpServers": []}), Some(&server("/s"))).is_err());
        let renamed = McpServer {
            executable: executable().with_file_name("langspan-0.2"),
            state_dir: "/s".into(),
        };
        assert!(plan_claude(json!({}), Some(&renamed)).is_err());
    }

    #[test]
    fn codex_block_is_appended_replaced_in_place_and_removed_byte_for_byte() {
        let original = "model = \"o3\"\n\n[mcp_servers.docs]\ncommand = \"npx\"\nargs = [\"-y\", \"docs\"]\n\n[projects.\"/w\"]\ntrust_level = \"trusted\"\n";
        let installed = plan_codex(Some(original), Some(&server("/s"))).unwrap();
        assert!(installed.starts_with(original));
        let command = toml_string(&executable().to_string_lossy());
        assert!(installed.contains(&format!("[mcp_servers.langspan]\ncommand = {command}\nargs = [\"mcp\", \"--state-dir\", \"/s\"]\n")));
        assert_eq!(
            plan_codex(Some(&installed), Some(&server("/s"))).unwrap(),
            installed
        );
        assert_eq!(parse_codex(&installed).unwrap(), Some(server("/s")));
        let moved_block = format!(
            "{}\n[later]\nx = 1\n",
            installed.replace(original, "").trim_start()
        ) + original;
        let replaced = plan_codex(Some(&moved_block), Some(&server("/t"))).unwrap();
        assert!(replaced.starts_with(TOML_BEGIN));
        assert!(replaced.contains("\"/t\"]"));
        assert_eq!(plan_codex(Some(&installed), None).unwrap(), original);
        let fresh = plan_codex(None, Some(&server("/s"))).unwrap();
        assert_eq!(plan_codex(Some(&fresh), None).unwrap(), "");
        assert_eq!(plan_codex(Some(original), None).unwrap(), original);
    }

    #[test]
    fn codex_strings_round_trip_through_escaping() {
        let odd = server("/tmp/it's \"quoted\" \\ here\u{1}");
        let text = plan_codex(None, Some(&odd)).unwrap();
        assert_eq!(parse_codex(&text).unwrap(), Some(odd));
    }

    #[test]
    fn codex_tables_appended_inside_the_block_are_recognized_and_kept() {
        let original = "model = \"o3\"\n";
        let installed = plan_codex(Some(original), Some(&server("/s"))).unwrap();
        let appended = "\n[mcp_servers.docs]\ncommand = \"npx\"\nargs = [\"-y\", \"docs\"]\n\n# trusted\n[projects.\"/w\"]\ntrust_level = \"trusted\"\n";
        let drifted =
            installed.replace(&format!("{TOML_END}\n"), &format!("{appended}{TOML_END}\n"));
        assert_ne!(drifted, installed);
        assert_eq!(parse_codex(&drifted).unwrap(), Some(server("/s")));

        let repaired = plan_codex(Some(&drifted), Some(&server("/t"))).unwrap();
        assert_eq!(
            repaired,
            format!(
                "{}{}{appended}",
                original.to_owned() + "\n",
                server("/t").toml_block()
            )
        );
        assert_eq!(parse_codex(&repaired).unwrap(), Some(server("/t")));
        assert_eq!(
            plan_codex(Some(&repaired), Some(&server("/t"))).unwrap(),
            repaired
        );
        assert_eq!(
            plan_codex(Some(&drifted), None).unwrap(),
            format!("{original}{appended}")
        );

        let doubled = installed.replace(
            &format!("{TOML_END}\n"),
            &format!("[other]\ncommand = \"x\"\nargs = [\"y\"]\n[mcp_servers.langspan.env]\nK = \"v\"\n{TOML_END}\n"),
        );
        assert!(parse_codex(&doubled).is_err());
        assert!(plan_codex(Some(&doubled), Some(&server("/s"))).is_err());

        let block = server("/s").toml_block();
        for tail in ["\n[foo]\nx = 1\n", "\n# tail\n", "[foo]\nx = 1\n"] {
            let text = format!("{original}\n{block}{tail}");
            assert_eq!(
                plan_codex(Some(&text), None).unwrap(),
                format!("{original}\n{tail}"),
                "{tail:?}"
            );
        }
    }

    #[test]
    fn a_foreign_codex_langspan_table_is_refused_without_changes() {
        for foreign in [
            "[mcp_servers.langspan]\ncommand = \"x\"\n",
            "[ mcp_servers . \"langspan\" ]\ncommand = \"x\"\n",
            "[mcp_servers.langspan.env]\nK = \"v\"\n",
            "[mcp_servers]\nlangspan = { command = \"x\" }\n",
            "mcp_servers.langspan.command = \"x\"\n",
            "mcp_servers = { langspan = { command = \"x\" } }\n",
        ] {
            let error = plan_codex(Some(foreign), Some(&server("/s"))).unwrap_err();
            assert!(error.contains("nothing was changed"), "{foreign}: {error}");
            assert!(plan_codex(Some(foreign), None).is_err(), "{foreign}");
        }
        for broken in [
            format!("{TOML_BEGIN}\n[mcp_servers.langspan]\n"),
            format!("{TOML_END}\n"),
            format!("{TOML_BEGIN}\ncommand = 1\n{TOML_END}\n"),
        ] {
            assert!(
                plan_codex(Some(&broken), Some(&server("/s"))).is_err(),
                "{broken}"
            );
        }
        let extended = plan_codex(None, Some(&server("/s"))).unwrap() + "extra = 1\n";
        assert!(plan_codex(Some(&extended), Some(&server("/s"))).is_err());
        let other = "[mcp_servers.langspan-dev]\ncommand = \"x\"\n";
        assert!(plan_codex(Some(other), Some(&server("/s"))).is_ok());
    }

    #[test]
    fn host_files_follow_each_hosts_documented_layout() {
        let home = Path::new("/h");
        assert_eq!(
            host_files(Vendor::ClaudeCode, home, None),
            HostFiles {
                config_dir: "/h/.claude".into(),
                hooks: "/h/.claude/settings.json".into(),
                mcp: "/h/.claude.json".into(),
            }
        );
        assert_eq!(
            host_files(Vendor::Codex, home, None),
            HostFiles {
                config_dir: "/h/.codex".into(),
                hooks: "/h/.codex/hooks.json".into(),
                mcp: "/h/.codex/config.toml".into(),
            }
        );
        assert_eq!(
            host_files(Vendor::ClaudeCode, home, Some("/c".into())).mcp,
            PathBuf::from("/c/.claude.json")
        );
    }
}
