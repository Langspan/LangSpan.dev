"""Where LangSpan's extra context goes in one shared checkout (issue #844).

    python3 context_split.py extract RUN_DIR... --output EXTRACT.json
    python3 context_split.py report EXTRACT.json --output SPLIT.md

`extract` reads every `shared` and `langspan_shared` trial under the matrix
directories RUN_DIR and keeps, for each session, only numbers: the
input-side tokens of each model call (input, cache read and cache write,
from the transcript's usage) and, for each piece of text a LangSpan hook
added, the call it first reached, its kind and its size in bytes. The
extract names no path and holds no session text, so it can be published.

`report` splits `langspan_shared`'s extra input-side tokens over `shared`
into what each part costs on every call it stays in context:

- the skill, appended to the system prompt, is in every call. Its tokens
  are measured from the records, not estimated from its size: across the
  session pairs (the same trial and session in both arms), the first
  call's difference is fitted against the bytes the hooks added before
  that call. The intercept is the skill's tokens per call (with the
  prompts' few differing words); the slope is tokens per byte of hook text.
- each briefing and notice is read again by every later call, so it costs
  its bytes times that slope times the calls from the one it reached on.
- the remainder is what is left: other differences between the arms'
  sessions, such as their own tool output and the number of calls.
"""

import argparse
import json
import re
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

import driver  # noqa: E402

VERSION = 1
ARMS = ("shared", "langspan_shared")
# What a hook's text is, by how each line starts. A line that starts no
# part is a notice; a blank line belongs to the part above it.
PARTS = (
    ("header", re.compile(r"LangSpan: other agent sessions|LangSpan, changes since|Messages from other sessions")),
    ("peer_sessions", re.compile(r"- \S+ session [0-9a-f]")),
    ("messages", re.compile(r"- From ")),
    ("source_index", re.compile(r"LangSpan source index|- \"")),
    ("footer", re.compile(r"A file another session is editing|\(\d+ (unchanged|more) |\(Your session ID")),
    ("session_id", re.compile(r"Your LangSpan session ID")),
)
NOTICES = "notices"   # other lines: interface changes, edited reads, the checkout changing
HOLDS = "holds"       # a refused call's reason, which the session reads as its result
SKILL = "skill"
ORDER = ("skill", "peer_sessions", "header", "source_index", "footer", "notices", "messages", "session_id", "holds")
START_EVENTS = ("SessionStart", "UserPromptSubmit")
# The tokens a call reads, as the record's cost counts them.
INPUT_SIDE = ("input", "cache_read", "cache_creation")
LANGSPAN_COMMAND = re.compile(r"\blangspan\s+([a-z][a-z-]*)")


def bounded_text(path):
    with open(path, "rb") as source:
        body = source.read(driver.MAX_CONFIG_BYTES + 1)
    if len(body) > driver.MAX_CONFIG_BYTES:
        raise ValueError("%s exceeds its input bound" % path)
    return body.decode("utf-8")


def calls(events):
    """Each model call's input-side tokens, in order, the call each tool
    use was made in, and how often each `langspan` command was run. A call
    is one message ID: the stream repeats it for each content block."""
    tokens, made_in, commands = {}, {}, {}
    for event in events:
        message = event.get("message") if event.get("type") == "assistant" else None
        if not isinstance(message, dict) or not isinstance(message.get("id"), str):
            continue
        usage = message.get("usage") or {}
        tokens.setdefault(message["id"], sum(usage.get(driver.TOKEN_FIELDS[name], 0) for name in INPUT_SIDE))
        for block in message.get("content") or []:
            if isinstance(block, dict) and block.get("type") == "tool_use" and block.get("id") not in made_in:
                made_in[block.get("id")] = len(tokens) - 1
                command = (block.get("input") or {}).get("command")
                for name in LANGSPAN_COMMAND.findall(command if isinstance(command, str) else ""):
                    commands[name] = commands.get(name, 0) + 1
    return list(tokens.values()), made_in, commands


def parts(text):
    """The bytes of each part of one hook's TEXT, by `PARTS`."""
    found, part = {}, "header"
    for line in text.split("\n"):
        stripped = line.strip()
        if stripped:
            part = next((name for name, start in PARTS if start.match(stripped)), NOTICES)
        found[part] = found.get(part, 0) + len((line + "\n").encode())
    return found


