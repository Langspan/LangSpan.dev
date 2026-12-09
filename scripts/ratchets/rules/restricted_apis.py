from bisect import bisect_right
import os
import re

from ._common import RatchetError, Workspace, _GIT_MARK

RESTRICTED_COUNTS = "scripts/ratchets/restricted-apis.tsv"
HARD_BANS = {"sql", "git"}
RESTRICTED_APIS = {
    "git": ("start git through crate::git for a caller-owned deadline and bounded output", {
        "src/git.rs": "Runs git with bounded output to the caller's deadline.",
    }),
    "process": ("use the process adapter for the child's lifecycle "
                "(crate::process::bounded for short commands, "
                "crate::process::group for long-running agents, "
                "crate::process::terminal::open_dashboard for setup's dashboard handoff)", {
        "src/process/bounded.rs": "Owns process-group deadlines and bounded output.",
        "src/process/group.rs": "Starts agents in a group the dispatcher can observe and cancel.",
        "src/process/terminal.rs": "Hands the setup terminal to the dashboard.",
    }),
    "sql": ("use crate::store for persisted state or crate::graph for the source index", {
        "src/store.rs": "Owns the SQLite store and its single write path.",
        "src/store/": "Implements the store.",
        "src/graph.rs": "Owns the SQLite source index.",
        "src/graph/compact.rs": "Compacts the source index.",
        "src/graph/head.rs": "Indexes the Git head.",
        "src/graph/query.rs": "Queries the source index.",
        "src/graph/write.rs": "Reads and writes source index rows.",
        "src/hook/hermes/state.rs": "Reads the Hermes host's database.",
    }),
    "sleep": ("wait on an observed event or a caller-owned deadline, "
              "or hold a setup animation frame with pace::hold_frame", {
        "src/process/bounded.rs": "Polls child exit until the caller's deadline.",
        "crates/langspan-windows/src/pipe_client/deadline.rs": "Bounds busy pipe retries by the connection deadline.",
        "src/cli/setup/pace.rs": "Holds a terminal animation frame for a fixed duration.",
    }),
}


_GIT_ARGUMENT = re.compile(r"\s*" + _GIT_MARK + r"\s*[,)]")
_COMMAND_ALIAS = re.compile(r"\bCommand\s+as\s+(\w+)")
_SQL = re.compile(r"\brusqlite\b|\.\s*(execute|execute_batch|prepare|prepare_cached|query_row)\s*\(")
_SLEEP_PATH = r"\b(?:thread|tokio\s*::\s*time)\s*::\s*sleep"
_SLEEP_IMPORT = re.compile(r"\buse\s+(?:std\s*::\s*)?" + _SLEEP_PATH + r"(?:\s+as\s+(\w+))?\s*;")
_CALL_DELIMITERS = re.compile(r"[][(){},]")


def _sqlite_execute(text, start):
    depth = commas = 0
    for match in _CALL_DELIMITERS.finditer(text, start):
        token = match.group()
        if token == ")" and depth == 0:
            break
        if token == "," and depth == 0:
            commas += 1
            if commas == 3:
                return False
        elif token in "([{":
            depth += 1
        elif token in ")]}":
            depth -= 1
    return True


def restricted_lines(source):
    text = source.api_text
    hits = {api: [] for api in RESTRICTED_APIS}
    commands = ["Command", *_COMMAND_ALIAS.findall(source.text)]
    constructor = re.compile(r"\b(?:" + "|".join(commands) + r")\s*::\s*new\s*\(")
    sleep_names = [_SLEEP_PATH, *(r"\b" + (alias or "sleep") for alias in _SLEEP_IMPORT.findall(source.text))]
    sleep = re.compile("(?:" + "|".join(sleep_names) + r")\s*\(")
    for api, pattern in (("process", constructor), ("sql", _SQL), ("sleep", sleep)):
        for match in pattern.finditer(text):
            line = bisect_right(source._starts, match.start())
            if line - 1 in source.excluded:
                continue
            if api == "sql" and match.group(1) == "execute" and not _sqlite_execute(text, match.end()):
                continue
            kind = "git" if api == "process" and _GIT_ARGUMENT.match(text, match.end()) else api
            hits[kind].append(line)
    return hits


def load_restricted_counts(root):
    rows = {}
    table = os.path.join(root, RESTRICTED_COUNTS)
    if os.path.isfile(table):
        with open(table, encoding="utf-8") as f:
            for number, line in enumerate(f, 1):
                fields = line.rstrip("\n").split("\t")
                at = f"{RESTRICTED_COUNTS}:{number}"
                if len(fields) != 3 or fields[0] not in RESTRICTED_APIS or not fields[2].isdigit():
                    raise RatchetError(f"{at}: expected API, file and positive count, tab-separated")
                api, path, count = fields
                if api in HARD_BANS:
                    raise RatchetError(f"{at}: {api} does not allow a baseline. {RESTRICTED_APIS[api][0].capitalize()} (ORG-003)")
                if int(count) <= 0 or (api, path) in rows:
                    raise RatchetError(f"{at}: expected one positive count for {api} in {path}")
                rows[api, path] = (int(count), at)
    return rows


def _restricted_uses(ws):
    uses = {}
    for path, source in ws.sources.items():
        for api, lines in restricted_lines(source).items():
            exceptions = RESTRICTED_APIS[api][1]
            if lines and path not in exceptions and not any(
                path.startswith(p) for p in exceptions if p.endswith("/")
            ):
                uses[api, path] = lines
    return uses


def _restricted_check(ws):
    rows = load_restricted_counts(ws.root)
    uses = _restricted_uses(ws)
    failures, improvements = [], []
    for api, path in sorted(uses.keys() | rows.keys()):
        lines = uses.get((api, path), [])
        allowed, at = rows.get((api, path), (0, None))
        if len(lines) > allowed:
            sites = ", ".join(f"{path}:{line}" for line in lines)
            fix = RESTRICTED_APIS[api][0]
            rule = (f"direct {api} outside its owner" if api in HARD_BANS
                    else f"{api} count {len(lines)} exceeds baseline {allowed}")
            failures.append(f"{sites}: {rule}. {fix.capitalize()} (ORG-003)")
        elif len(lines) < allowed:
            improvements.append(
                f"{at}: {path} has {len(lines)} direct {api} uses, baseline {allowed}; "
                f"run `python3 -I -B scripts/ratchets.py --tighten {RESTRICTED_COUNTS}`"
            )
    return failures, improvements


def restricted_failures(ws):
    return _restricted_check(ws)[0]


def tighten_restricted_apis(root):
    """Lower each row of RESTRICTED_COUNTS to its measured count, dropping 0-use rows and never raising."""
    table = os.path.join(root, RESTRICTED_COUNTS)
    if not os.path.isfile(table):
        raise RatchetError(f"{RESTRICTED_COUNTS}: file not found")
    load_restricted_counts(root)
    uses = _restricted_uses(Workspace(root))
    with open(table, encoding="utf-8") as f:
        raw = f.read()
    out = []
    for line in raw.splitlines():
        if not line.strip() or line.startswith("#"):
            out.append(line)
            continue
        api, path, count = line.split("\t")
        new = min(int(count), len(uses.get((api, path), ())))
        if new > 0:
            out.append(f"{api}\t{path}\t{new}")
    with open(table, "w", encoding="utf-8") as f:
        f.write("".join(row + "\n" for row in out))


TIGHTEN = {RESTRICTED_COUNTS: tighten_restricted_apis}


def run(ws, root):
    return _restricted_check(ws)
