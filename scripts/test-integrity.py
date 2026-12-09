#!/usr/bin/env python3
"""Check that a green test result is real.

  test-integrity.py counts FILE [--summaries N]
      Read the saved output of cargo nextest or cargo test. Green means a
      summary is present, at least one test ran, every test that ran passed
      (none failed or timed out), and no line reports an error such as a
      failed build. With --summaries N, the output must hold N summaries,
      one per shard or per test binary, so a missing shard is caught.
      Anything else is inconclusive or failed, never green.

  test-integrity.py diff [--base REV] [--json PATH]
      List what the change from the merge base with REV (default
      origin/main) to the working tree does to the checks: removed test
      functions, removed assertions, new ignore markers, deleted or renamed
      test files, changed golden files, and changed CI workflows or test
      selection. With --json PATH, write the structured findings to PATH as
      JSON without changing stdout or exit codes. Exit 1 when anything is
      listed, so each item gets a stated reason in the pull request. It
      reports; it judges nothing.

  test-integrity.py fence FILE
      Print FILE wrapped in a Markdown text fence longer than any backtick
      run in FILE.

  test-integrity.py approval --head-sha SHA --author LOGIN --reviews-json FILE
      Exit 0 when FILE contains an active APPROVED review on SHA from a
      GitHub User other than LOGIN with OWNER, MEMBER or COLLABORATOR
      association; exit 1 otherwise.

  test-integrity.py merge-group-pr REF [--base REV] [--head REV]
      Print the pull request number from a GitHub merge-queue head ref
      (gh-readonly-queue/<base>/pr-<N>-<sha>) and exit 0. With --base REV,
      also verify that REV..HEAD (or REV..--head) contains one first-parent
      commit (one pull request in the merge group); exit 1 otherwise.
"""

import json
import re
import subprocess
import sys

NEXTEST = re.compile(r"Summary \[[^\]]*\]\s+(\d+) tests? run: (.*)")
CARGO = re.compile(r"test result: (\w+)\. (\d+) passed; (\d+) failed; (\d+) ignored")
ERROR = re.compile(r"^error(\[|:)", re.M)
TEST_PATH = re.compile(r"(^|/)(tests/|fuzz/)|(^|/)tests?\.rs$|_tests?\.rs$")
GOLDEN = re.compile(r"(^|/)tests/golden/")
SELECTION = re.compile(
    r"^(\.github/workflows/|\.config/nextest\.toml$|scripts/check\.sh$"
    r"|scripts/ci-test-times\.tsv$|scripts/ci-changes\.sh$|(.+/)?\.gitattributes$)"
)
ASSERT = re.compile(r"\b(assert(_eq|_ne|_matches)?!|prop_assert(_eq|_ne)?!|should_panic)")
TEST_ATTR = re.compile(r"#\[(test|tokio::test|rstest)\b|proptest!")
IGNORE = re.compile(r"#\[ignore|cfg_attr\([^)]*ignore")
HEX_SHA = re.compile(r"^[0-9a-f]{40}$")
MERGE_GROUP_PR = re.compile(r"^(?:refs/heads/)?gh-readonly-queue/.+/pr-([0-9]+)-[0-9a-f]+$")
APPROVER_ASSOCIATIONS = frozenset({"OWNER", "MEMBER", "COLLABORATOR"})
C_ESCAPES = {
    "a": 0x07,
    "b": 0x08,
    "f": 0x0C,
    "n": 0x0A,
    "r": 0x0D,
    "t": 0x09,
    "v": 0x0B,
    "\\": 0x5C,
    '"': 0x22,
}


def counts(path, summaries=None):
    text = open(path, encoding="utf-8", errors="replace").read()
    run = passed = 0
    found = 0
    invalid_summary = False
    for m in NEXTEST.finditer(text):
        found += 1
        invalid_summary |= int(m.group(1)) == 0
        run += int(m.group(1))
        tally = re.match(r"(\d+) passed(?: \([^)]+\))?(?:,|$)", m.group(2))
        if tally:
            passed += int(tally.group(1))
        else:
            invalid_summary = True
    for m in CARGO.finditer(text):
        found += 1
        observed = int(m.group(2)) + int(m.group(3))
        invalid_summary |= m.group(1) != "ok" or observed == 0
        run += observed
        passed += int(m.group(2))
    if not found:
        print("test-integrity: inconclusive: no test summary in the output")
        return 1
    print(f"test-integrity: {found} summaries, {run} run, {passed} passed, {run - passed} not passed")
    if summaries is not None and found != summaries:
        print(f"test-integrity: inconclusive: expected {summaries} summaries, found {found}")
        return 1
    if invalid_summary:
        print("test-integrity: a summary failed or ran zero tests")
        return 1
    if ERROR.search(text):
        print("test-integrity: failed: the output reports an error")
        return 1
    return 0 if passed == run else 1


