"""Content checks for this repository's tree and for pull request text.

    python3 -I -B scripts/content-check.py [--blocklist FILE] [--text-env NAME]... TREE
    python3 -I -B scripts/content-check.py --entry PHRASE

The first form checks every file under TREE (the `.git` directory aside),
then the text of each named environment variable (CI passes a pull request's
title and body this way, never on the command line or inside a script).
It exits 1 naming each hit by file and line, without quoting the text.
--blocklist reads another list than scripts/content-blocklist.txt (tests use
it with made-up terms).
The second form prints the blocklist line for PHRASE, to add a term.

Checks:

- blocked terms from scripts/content-blocklist.txt. The list holds salted
  SHA-256 digests, not the terms, so this repository does not carry the
  words it refuses. A one-word term matches inside any word, in any case; a
  longer term matches those words in sequence, separated by anything that
  is not a letter or digit, line breaks included;
- home directories other than the placeholders tests use (/Users/owner,
  /home/user and similar);
- links to agent sandboxes and agent sessions anywhere, and a
  `Claude-Session:` trailer in pull request text (a `Co-Authored-By:`
  trailer and a "Generated with Claude Code" line are fine);
- names of the project's earlier repositories, and wording that says this
  repository is closed or needs access;
- literal live-key-shaped strings (build test values at run time instead);
- with --committed, the messages of the commits being landed (from
  LANGSPAN_GATE_BASE, else the first of refs/langspan/land/origin/trunk and
  origin/trunk, to LANGSPAN_GATE_TIP, else HEAD): an agent session link or a
  `Claude-Session:` trailer fails, since a landed commit is public, and each
  one that is not a merge needs a Conventional Commits subject of a type
  CONTRIBUTING.md lists, or git's `Revert "`. Other text checks don't apply
  to messages;
- in the tree only: a file over 1 MiB, a relative Markdown link or a
  CLAUDE.md import that does not resolve, a missing Apache-2.0 licence, and
  a symbolic link to an absolute path (it names one machine's files and
  resolves nowhere else).

It does not judge prose and does not replace secret scanning.
"""

import hashlib
import os
import re
import subprocess
import sys

SALT = b"langspan-content-check-1:"
HERE = os.path.dirname(os.path.abspath(__file__))
BLOCKLIST = os.path.join(HERE, "content-blocklist.txt")
MAX_BYTES = 1024 * 1024

WORD = re.compile(r"[a-z0-9]+")
PLACEHOLDERS = {
    "user", "u", "owner", "owner2", "ownership", "me", "you", "alice", "bob",
    "example", "runner", "name", "someone",
}
HOME = re.compile(r"/(?:Users|home)/([A-Za-z0-9._-]+)")
# Each pattern is written so that it does not match its own text here.
PATTERNS = [
    # A session link opens only for the account that owns it (PR #391).
    ("agent session link", re.compile(r"claude\.ai/code/session_", re.I)),
    ("agent sandbox link", re.compile(
        r"cursor\.com/agents|/workspace/(?:reports|scratch)", re.I)),
    ("earlier repository name", re.compile(
        r"langspan/[l]angspan(?:\.git)?(?:[^.a-z0-9_-]|$)", re.I)),
    ("externally hosted report link", re.compile(r"grok\.bot", re.I)),
    ("restricted-access wording", re.compile(
        r"repository access is [r]equired|private (?:core )?[r]epositor|requires? (?:source|repository) access", re.I)),
    ("literal live-key-shaped string", re.compile(
        r"(?:sk|rk)_live_[0-9A-Za-z]{8,}|xox[abposr]-[0-9A-Za-z-]{8,}"
        r"|ghp_[0-9A-Za-z]{8,}|github_pat_[0-9A-Za-z_]{8,}"
        r"|\bsk-[0-9A-Za-z_-]{8,}|\bnpm_[0-9A-Za-z]{16,}\b")),
]


def digest(text):
    return hashlib.sha256(SALT + text.encode("utf-8")).hexdigest()[:24]


def entry(phrase):
    words = WORD.findall(phrase.lower())
    if not words:
        raise ValueError("a term needs at least one letter or digit")
    if len(words) == 1:
        return f"1 {len(words[0])} {digest(words[0])}"
    return f"{len(words)} 0 {digest(' '.join(words))}"


