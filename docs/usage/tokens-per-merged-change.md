# Tokens per merged change

**For:** teams that want to watch the token overhead of their whole process
over time.
**Covers:** `langspan tokens`, its options and `--json` fields, how each
figure is computed and what it can't tell you.
**Before you start:** Claude Code transcripts on this machine, and a local
repository with the branch changes merge onto. No coordinator is needed.

## Show tokens per merged change

`tokens` shows how many Claude Code tokens each merged change took, day by
local day. It doesn't measure what LangSpan adds or saves: the
[coordination benchmark](../../benchmarks/coordination/README.md) is the
controlled measurement.

```text
$ ./target/release/langspan tokens --onto main --days 3
Claude Code tokens per merged change on main, by local day
2026-11-25: 4 merged, 25.4M tokens per change (3.1M uncached input, 0.2M output)
2026-11-26: 6 merged, 19.1M tokens per change (2.4M uncached input, 0.1M output)  [process change: AGENTS.md]
2026-11-27: no merged change, 4.0M tokens
Read the usage counts of 9120 messages in 212 transcripts under /Users/me/.claude/projects; no prompts, code or credentials.
Confounders:
- Tokens are every Claude Code session in this folder, including work on other repositories and work never merged.
- A merged change is one first-parent commit; changes differ in size and difficulty.
- The trend reflects the whole process (models, prompts, tasks, people), not LangSpan alone; the coordination benchmark is the controlled measurement.
- Other hosts' sessions and deleted transcripts are not counted.
```

The figures in this example are illustrative, not a measurement.

| Option | Effect |
| --- | --- |
| `--onto BRANCH` | The branch changes merge onto. |
| `--root DIR` | The repository; the current directory by default. |
| `--days N` | How many local days to show, ending today: 14 by default, at most 90. |
| `--json` | The fields below. |

`tokens` changes nothing.

## The method

```mermaid
flowchart LR
    Tx["Claude Code transcripts<br/>under projects"] -->|"usage per message ID, once"| Days["Tokens by local day"]
    Git["First-parent commits<br/>of --onto"] -->|"committer time"| Merged["Merged changes by local day"]
    Days -->|"divided by"| Per["Tokens per change"]
    Merged -->|"into"| Per
```

*Figure 1. `tokens` sums transcript usage by local day, counts the merged
changes on the same days, and divides one by the other.*

The same transcripts, history and time zone always give the same answer,
whatever order the files are read in.

| Term | Definition |
| --- | --- |
| Tokens | The `usage` of every `assistant` line in the `.jsonl` transcripts under `projects` in the Claude Code folder: `CLAUDE_CONFIG_DIR` when it's set, else `~/.claude`. |
| Total | Input, cache writes, cache reads and output. |
| Uncached input | Input and cache writes: what wasn't served from the cache. |
| Output | Output tokens. No dollar amounts are shown. |
| A merged change | A first-parent commit of `--onto`, on the local day of its committer time. Every first-parent commit is visited, so one whose date is older than its parent's doesn't hide the commits before it. |
| A process change | A merged change that touches an `AGENTS.md`, a `CLAUDE.md` or a file under `.claude/`, including renaming one away. The day shows those paths. |
| Per change | The day's tokens divided by its merged changes, rounded down. A day without a merged change shows its tokens and no per-change figure. |
| Days | Local, in the system's time zone (`TZ` is honored). |

Claude Code writes one line per content block, each repeating its message's
usage. A resumed session copies earlier lines into its new file. So each
message ID is counted once: each count takes its largest value across those
copies, and the message falls on the day of its earliest time.

### What is read

Only the message ID, time and the four usage counts are kept from each line.
Prompts, code, tool output and credentials are not stored or printed.

| Bound | Detail |
| --- | --- |
| Files | Only files changed during the window, and the day before it. |
| Links | Not followed. |
| Depth | The walk goes four directories deep. |
| Line size | A line over 4 MiB is skipped. |
| Unreadable usage | A line whose usage can't be read (one still being written, say) is counted and shown, not guessed. |
| Transcripts | More than 20,000 changed in the window is an error: ask for fewer days. |

## JSON fields

| Field | Meaning |
| --- | --- |
| `onto` | The branch. |
| `transcripts` | The folder read. |
| `files`, `messages` | How many were read. |
| `unread_lines` | Lines whose usage couldn't be read. |
| `days` | One entry per day: `day` (`YYYY-MM-DD`), `merged`, `tokens`, `per_change` and `process_changes`. `tokens` and `per_change` each have `total`, `uncached_input` and `output`; `per_change` is `null` without a merged change. |
| `confounders` | The confounders printed with the answer. |

## What it can't tell you

Each answer lists its confounders. Read the trend as the whole process
changing: models, prompts, the mix of tasks and who is working all move it.
The folder holds every Claude Code session on this machine, including work on
other repositories and work that never merged, and nothing from other hosts.
A change counts the same whatever its size.

| Error | What to do |
| --- | --- |
| The Claude Code folder has no `projects` (exit status 1) | Set `CLAUDE_CONFIG_DIR`. |
| The branch can't be read (exit status 1) | Check `--onto` and `--root`. |

## Check that it worked

Run `langspan tokens --onto main --days 1`. It prints today's line and the
number of messages and transcripts it read.

## Next steps

- [Tokens per session](tokens-per-session.md)
- [Person-touches per merged change](person-touches-per-merged-change.md)
- [Deliver value first](value-first-delivery.md)
