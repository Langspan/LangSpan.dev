"""PreToolUse hook: close an issue as completed only when trunk CI is green.

Claude Code sends the Bash call as JSON on stdin. A command that closes no
issue passes at once, with no output and no `gh` call. A close is
`gh issue close`, a GraphQL closeIssue or updateIssue to CLOSED, or
`gh api` on an issue with state=closed or a JSON body (`--input`), whose
state can't be read. One with
reason "not planned" always passes. Any other close names a commit: the first
7-40 digit hex SHA in `--comment` that is on origin/trunk, else origin/trunk's
head. Every workflow run on trunk for that commit must have finished with
conclusion success. No runs, a run still going, a `gh` or `git` failure, a
guard error or running out of time denies the call, with the reason: Claude
Code lets the call run when a hook crashes or times out, so every failure
here is a denial. Standard library only.
"""

import json
import os
import re
import shlex
import shutil
import signal
import subprocess
import sys
import time

GH = re.compile(r"\bgh\b", re.I)
HEREDOC = re.compile(r"(?<!<)<<(?!<)(-?)\s*(['\"]?)([A-Za-z_][A-Za-z0-9_]*)\2")
SHELL_FED = re.compile(r"\b(?:ba|z|da|k|fi)?sh\b|\b(?:ssh|eval|source|xargs|python3?|perl|ruby|node)\b")
MAY_CLOSE = re.compile(r"close|\bapi\b", re.I)
SHA = re.compile(r"\b[0-9a-fA-F]{7,40}\b")
ISSUE_URL = re.compile(r"^https?://[^/]+/([^/]+/[^/]+)/issues/\d+")
ISSUE_PATH = re.compile(r"^(?:https?://[^/]+)?/?repos/([^/]+)/([^/]+)/issues/\d+/?$")
GRAPHQL_CLOSE = re.compile(r"closeIssue|updateIssue[\s\S]*\bstate\s*:\s*CLOSED", re.I)
PUNCTUATION = "();<>|&\n"
CLOSE_FLAGS = {"-R": "repo", "--repo": "repo", "-r": "reason", "--reason": "reason",
               "-c": "comment", "--comment": "comment", "--duplicate-of": None}
API_FLAGS = {"-X": "method", "--method": "method", "-f": "field", "-F": "field",
             "--field": "field", "--raw-field": "field", "-H": None, "--header": None,
             "-q": None, "--jq": None, "-t": None, "--template": None, "--input": "input",
             "-p": None, "--preview": None, "--hostname": None, "--cache": None}
DEADLINE_S = 20.0


def may_close(text):
    text = text.replace("\\\n", "")
    return bool(GH.search(text) and MAY_CLOSE.search(text))


class Deny(Exception):
    pass


def deny(reason):
    json.dump({"hookSpecificOutput": {
        "hookEventName": "PreToolUse",
        "permissionDecision": "deny",
        "permissionDecisionReason": f"issue-close guard: {reason}",
    }}, sys.stdout)
    sys.exit(0)


def without_heredocs(command):
    """COMMAND without its here-documents' bodies, which are data, not commands.

    Only for deciding to skip a command or to deny one that can't be parsed: a
    body inside `$(cat <<EOF ...)` is an argument, so the parse reads the full text.
    A body fed to a shell (or one that might be) is kept: it is commands.
    """
    lines, out, at = command.split("\n"), [], 0
    while at < len(lines):
        line = lines[at]
        out.append(line)
        at += 1
        if SHELL_FED.search(line):
            continue
        for strip_tabs, _, delimiter in HEREDOC.findall(line):
            end = next((i for i in range(at, len(lines))
                        if (lines[i].lstrip("\t") if strip_tabs else lines[i]) == delimiter), None)
            if end is None:
                break
            at = end + 1
    return "\n".join(out)


def without_comments(command):
    """COMMAND with line continuations joined and its unquoted `#` comments left out."""
    out, quote, at = [], None, 0
    while at < len(command):
        char = command[at]
        if char == "\\" and quote != "'" and command[at + 1:at + 2] == "\n":
            at += 2
            continue
        if char == "\\" and quote != "'" and at + 1 < len(command):
            out.append(command[at:at + 2])
            at += 2
            continue
        if quote:
            quote = None if char == quote else quote
        elif char in "'\"":
            quote = char
        elif char == "#" and (not out or out[-1] in " \t\r" + PUNCTUATION):
            end = command.find("\n", at)
            at = len(command) if end < 0 else end
            continue
        out.append(char)
        at += 1
    return "".join(out)


