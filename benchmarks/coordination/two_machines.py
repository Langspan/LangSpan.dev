"""The cross-machine arm, `langspan_remote` (issue #172).

The sessions are split between two participants, `mA` (sessions 1, 3, ...)
and `mB` (sessions 2, 4, ...), as two developers' machines would be. Each
participant has its own LangSpan coordinator, state folder and clone,
WORK/mA or WORK/mB, of one bare remote, WORK/origin.git; each of its
sessions works in a worktree of that clone, on its own branch, at WORK/sN.
Within one participant LangSpan works as in the `langspan` arm. Between the
two, the only channel is LangSpan's Git-ref transport (ADR 0006): each
coordinator publishes its work summary, with task lines, to `origin` and
reads the other's from there.

Both participants run on this machine. Their coordinators share nothing but
the remote, so what crosses between them is what would cross between two
machines, but a run across two physical machines is not automated here.

Turning publication on is an owner grant (ADR 0039): the driver, as the
operator, turns `owner_grants` on for the `remote enable` command alone and
off again before any session starts.
"""

import json
import os
import subprocess
import time
from pathlib import Path

import shared_checkout

ARM = "langspan_remote"
MACHINES = ("mA", "mB")
REMOTE_PASS_MS = 1000
PEER_WAIT_SECONDS = 60


def machine(index):
    """The participant session INDEX (counted from 1) belongs to."""
    return MACHINES[(index - 1) % len(MACHINES)]


def prepare(work, repo, base, branches):
    """The bare remote WORK/origin.git holding REPO's `main`, one clone of it
    per participant, and one worktree per session of its participant's clone
    at BASE, on its branch from BRANCHES. Returns the worktrees, session 1
    first."""
    shared_checkout.prepare(work, repo, MACHINES)
    checkouts = []
    for index, name in enumerate(branches, 1):
        path = work / ("s%d" % index)
        subprocess.run(["git", "worktree", "add", "-q", "-b", name, str(path), base], cwd=work / machine(index),
                       check=True, capture_output=True, text=True, timeout=shared_checkout.GIT_SECONDS)
        checkouts.append(path)
    return checkouts


def write_config(state_dir, grants):
    """The coordinator's owner-only `config.json`: the publication pass, and
    `owner_grants` set to GRANTS."""
    fd = os.open(Path(state_dir) / "config.json", os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
    with os.fdopen(fd, "w") as config:
        json.dump({"remote_pass_ms": REMOTE_PASS_MS, "owner_grants": grants}, config)


def enable(cli, langspan, state_dir, workspace, root, name):
    """Publish WORKSPACE (registered at ROOT) to `origin` as NAME, task
    lines included, with the owner grant on for this command alone. CLI
    runs one langspan command (driver.langspan_cli)."""
    write_config(state_dir, True)
    try:
        cli(langspan, state_dir, "remote", "enable", workspace, "--name", name, "--remote", "origin",
            "--share-task", "on", "--root", str(root), "--request-id", "bench-remote-" + name)
    finally:
        write_config(state_dir, False)


def link(cli, langspan, state_dir):
    """The one remote link of the coordinator in STATE_DIR."""
    state = json.loads(cli(langspan, state_dir, "status", "--json"))["outcome"]["state"]
    return next(iter(state["remote_links"].values()))


def fetched(root, remote, participant):
    """Whether the receive pass at ROOT has fetched PARTICIPANT's
    publication from REMOTE, and so holds its baseline (ADR 0006)."""
    listed = subprocess.run(["git", "for-each-ref", "--format=%(refname)",
                             "refs/langspan/remote/%s/%s" % (remote, participant)],
                            cwd=root, check=True, capture_output=True, text=True,
                            timeout=shared_checkout.GIT_SECONDS)
    return bool(listed.stdout.strip())


def wait_for_peers(cli, langspan, states, roots, seconds=PEER_WAIT_SECONDS):
    """Wait until each coordinator in STATES, publishing from the workspace
    at the matching entry of ROOTS, has read the other's publication, so the
    next one it reads is shown; raise RuntimeError, naming the one that has
    not, after SECONDS. A first read only sets a baseline and a publication
    with no work is not repeated, so none is shown before sessions start."""
    links = [link(cli, langspan, state) for state in states]
    deadline = time.monotonic() + seconds
    waiting = list(zip(states, roots, links))
    while waiting:
        waiting = [(state, root, own) for state, root, own in waiting
                   if not all(fetched(root, own["remote"], other["participant"])
                              for other in links if other["participant"] != own["participant"])]
        if waiting and time.monotonic() > deadline:
            raise RuntimeError("the coordinator in %s read no publication from the other participant through the "
                               "Git remote within %d s; see its coordinator log" % (waiting[0][0], seconds))
        if waiting:
            time.sleep(.2)


def exchange(events_by_machine):
    """What crossed the Git remote: per participant, the publications its
    coordinator pushed and the other's it read, from each event log. None
    for a log that was not read."""
    counted = {}
    for name, events in events_by_machine.items():
        if events is None:
            counted[name] = None
            continue
        kinds = [(record.get("event") or {}).get("type") for record in events]
        counted[name] = {"published": kinds.count("remote_published"), "observed": kinds.count("remote_observed")}
    return counted
