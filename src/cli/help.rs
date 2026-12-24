//! `langspan --help`: the text it prints.

pub(crate) const HELP: &str = r#"LangSpan — local cooperative coordination for AI coding agents

Usage: langspan [--state-dir DIR] COMMAND [--json]
Usage: langspan --help

  setup [--home DIR] [--hosts ...] [--yes] [--verbose]
        [--trust-codex-hooks SET] [--grok yes|no] [--prompt-summary off]
        [--presence off] [--presence-minutes N] [--statusline on|off]
        [--mcp-tools all|hooked]
                                 From nothing to coordinated sessions: shows one plan
                                 (the hosts found, the files `install --skill` changes,
                                 the state directory), asks once, applies it, starts
                                 the coordinator and runs `doctor`. --yes applies without
                                 asking; without a terminal and without --yes it only
                                 prints the plan. The plan lists each file; --verbose
                                 shows each file's full text. A second run changes nothing.
                                 It shows the hooks Codex has not approved and asks
                                 about them on their own: --yes does not cover them.
                                 --trust-codex-hooks approves exactly the set shown
                                 under that name; if the hooks differ, none
  setup repository [--onto BRANCH] [--check COMMAND] [--remote NAME]
        [--release-branch] [--yes]
                                 Show this checkout's landing policy, or the one it
                                 would write. Asks once; without a terminal it needs
                                 --yes, which also registers the workspace. Landing on
                                 the remote's default branch is asked about on its own;
                                 with --yes it needs --release-branch
  daemon                         Run the local coordinator in the foreground
  mcp [--tools all|hooked] [--host claude-code|codex]
                                 Serve MCP over stdin/stdout using the coordinator.
                                 --tools hooked leaves the four tools the hooks call
                                 out of the list while that host's hooks report here;
                                 each still answers when called
  task add TITLE --session SESSION [--request-id ID]
                                 Add an open task to the session's swarm
  task claim TASK --session SESSION [--request-id ID]
                                 Claim an open task or resume a blocked task
  task block TASK --reason TEXT --session SESSION [--request-id ID]
                                 Record why work on the task is blocked
  task verify TASK --evidence TEXT --session SESSION [--request-id ID]
                                 Record the evidence that verifies the task
  task release TASK --session SESSION [--request-id ID]
                                 Give your claimed or blocked task back to the pool
  task done TASK --session SESSION [--request-id ID]
                                 Mark a verified task done as the lead
  task reopen TASK --session SESSION [--request-id ID]
                                 Return a task to open as the lead
  task list --session SESSION [--after TASK]
                                 List the swarm's tasks with their state and owner
  workspace add ID ROOT [--request-id ID]
                                 Register a physical workspace
  workspace list [--after ID]    Every workspace: root and whether it exists, current
                                 sessions, notes, pending messages, check records;
                                 a page at a time, in ID order, naming the next
                                 page's command
  workspace move ID NEW_ROOT [--switch] [--request-id ID]
                                 Rebind a workspace to a checkout you moved (the old
                                 root is gone), or with --switch to another checkout of
                                 the same repository. Notes, messages, checks,
                                 landings and settings are kept. Prints the project
                                 hook installs to rerun; edits no host configuration
  workspace remove ID [--apply] [--request-id ID]
                                 Dry run: what would end. With --apply, take the
                                 workspace out of status and briefings; its
                                 events stay. Refused while a session holds an
                                 admission there or a landing holds or waits for
                                 its push turn
  session start ID WORKSPACE [--headless] [--request-id ID]
                                 Register or reattach a logical session; --headless
                                 marks it as run without a person
  session end ID [--session CALLER] [--request-id ID]
                                 End an idle session with no live process or lease
  session attach-pid SESSION PID [--request-id ID]
                                 Observe an owned process incarnation (Linux, macOS)
  intent set SESSION PATH... [--summary TEXT] [--ttl-ms N] [--request-id ID]
                                 Declare work
  intent end SESSION [--request-id ID]
                                 End a work intention
  admit SESSION PATH... [--ttl-ms N] [--request-id ID]
                                 Request a whole file set; --ttl-ms defaults to 5000
  complete SESSION LEASE [--request-id ID]
                                 Complete a current admission
  brief SESSION [--recent] [--max-peers N] [--request-id ID]
                                 Look at the peer work a session would be told about;
                                 --max-peers 1 to 16; --recent adds what changed
                                 recently, as told at a session's start. Does not count as delivery
  check run WORKSPACE --name NAME [--timeout-s N] -- COMMAND...
                                 Run a command and record its result for the exact
                                 working tree it ran on
  check --mine [--session ID] [--root DIR] -- COMMAND...
                                 Run COMMAND against HEAD plus only this session's
                                 uncommitted lines, in a temporary tree, and leave
                                 this checkout as it is. Its exit code is COMMAND's.
                                 CARGO_TARGET_DIR is the one this process was given
  land COMMIT... [--root DIR]
                                 Put your commits (oldest first) onto the newest state
                                 of the branch that .langspan/land.json names, run the
                                 check it declares on exactly that, and push what
                                 passes. Never forced. Exit 1: some did not land; the
                                 answer says which and why
  line on [unsigned]             In the main checkout: agents work in folders of their
                                 own, and each commit they make is checked and lands by
                                 itself. unsigned: when your signing key would ask you.
                                 Only from your own terminal, as is off
  line off                       End that
  line folder PATH [SESSION]     Make a folder that lands by itself
  line follow                    Bring this folder up to the newest state
  line back COMMIT               Have a commit that did not land in this folder again
  line land [waiting|watch]      Check and push what waits: once, until nothing
                                 waits, or until stopped
  catch-up [--onto BRANCH] [--remote NAME] [--root DIR] [--upstream-wins]
           [--timeout-s N]
                                 Bring this checkout's branch up to date with the
                                 remote's BRANCH (default: the same name) file by file:
                                 a file nobody edits takes the new version, an edited
                                 one gets the change merged into its working copy. Any
                                 conflict with an edit changes nothing (exit 1). The
                                 sessions editing those files are told.
                                 --upstream-wins: where this branch's commits conflict
                                 with BRANCH's, BRANCH's side wins (commits that land
                                 with `land` are on BRANCH as they landed).
                                 --timeout-s: the fetch and every Git step together
                                 (default 600, at most 3600)
  graph references WORKSPACE NAME [--limit N]
                                 Where a name is defined and where it is mentioned
  policy WORKSPACE               The coordination policy table in effect: each kind
                                 of case, advisory, wait or refuse, and whether it can
                                 be set. Reads only
  policy set WORKSPACE conflict refuse|wait [--wait-ms N] [--request-id ID]
                                 What a write meets when another session holds its file
                                 now: refuse at once (the default) or wait for the
                                 holder, up to N ms (0 to 2000, default 2000; 0 is
                                 refuse), never past half the hook's remaining budget,
                                 then compare the file again. Every other kind is fixed
  remember WORKSPACE TEXT [PATH...] [--session ID] [--symbol NAME] [--tag TAG]... [--tripwire] [--request-id ID]
                                 Keep a one-line note for the repository or for files;
                                 sessions working there are told. Survives restarts.
                                 --symbol anchors it to the one indexed definition of
                                 NAME in PATH (or the workspace); briefings then say
                                 whether that code changed since. Up to 4 tags, each
                                 1 to 32 bytes of a-z, 0-9 and '-'. --tripwire (the tag
                                 "tripwire") tells it in the tool result of another
                                 session's first write of PATH, once, not at a prompt
  forget WORKSPACE ID [--request-id ID]
                                 Remove a note or a standing decision
  decide WORKSPACE TEXT PATH... [--keep LINE]... [--avoid LINE]... [--session ID] [--request-id ID]
                                 Record a standing decision about lines of 1 to 8 files:
                                 each --keep line must stay and each --avoid line must
                                 not come back, up to 4 of each, 200 bytes a line,
                                 compared as literal lines. Recorded and listed only:
                                 a write that reverses it is not held yet
  decisions WORKSPACE            List the standing decisions, with who recorded each
  recall WORKSPACE QUERY [--path PATH] [--limit N]
                                 Find held notes holding every word of QUERY (1 to 200
                                 bytes, at most 8 words) in their text or paths, without
                                 case; with --path, only notes about PATH or the whole
                                 workspace. Best first, --limit 1 to 50 (default 10).
                                 Reads only; no briefing changes
  commit --mine -m MESSAGE [-m MESSAGE]... [--adopt SESSION] [--same-task] [--handoff SESSION [--report PATH]] [--session ID] [--root DIR] [PATH...]
                                 Commit only this session's own uncommitted changes in
                                 a checkout other sessions share: whole files that are
                                 all its own, its hunks of files that hold others'
                                 too. Repeat -m or --message for each paragraph, in
                                 order. Staged in a private index, committed with your
                                 identity and hooks; other changes stay as they are,
                                 staged or not. Exit 3 means it committed some changes
                                 and lists the hunks it refused. With PATH..., it checks
                                 only those files. Lines no session wrote in them
                                 (a script's output) are this
                                 session's unless another session has uncommitted
                                 changes there. Without --session, the session whose
                                 shell call is running it now. --adopt first takes
                                 over an ended session's lines, as adopt does;
                                 --same-task those of every ended session with this
                                 session's task line. A live session's lines stay its
                                 own. --handoff then sends SESSION one message: the
                                 commit, the files of this session's it left
                                 uncommitted and the adopt command, with --report's
                                 path
  commit --shared -m MESSAGE [-m MESSAGE]... [--wait-s SECONDS] [--session ID] [--root DIR] PATH...
                                 Commit the named files whole, as they are on disk,
                                 other sessions' uncommitted lines in them included:
                                 each is named with its lines and credited in a
                                 LangSpan-Co-author trailer, and told once it is
                                 committed. Refused while another session is writing
                                 a named file (--wait-s waits). The gate
                                 .langspan/land.json declares runs on exactly the
                                 commit before the branch moves; a failure commits
                                 nothing
  adopt SESSION [--session ID] [--root DIR] [--request-id ID]
                                 Take over the uncommitted lines an ended session left
                                 in this workspace: status --mine and commit --mine then
                                 treat them as this session's; lines another session
                                 also wrote stay shared. Refused for a live session and
                                 for one of another workspace; each adoption checks the
                                 ended session's process, so it holds as soon as that
                                 process exits. Recorded as an event.
                                 Session found as for commit --mine
  git-hook install|remove [pre-commit|pre-push] [--root DIR] [--apply]
                                 pre-commit (when none is named) holds a commit made
                                 in a terminal or an IDE once when it takes a live
                                 session's uncommitted lines. pre-push stops an
                                 agent's push to the default branch, or one that
                                 deletes or overwrites; never a person's. It is an
                                 entry in your Git settings, which `langspan install`
                                 writes too; before Git 2.54 it is a file inside the
                                 Git directory. Without --apply, prints the hook. A
                                 hook LangSpan did not write is never replaced: where
                                 it has to call the check, prints the lines to add and
                                 exits 1
  git-hook run pre-commit|pre-push [--root DIR]
                                 What the installed hook runs: exits 10 to stop Git,
                                 0 otherwise (for a commit, also when the check
                                 cannot run)
  message WORKSPACE TEXT [PATH...] [--to SESSION] [--from SESSION] [--to-path]
          [--request-id ID]
                                 Send one line to a session, or without --to to every
                                 other session at work in the repository. Without
                                 --from it is
                                 from the owner, in a terminal of their own, or from
                                 an unknown sender. Each recipient is told once, at its
                                 next prompt or start, or after its next tool call.
                                 --to-path tells each session concerned
                                 with a PATH, decided at each briefing until the
                                 sender ends (for the owner's: for 30 minutes)
  handoff SESSION TEXT [PATH...] [--request-id ID]
                                 Leave one line for the next other session that starts
                                 or is prompted in SESSION's workspace
  messages show WORKSPACE MESSAGE
                                 One message in full, as it was sent, also after it
                                 was acknowledged: what a briefing line marked
                                 "(cut; ...)" left out. Read-only
  doctor [--root DIR] [--home DIR]
                                 Name what keeps the checkout of DIR, or of the
                                 current folder, from being coordinated, each with
                                 the command that fixes it. Exit 1 when there is any
  status [--json]                Show workspaces, live or recent sessions, intents and
                                 open admissions; closed ones are counted per session.
                                 JSON includes the all-workspace state summary
  status --mine [--session ID] [--root DIR]
                                 This session's uncommitted changes in a shared
                                 checkout, file by file and hunk by hunk: each file
                                 mine, mixed or unknown, each hunk mine, another
                                 session's, no session's or not known; at most 200
                                 files. What commit --mine would commit and refuse;
                                 changes nothing. Session found as for commit --mine
  statusline [--root DIR] [--deadline-ms N] [--width N]
                                 Working sessions, prompts needing you and
                                 refusals since midnight, as
                                 Claude Code's statusLine (directory from its input
                                 on stdin) or a shell prompt (--root). Never starts
                                 the coordinator; within 200 ms (100-5000) or it
                                 prints "starting or busy · wait a moment", or with no
                                 coordinator "paused · run langspan to restart", exit 0
  status --all [--after CURSOR]  Read every record, history included, one page at a
                                 time; pass the page's `next` as --after for the next
  events [--after SEQ] [--limit N]
                                 Read ordered events (default limit 100; maximum 1000)
  events verify                  Recompute the event log's hash chain from the store
                                 file, without the coordinator; prints ok and the
                                 head digest, or the first sequence whose digest is
                                 wrong, and exits 1
  replay [--at SEQ] [--session ID]
                                 Rebuild the state at event SEQ (default the newest)
                                 from the store file, without the coordinator and
                                 writing nothing; prints the peers, admissions,
                                 intents, notes and pending messages a session
                                 (--session) or every session would have been told
  request JSON                   Send a complete version 3 request envelope
  hook claude-code|codex|antigravity [--event NAME] [--caller grok]
       [--workspace ID --root DIR] [--ttl-ms N] [--budget-ms N]
       [--prompt-summary off] [--code-briefing off] [--presence off]
       [--presence-minutes N]
                                 PreToolUse/PostToolUse(Failure) adapter for Edit,
                                 Write, MultiEdit, NotebookEdit, Read, Grep and Bash
                                 (Codex: apply_patch and Bash; Antigravity:
                                 PreToolUse and PostToolUse for edit_file,
                                 write_to_file, replace_file_content,
                                 multi_replace_file_content, run_command, read_file
                                 and view_file, whose events do not name themselves,
                                 so --event NAME is required for it alone).
                                 Reads one event on stdin. Use claude-code with
                                 --caller grok for Grok Build. Shell commands are covered partly
                                 (ADR 0011).
                                 Without --workspace and --root (the user-level form),
                                 the repository is the Git toplevel of the event's cwd;
                                 outside a repository, or where a project-level LangSpan
                                 hook covers it, the hook does nothing.
                                 --ttl-ms defaults to 30000, --budget-ms to 1500.
                                 SessionStart and UserPromptSubmit (Antigravity:
                                 PreInvocation) register the
                                 session and print relevant peer work for the model;
                                 --prompt-summary off keeps the prompt's first line
                                 out of what peers are told. At a prompt, names it
                                 mentions that the source index defines are listed
                                 with their files and signatures (matched by name;
                                 the prompt is used for that local lookup only and
                                 is not stored); --code-briefing off turns this off.
                                 Reads, a search's path and the files a shell command
                                 reads are shown to peers as where the session is
                                 looking (never a pattern or command text);
                                 --presence off stops that, --presence-minutes N
                                 (1-30, default 10) is how old a peer's is shown.
  hooks install claude-code|codex|antigravity --workspace ID --root DIR
       [--settings FILE] [--prompt-summary off] [--code-briefing off]
       [--presence off] [--presence-minutes N] [--skill] [--apply]
  hooks remove claude-code|codex|antigravity --root DIR
               [--settings FILE] [--apply]
                                 Show (default) or apply the change to project Claude
                                 settings, Codex hooks, or Antigravity's
                                 .agents/hooks.json and .agents/mcp_config.json,
                                 preserving other settings. For Antigravity, --skill
                                 also writes the LangSpan skill as the project rule
                                 .agents/rules/langspan.md, which hooks remove removes
  install [--home DIR] [--hosts claude-code,codex,antigravity]
          [--grok yes|no]
          [--prompt-summary off] [--presence off] [--presence-minutes N]
          [--skill] [--statusline on|off]
          [--mcp-tools all|hooked] [--apply]
                                 Install the hooks once for every repository, in each
                                 host's user configuration, and register `langspan mcp`
                                 as the MCP server `langspan`. Hosts default to agents
                                 detected for this coordinator. --grok yes writes Grok
                                 Build hooks on its own; no never writes them. Without
                                 --grok, installing Claude Code still writes them when
                                 a Grok home exists. Dry run unless --apply.
                                 --home DIR ignores PATH, HOME, CLAUDE_CONFIG_DIR,
                                 CODEX_HOME, LANGSPAN_STATE_DIR and
                                 XDG_STATE_HOME. --skill (off by default) also writes
                                 the LangSpan skill, which teaches an agent how to work
                                 with LangSpan: Claude Code skills/langspan/SKILL.md, a
                                 marked section of Codex's AGENTS.md, Antigravity's
                                 rule ~/.gemini/config/rules/langspan.md.
                                 --statusline on sets Claude Code's statusLine
                                 and Grok Build's [ui.status_line] when
                                 ~/.grok exists, to `langspan statusline` where none is
                                 set (never replacing one); off removes LangSpan's.
                                 --mcp-tools hooked writes `mcp --tools hooked` for
                                 Claude Code and Codex (default all)
  uninstall [--home DIR] [--hosts ...] [--grok yes|no] [--purge] [--apply]
                                 Remove only what install and setup wrote, the skill
                                 included, and stop the coordinator. The state directory stays
                                 unless --purge, which also removes the program in
                                 ~/.local/bin

A hook, `mcp` or a command that finds no coordinator starts `langspan daemon` in the
background and logs it to daemon.log in the state directory. It ends five minutes
after nobody needs it. LANGSPAN_AUTOSTART=off turns both off.

A command that takes --request-id makes an ID itself when none is given. After an unknown
outcome, repeat the command with the ID the error names: it is done once. Give a new
operation a new ID. Old grants never become fresh on retry.
Admission is cooperative and does not fence filesystem writes.

State directory: --state-dir, then LANGSPAN_STATE_DIR, then XDG_STATE_HOME/langspan
or $HOME/.local/state/langspan. Optional owner-only config.json in that directory.
Use --json for the complete response, including replayed, generation, lease_valid.
Exit codes: 0 success, 1 error/unavailable or a failed check, 2 conflict,
3 inactive historical grant or partial commit, 4 stale source (a file
changed since the session read it), 5 inconclusive check.
"#;

/// Where the help's descriptions begin; a usage line that goes on begins before it.
const DESCRIPTION: &str = "                                 ";

pub(crate) struct Opt {
    pub(crate) name: &'static str,
    pub(crate) value: bool,
    pub(crate) repeats: bool,
    pub(crate) required: bool,
}

pub(crate) struct Entry {
    lines: Vec<&'static str>,
    pub(crate) words: Vec<&'static str>,
    pub(crate) options: Vec<Opt>,
}

fn is_named(shown: &str, given: &str) -> bool {
    shown.split('|').any(|one| one == given)
}

impl Entry {
    fn read(lines: Vec<&'static str>) -> Self {
        let usage: Vec<&'static str> = (lines.iter())
            .filter(|line| !line.starts_with(DESCRIPTION))
            .filter_map(|line| line.trim_start().split("  ").next())
            .flat_map(str::split_whitespace)
            .take_while(|token| *token != "--")
            .collect();
        let word = |token: &&&str| {
            !token.starts_with('-')
                && (token.chars()).all(|c| c.is_ascii_lowercase() || c == '-' || c == '|')
        };
        let words = usage.iter().take_while(word).copied().collect();
        let mut depth = 0;
        let mut options = Vec::new();
        for (at, token) in usage.iter().enumerate() {
            depth += token.matches('[').count();
            let name = token.trim_matches(['[', ']', '.']);
            if name.starts_with('-') {
                let next = usage
                    .get(at + 1)
                    .filter(|next| !token.ends_with(']') && !next.starts_with(['-', '[', '|']));
                options.push(Opt {
                    name: if name == "-m" { "--message" } else { name },
                    value: next.is_some(),
                    repeats: next.is_some_and(|next| next.ends_with("]...")),
                    required: depth == 0,
                });
            }
            depth -= token.matches(']').count();
        }
        Entry {
            lines,
            words,
            options,
        }
    }

    pub(crate) fn names(&self, given: &[&str]) -> bool {
        self.shares(given) == self.words.len()
    }

    fn shares(&self, given: &[&str]) -> usize {
        let pairs = self.words.iter().zip(given);
        pairs
            .take_while(|(shown, given)| is_named(shown, given))
            .count()
    }

    pub(crate) fn takes(&self, name: &str) -> bool {
        self.options.iter().any(|option| option.name == name)
    }
}

/// Every command form, read from [`HELP`]: the help is the parser's table.
pub(crate) fn entries() -> Vec<Entry> {
    let mut entries: Vec<Vec<&'static str>> = Vec::new();
    for line in HELP.split("\n\n").nth(2).unwrap_or_default().lines() {
        match entries.last_mut() {
            Some(entry) if line.starts_with("   ") => entry.push(line),
            _ => entries.push(vec![line]),
        }
    }
    entries.into_iter().map(Entry::read).collect()
}

pub(crate) fn of_command(words: &[&str]) -> Option<String> {
    let mut parts = HELP.split("\n\n");
    let (title, usage) = (parts.next()?, parts.next()?);
    let entries = entries();
    let best = entries.iter().map(|entry| entry.shares(words)).max()?;
    let lines: Vec<&str> = (entries.iter())
        .filter(|entry| best > 0 && entry.shares(words) == best)
        .flat_map(|entry| entry.lines.iter().copied())
        .collect();
    (best > 0).then(|| {
        format!(
            "{title}\n\n{usage}\n\n{}\n\n`langspan --help` lists every command, the exit codes and the state directory.\n",
            lines.join("\n")
        )
    })
}