def segments(command):
    """COMMAND's simple commands, split at newlines and shell operators."""
    lexer = shlex.shlex(without_comments(command), posix=True, punctuation_chars=PUNCTUATION)
    lexer.commenters = ""
    lexer.whitespace = " \t\r"
    lexer.whitespace_split = True
    segment = []
    for token in list(lexer) + ["\n"]:
        if token and all(c in PUNCTUATION for c in token):
            if segment:
                yield segment
            segment = []
        else:
            segment.append(token)


def options(args, table):
    """(values by TABLE's name, positional words) of ARGS; values are lists."""
    values, words = {}, []
    args = iter(args)
    for word in args:
        name, eq, value = word.partition("=")
        if name.startswith("--") and name in table and eq:
            pass
        elif word in table:
            name, value = word, next(args, "")
        elif word[:2] in table and not word.startswith("--") and len(word) > 2:
            name, value = word[:2], word[2:].removeprefix("=")
        else:
            if not word.startswith("-"):
                words.append(word)
            continue
        if table[name]:
            values.setdefault(table[name], []).append(value)
    return values, words


def closes(command):
    """Each close in COMMAND as a dict of repo, reason and comment."""
    found = []
    for segment in segments(command):
        at = next((i for i, word in enumerate(segment) if os.path.basename(word).lower() == "gh"), None)
        if at is None:
            continue
        env_repo = next((w.split("=", 1)[1] for w in segment[:at] if w.startswith("GH_REPO=")), None)
        values, words = options(segment[at + 1:], {**CLOSE_FLAGS, **API_FLAGS})
        if words[:2] == ["issue", "close"]:
            close = close_args(segment[at + 1:], values)
        elif words[:1] == ["api"]:
            close = api_close(values, words[1:])
        else:
            continue
        if close is not None:
            close["repo"] = close["repo"] or env_repo or os.environ.get("GH_REPO") or None
            found.append(close)
    return found


def close_args(args, global_values):
    values, words = options(args, CLOSE_FLAGS)
    issue = words[2] if len(words) > 2 else ""
    url = ISSUE_URL.match(issue)
    repo = (values.get("repo") or global_values.get("repo") or [None])[-1]
    return {
        "repo": repo or (url.group(1) if url else None),
        "reason": (values.get("reason") or [""])[-1],
        "comment": " ".join(values.get("comment", [])),
    }


def api_close(values, words):
    fields = dict(f.partition("=")[::2] for f in values.get("field", []))
    text = " ".join(values.get("field", []))
    graphql = words[:1] == ["graphql"]
    if GRAPHQL_CLOSE.search(text) or graphql and (
            values.get("input") or any(v.startswith("@") or v.strip().upper() == "CLOSED"
                                       or "$(" in v or "`" in v for v in fields.values())):
        return {"repo": None, "reason": "not planned" if "NOT_PLANNED" in text.upper() else "", "comment": ""}
    path = ISSUE_PATH.match(words[0]) if words else None
    method = (values.get("method") or ["POST"])[-1].upper()
    closed = fields.get("state", "").strip().lower() == "closed"
    if not path or method == "GET" or not (closed or values.get("input")):
        return None
    owner, name = path.groups()
    repo = None if "{" in owner + name or ":" in owner + name else f"{owner}/{name}"
    return {"repo": repo, "reason": fields.get("state_reason", ""), "comment": ""}


def remaining(deadline):
    left = deadline - time.monotonic()
    if left <= 0:
        raise Deny("trunk CI couldn't be checked in time; try again.")
    return left


def run(argv, cwd, deadline):
    """(exit status, stdout, stderr) of ARGV, killed with its children at DEADLINE."""
    remaining(deadline)
    child = subprocess.Popen(argv, cwd=cwd, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                             stderr=subprocess.PIPE, text=True, start_new_session=True)
    try:
        out, err = child.communicate(timeout=remaining(deadline))
    except subprocess.TimeoutExpired:
        os.killpg(child.pid, signal.SIGKILL)
        child.communicate()
        raise Deny(f"`{' '.join(argv[1:3])}` didn't answer in time; trunk CI is unknown. Try again.") from None
    return child.returncode, out, err