def load_blocklist(path):
    singles = {}  # length -> set of digests
    phrases = {}  # word count -> set of digests
    with open(path, encoding="utf-8") as f:
        for n, line in enumerate(f, 1):
            line = line.split("#", 1)[0].strip()
            if not line:
                continue
            parts = line.split()
            if len(parts) != 3 or not parts[0].isdigit() or not parts[1].isdigit():
                raise ValueError(f"{path}:{n}: expected 'WORDS LENGTH DIGEST'")
            words, length, d = int(parts[0]), int(parts[1]), parts[2]
            if words == 1:
                singles.setdefault(length, set()).add(d)
            else:
                phrases.setdefault(words, set()).add(d)
    if not singles and not phrases:
        raise ValueError(f"{path}: the blocklist is empty")
    return singles, phrases


class Checker:
    def __init__(self, singles, phrases):
        self.singles = singles
        self.phrases = phrases
        self.seen = {}
        self.hits = []

    def word_blocked(self, word):
        if word not in self.seen:
            found = False
            for length, digests in self.singles.items():
                for i in range(len(word) - length + 1):
                    if digest(word[i:i + length]) in digests:
                        found = True
                        break
                if found:
                    break
            self.seen[word] = found
        return self.seen[word]

    def lines(self, located):
        """Check (where, text) pairs, one per line of one file or text.

        Patterns are matched per line. Blocked terms are matched over the
        words of all the lines in order, so a phrase broken across a line
        break is still found; a hit is named at the line of its first word.
        """
        words = []  # (word, where)
        for where, text in located:
            words.extend((w, where) for w in WORD.findall(text.lower()))
            for m in HOME.finditer(text):
                if m.group(1) not in PLACEHOLDERS:
                    self.hits.append((where, "home directory"))
            for label, pattern in PATTERNS:
                if pattern.search(text):
                    self.hits.append((where, label))
        blocked = []
        for i, (w, where) in enumerate(words):
            if self.word_blocked(w):
                blocked.append(where)
                continue
            for n, digests in self.phrases.items():
                if i + n <= len(words) and digest(" ".join(x for x, _ in words[i:i + n])) in digests:
                    blocked.append(where)
                    break
        for where in dict.fromkeys(blocked):
            self.hits.append((where, "blocked term"))

    def text(self, name, value):
        lines = [(f"{name}:{n}", t) for n, t in enumerate(value.splitlines(), 1)]
        self.lines(lines)
        for where, t in lines:
            if SESSION_TRAILER.search(t):
                self.hits.append((where, "agent session trailer"))


def tree_files(root):
    """Yield (path, is_link) for each file and each symbolic link.

    A link to a directory is listed, not followed.
    """
    for dirpath, dirnames, filenames in os.walk(root):
        dirnames[:] = sorted(d for d in dirnames if d != ".git")
        for name in sorted(dirnames + filenames):
            path = os.path.join(dirpath, name)
            link = os.path.islink(path)
            if link or name in filenames:
                yield path, link


LINK = re.compile(r"\]\(([^)]+)\)")


def broken_links(root, rel, text):
    base = os.path.dirname(os.path.join(root, rel))
    fence = False
    for n, line in enumerate(text.splitlines(), 1):
        if line.startswith("```"):
            fence = not fence
            continue
        if fence:
            continue
        targets = [m.group(1) for m in LINK.finditer(line)]
        if os.path.basename(rel) == "CLAUDE.md" and re.fullmatch(r"@[^ ]+", line):
            targets.append(line[1:])
        for t in targets:
            t = t.split(" ", 1)[0].split("#", 1)[0]
            if not t or ":" in t or t.startswith("<"):
                continue
            p = os.path.join(root, t.lstrip("/")) if t.startswith("/") else os.path.join(base, t)
            if not os.path.exists(p):
                yield n, t


def committed_files(root):
    entries = subprocess.check_output(["git", "-C", root, "ls-tree", "-rz", "HEAD"])
    for entry in entries.split(b"\0"):
        if not entry:
            continue
        header, name = entry.split(b"\t", 1)
        if header.split()[1] == b"blob":
            path = os.path.join(root, os.fsdecode(name))
            yield path, os.path.islink(path)


SESSION_TRAILER = re.compile(r"^claude-session:", re.I)
FIXES = {
    "agent session link": "public text never links an agent session; delete the URL (a Co-Authored-By trailer may stay)",
    "agent session trailer": "public text never links an agent session; delete the Claude-Session: line",
    "home directory": "keep personal home paths out of fixtures, evidence and source; replace with a placeholder such as /Users/owner or /home/user",
    "literal live-key-shaped string": "keep secrets and tokens out of fixtures, evidence and source; redact or construct test values at run time",
    "subject not in Conventional Commits form": "reword the subject as type(scope): summary, such as fix(cli): name the missing flag, then amend",
}
SUBJECT = re.compile(
    r'(?:(?:feat|fix|perf|build|revert|docs|test|refactor|ci|chore|style)'
    r'(?:\([^()\s]+\))?!?: \S|Revert ")')