def git(*args):
    return subprocess.run(
        ["git", "--no-optional-locks", "-c", "core.attributesFile=/dev/null", *args],
        capture_output=True,
        text=True,
        check=True,
    ).stdout


def unquote_git_path(token):
    if len(token) < 2 or not (token.startswith('"') and token.endswith('"')):
        return token
    body = token[1:-1]
    buf = bytearray()
    index = 0
    while index < len(body):
        ch = body[index]
        if ch != "\\":
            buf.extend(ch.encode("utf-8"))
            index += 1
            continue
        index += 1
        if index >= len(body):
            buf.append(ord("\\"))
            break
        esc = body[index]
        if esc in C_ESCAPES:
            buf.append(C_ESCAPES[esc])
            index += 1
        elif (
            index + 2 < len(body)
            and all("0" <= c <= "7" for c in body[index : index + 3])
            and int(body[index : index + 3], 8) <= 0xFF
        ):
            buf.append(int(body[index : index + 3], 8))
            index += 3
        else:
            buf.extend(esc.encode("utf-8"))
            index += 1
    return buf.decode("utf-8", errors="replace")


def _read_quoted_token(text, start):
    index = start + 1
    while index < len(text):
        ch = text[index]
        if ch == "\\":
            index += 2
            continue
        if ch == '"':
            return text[start : index + 1], index + 1
        index += 1
    return None, start


def _strip_diff_prefix(path, prefix):
    return path[len(prefix) :] if path.startswith(prefix) else path


def parse_diff_git_path(line):
    prefix = "diff --git "
    if not line.startswith(prefix):
        return None
    rest = line[len(prefix) :]
    if not rest:
        return None
    if rest.startswith('"'):
        src_tok, end = _read_quoted_token(rest, 0)
        if src_tok is None or end >= len(rest) or rest[end] != " ":
            return None
        dst_tok = rest[end + 1 :]
        src = _strip_diff_prefix(unquote_git_path(src_tok), "a/")
        dst = _strip_diff_prefix(unquote_git_path(dst_tok), "b/")
        return dst or src or None
    if rest.endswith('"'):
        marker = ' "b/'
        pos = rest.find(marker)
        if pos != -1:
            src = _strip_diff_prefix(rest[:pos], "a/")
            dst = _strip_diff_prefix(unquote_git_path(rest[pos + 1 :]), "b/")
            return dst or src or None
    if len(rest) >= 5 and len(rest) % 2 == 1:
        mid = len(rest) // 2
        if (
            rest[mid] == " "
            and rest.startswith("a/")
            and rest[mid + 1 :] == "b/" + rest[2:mid]
        ):
            return rest[2:mid]
    if rest.startswith("a/") and " b/" in rest:
        _, dst_part = rest.rsplit(" b/", 1)
        if dst_part:
            return dst_part
    return None


def parse_header_path(rest, prefix):
    if rest == "/dev/null":
        return None
    if rest.endswith("\t"):
        rest = rest[:-1]
    unquoted = unquote_git_path(rest)
    if unquoted.startswith(prefix):
        return unquoted[len(prefix) :]
    return unquoted or None


def iter_name_status(raw):
    tokens = raw.split("\0")
    index = 0
    while index < len(tokens) and tokens[index]:
        status = tokens[index]
        index += 1
        if status.startswith(("R", "C")):
            if index + 1 >= len(tokens):
                break
            yield status, [tokens[index], tokens[index + 1]]
            index += 2
        else:
            if index >= len(tokens):
                break
            yield status, [tokens[index]]
            index += 1


def parse_rust_diff(diff_text):
    current = None
    in_hunk = False
    for line in diff_text.splitlines():
        if line.startswith("diff --git "):
            in_hunk = False
            current = parse_diff_git_path(line)
            continue
        if not in_hunk:
            if line.startswith("--- "):
                parsed = parse_header_path(line[4:], "a/")
                if parsed is not None:
                    current = parsed
            elif line.startswith("+++ "):
                parsed = parse_header_path(line[4:], "b/")
                if parsed is not None:
                    current = parsed
            elif line.startswith("@@ "):
                in_hunk = True
            continue
        path = current or "<unknown>"
        if line.startswith("-") and TEST_ATTR.search(line):
            yield "removed_test", path, line[1:].strip()[:80]
        elif line.startswith("-") and ASSERT.search(line):
            yield "removed_assertion", path, line[1:].strip()[:80]
        elif line.startswith("+") and IGNORE.search(line):
            yield "new_ignore_marker", path, line[1:].strip()[:80]