def git(cwd, deadline, *args):
    status, out, _ = run(["git", *args], cwd, deadline)
    return out.strip() if status == 0 else None


def gh_path():
    found = shutil.which("gh")
    if found:
        return found
    for path in ("/opt/homebrew/bin/gh", "/usr/local/bin/gh"):
        if os.access(path, os.X_OK):
            return path
    raise Deny("`gh` is not installed or not on PATH, so trunk CI can't be checked.")


def landing_commit(cwd, comment, deadline):
    """The comment's first SHA on origin/trunk, else origin/trunk's head."""
    for word in SHA.findall(comment):
        full = git(cwd, deadline, "rev-parse", "--verify", "--quiet", f"{word}^{{commit}}")
        if full and git(cwd, deadline, "merge-base", "--is-ancestor", full, "origin/trunk") is not None:
            return full, f"{full[:12]} (named in the comment)"
    head = git(cwd, deadline, "rev-parse", "--verify", "--quiet", "origin/trunk^{commit}")
    if not head:
        raise Deny("origin/trunk is unknown in this checkout; run `git fetch origin` and try again.")
    return head, f"origin/trunk head {head[:12]}"


def check_green(gh, repo, commit, label, cwd, deadline):
    argv = [gh, "run", "list", "--branch", "trunk", "--commit", commit, "--limit", "100",
            "--json", "status,conclusion,name"]
    if repo:
        argv += ["-R", repo]
    status, out, err = run(argv, cwd, deadline)
    if status != 0:
        detail = (err.strip().splitlines() or [f"exit {status}"])[-1]
        raise Deny(f"`gh run list` failed ({detail}); trunk CI for {label} is unknown. "
                   "Run `gh auth status` and try again.")
    try:
        runs = json.loads(out)
    except ValueError:
        runs = None
    if not isinstance(runs, list) or not all(isinstance(r, dict) for r in runs):
        raise Deny(f"`gh run list` printed no list of runs; trunk CI for {label} is unknown.")
    if not runs:
        raise Deny(f"trunk has no workflow runs for {label} yet. Wait for CI, or name a pushed "
                   "trunk head in --comment.")
    going = sorted(str(r.get("name", "?")) for r in runs if r.get("status") != "completed")
    if going:
        raise Deny(f"trunk CI for {label} is still running ({', '.join(going)}). "
                   "Close the issue after it finishes green.")
    red = sorted(f"{r.get('name', '?')}: {r.get('conclusion') or 'none'}"
                 for r in runs if r.get("conclusion") != "success")
    if red:
        raise Deny(f"trunk CI for {label} is not green ({'; '.join(red)}). Leave the issue open "
                   "until trunk CI passes, or close it with --reason \"not planned\" if it isn't fixed.")


def guard(raw):
    try:
        event = json.loads(raw)
        command = event["tool_input"]["command"]
        cwd = event.get("cwd") or os.getcwd()
    except (ValueError, KeyError, TypeError, AttributeError):
        if may_close(raw):
            raise Deny("the hook input is unreadable and may close an issue.") from None
        return
    if not isinstance(command, str) or not may_close(without_heredocs(command)):
        return
    deadline = time.monotonic() + min(DEADLINE_S, float(os.environ.get("ISSUE_CLOSE_GUARD_DEADLINE_S", DEADLINE_S)))
    try:
        found = closes(command)
    except ValueError as error:
        if not GH.search(without_heredocs(command)):
            return
        raise Deny(f"can't read the command ({error}); write the close as a plain command.") from None
    checked = set()
    for close in found:
        if close["reason"].strip().lower().replace("_", " ") == "not planned":
            continue
        gh = gh_path()
        commit, label = landing_commit(cwd, close["comment"], deadline)
        if (close["repo"], commit) in checked:
            continue
        check_green(gh, close["repo"], commit, label, cwd, deadline)
        checked.add((close["repo"], commit))


def main():
    try:
        guard(sys.stdin.read())
    except Deny as reason:
        deny(str(reason))
    except Exception as error:
        deny(f"the guard failed ({type(error).__name__}: {error}), so the close is denied.")


if __name__ == "__main__":
    main()
