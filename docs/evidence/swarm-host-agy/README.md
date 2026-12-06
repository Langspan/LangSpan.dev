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