def diff(base, json_path=None):
    since = git("merge-base", base, "HEAD").strip()
    head = git("rev-parse", "HEAD").strip()
    findings = []
    structured = []

    def record(text, kind, path, detail):
        findings.append(text)
        structured.append({"kind": kind, "path": path, "detail": detail})

    name_status_raw = git(
        "diff", "--name-status", "-z", "-M", "--no-color", "--no-ext-diff", "--no-textconv", since
    )
    for status, paths in iter_name_status(name_status_raw):
        path = paths[-1]
        if status.startswith("D") and TEST_PATH.search(paths[0]):
            text = f"deleted test file: {paths[0]}"
            record(text, "deleted_test_file", paths[0], text)
        elif status.startswith("R") and TEST_PATH.search(paths[0]):
            detail = f"{paths[0]} -> {path}"
            record(f"renamed test file: {detail}", "renamed_test_file", paths[0], detail)
        if GOLDEN.search(path) and not status.startswith("A"):
            text = f"changed golden file: {path}"
            record(text, "changed_golden_file", path, text)
        if SELECTION.search(path):
            text = f"changed CI or test selection: {path}"
            record(text, "changed_ci_or_selection", path, text)
        elif SELECTION.search(paths[0]):
            text = f"changed CI or test selection: {paths[0]}"
            record(text, "changed_ci_or_selection", paths[0], text)

    rust_diff = git(
        "diff",
        "-U0",
        "--no-color",
        "--src-prefix=a/",
        "--dst-prefix=b/",
        "--text",
        "--no-ext-diff",
        "--no-textconv",
        since,
        "--",
        "*.rs",
    )
    for kind, path, snippet in parse_rust_diff(rust_diff):
        if kind == "removed_test":
            record(f"removed test in {path}: {snippet}", kind, path, snippet)
        elif kind == "removed_assertion":
            record(f"removed assertion in {path}: {snippet}", kind, path, snippet)
        elif kind == "new_ignore_marker":
            record(f"new ignore marker in {path}", kind, path, snippet)
    if json_path is not None:
        payload = {"base": since, "head": head, "findings": structured}
        with open(json_path, "w", encoding="utf-8") as fh:
            fh.write(json.dumps(payload) + "\n")
    for f in findings:
        print(f"test-integrity: {f}")
    if not findings:
        print(f"test-integrity: no test, assertion, golden file or test selection removed or weakened since {since[:10]}")
    return 1 if findings else 0


def format_fenced_block(text, info="text"):
    max_run = max((len(m.group(0)) for m in re.finditer(r"`+", text)), default=0)
    fence = "`" * max(3, max_run + 1)
    body = text if not text or text.endswith("\n") else text + "\n"
    return f"{fence}{info}\n{body}{fence}\n"


def fence_file(path):
    try:
        text = open(path, encoding="utf-8", errors="replace").read()
    except OSError as error:
        print(f"test-integrity: cannot read {path}: {error}", file=sys.stderr)
        return 2
    sys.stdout.write(format_fenced_block(text))
    return 0


def parse_merge_group_pr(head_ref):
    match = MERGE_GROUP_PR.match(head_ref.strip())
    return int(match.group(1)) if match else None


def flatten_reviews(data):
    if not isinstance(data, list):
        raise ValueError("reviews payload must be a JSON array")
    flat = []
    for item in data:
        if isinstance(item, list):
            flat.extend(item)
        else:
            flat.append(item)
    return flat


def approving_humans(reviews, head_sha, author):
    target_sha = head_sha.strip().lower()
    author_lower = author.strip().lower()
    if not HEX_SHA.match(target_sha) or not author_lower:
        return []
    latest = {}
    for review in flatten_reviews(reviews):
        if not isinstance(review, dict):
            continue
        if (review.get("commit_id") or "").strip().lower() != target_sha:
            continue
        user = review.get("user")
        if not isinstance(user, dict) or user.get("type") != "User":
            continue
        association = (review.get("author_association") or "").strip().upper()
        if association not in APPROVER_ASSOCIATIONS:
            continue
        login = (user.get("login") or "").strip()
        if not login or login.lower() == author_lower or login.lower().endswith("[bot]"):
            continue
        state = (review.get("state") or "").upper()
        if state in ("APPROVED", "CHANGES_REQUESTED", "DISMISSED"):
            latest[login.lower()] = (login, state)
    return sorted(login for login, state in latest.values() if state == "APPROVED")


