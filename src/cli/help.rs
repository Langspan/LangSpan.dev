//! `langspan --help`: the text it prints.

pub(crate) const HELP: &str = r#"LangSpan — local cooperative coordination for AI coding agents

Usage: langspan [--state-dir DIR] COMMAND [--json]
Usage: langspan --help

  setup [--home DIR] [--hosts ...] [--yes] [--verbose]
                                 From nothing to coordinated sessions: shows one plan
                                 (the hosts found, the files `install --skill` changes,
                                 the coordinator's login service and the state
                                 directory), asks once, applies it, starts the
                                 coordinator and runs `doctor`. --yes applies without
                                 asking; without a terminal and without --yes it only
                                 prints the plan. The plan lists each file; --verbose
                                 shows each file's full text. A second run changes nothing
  setup repository [--onto BRANCH] [--check COMMAND] [--remote NAME]
        [--quarantine] [--release-branch] [--yes]
                                 Show this checkout's landing policy, or the one it
                                 would write. Asks once; without a terminal it needs
                                 --yes, which also registers the workspace. Landing on
                                 the remote's default branch is asked about on its own;
                                 with --yes it needs --release-branch
  demo                           Show a real refusal with no agent: two example
                                 sessions edit one file in a temporary workspace,
                                 with a coordinator of the demo's own. Removes
                                 everything it made
  daemon                         Run the local coordinator in the foreground
  mcp [--tools all|wcp|hooked] [--host claude-code|codex] [--accept-push on]
                                 Serve MCP over stdin/stdout using the coordinator.
                                 --tools wcp lists the workspace coordination tools.
                                 --tools hooked leaves the four tools the hooks call
                                 out of the list while that host's hooks report here;
                                 each still answers when called. --accept-push on lets
                                 a message sent with --now reach the Claude Code
                                 session at once, through its channel
  setup --interactive            Print that `langspan setup` shows its plan and asks once
  wcp                            Negotiate WCP over stdio with the running coordinator
  live                           Prints the retirement notice for the full-screen view.
                                 Use langspan with no command, or langspan watch.
  swarm start --lead HOST [--with HOST,...] [--goal TEXT]
                                 Start up to four agents in tmux panes in this
                                 workspace. Choose claude-code, codex, antigravity or grok per pane.
                                 --goal starts the lead and workers on the task. With
                                 --json, print the pane details and stay in the shell
  swarm start --headless --lead SESSION [--request-id ID]
                                 Start a headless swarm for a live headless session
                                 in its registered workspace, without tmux
  swarm join --session SESSION --request-id ID
                                 Join a running headless swarm as a live headless
                                 session in its registered workspace
  swarm end --session LEAD [--summary TEXT] --request-id ID
                                 End the run (keeps tmux panes open for review)
  swarm end [SWARM] [--yes]      End the run as its owner, from your own terminal.
                                 Asks once; without a terminal it needs --yes
  swarm add --session SESSION --host claude-code --request-id ID
                                 Ask the control pane to open another member as the joined lead
  swarm attach [SWARM] [--member NAME]
                                 Return to the recorded swarm in this workspace, at the
                                 named member, else at the agent waiting on you
  swarm message TEXT [SWARM] [--to NAME]
                                 Tell every joined member, or the one named, by member
                                 name or session ID. Each reads it at its next step
  swarm stop [SWARM] [--yes]     Stop the current swarm or a named run and close its panes.
                                 In a terminal it asks first; --yes skips the question
  swarm view [SWARM] [--follow | --member NAME]
                                 Show who works, who waits and on what, and task progress.
                                 --follow keeps it current until you stop it; --member
                                 shows one member, with its session and workspace IDs
  task add TITLE --session SESSION --request-id ID
                                 Add an open task to the session's swarm
  task claim TASK --session SESSION --request-id ID
                                 Claim an open task or resume a blocked task
  task block TASK --reason TEXT --session SESSION --request-id ID
                                 Record why work on the task is blocked
  task verify TASK --evidence TEXT --session SESSION --request-id ID
                                 Record the evidence that verifies the task
  task release TASK --session SESSION --request-id ID
                                 Give your claimed or blocked task back to the pool
  task done TASK --session SESSION --request-id ID
                                 Mark a verified task done as the lead
  task reopen TASK --session SESSION --request-id ID
                                 Return a task to open as the lead
  task list --session SESSION [--after TASK]
                                 List the swarm's tasks with their state and owner
  dashboard                      Prints the retirement notice for the browser dashboard.
                                 Run `langspan` for a short status.
  workspace add ID ROOT          Register a physical workspace
  workspace list [--after ID]    Every workspace: root and whether it exists, current
                                 sessions, notes, pending messages, check records,
                                 automatic check and remote sharing; a page at a
                                 time, in ID order, naming the next page's command
  workspace move ID NEW_ROOT [--switch] --request-id ID
                                 Rebind a workspace to a checkout you moved (the old
                                 root is gone), or with --switch to another checkout of
                                 the same repository. Notes, messages, checks,
                                 landings and settings are kept. Prints the project
                                 hook installs to rerun; edits no host configuration
  workspace remove ID [--apply] [--request-id ID]
                                 Dry run: what would end. With --apply, take the
                                 workspace out of status, recap, briefings and the
                                 dashboard; its events stay. Refused while a session
                                 holds an admission there, a landing holds or waits
                                 for its push turn, or remote sharing is on
  session list [--json]          List sessions, generation and live lease counts
  session show ID [--json]       Show the session, its leases and intent
  claim PATH... --session ID --request-id ID [--ttl-ms N] [--shared]
                                 Request an exclusive lease. Shared claims are refused.
  release PATH... --session ID   Complete each matching lease, including its other paths
  gate status [OID] [--root DIR] Read check receipts for a commit tree (default HEAD)
  session start ID WORKSPACE [--headless]
                                 Register or reattach a logical session; --headless
                                 marks it headless for headless swarms and handoffs
  session end ID [--session CALLER] --request-id ID
                                 End an idle session with no live process or lease
  session attach-pid SESSION PID  Observe an owned process incarnation (Linux, macOS)
  intent set SESSION PATH...     Declare work; optional --ttl-ms N, --summary TEXT, --changes/--reads KEYS,
                                 --kind rename|change_signature|remove|move --symbol NAME [--to NAME]
  intent end SESSION             End a work intention
  reserve SESSION KEY [AFTER]    Take the next number of KEY (adr, migration) for this
                                 repository: above AFTER and every number given out
  admit SESSION PATH...          Request a whole file set; --ttl-ms defaults to 5000
  complete SESSION LEASE         Complete a current admission
  brief SESSION                  --wait waits for a swarm lead's assignment.
                                 Look at the peer work a session would be told about;
                                 optional --max-peers N (1..16); --recent adds what changed
                                 recently, as told at a session's start. Does not count as delivery
  remote enable WORKSPACE --name NAME [--remote origin] [--share-task on] [--root DIR]
                [--publish-as-branch] [--share-messages on]
                                 Publish this workspace's work summary to teammates
                                 through the Git remote, and receive theirs. Off until
                                 enabled. Task lines leave only with --share-task on,
                                 messages sent with --remote on only with
                                 --share-messages on; everyone who can fetch the
                                 repository reads them.
                                 --publish-as-branch publishes as the branch
                                 langspan/peers/ID, visible to everyone in the
                                 repository, for hosts that accept pushes only to
                                 branches. Each enable states every choice again
  remote disable WORKSPACE       Stop publishing and remove the published ref
  remote outbox WORKSPACE        Show exactly what is, or would be, published
  remote sent WORKSPACE [--limit N]
                                 Every publication that left the machine for the
                                 workspace, newest first (default 10, at most 100):
                                 time, sequence and the exact payload pushed
  check run WORKSPACE --name NAME [--timeout-s N] -- COMMAND...
                                 Run a command and record its result for the exact
                                 working tree it ran on
  check status WORKSPACE         Which recorded results apply to the tree as it is now
  check --mine [--session ID] [--root DIR] -- COMMAND...
                                 Run COMMAND against HEAD plus only this session's
                                 uncommitted lines, in a temporary tree, and leave
                                 this checkout as it is. Its exit code is COMMAND's.
                                 CARGO_TARGET_DIR is the one this process was given
  review [--since REV] [--to REV] [--root DIR] [--workspace ID]
                                 Read-only local comparison between a reviewed revision
                                 (default: the last review handoff) and the current
                                 candidate (default: the working tree). Shows commit
                                 and tree identity, per-step deltas, tree-bound checks
                                 (including failed runs), missing evidence, the last
                                 reviewer handoff and unresolved concerns
  review handoff --summary TEXT [--checking-for TEXT] [--unverified TEXT]
                 [--concern TEXT]... [--rev REV] [--root DIR] [--submit --session ID]
                                 Record a short local review handoff bound to REV
                                 (default: current working tree) and append explicit
                                 unresolved concerns while carrying earlier ones forward.
                                 On acceptance, --submit starts the named producer's
                                 landing for the full commit ID in --rev.
  review resolve CONCERN_ID --disposition addressed|accepted|dismissed
                 (--evidence TEXT | --note TEXT) [--root DIR]
                                 Mark a recorded review concern resolved with an
                                 explicit reviewer disposition and evidence or a note
  check auto WORKSPACE --name NAME [--timeout-s N] -- COMMAND... | --off
                                 Off by default. When on, the daemon runs COMMAND after
                                 a session's batch of writes (Claude Code PostToolBatch,
                                 Claude Code and Codex Stop), on the exact working tree,
                                 records it as check NAME and tells that session the
                                 result at its next briefing. Without options: show it
    [COMMAND... --on-interface-change NAME2 [--timeout-s N] -- COMMAND2...]
                                 When the writes changed an indexed export that other
                                 files mention, COMMAND2 runs whole after COMMAND on the
                                 same tree, recorded as NAME2 and graded kept or broke
  wake enable WORKSPACE --host claude-code [--after-s N] [--max-per-day N] [--run-limit-s N] --request-id ID
                                 Off by default; an owner grant. When on, the daemon
                                 starts the host headless, in a Git worktree of its own,
                                 for an owner message nobody has taken for N s (600), once
                                 no session there is live: at most N a day (4), each
                                 stopped after N s (1800). It gets only what the host's
                                 own settings allow unattended
  wake disable WORKSPACE --request-id ID
                                 Turn wake off
  check flaky WORKSPACE [--name NAME] | --forget TEST [--name NAME] --request-id ID
                                 Tests that flipped on unchanged code (two results on
                                 one tree, no write between); --forget clears one
  example list WORKSPACE         Worked examples: a session's task, the definitions it
                                 added and the helpers they call, kept when a check
                                 passed after its last write. Names only, no code
  example retire WORKSPACE ID --request-id ID
                                 Offer that example to no later prompt
  integrate check WORKSPACE --onto BRANCH --name NAME [--symbols] BRANCH...
       -- COMMAND...
                                 Combine branches onto the remote's BRANCH without
                                 touching your checkout, run the command on that exact
                                 result, and record it. Reports conflicts instead,
                                 and functions BRANCH renamed that a branch still
                                 calls. [--rebase] [--adapt-renames]: as for land.
                                 --symbols also names definitions the branches changed
                                 in ways that disagree (advisory; never the result)
  land WORKSPACE --onto BRANCH --name NAME BRANCH... [--apply] [--session ID]
       [--wait-s N] [--rebase] [--adapt-renames] [--check-again -- COMMAND...]
                                 Push that combined result, only if check NAME passed
                                 on exactly its tree. Never forced. Dry run unless --apply.
                                 --apply takes the push turn for BRANCH first; if another
                                 landing has it, waits in line for it, first come first
                                 served, up to --wait-s (default 240, at most 3600; 0: do
                                 not wait; exit 7 if it does not get the turn). It then
                                 fetches, and if the push is refused because BRANCH
                                 moved, combines again and retries (3 attempts). A new
                                 tree lands only with its own passing check;
                                 --check-again runs COMMAND on it to get one. Conflicts
                                 are shown as hunks; renames that landed are followed.
                                 --rebase replays the branch's commits onto BRANCH
                                 instead of merging (linear history). --adapt-renames
                                 rewrites the branch's uses of names BRANCH renamed in
                                 one new commit on top of it, only when that is
                                 certain. Your branches are never changed.
                                 Optional --remote (default origin), --request-id
  land [COMMIT...] [--session ID] [--wait-s N] [--root DIR] [--submit] [--alone]
       [--ready]
                                 Without --onto: land your own commits (oldest first)
                                 on the integration branch that .langspan/land.json
                                 names, cherry-picked in memory onto its newest tip,
                                 only if the gate that file declares on that branch
                                 passes on exactly the result. Lands when run. Waits
                                 for the push turn, then pushes and retries as above.
                                 A failing gate prints the end of its output first.
                                 Landings that wait while a gate runs are gated
                                 together, up to 8 in one run: start several lands
                                 at once rather than one after another.
                                 With no COMMIT, the session's commit --mine commits
                                 on HEAD that the branch has no copy of. Runs the
                                 file's close_issue for each issue they fix, then
                                 starts promote --follow in the background when the
                                 file sets "promote".
                                 A COMMIT that builds on an unlanded commit of yours,
                                 or one no session made, that isn't named is refused;
                                 --alone lands it without that commit.
                                 --ready also lands every commit other sessions
                                 handed to this one (commit --mine --handoff) that
                                 the branch lacks, oldest first, in one batch. While
                                 any is ready, land without --ready is refused and
                                 names them; --alone lands only your commits.
                                 --submit hands reviewed commit IDs to a supervised
                                 landing and prints its durable receipt path.
                                 No landing without the coordinator (ADR 0054)
  ship BRANCH COMMIT... [--pr --title TEXT --body-file FILE [--base BRANCH]]
       [--remote NAME] [--root DIR]
                                 Put your own commits (oldest first) on your pull-
                                 request BRANCH without touching your checkout:
                                 cherry-picked in memory onto the remote's BRANCH, or
                                 its default branch when BRANCH is new, and pushed as
                                 a fast-forward. Never forced, never to the default
                                 branch. On a conflict nothing is pushed and the paths
                                 are named (exit 1). With --pr, opens the pull request
                                 for BRANCH on GitHub through gh (or updates title and
                                 body of the open one), prints its number and URL, and
                                 never merges; --base defaults to the default branch
  ship BRANCH --sync [--remote NAME] [--root DIR]
                                 Merge the remote's default branch into its BRANCH in
                                 memory and push the merge, as for ship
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
  promote [--merge | --dry-run | --follow] [--root DIR]
                                 Open or update the one pull request from the
                                 integration branch .langspan/land.json names to the
                                 remote's default branch, through gh: what landed
                                 since the last promotion merged, and the issues it
                                 fixes. --merge asks GitHub to merge it at that head
                                 only once every check the default branch requires
                                 passed on it, through GitHub's auto-merge while one
                                 runs (every check, when its rules can't be read;
                                 exit 7 while one runs then, 1 if one failed). Pushes nothing, unless
                                 land.json sets "snapshot": then the pull request comes
                                 from promote/COMMIT, a new branch at the integration
                                 branch's head, pushed once and never forced; a failed
                                 one is closed and replaced by the newest head.
                                 --follow runs --merge until nothing waits: while
                                 GitHub checks the pull request it waits and runs
                                 again, and once it merges it merges back and opens
                                 the next. It stops when a check fails or a pull
                                 request needs review. One per checkout; a second
                                 tells the first to run again
  dispatch run --queue FILE [--max N] [--parked FILE] [--prompt FILE[,FILE...]]
       [--host claude-code|codex] [--host-settings FILE] [--model M] [--strong-model M] [--refill N]
       [--every-s N] [--once | --dry-run] [--root DIR]
                                 Keep up to N agents (1) working through the queue's
                                 GitHub issues in this checkout: a pass every N s
                                 (120). Each pick uses the selected host on the
                                 agents' own sign-in. Codex needs CODEX_HOME and --model.
                                 Claude Code uses CLAUDE_CONFIG_DIR. Each host reads the
                                 prompt from the template (.langspan/dispatch.md).
                                 Off by default: "dispatch": true in config.json.
                                 --dry-run says what one pass would start
  dispatch status                Show the loop, running agents, parked issues and transient retries
  dispatch record-failure ISSUE ATTEMPT deterministic|transient
       --check FILE --definition BLOB --tree TREE --cause TEXT
                                 Record the cause and inputs of a failed attempt
  dispatch retry ISSUE           Release a parked attempt in this checkout
  dispatch worker-commit enable --branch BRANCH [--root DIR]
                                 Turn on the owner-only worker-commit policy for one
                                 canonical worktree root and exact local branch
                                 (refs/heads/<branch>), after verifying that the state
                                 directory and its ancestors lie outside the worker's
                                 writable sandbox. Off by default; stored in
                                 worker-commit-policy.json (0600)
  dispatch worker-commit disable --branch BRANCH [--root DIR]
                                 Revoke the worker-commit policy grant for that worktree
                                 and local branch at once
  dispatch worker-commit status [--root DIR] [--branch BRANCH]
                                 Show active worker-commit policy grants, or whether one
                                 canonical worktree and local branch is on or off
  dispatch worker-commit request --request-id ID -m MESSAGE [-m MESSAGE]... [--path PATH]...
                                 Send one typed commit request from an enrolled Codex
                                 worker over its confined per-job socket
                                 (LANGSPAN_WORKER_COMMIT_SOCKET and
                                 LANGSPAN_WORKER_COMMIT_TOKEN). Repeat -m or --message
                                 for each paragraph, in order
  land-queue WORKSPACE --onto BRANCH
                                 Who holds BRANCH's push turn and who waits for it
  land-cancel WORKSPACE --onto BRANCH --request-id ID
                                 Stop the waiting landing ID; it pushes nothing
  graph symbol WORKSPACE NAME    Where a name is defined (Rust, Python, TypeScript, Go, Java, C#, C, Ruby, PHP, C++, Kotlin, Swift)
                                 [--detail]: with its body digest, calls, callers
                                 by name, notes on its file and last check;
                                 [--renamed]: under the newest name a recorded
                                 rename of NAME leads to
  graph references WORKSPACE NAME  Where a name is mentioned
  graph impact WORKSPACE PATH    What a file exports and which files mention those names.
                                 [--depth N]: 1 to 3 levels, each the files that
                                 mention an export of the level before
                                 All three match by name and report index coverage
  graph path WORKSPACE FROM TO [--max-hops N]
                                 The shortest chains of calls from FROM to TO, at
                                 most 5, each N (1 to 6, default 4) calls at most;
                                 found by name and by import path, not type-checked
  graph map WORKSPACE [--depth D]
                                 Areas at depth D (1 to 3): files, exports and
                                 languages, and the imports and calls between them
  plan WORKSPACE --units FILE.json
                                 Split planned work into groups that touch no
                                 common file and no name one exports and another
                                 mentions. FILE: a list of {"id", "paths",
                                 "symbols"}, 1 to 32 units. Read-only; says which
                                 files a live admission holds
  graph blind-spots WORKSPACE [--limit N]
                                 Files the index cannot answer for: partial, never
                                 parsed cleanly, waiting, too large, left out of the
                                 scan, and other languages by extension
  graph inflight WORKSPACE       Exported names other worktrees of the repository
                                 added or changed and not committed, that this
                                 workspace's files mention or import
  graph export WORKSPACE --out FILE
                                 Write the source index to a new owner-only FILE
                                 (JSON Lines); it never replaces an existing file
  graph import WORKSPACE --in FILE [--apply]
                                 Dry run: how many exported files have the same
                                 content here. --apply loads those the index does
                                 not hold yet; the rest are indexed from disk
  check-write SESSION PATH... [--symbol NAME]...
                                 Before a write, for a host without hooks: per PATH
                                 (1 to 8) who holds it, lines other sessions wrote in
                                 the last 30 minutes and whether it changed since
                                 SESSION read it; per NAME (up to 16, or without any,
                                 the definitions in PATH) a peer's recent signature
                                 change, removal or body lines, matched by name.
                                 Records nothing
  graph history WORKSPACE NAME [--path PATH] [--limit N] [--before SEQ]
                                 The recorded interface changes of definitions named
                                 NAME, newest first (--limit 1 to 50, default 10):
                                 before and after, the last session that reported
                                 editing the file (not proof of authorship), its task
                                 line, notes and messages naming the file within 30
                                 minutes, and changes back to an earlier signature.
                                 Reads only
  refactor rename WORKSPACE --symbol OLD --to NEW [--session ID] [--apply]
                                 Dry run: a diff of OLD's one indexed definition and
                                 every identifier written OLD, matched by name, and
                                 the mentions left as they are (comments, strings,
                                 other files). --apply --session ID writes it as one
                                 admitted change of that session; a holder, unread
                                 lines, an incomplete scan or an unresolved site
                                 changes nothing
  refactor add-parameter WORKSPACE --symbol NAME --parameter TEXT --default TEXT
                         [--session ID] [--apply]
                                 Dry run: a diff adding TEXT last to NAME's one
                                 indexed definition and the default last to every
                                 call, matched by name. As rename, --apply writes it
                                 as one admitted change; a use that is not a call, or
                                 a list ending in a spread, keyword or default item,
                                 changes nothing
  refactor move WORKSPACE --symbol NAME --to FILE [--session ID] [--apply]
                                 Dry run: a diff moving NAME's one indexed definition
                                 to FILE, an existing Rust or Go file beside it, and
                                 rewriting each Rust path through the module it
                                 leaves. As rename, --apply writes it as one admitted
                                 change; a use a path rewrite cannot reach, or a name
                                 the definition needs from the file it leaves,
                                 changes nothing
  refactor recipe WORKSPACE --name NAME [--session ID] [--apply]
                                 Run recipes/NAME.json in the state directory, a
                                 JSON array of rename, add_parameter and move steps;
                                 never a file in the repository. Dry run: the first
                                 step's plan. --apply --session ID writes each step
                                 in order as its own admitted change, waiting for
                                 the index between them, and stops at the first that
                                 changes nothing
  recap WORKSPACE [--tag TAG]    A bounded account of one workspace: sessions, recent
                                 edits, interface changes, checks, landings, notes and
                                 messages not yet acknowledged, then withdrawn ones.
                                 --tag lists only the notes carrying TAG.
                                 --since-away (or --since-seq SEQ) adds what happened
                                 since the last interactive session before a gap of
                                 2 hours (LANGSPAN_AWAY_AFTER_MS), or since event SEQ
  trail WORKSPACE [--limit N]    Trails ended sessions left, newest first (--limit 1
                                 to 16, default 4): task line, files read and edited
                                 with line ranges, checks after the last write, files
                                 left uncommitted, and who was told. Reads only
  today [WORKSPACE] [--since RFC3339]
                                 What each session did since local midnight (or the
                                 time given), refusals by kind, checks, landings, and
                                 what is still open. Reads only; acknowledges nothing
  usage [WORKSPACE] [--since RFC3339]
                                 Tokens per session, host and model, as hooks
                                 installed with --usage on recorded them at each stop.
                                 Tokens only; a cost column appears only when
                                 prices.json in the state directory gives prices,
                                 and says it is computed from that file
  report WORKSPACE [--since RFC3339]
                                 Per session and per host kind: edits admitted, those
                                 not compared with a read, edits observed without
                                 admission, shell writes seen only after the command,
                                 reads, intents set/ended/left open, refusals,
                                 unchanged retries, briefings. Counts of recorded
                                 events (all of them without --since). Reads only
  report ledger --since TIME [--until TIME] [--rev REV] [--runs FILE] [--junit DIR]
                [--issues FILE] [--out FILE] [--root DIR]
                                 Landed commits in the window on REV's first parent
                                 (default origin/main), reverts and Fixes-landed
                                 fix-ups within 7 days of their landing, retried tests
                                 in nextest JUnit reports, CI reruns that passed and
                                 main-red and trunk-red issues opened, from files
                                 gh saved. Markdown, or the JSON with --out or --json
  report touches (--repo OWNER/NAME | --from FILE) --person LOGIN... [--since DATE]
                 [--limit N] [--save FILE]
                                 Person-touches per merged pull request, by ISO week:
                                 merges, approvals, reviews, comments, commits and
                                 needs-owner, read through gh or from a saved file
  count [--month YYYY-MM]        Refusals in one local month (default: this one), by
                                 kind and workspace, once per session, kind and files
                                 a day, and how many were retried and let through.
                                 Says what LangSpan did, not what it saved. Reads only
  collisions WORKSPACE [--open]  Refused writes and held commits still to reconcile
                                 (at most 20 open), each naming both sessions: open
                                 until the refused session's retry is admitted, expired
                                 after 24 hours. --open leaves out the closed ones.
                                 Reads only
  collision resolve WORKSPACE ID --request-id ID [--session SESSION]
                                 Mark an open collision resolved by hand, naming
                                 the session that did it (none from your own
                                 terminal). One already closed is left as it is
  git-trouble WORKSPACE [--weeks N]
                                 Per ISO week (default 26, at most 104) of the
                                 checkout's history: commits, reverts and merges
                                 that name a conflict, from `git log` (at most 20,000
                                 commits and 10 s). Then the conflicts, rejected
                                 pushes and reverts hooks saw in agents' shells.
                                 Computed here; nothing is sent. Reads only
  briefing stats WORKSPACE       Which briefed files ended sessions used: per path, written
                                 after a read, written unread, read only or unopened,
                                 and the files written that no briefing named. Counts
                                 of what sessions did after a briefing, not of what it
                                 caused. Reads only
  tokens --onto BRANCH [--days N] [--root DIR]
                                 Claude Code tokens per merged change by local day
                                 (default 14 days): usage counts from the transcripts
                                 in CLAUDE_CONFIG_DIR or ~/.claude, first-parent
                                 commits of BRANCH, process changes marked, and the
                                 confounders. No daemon. Reads only
  policy WORKSPACE               The coordination policy table in effect: each kind
                                 of case, advisory, wait or refuse, and whether it can
                                 be set. Reads only
  policy set WORKSPACE conflict refuse|wait [--wait-ms N] --request-id ID
                                 What a write meets when another session holds its file
                                 now: refuse at once (the default) or wait for the
                                 holder, up to N ms (0 to 2000, default 2000; 0 is
                                 refuse), never past half the hook's remaining budget,
                                 then compare the file again. Every other kind is fixed
  remember WORKSPACE TEXT [PATH...] [--session ID] [--symbol NAME] [--tag TAG]... [--tripwire]
                                 Keep a one-line note for the repository or for files;
                                 sessions working there are told. Survives restarts.
                                 --symbol anchors it to the one indexed definition of
                                 NAME in PATH (or the workspace); briefings then say
                                 whether that code changed since. Up to 4 tags, each
                                 1 to 32 bytes of a-z, 0-9 and '-'. --tripwire (the tag
                                 "tripwire") tells it in the tool result of another
                                 session's first write of PATH, once, not at a prompt
  forget WORKSPACE ID            Remove a note or a standing decision
  decide WORKSPACE TEXT PATH... [--keep LINE]... [--avoid LINE]... [--session ID] --request-id ID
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
  adopt SESSION [--session ID] [--root DIR]
                                 Take over the uncommitted lines an ended session left
                                 in this workspace: status --mine and commit --mine then
                                 treat them as this session's; lines another session
                                 also wrote stay shared. Refused for a live session and
                                 for one of another workspace; each adoption checks the
                                 ended session's process, so it holds as soon as that
                                 process exits. Recorded as an event.
                                 Session found as for commit --mine
  git-hook install|remove [--root DIR] [--apply]
                                 A Git pre-commit hook that holds a commit made in a
                                 terminal or an IDE once when it takes a live
                                 session's uncommitted lines. Without --apply, prints
                                 the hook. Follows core.hooksPath; refuses to replace
                                 a pre-commit hook LangSpan did not write
  git-hook run pre-commit [--root DIR]
                                 What the installed hook runs: exits 10 to hold the
                                 commit, 0 otherwise (also when the check cannot run)
  message WORKSPACE TEXT [PATH...] [--to SESSION] [--from SESSION] [--remote on] [--now]
                                 Send one line to a session, or without --to to every
                                 other session of the workspace. Without --from it is
                                 from the owner. Each recipient is told once, at its
                                 next prompt or start (Claude Code: also mid-turn).
                                 --now with --to pushes it into that session at once
                                 when the session turned pushes on; the result says
                                 whether it was pushed.
                                 --remote on also tells every session on other
                                 machines, for 30 minutes, where the owner shares
                                 messages. --to-symbol NAME tells the sessions working on a
                                 file that mentions NAME. --to-path tells each session concerned
                                 with a PATH, decided at each briefing for 30 minutes
  handoff SESSION TEXT [PATH...] Leave one line for the next other session that starts
                                 or is prompted in SESSION's workspace
  ack SESSION MESSAGE            Mark a message seen so it is not delivered again
  messages show WORKSPACE MESSAGE
                                 One message in full, as it was sent, also after it
                                 was acknowledged: what a briefing line marked
                                 "(cut; ...)" left out. Read-only
  messages status WORKSPACE MESSAGE|last [--from SESSION]
                                 Which sessions were given a message, and how; `last`
                                 is the newest one SESSION (or the owner) sent.
                                 Delivered means LangSpan recorded an acknowledgement.
                                 Whether the model read it is unknown. Read-only
  messages retract WORKSPACE MESSAGE|last [--from SESSION]
                                 Withdraw a message or handoff: copies not yet
                                 delivered are removed, and each session that received
                                 it is told once, at its next briefing, to disregard
                                 it. `last` is the sender's newest message. Without
                                 --from it is the owner, who may withdraw any message;
                                 a session may withdraw only its own
  doctor [--root DIR] [--home DIR]
                                 Say what is and is not working: coordinator, scans,
                                 index, publication, working copies lacking lines
                                 HEAD gained with no live owner, the hooks installed
                                 in DIR, and the user-level install under the home,
                                 each with whether the LangSpan skill is installed
                                 and current, and whether the coordinator's version
                                 matches the binary each hook names (read, never run).
                                 For DIR's repository: each checkout's age, changes
                                 and whether it landed, the build caches and their
                                 sizes, and the heavy builds running now on this
                                 machine
  doctor restore [--root DIR] [--apply] [PATH...]
                                 Dry run: show flagged working copies that lack lines
                                 HEAD gained. With --apply, save each leftover copy
                                 and its diff against HEAD under STATE/backups/
                                 before restoring HEAD. Skips files held by an active
                                 lease, and skips files whose last writer is still
                                 live unless PATH is named explicitly
  hosts [--home DIR]             Show each host's detection and user-level install
                                 status (none, current, outdated, other_state_dir,
                                 unknown) and its install command. Reads only
  guidance [--format agents|cursor-rules]
                                 Print LangSpan's coordination instructions for
                                 AGENTS.md or a project rule. Without hooks they
                                 are advice, not a gate
  guidance install --root DIR --file FILE [--create] [--apply]
  guidance remove --root DIR --file FILE [--apply]
                                 Show (default) or write the block into FILE under DIR
                                 between <!-- langspan:begin --> and <!-- langspan:end
                                 -->, or take out only that block; every other byte of
                                 FILE stays. A missing FILE is created only with
                                 --create. A hand-edited block stops it, with its lines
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
  notify on|off|status [--sound on|off]
                                 Desktop notices for the person (off by default): a
                                 refusal, a failed automatic check, a handoff not taken
                                 up for 10 minutes. Shown by osascript (macOS) or
                                 notify-send, at most one of a kind per 5 minutes and
                                 10 an hour; workspace, session and paths only, at most
                                 200 bytes. Sound off unless --sound on. Kept as notify
                                 and notify_sound in config.json; status names the
                                 notifier found on this PATH, or says none was
  websocket token|revoke NAME    A client token for the opt-in loopback WebSocket
                                 ("websocket" in config.json), printed once and kept
                                 only as a digest; revoke stops it at once
  watch --ndjson [--root DIR] [--max-lines N]
                                 Stream a snapshot followed by one line per event.
                                 Stop after N lines when --max-lines is given
  statusline [--root DIR] [--deadline-ms N] [--width N]
                                 Working sessions, prompts needing you, prevented
                                 conflicts and broken builds since midnight, as
                                 Claude Code's statusLine (directory from its input
                                 on stdin) or a shell prompt (--root). Never starts
                                 the coordinator; within 200 ms (100-5000) or it
                                 prints "paused · run langspan to restart", exit 0
  status --all [--after CURSOR]  Read every record, history included, one page at a
                                 time; pass the page's `next` as --after for the next
  events [--after SEQ] [--limit N] Read ordered events (default limit 100; maximum 1000)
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
  conformance run VECTORS -- ADAPTER [ARG...]
                                 Replay each scenario vector (*.json) of the folder
                                 VECTORS against a coordinator behind ADAPTER, a
                                 program that reads a starting log and timed requests
                                 on stdin and writes each answer and the events it
                                 appended (docs/protocol/README.md, "Conformance
                                 suite"); prints each vector's result and exits 1
                                 when one fails. No coordinator needs to run
  conformance adapter            The reference coordinator as such an adapter, on
                                 stdin and stdout
  compact [--keep-days N] [--apply]
                                 Delete events and receipts older than N days (default
                                 90, 7..3650) after snapshotting the state they built.
                                 A dry run unless --apply: shows what would go
  changes WORKSPACE [--after SEQ] [--limit N]
                                 Read disk and local-branch observations and scan freshness
  request JSON                   Send a complete version 3 request envelope
  hook claude-code|codex|antigravity [--event NAME] [--caller grok]
       [--workspace ID --root DIR]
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
                                 (ADR 0011). `hook gemini-cli` is refused: Gemini CLI
                                 support was removed, and the refusal names the files
                                 to clean by hand.
                                 Without --workspace and --root (the user-level form),
                                 the repository is the Git toplevel of the event's cwd;
                                 outside a repository, or where a project-level LangSpan
                                 hook covers it, the hook does nothing.
                                 Optional --ttl-ms (default 30000), --budget-ms (1500)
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
                                 --outline-reads on (off by default; Claude Code)
                                 refuses a session's first whole read
                                 of a large indexed file once, with the file's
                                 definitions and their lines as the reason.
                                 --usage on (off by default; Claude Code) records
                                 each turn's token counts from the transcript at
                                 its stop; off, no transcript is opened
  hooks install claude-code|codex|antigravity --workspace ID --root DIR
                                 [--settings FILE] [--prompt-summary off]
                                 [--code-briefing off] [--presence off]
                                 [--presence-minutes N] [--outline-reads on]
                                 [--usage on] [--skill] [--apply]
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
          [--outline-reads on] [--usage on] [--skill] [--statusline on|off]
          [--mcp-tools all|hooked] [--accept-push on] [--apply]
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
                                 Claude Code and Codex (default all). --accept-push on
                                 writes `mcp --accept-push on` for Claude Code, which
                                 shows a pushed message only when started with its
                                 development channel for server:langspan enabled
  uninstall [--home DIR] [--hosts ...] [--purge] [--apply]
                                 Remove only what install and setup wrote, the skill
                                 and the coordinator's login service included, and
                                 stop the coordinator. The state directory stays
                                 unless --purge. --hosts gemini-cli is refused and
                                 names the Gemini CLI files to clean by hand

A hook or `mcp` that finds no coordinator, where no login service is installed for
its state directory, starts `langspan daemon` in the background and logs it to
daemon.log in the state directory. LANGSPAN_AUTOSTART=off turns that off.

Every mutation requires --request-id ID, except swarm start, attach, message and stop, which
supply their own. Retry the identical ID and command after an unknown outcome;
a new operation needs a new ID. Old grants never become fresh on retry.
Admission is cooperative and does not fence filesystem writes.

State directory: --state-dir, then LANGSPAN_STATE_DIR, then XDG_STATE_HOME/langspan
or $HOME/.local/state/langspan. Optional owner-only config.json in that directory.
Use --json for the complete response, including replayed, generation, lease_valid.
Exit codes: 0 success, 1 error/unavailable or a failed check, 2 conflict, a refused
push or a target that kept moving, 3 inactive historical grant or partial commit, 4 stale source (a file
changed since the session read it), 5 inconclusive check, 6 not ready to land (no
current evidence), 7 the landing pushed nothing: the turn was busy, the line was full
or stopped, or the wait timed out or was canceled, 8 pushed
but the landing not recorded, 9 whether a push happened is not known (see its output).
"#;