def injections(hook_lines, made_in):
    """Each piece of hook text as [call, part, bytes], where call is the
    first model call that reads it, and the bytes no call could be found
    for. A hook at session start reaches the first call; a hook after a
    tool use reaches the call after the one that made it (a batch's hook,
    which names no tool use, follows the last tool use logged before it)."""
    placed, unplaced, last = [], 0, None
    for row in sorted(hook_lines, key=lambda row: row.get("at") or ""):
        last = row.get("tool_use_id") or last
        try:
            output = json.loads((row.get("stdout") or "").strip() or "{}")
        except ValueError:
            continue
        hook = output.get("hookSpecificOutput") if isinstance(output, dict) else None
        if not isinstance(hook, dict):
            continue
        texts = [(None, hook.get("additionalContext")), (HOLDS, hook.get("permissionDecisionReason"))]
        anchor = None if row.get("event") in START_EVENTS else (row.get("tool_use_id") or last)
        at = 0 if anchor is None else made_in.get(anchor)
        for kind, text in texts:
            if not isinstance(text, str) or not text:
                continue
            sizes = {HOLDS: len(text.encode())} if kind else parts(text)
            if at is None:
                unplaced += sum(sizes.values())
                continue
            placed += [[at + 1 if anchor else 0, part, size] for part, size in sizes.items()]
    return placed, unplaced


def extract(paths):
    """The extract of every shared-checkout trial under the matrix
    directories PATHS. Raises ValueError for a trial without its record."""
    trials = []
    for path in paths:
        for directory in sorted(Path(path).iterdir()):
            arm = next((arm for arm in ARMS if directory.name.endswith("-" + arm)), None)
            if not directory.is_dir() or arm is None:
                continue
            if not (directory / "record.json").is_file():
                raise ValueError("trial %s has no record.json" % directory.name)
            record = json.loads(bounded_text(directory / "record.json"))
            sessions = []
            for index in range(1, record["sessions"] + 1):
                stdout = sorted(directory.glob("runner/*/agent-s%d.stdout" % index))
                tokens, made_in, commands = calls(driver.transcript_events(bounded_text(stdout[-1]))) if stdout \
                    else ([], {}, {})
                hooks = directory / ("hooks-s%d.jsonl" % index)
                rows = [json.loads(line) for line in bounded_text(hooks).splitlines() if line.strip()] \
                    if hooks.is_file() else []
                placed, unplaced = injections(rows, made_in)
                sessions.append({"calls": tokens, "injections": placed, "unplaced_bytes": unplaced,
                                 "langspan_commands": dict(sorted(commands.items()))})
            reported = ((record.get("cost") or {}).get("run") or {}).get("tokens")
            reported = sum(reported[name] for name in INPUT_SIDE) if reported else None
            counted = sum(sum(session["calls"]) for session in sessions)
            if reported is not None and counted != reported:
                raise ValueError("trial %s: its transcripts' calls hold %d input-side tokens and its record %d; "
                                 "extract the run directory the record was written from" % (directory.name, counted,
                                                                                            reported))
            trials.append({"trial": directory.name[: -len(arm) - 1], "arm": arm, "family": record["family"],
                           "sessions": record["sessions"], "seed": record["seed"],
                           "tasks_accepted": record["tasks_accepted"], "session_calls": sessions})
    return {"version": VERSION, "trials": trials}


def pairs(found):
    """(langspan_shared session, shared session) for the same trial and
    session index, wherever both made a call."""
    shared = {t["trial"]: t for t in found["trials"] if t["arm"] == "shared"}
    for trial in found["trials"]:
        twin = shared.get(trial["trial"])
        if trial["arm"] != "langspan_shared" or twin is None:
            continue
        for ours, theirs in zip(trial["session_calls"], twin["session_calls"]):
            if ours["calls"] and theirs["calls"]:
                yield trial, ours, theirs


def fit(found):
    """Least squares of the first call's token difference on the hook bytes
    that call held: (skill tokens per call, tokens per byte, pairs, largest
    residual)."""
    points = [(sum(size for at, _, size in ours["injections"] if at == 0), ours["calls"][0] - theirs["calls"][0])
              for _, ours, theirs in pairs(found)]
    if len(points) < 3 or len({x for x, _ in points}) < 2:
        raise ValueError("the fit needs at least 3 session pairs with different start bytes; found %d" % len(points))
    n = len(points)
    mean_x, mean_y = sum(x for x, _ in points) / n, sum(y for _, y in points) / n
    slope = sum((x - mean_x) * (y - mean_y) for x, y in points) / sum((x - mean_x) ** 2 for x, _ in points)
    intercept = mean_y - slope * mean_x
    residual = max(abs(y - intercept - slope * x) for x, y in points)
    return intercept, slope, n, residual