def parse_diff_args(args):
    base = "origin/main"
    json_path = None
    index = 0
    while index < len(args):
        flag = args[index]
        if flag == "--base" and index + 1 < len(args):
            base = args[index + 1]
            index += 2
        elif flag == "--json" and index + 1 < len(args):
            json_path = args[index + 1]
            index += 2
        else:
            return None
    return base, json_path


def parse_approval_args(args):
    head_sha = None
    author = None
    reviews_path = None
    index = 0
    while index < len(args):
        flag = args[index]
        if flag == "--head-sha" and index + 1 < len(args):
            head_sha = args[index + 1]
            index += 2
        elif flag == "--author" and index + 1 < len(args):
            author = args[index + 1]
            index += 2
        elif flag == "--reviews-json" and index + 1 < len(args):
            reviews_path = args[index + 1]
            index += 2
        else:
            return None
    if not head_sha or not author or not reviews_path:
        return None
    if not HEX_SHA.match(head_sha.strip().lower()):
        return None
    return head_sha.strip().lower(), author.strip(), reviews_path


def check_approval(head_sha, author, reviews_path):
    try:
        reviews = json.loads(open(reviews_path, encoding="utf-8").read())
        approvers = approving_humans(reviews, head_sha, author)
    except (OSError, ValueError) as error:
        print(f"test-integrity: cannot evaluate reviews in {reviews_path}: {error}", file=sys.stderr)
        return 2
    if approvers:
        print(f"test-integrity: approved on {head_sha[:10]} by {', '.join(approvers)}")
        return 0
    print(f"test-integrity: no human approval on {head_sha[:10]}")
    return 1


def parse_merge_group_args(args):
    if not args or args[0].startswith("--"):
        return None
    head_ref = args[0]
    base = None
    head = "HEAD"
    index = 1
    while index < len(args):
        flag = args[index]
        if flag == "--base" and index + 1 < len(args):
            base = args[index + 1]
            index += 2
        elif flag == "--head" and index + 1 < len(args):
            head = args[index + 1]
            index += 2
        else:
            return None
    return head_ref, base, head


def check_merge_group_pr(head_ref, base=None, head="HEAD"):
    pr = parse_merge_group_pr(head_ref)
    if pr is None:
        print(f"test-integrity: merge_group ref names no pull request: {head_ref}", file=sys.stderr)
        return 1
    if base is not None:
        try:
            commits = [
                line
                for line in git("rev-list", "--first-parent", f"{base}..{head}").splitlines()
                if line.strip()
            ]
        except subprocess.CalledProcessError as error:
            detail = (error.stderr or str(error)).strip()
            print(
                f"test-integrity: cannot inspect merge_group commits {base}..{head}: {detail}",
                file=sys.stderr,
            )
            return 1
        if len(commits) > 1:
            print(
                f"test-integrity: merge_group contains {len(commits)} pull requests "
                f"between {base[:10]} and {head[:10]}; only single-PR merge groups are supported",
                file=sys.stderr,
            )
            return 1
        if not commits:
            print(
                f"test-integrity: merge_group contains no commits between {base[:10]} and {head[:10]}",
                file=sys.stderr,
            )
            return 1
    print(pr)
    return 0


def main(argv):
    if len(argv) >= 2 and argv[0] == "counts":
        summaries = int(argv[argv.index("--summaries") + 1]) if "--summaries" in argv else None
        return counts(argv[1], summaries)
    if argv and argv[0] == "diff":
        parsed = parse_diff_args(argv[1:])
        if parsed is None:
            print(__doc__, file=sys.stderr)
            return 2
        return diff(*parsed)
    if len(argv) == 2 and argv[0] == "fence":
        return fence_file(argv[1])
    if argv and argv[0] == "approval":
        parsed = parse_approval_args(argv[1:])
        if parsed is None:
            print(__doc__, file=sys.stderr)
            return 2
        return check_approval(*parsed)
    if argv and argv[0] == "merge-group-pr":
        parsed = parse_merge_group_args(argv[1:])
        if parsed is None:
            print(__doc__, file=sys.stderr)
            return 2
        return check_merge_group_pr(*parsed)
    print(__doc__, file=sys.stderr)
    return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
