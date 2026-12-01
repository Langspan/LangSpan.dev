"""Time both hook clients on the same warm daemon, alternating the order per pair."""
import argparse
import contextlib
import json
import os
from pathlib import Path
import runpy
from types import SimpleNamespace


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("binaries", "base", "output"):
        parser.add_argument("--" + name, type=Path, required=True)
    parser.add_argument("--driver", type=Path, default=Path(__file__).with_name("prompt_pairs.py"))
    parser.add_argument("--bundle", type=Path)
    opt = parser.parse_args()
    opt.files, opt.dirty, opt.peers = 20000, 300, 20
    opt.output = opt.output.resolve()
    opt.output.mkdir(mode=0o700, exist_ok=False)
    api = runpy.run_path(str(opt.driver))
    env = api["bench"]["ENV"]
    env.clear()
    env.update(PATH=os.environ["PATH"], HOME=str(opt.base/"home"), TMPDIR=str(opt.base/"tmp"),
               GIT_CONFIG_NOSYSTEM="1", LANGSPAN_AUTOSTART="off", LC_ALL="C")
    tools = json.loads(opt.binaries.read_text())
    with contextlib.ExitStack() as stack:
        arm, tree = api["fixture"](Path(tools["baseline"]["binary"]), opt, stack)
        daemon = arm.daemon
        event = arm.event(api["bench"]["ME"], "UserPromptSubmit")
        clients = {k: SimpleNamespace(hook=[v["binary"], *arm.hook[1:]]) for k,v in tools.items()}

        def git(*args, data=None):
            result = api["run"](["git", "-c", "user.name=Benchmark", "-c", "user.email=bench@example.invalid",
                                 *args], cwd=arm.root, data=data)
            result.check_returncode()
            return result.stdout.decode().strip()

        base = git("rev-parse", "HEAD")
        ahead = git("commit-tree", tree, "-p", base, "-m", "work branch")
        other = git("commit-tree", tree, "-p", base, "-m", "remote branch")
        assert len({base,ahead,other}) == 3
        for shape in ("local-equal", "remote-ancestor", "remote-diverged", "4096-packed-equal"):
            if shape == "remote-ancestor":
                git("checkout", "-q", "-b", "bench-feature", ahead)
                git("update-ref", "refs/remotes/origin/main", base)
                git("symbolic-ref", "refs/remotes/origin/HEAD", "refs/remotes/origin/main")
            elif shape == "remote-diverged":
                git("update-ref", "refs/remotes/origin/main", other)
            elif shape == "4096-packed-equal":
                git("checkout", "-q", "--detach", ahead)
                git("update-ref", "refs/remotes/origin/main", ahead)
                refs = "".join(f"create refs/heads/bench-r{i:05d} {base}\n" for i in range(4096))
                git("update-ref", "--stdin", data=refs.encode())
                git("pack-refs", "--all")
            folder = opt.output / shape
            folder.mkdir()
            head = git("rev-parse", "HEAD")
            target = git("rev-parse", "refs/heads/main" if shape=="local-equal" else "refs/remotes/origin/HEAD")
            merge_base = git("merge-base", head, target)
            expected = {"local-equal":(base,base,base), "remote-ancestor":(ahead,base,base),
                        "remote-diverged":(ahead,other,base), "4096-packed-equal":(ahead,ahead,ahead)}
            assert (head,target,merge_base)==expected[shape]
            nrefs = len(git("for-each-ref", "--format=%(refname)").splitlines())
            (folder/"setup.json").write_text(json.dumps(dict(tree=tree,head=head,target=target,
                                                              merge_base=merge_base,refs=nrefs)))
            for label, client in clients.items():
                env["GIT_TRACE2_EVENT"] = str(folder / f"{label}-git.jsonl")
                result = api["one_prompt"](client,event)
                env.pop("GIT_TRACE2_EVENT")
                (folder / f"{label}-warmup.json").write_text(json.dumps(result))
            with (folder/"pairs.jsonl").open("x") as output:
                for i in range(32):
                    order = ["baseline","candidate"] if i%2==0 else ["candidate","baseline"]
                    row = {"pair":i, "order":order}
                    for label in order:
                        before = arm.ready_peers()
                        row[label] = api["one_prompt"](clients[label],event)
                        if before != arm.peer_grants() or len(before) != 20:
                            raise RuntimeError("peer grant changed inside a measured request")
                    print(json.dumps(row),file=output,flush=True)
    assert daemon.returncode == 0
    (opt.output/"stopped.json").write_text(json.dumps({"pid":daemon.pid,"exit":daemon.returncode}))


if __name__ == "__main__":
    main()