def split(found):
    """The extra input-side tokens of `langspan_shared` over `shared`, over
    every session pair, by part, with the remainder."""
    intercept, slope, n, residual = fit(found)
    by_part = dict.fromkeys(ORDER, 0.0)
    ours_total = theirs_total = calls_ours = calls_theirs = 0
    trials, unplaced, commands = set(), 0, {}
    for trial, ours, theirs in pairs(found):
        trials.add(trial["trial"])
        count = len(ours["calls"])
        ours_total, theirs_total = ours_total + sum(ours["calls"]), theirs_total + sum(theirs["calls"])
        calls_ours, calls_theirs = calls_ours + count, calls_theirs + len(theirs["calls"])
        by_part[SKILL] += intercept * count
        for at, part, size in ours["injections"]:
            by_part[part] += slope * size * max(count - at, 0)
        unplaced += ours["unplaced_bytes"]
        for name, times in ours["langspan_commands"].items():
            commands[name] = commands.get(name, 0) + times
    accepted = {arm: sum(t["tasks_accepted"] or 0 for t in found["trials"] if t["arm"] == arm and t["trial"] in trials)
                for arm in ARMS}
    return {"pairs": n, "trials": len(trials), "skill_tokens_per_call": intercept, "tokens_per_byte": slope,
            "largest_residual": residual, "ours": ours_total, "theirs": theirs_total,
            "calls": {"langspan_shared": calls_ours, "shared": calls_theirs}, "accepted": accepted,
            "by_part": by_part, "remainder": ours_total - theirs_total - sum(by_part.values()),
            "unplaced_bytes": unplaced, "langspan_commands": dict(sorted(commands.items(), key=lambda c: -c[1]))}


def report(found):
    s = split(found)
    extra = s["ours"] - s["theirs"]
    tasks = s["accepted"]["langspan_shared"]

    def row(name, tokens):
        return "| %s | %s | %s | %.1f%% |" % (name, format(round(tokens), ","),
                                               format(round(tokens / tasks), ",") if tasks else "unknown",
                                               100 * tokens / extra if extra else 0)

    lines = [
        "# Context split, `langspan_shared` against `shared`",
        "",
        "Generated by `context_split.py report` from the extract; not edited.",
        "",
        "| | |", "| --- | --- |",
        "| Trial pairs, session pairs | %d, %d |" % (s["trials"], s["pairs"]),
        "| Calls, `shared` and `langspan_shared` | %d, %d |" % (s["calls"]["shared"], s["calls"]["langspan_shared"]),
        "| Tasks accepted, `shared` and `langspan_shared` | %d, %d |" % (s["accepted"]["shared"], tasks),
        "| Input-side tokens per call, `shared` and `langspan_shared` | %s, %s |" % (
            format(round(s["theirs"] / s["calls"]["shared"]), ","),
            format(round(s["ours"] / s["calls"]["langspan_shared"]), ",")),
        "| Input-side tokens per accepted task, `shared` and `langspan_shared` | %s, %s |" % (
            format(round(s["theirs"] / s["accepted"]["shared"]), ","), format(round(s["ours"] / tasks), ",")),
        "| Skill, tokens on every call (fit intercept) | %s |" % format(round(s["skill_tokens_per_call"]), ","),
        "| Hook text, tokens per byte (fit slope) | %.3f |" % s["tokens_per_byte"],
        "| Largest fit residual, tokens | %d |" % round(s["largest_residual"]),
        "| Hook bytes placed at no call | %d |" % s["unplaced_bytes"],
        "",
        "Extra input-side tokens of `langspan_shared` over `shared`, by part:",
        "",
        "| Part | Tokens | Per task accepted in `langspan_shared` | Share of the extra |",
        "| --- | --- | --- | --- |",
    ]
    lines += [row(part, s["by_part"][part]) for part in ORDER if s["by_part"][part]]
    lines += [row("remainder", s["remainder"]), row("**extra, all parts**", extra), "",
              "`langspan` commands the sessions ran: " +
              (", ".join("`%s` %d" % item for item in s["langspan_commands"].items()) or "none"), ""]
    return "\n".join(lines)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    commands = parser.add_subparsers(dest="command", required=True)
    take = commands.add_parser("extract", help="keep the numbers of every shared-checkout trial")
    take.add_argument("paths", nargs="+", type=Path, help="matrix directories")
    take.add_argument("--output", type=Path, required=True)
    document = commands.add_parser("report", help="write the split from an extract")
    document.add_argument("extract", type=Path)
    document.add_argument("--output", type=Path, required=True)
    args = parser.parse_args(argv)
    try:
        if args.command == "extract":
            body = json.dumps(extract(args.paths), separators=(",", ":")) + "\n"
        else:
            found = json.loads(bounded_text(args.extract))
            if found.get("version") != VERSION:
                raise ValueError("%s has version %s; this report reads version %d" % (args.extract, found.get("version"), VERSION))
            body = report(found)
    except (OSError, ValueError, KeyError, TypeError) as error:
        print(json.dumps({"error": "%s: %s" % (type(error).__name__, error)}), file=sys.stderr)
        return 2
    args.output.write_text(body, encoding="utf-8")
    print(json.dumps({"output": str(args.output)}))
    return 0


if __name__ == "__main__":
    sys.exit(main())
