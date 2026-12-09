"""PreToolUse hook: close an issue as completed only when trunk CI is green.

Claude Code sends the Bash call as JSON on stdin. A command without `gh issue
close` passes at once, with no output and no `gh` call. `--reason "not planned"`
always passes. Any other close names a commit: the first 7-40 digit hex SHA in
`--comment` that is on origin/trunk, else origin/trunk's head. Every workflow
run on trunk for that commit must have finished with conclusion success. No
runs, a run still going, or a `gh` or `git` failure denies the call, with the
reason. Standard library only.
"""

import json
import os
import re
import shlex
import shutil
import subprocess
import sys

CLOSE = re.compile(r"\bgh\b.*\bissue\b.*\bclose\b", re.S)
SHA = re.compile(r"\b[0-9a-fA-F]{7,40}\b")
ISSUE_URL = re.compile(r"^https?://[^/]+/([^/]+/[^/]+)/issues/\d+")
OPERATORS = {"&&", "||", ";", "|", "&", ";;", "(", ")", "|&"}
VALUED = {"-R": "repo", "--repo": "repo", "-r": "reason", "--reason": "reason",
          "-c": "comment", "--comment": "comment", "--duplicate-of": None}
GH_TIMEOUT = 20


def deny(reason):
    json.dump({"hookSpecificOutput": {
        "hookEventName": "PreToolUse",
        "permissionDecision": "deny",
        "permissionDecisionReason": f"issue-close guard: {reason}",
    }}, sys.stdout)
    sys.exit(0)


def closes(command):
    """Each `gh issue close` in COMMAND as a dict of repo, reason and comment."""
    lexer = shlex.shlex(command, posix=True, punctuation_chars=True)
    lexer.whitespace_split = True
    segment, found = [], []
    for token in list(lexer) + [";"]:
        if token not in OPERATORS:
            segment.append(token)
            continue
        for at, word in enumerate(segment):
            if os.path.basename(word) == "gh" and segment[at + 1:at + 3] == ["issue", "close"]:
                found.append(parse_close(segment[at + 3:]))
                break
        segment = []
    return found


def parse_close(args):
    close = {"repo": None, "reason": None, "comment": "", "issue": None}
    words = iter(args)
    for word in words:
        name, eq, value = word.partition("=")
        if name in VALUED and name.startswith("--") and eq:
            pass
        elif word in VALUED:
            name, value = word, next(words, "")
        elif word[:2] in VALUED and not word.startswith("--"):
            name, value = word[:2], word[2:]
        else:
            if not word.startswith("-") and close["issue"] is None:
                close["issue"] = word
            continue
        if VALUED[name]:
            close[VALUED[name]] = value
    url = ISSUE_URL.match(close["issue"] or "")
    if url and close["repo"] is None:
        close["repo"] = url.group(1)
    return close


def gh_path():
    found = shutil.which("gh")
    if found:
        return found
    for path in ("/opt/homebrew/bin/gh", "/usr/local/bin/gh"):
        if os.access(path, os.X_OK):
            return path
    return None


def git(cwd, *args):
    result = subprocess.run(["git", *args], cwd=cwd, capture_output=True, text=True, timeout=10)
    return result.stdout.strip() if result.returncode == 0 else None


def landing_commit(cwd, comment):
    """The comment's first SHA on origin/trunk, else origin/trunk's head."""
    for word in SHA.findall(comment):
        full = git(cwd, "rev-parse", "--verify", "--quiet", f"{word}^{{commit}}")
        if full and git(cwd, "merge-base", "--is-ancestor", full, "origin/trunk") is not None:
            return full, f"{full[:12]} (named in the comment)"
    head = git(cwd, "rev-parse", "--verify", "--quiet", "origin/trunk^{commit}")
    if not head:
        deny("origin/trunk is unknown in this checkout; run `git fetch origin` and try again.")
    return head, f"origin/trunk head {head[:12]}"


def check_green(close, cwd):
    gh = gh_path()
    if gh is None:
        deny("`gh` is not installed or not on PATH, so trunk CI can't be checked.")
    commit, label = landing_commit(cwd, close["comment"])
    argv = [gh, "run", "list", "--branch", "trunk", "--commit", commit, "--limit", "100",
            "--json", "status,conclusion,name"]
    if close["repo"]:
        argv += ["-R", close["repo"]]
    try:
        result = subprocess.run(argv, cwd=cwd, capture_output=True, text=True, timeout=GH_TIMEOUT)
    except (OSError, subprocess.TimeoutExpired) as error:
        deny(f"`gh run list` failed ({error}); trunk CI for {label} is unknown.")
    if result.returncode != 0:
        detail = (result.stderr.strip().splitlines() or [f"exit {result.returncode}"])[-1]
        deny(f"`gh run list` failed ({detail}); trunk CI for {label} is unknown. "
             "Run `gh auth status` and try again.")
    try:
        runs = json.loads(result.stdout)
    except ValueError:
        deny(f"`gh run list` printed no JSON; trunk CI for {label} is unknown.")
    if not runs:
        deny(f"trunk has no workflow runs for {label} yet. Wait for CI, or name a pushed "
             "trunk head in --comment.")
    going = sorted(run.get("name", "?") for run in runs if run.get("status") != "completed")
    if going:
        deny(f"trunk CI for {label} is still running ({', '.join(going)}). "
             "Close the issue after it finishes green.")
    red = sorted(f"{run.get('name', '?')}: {run.get('conclusion') or 'none'}"
                 for run in runs if run.get("conclusion") != "success")
    if red:
        deny(f"trunk CI for {label} is not green ({'; '.join(red)}). Leave the issue open "
             "until trunk CI passes, or close it with --reason \"not planned\" if it isn't fixed.")


def main():
    try:
        event = json.load(sys.stdin)
        command = event["tool_input"]["command"]
    except (ValueError, KeyError, TypeError):
        return
    if not isinstance(command, str) or not CLOSE.search(command):
        return
    try:
        found = closes(command)
    except ValueError as error:
        deny(f"can't read the command ({error}); write `gh issue close` as a plain command.")
    cwd = event.get("cwd") or os.getcwd()
    for close in found:
        if (close["reason"] or "").strip().lower().replace("_", " ") == "not planned":
            continue
        check_green(close, cwd)


if __name__ == "__main__":
    main()
