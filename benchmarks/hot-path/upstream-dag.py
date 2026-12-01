"""Check the upstream lookup's merge-base rule against a known commit graph.

Pass a private scratch directory. The repository and all commits are disposable.
"""
import argparse
import itertools
import json
import os
from pathlib import Path
import subprocess
import tempfile


def main():
    arguments = argparse.ArgumentParser(description=__doc__)
    arguments.add_argument("scratch", type=Path)
    with tempfile.TemporaryDirectory(dir=arguments.parse_args().scratch) as root:
        env = {"PATH": os.environ["PATH"], "HOME": root, "LC_ALL": "C",
               "GIT_CONFIG_NOSYSTEM": "1", "GIT_TERMINAL_PROMPT": "0"}

        def git(*args, data=None, accepted=(0,)):
            result = subprocess.run(["git", "-c", "user.name=Benchmark", "-c",
                                     "user.email=bench@example.invalid", *args],
                                    cwd=root, env=env, input=data, capture_output=True, text=True)
            if result.returncode not in accepted:
                raise RuntimeError(f"git {args} failed: {result.stderr}")
            return result.returncode, result.stdout.split()

        git("init", "-q", "-b", "main")
        _, (tree,) = git("mktree", data="")
        # Independent roots, ordinary branches, two criss-cross merges and a join.
        parents = [(), (), (0,), (0,), (2, 3), (3, 2), (4,), (5,), (6, 7), (1,), (0, 1)]
        oids, ancestors = [], []
        for i, previous in enumerate(parents):
            args = [arg for parent in previous for arg in ("-p", oids[parent])]
            _, (oid,) = git("commit-tree", tree, *args, "-m", f"node {i}")
            oids.append(oid)
            ancestors.append({i}.union(*(ancestors[parent] for parent in previous)))
        counts = {"ordered_pairs": 0, "ancestor": 0, "unrelated": 0, "multiple_best_bases": 0}
        for head, tip in itertools.product(range(len(parents)), repeat=2):
            common = ancestors[head] & ancestors[tip]
            best = {node for node in common
                    if not any(node in ancestors[other] for other in common - {node})}
            args = (oids[head], oids[tip])
            _, bases = git("merge-base", "--all", *args, accepted=(0, 1))
            _, chosen = git("merge-base", *args, accepted=(0, 1))
            status, _ = git("merge-base", "--is-ancestor", oids[tip], oids[head], accepted=(0, 1))
            assert set(bases) == {oids[node] for node in best}
            assert len(chosen) == int(bool(best)) and set(chosen).issubset(bases)
            assert (status == 0) == (tip in ancestors[head]) == (chosen == [oids[tip]])
            counts["ordered_pairs"] += 1
            counts["ancestor"] += status == 0
            counts["unrelated"] += not best
            counts["multiple_best_bases"] += len(best) > 1
        assert all(counts.values())
        print(json.dumps({"parents": parents, "git_version": " ".join(git("--version")[1]), **counts}))


if __name__ == "__main__":
    main()
