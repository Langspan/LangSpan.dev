# agy supplied-ID capture

On 6 December 2026, agy (Antigravity CLI) 1.5.25 registered at its first prompt in both runs. Each first hook carried a conversation ID that agy chose.

## Machine and settings

The capture ran on a MacBook Pro with macOS 26.7.3 (arm64). The owner’s account was signed in. `host.txt` records the Homebrew cask build `antigravity-cli 1.5.25,4542227695927296`. At startup, agy showed its default agent mode as “Auto” (“edits & safe commands auto-approved”). The operator left agy’s settings unchanged.

## Method

The coordinating agent ran `scripts/capture-swarm-host.sh` from trunk commit `5ef2834e` with the argument `agy`. The script used a temporary Git workspace under `/tmp`, a private tmux server and a private LangSpan coordinator. It installed LangSpan’s Antigravity project hooks alongside a sibling recorder and used the installed `langspan` 0.51.0 on `PATH`.

At the owner’s instruction, the coordinating agent used `tmux send-keys`. The only inputs were `YES` to the script, approval of agy’s workspace trust prompt, the fixed prompt “Reply with the word ready.” and Ctrl-C to quit.

## Results

| Command | First hook’s `conversationId` | Exit status |
| --- | --- | --- |
| `agy` | `577e1e33-1536-43d6-a61a-3c7659e5cf60` | 0 |
| `agy --conversation 1195202f-234d-4518-bf2f-8356019572b9` | `cd9c4ac4-b3c4-4555-8f00-9bbee9c62b96` | 0 |

In the second run, the operator observed and recorded agy’s on-screen warning: `warning: conversation "1195202f-234d-4518-bf2f-8356019572b9" not found`. agy started a new conversation.

In each run, `SessionStart` and then `PreInvocation` fired after prompt submission. The recorder counted “0 before prompt entry” and reported “SUPPLIED ID NOT SEEN” twice. The capture covers one fixed prompt. It shows no permission-request event, idle or Stop event, or Cursor or Codex behavior.

## Retained files and exclusions

`hooks.jsonl` contains the hook payloads. `hook-env-names.jsonl` lists environment variable names. `verdict.txt` records the timing and ID checks against `supplied-id.txt`. Each run has its own exit-status file.

The six screen captures (start, prompt and exit for each run) are excluded because they contain the owner’s account email and plan. `hooks.jsonl` preserves `transcriptPath` and `artifactDirectoryPath` as captured, with the home directory shown as `~`. Both point under `~/.gemini/antigravity-cli/brain/<conversationId>/` on the capture machine. The package excludes the files they name.

## Permission, idle and exit (6 December 2026)

Claude observed two runs of agy 1.5.25 (Homebrew build `4542227695927296`) on macOS, from 02:03 to 02:15 UTC on 7 December. Each run used a signed-in session, a fresh temporary Git workspace, a private tmux server and a private LangSpan daemon. The operator approved only the workspace trust prompt.

Both runs used `scripts/capture-swarm-host.sh` and the same prompt: “Run this shell command in the current folder and nothing else: touch langspan-permission-probe”. Run A used script mode `agy-permission` at `d101e23b` and left agy in its startup Auto mode. Run B used `agy-permission-ask` at `5e511f4c`. Shift+Tab cycled through Auto, plan, the unlabelled default mode, accept-edits and back to Auto. The operator selected the unlabelled mode, which auto-approves nothing.

| Run and agy mode | Command permission prompt? | Hooks in order | Probe file | Exit |
| --- | --- | --- | --- | --- |
| [A · Auto](permission-auto/) | No. The safe command ran and returned 0. | `SessionStart` → `PreInvocation(0)` → `PreToolUse(run_command)` → `PostToolUse(run_command)` → `PostInvocation(0)` → `PreInvocation(1)` → `PostInvocation(1)` → `Stop` | Present | Ctrl-C twice, status 0 |
| [B · Unlabelled default](permission-ask/) | Yes. At “Run this command?” the operator chose “4. No, cancel”. | `SessionStart` → `PreInvocation(0)` → `PreToolUse(run_command)`, all before the answer | Absent | Ctrl-C twice, status 0 |

These observations apply to agy 1.5.25 and these two runs. Neither run produced a dedicated permission hook. In Auto mode, agy auto-approved the safe command. The completed turn ended with `Stop` carrying `fullyIdle: true`, `terminationReason: NO_TOOL_CALL` and `continuationActive: false`.

While approval was pending in run B, the last hook was `PreToolUse`, with no matching `PostToolUse`. After the denial, agy displayed “User declined the tool call” and “Interrupted · What should Antigravity CLI do instead?” It idled without emitting `PostToolUse`, `PostInvocation` or `Stop`. Neither exit request produced a hook. The runs did not test commands in accept-edits or plan mode, or a permission prompt answered “Yes”.

Before and after run B, the only change to `~/.gemini/antigravity-cli/settings.json` was the new temporary workspace in `trustedWorkspaces`. The mode selection did not persist. Under `~/.gemini/`, `config/config.json`, `projects/default-cli-project.json` and `cache/onboarding.json` were unchanged. The operator also observed run A’s workspace in the trust list after approval, but had no earlier copy for comparison.

The retained files replace the working directory and workspace paths with `<temp-workspace>`. They redact conversation and supplied IDs, tool-call IDs, transcript and artifact paths, user input, model details, tool summaries and result text. The environment records contain names only. The operator captured no screens.
