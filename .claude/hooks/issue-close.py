"""PreToolUse hook: close an issue as completed only when trunk CI is green.

Claude Code sends the Bash call as JSON on stdin. A command that closes no
issue passes at once, with no output and no `gh` call. A close is
`gh issue close`, a GraphQL closeIssue or updateIssue to CLOSED, or
`gh api` on an issue with state=closed or a JSON body (`--input`), whose
state can't be read. One with reason "not planned" passes unless the issue is
labeled trunk-red (read with one `gh issue view`) or has no number here, so the
red issue can't be closed to unblock the gate. Any other close names a commit: the first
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
HEREDOC = re.compile(r"<<(-?)[ \t]*(?:'([^'\n]*)'|\"([^\"\n]*)\"|\\?([A-Za-z0-9_.-]+))")
SHELL_FED = re.compile(r"\b(?:ba|z|da|k|fi)?sh\b|\b(?:ssh|eval|source|xargs|python3?|perl|ruby|node)\b"
                       r"|\$\{?SHELL\b")
MAY_CLOSE = re.compile(r"close|\bapi\b", re.I)
SHA = re.compile(r"\b[0-9a-fA-F]{7,40}\b")
ISSUE_URL = re.compile(r"^https?://[^/]+/([^/]+/[^/]+)/issues/(\d+)")
ISSUE_PATH = re.compile(r"^(?:https?://[^/]+)?/?repos/([^/]+)/([^/]+)/issues/(\d+)/?$")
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


def resolve_heredocs(command):
    """COMMAND with each here-document body resolved, for every later step.

    A body that is part of a `$(...)` argument stays, escaped for the quotes
    around it, so its text is still the argument's. A body fed to a shell
    stays as commands, and so does an unquoted delimiter's body that holds `$(`
    or a backtick, since the shell runs those. Any other body is data and is left out, so prose with
    apostrophes can't pair quotes across bodies and hide what lies between.
    """
    out, stack, pending, line_start, at = [], [[None, 0, ""]], [], 0, 0
    while at < len(command):
        char, ctx = command[at], stack[-1]
        if ctx[0] == "'":
            ctx[0] = None if char == "'" else ctx[0]
        elif char == "\\" and at + 1 < len(command):
            out.append(command[at:at + 2])
            at += 2
            continue
        elif char == "\n":
            out.append(char)
            at += 1
            if pending:
                at = heredoc_bodies(command, at, pending, command[line_start:at], out)
                pending = []
            line_start = at
            continue
        elif command.startswith("$(", at):
            stack.append([None, 0, ")"])
            out.append("$(")
            at += 2
            continue
        elif char == "`":
            if ctx[2] == "`":
                stack.pop()
            else:
                stack.append([None, 0, "`"])
        elif ctx[0] == '"':
            ctx[0] = None if char == '"' else ctx[0]
        elif char in "'\"":
            ctx[0] = char
        elif char == "(" and ctx[2] == ")":
            ctx[1] += 1
        elif char == ")" and ctx[2] == ")":
            if ctx[1]:
                ctx[1] -= 1
            else:
                stack.pop()
        elif command.startswith("<<", at) and not command.startswith("<<<", at):
            found = HEREDOC.match(command, at)
            if found:
                delimiter = next(g for g in found.groups()[1:] if g is not None)
                outer = stack[-2][0] if len(stack) > 1 else None
                expands = found.group(4) is not None and "\\" not in found.group(0)
                pending.append((found.group(1) == "-", delimiter, len(stack) > 1, outer, expands))
                out.append(found.group(0))
                at = found.end()
                continue
        out.append(char)
        at += 1
    return "".join(out)


def heredoc_bodies(command, at, pending, line, out):
    """Resolve the bodies PENDING's heredocs read from AT on; return where the text goes on."""
    for strip_tabs, delimiter, in_substitution, outer, expands in pending:
        lines = command[at:].split("\n")
        end = next((i for i, text in enumerate(lines)
                    if (text.lstrip("\t") if strip_tabs else text) == delimiter), None)
        body = "\n".join(lines[:end or 0])
        if end is None or (SHELL_FED.search(line) or expands and ("$(" in body or "`" in body)) \
                and not in_substitution:
            return at
        after = at + len(body) + (1 if end else 0) + len(lines[end]) + 1
        if in_substitution:
            if outer == '"':
                body = body.replace("\\", "\\\\").replace('"', '\\"')
            else:
                body = re.sub(r"([\\'\"])", r"\\\1", body).replace("\n", " ")
            out.append(body + ("\n" if end else "") + lines[end] + "\n")
        at = min(after, len(command))
    return at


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
    number = url.group(2) if url else issue.lstrip("#") if issue.lstrip("#").isdigit() else None
    return {
        "repo": repo or (url.group(1) if url else None),
        "reason": (values.get("reason") or [""])[-1],
        "comment": " ".join(values.get("comment", [])),
        "issue": number,
    }