def unlanded_messages(root):
    base = os.environ.get("LANGSPAN_GATE_BASE")
    refs = [base] if base else subprocess.check_output([
        "git", "-C", root, "for-each-ref", "--sort=refname", "--format=%(refname)",
        "refs/langspan/land/origin/trunk", "refs/remotes/origin/trunk",
    ], text=True).split()
    if not refs:
        raise SystemExit("content-check: --committed found no base to compare against, so it would check no commit; "
                         "fetch origin trunk or set LANGSPAN_GATE_BASE to the target commit")
    log = subprocess.check_output(
        ["git", "-C", root, "log", "--format=%H %P%x00%B%x01",
         f"{refs[0]}..{os.environ.get('LANGSPAN_GATE_TIP') or 'HEAD'}"], text=True)
    for record in log.split("\x01"):
        ids, _, body = record.strip("\n").partition("\0")
        if ids:
            sha, *parents = ids.split()
            yield sha[:12], len(parents) > 1, body


def check_messages(checker, root):
    session_link = dict(PATTERNS)["agent session link"]
    for sha, merge, body in unlanded_messages(root):
        if not merge and not SUBJECT.match(body):
            checker.hits.append((f"commit {sha}:1", "subject not in Conventional Commits form"))
        for n, t in enumerate(body.splitlines(), 1):
            if session_link.search(t):
                checker.hits.append((f"commit {sha}:{n}", "agent session link"))
            if SESSION_TRAILER.search(t):
                checker.hits.append((f"commit {sha}:{n}", "agent session trailer"))


def check_tree(checker, root, files=tree_files):
    for path, link in files(root):
        rel = os.path.relpath(path, root)
        if link:
            if os.path.isabs(os.readlink(path)):
                checker.hits.append((rel, "symbolic link to an absolute path"))
            continue
        size = os.path.getsize(path)
        if size > MAX_BYTES:
            checker.hits.append((rel, "file over 1 MiB"))
            continue
        with open(path, "rb") as f:
            data = f.read()
        if b"\0" in data[:8192]:
            continue
        text = data.decode("utf-8", errors="replace")
        checker.lines((f"{rel}:{n}", line) for n, line in enumerate(text.splitlines(), 1))
        if rel.endswith(".md"):
            for n, t in broken_links(root, rel, text):
                checker.hits.append((f"{rel}:{n}", f"broken relative link {t}"))
    licence = os.path.join(root, "LICENSE")
    try:
        with open(licence, encoding="utf-8") as f:
            text = f.read()
        if "Apache License" not in text or "Version 2.0" not in text:
            checker.hits.append(("LICENSE", "not the Apache-2.0 text"))
    except OSError:
        checker.hits.append(("LICENSE", "missing"))


def main(argv):
    args = argv[1:]
    if len(args) == 2 and args[0] == "--entry":
        print(entry(args[1]))
        return 0
    committed = args[:1] == ["--committed"]
    if committed:
        args = args[1:]
    envs = []
    blocklist = BLOCKLIST
    while len(args) >= 2 and args[0] in ("--text-env", "--blocklist"):
        if args[0] == "--text-env":
            envs.append(args[1])
        else:
            blocklist = args[1]
        args = args[2:]
    if len(args) != 1 or not os.path.isdir(args[0]):
        print("usage: content-check.py [--committed] [--blocklist FILE] [--text-env NAME]... TREE | --entry PHRASE", file=sys.stderr)
        return 2
    try:
        checker = Checker(*load_blocklist(blocklist))
    except (OSError, ValueError) as e:
        # A check that cannot load its list fails rather than passing.
        print(f"content-check: cannot read the blocklist: {e}", file=sys.stderr)
        return 2
    check_tree(checker, args[0], committed_files if committed else tree_files)
    if committed:
        check_messages(checker, args[0])
    for name in envs:
        if name not in os.environ:
            print(f"content-check: environment variable {name} is not set", file=sys.stderr)
            return 2
        checker.text(name, os.environ[name])
    for where, label in checker.hits:
        print(f"{where}: {label}" + (f"; {FIXES[label]}" if label in FIXES else ""))
    if checker.hits:
        print(f"content-check: {len(checker.hits)} hit(s)", file=sys.stderr)
        return 1
    print("content-check: clean")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
