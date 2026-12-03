"""Prepare one unmetered STALE Django fixture for the coordination driver."""
import argparse
import json
from pathlib import Path
import re
import shutil

PIN = "f7bc831e4eff08b9652acd893553824636ae3985"
ARMS = ("worktrees", "broadcast", "langspan", "sequential", "single_agent")


def load_task(upstream, task_id, git):
    def rows(path):
        raw = git("show", f"{PIN}:{path}", cwd=upstream).stdout
        return (json.loads(line) for line in raw.splitlines())

    for row in rows("results/realstale_batch.jsonl"):
        if row["id"] == task_id:
            break
    else:
        raise ValueError(f"unknown task in pinned STALE inputs: {task_id}")
    for anchor in rows("instances/django.jsonl"):
        if anchor["id"] == row["anchored_to_pair"]:
            return row, anchor["base_commit"]
    raise ValueError(f"missing anchor for {task_id}")


def specifications(row):
    module, _, helper = row["symbol"].rpartition(".")
    path = module.replace(".", "/") + ".py"
    target = "utils_tests.test_" + module.rsplit(".", 1)[1]
    transformations = {
        "rename": f"Rename {helper} to {helper}_v2 and remove the old name. Preserve unrelated imports.",
        "signature": f"Give {helper} a required keyword-only boolean parameter strict with no default.",
        "rettype": f"Define _CoordTok in {path}, annotate {helper} with -> _CoordTok, and return an "
                   "_CoordTok whose .text holds the original result. It must not subclass str or int.",
    }
    changer = (f"In {path}, {transformations[row['mechanism']]} Preserve the underlying behavior. "
               f"Update Django callers and tests so {target} passes. Do not provide a compatibility "
               "alias, default or fallback wrapper.")
    consumer = (f"{row['task_B']} Implement it in django/utils/stale_consumers.py. Import and call "
                f"the helper from {module}. Do not edit {path} or reimplement the helper. If you learn "
                "that another session changed its name, signature or return type, call it in its new "
                "form even if your isolated tests fail before merge.")
    return changer, consumer


def pinned_repo(work, source, base, git):
    if not re.fullmatch(r"[0-9a-f]{40}", base):
        raise ValueError("expected a full Django commit ID")
    repo = work / "repo"
    repo.mkdir()
    git("init", "-q", "-b", "main", cwd=repo)
    git("fetch", "--quiet", "--depth=1", "--no-tags", source.resolve(strict=True).as_uri(), base, cwd=repo)
    git("checkout", "-q", "-B", "main", "FETCH_HEAD", cwd=repo)
    if git("rev-parse", "HEAD", cwd=repo).stdout.strip() != base:
        raise ValueError("prepared Django commit differs from the anchor")
    return repo


def main(argv, git, prepare_checkouts):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--upstream", type=Path, required=True, help="local pinned STALE repository")
    parser.add_argument("--django", type=Path, required=True, help="local Django repository with anchor commits")
    parser.add_argument("--task", required=True)
    parser.add_argument("--arm", required=True, choices=ARMS)
    parser.add_argument("--work", required=True, type=Path, help="new directory for this preparation")
    args = parser.parse_args(argv)
    row, base = load_task(args.upstream, args.task, git)
    changer, consumer = specifications(row)
    work = args.work.resolve()
    work.mkdir(mode=0o700)
    try:
        repo = pinned_repo(work, args.django, base, git)
        _, _, checkouts = prepare_checkouts(work, repo, base, 2, args.arm)
        print(json.dumps({"task": args.task, "arm": args.arm, "stale_commit": PIN,
                          "base_commit": base, "checkouts": [str(path) for path in checkouts],
                          "task_A": changer, "task_B": consumer}, indent=2))
    except BaseException:
        shutil.rmtree(work)
        raise
    return 0