def api_close(values, words):
    fields = dict(f.partition("=")[::2] for f in values.get("field", []))
    text = " ".join(values.get("field", []))
    graphql = words[:1] == ["graphql"]
    query = fields.get("query", "")
    unread = [v for v in fields.values() if v.startswith("@") or "$(" in v or "`" in v]
    if GRAPHQL_CLOSE.search(text) or graphql and (
            values.get("input") or query in unread or "mutation" in query.lower() and (
                unread or any(v.strip().upper() == "CLOSED" for v in fields.values()))):
        return {"repo": None, "reason": "not planned" if "NOT_PLANNED" in text.upper() else "", "comment": "",
                "issue": None}
    path = ISSUE_PATH.match(words[0]) if words else None
    method = (values.get("method") or ["POST"])[-1].upper()
    closed = fields.get("state", "").strip().lower() == "closed"
    if not path or method == "GET" or not (closed or values.get("input")):
        return None
    owner, name, number = path.groups()
    repo = None if "{" in owner + name or ":" in owner + name else f"{owner}/{name}"
    return {"repo": repo, "reason": fields.get("state_reason", ""), "comment": "", "issue": number}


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


def trunk_red(gh, close, cwd, deadline):
    """Whether the issue CLOSE names carries the trunk-red label; an unknown issue counts as one."""
    if close["issue"] is None:
        return True
    argv = [gh, "issue", "view", close["issue"], "--json", "labels"]
    if close["repo"]:
        argv += ["-R", close["repo"]]
    status, out, err = run(argv, cwd, deadline)
    if status != 0:
        detail = (err.strip().splitlines() or [f"exit {status}"])[-1]
        raise Deny(f"`gh issue view` failed ({detail}), so whether #{close['issue']} is labeled trunk-red "
                   "is unknown. Run `gh auth status` and try again.")
    try:
        labels = {str(label["name"]) for label in json.loads(out)["labels"]}
    except (ValueError, TypeError, KeyError):
        raise Deny(f"`gh issue view` printed no labels for #{close['issue']}.") from None
    return "trunk-red" in labels


def guard(raw):
    try:
        event = json.loads(raw)
        command = event["tool_input"]["command"]
        cwd = event.get("cwd") or os.getcwd()
    except (ValueError, KeyError, TypeError, AttributeError):
        if may_close(raw):
            raise Deny("the hook input is unreadable and may close an issue.") from None
        return
    if not isinstance(command, str):
        return
    command = resolve_heredocs(command)
    if not may_close(command):
        return
    deadline = time.monotonic() + min(DEADLINE_S, float(os.environ.get("ISSUE_CLOSE_GUARD_DEADLINE_S", DEADLINE_S)))
    try:
        found = closes(command)
    except ValueError as error:
        if not GH.search(command):
            return
        raise Deny(f"can't read the command ({error}); write the close as a plain command.") from None
    checked = set()
    for close in found:
        gh = gh_path()
        red_issue = False
        if close["reason"].strip().lower().replace("_", " ") == "not planned":
            red_issue = trunk_red(gh, close, cwd, deadline)
            if not red_issue:
                continue
        commit, label = landing_commit(cwd, close["comment"], deadline)
        if (close["repo"], commit) in checked:
            continue
        try:
            check_green(gh, close["repo"], commit, label, cwd, deadline)
        except Deny as reason:
            if not red_issue:
                raise
            which = (f"#{close['issue']} is labeled trunk-red" if close["issue"]
                     else "this close names no issue number, so it may be the trunk-red issue")
            raise Deny(f"{which}, and closing that for any reason needs green trunk CI: {reason}") from None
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
