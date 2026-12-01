"""Emit status replay inputs from the checked-in decisions and seeded command sequences."""
import json
from pathlib import Path
import random
import sys


def recorded(root):
    for path in sorted(root.glob("*.golden")):
        steps = [json.loads(line) for line in path.with_suffix(".steps.jsonl").read_text().splitlines() if line]
        blocks = path.read_text().split("## ")[1:]
        yield {"reset": True, "name": path.stem}
        for step, block in zip(steps, blocks, strict=True):
            name, raw = block.split("\n", 1)
            if name != step["name"]:
                raise ValueError(f"{path}: expected {step['name']}, found {name}")
            yield {"name": path.stem + "/" + name, "now": step["now_ms"], "events": json.loads(raw)["events"]}


def generated():
    rng = random.Random(763)
    times = [5, 100, 60_000, 3_599_999, 3_600_000, 3_600_001, 7_200_000]
    for series in range(256):
        def command(name, now, **fields):
            return {"name": f"s{series}-{name}", "now": now, "command": fields}

        yield {"reset": True, "name": f"generated-{series}"}
        yield command("work", 0, op="workspace_register", workspace_id="w", root="/project")
        owners = rng.randrange(1, 9)
        for index in range(owners):
            yield command(f"reg-{index}", index, op="session_register",
                          session_id=f"session-{index}", workspace_id="w")
        for index in range(rng.randrange(1, 33)):
            owner = f"session-{rng.randrange(owners)}"
            now = rng.choice(times)
            operation = rng.choice([
                {"op": "session_prompt", "summary": "work"},
                {"op": "session_seen"},
                {"op": "admit", "paths": [f"src/{rng.randrange(8)}"], "ttl_ms": 5000},
                {"op": "session_register", "workspace_id": "w"},
                {"op": "intent_set", "summary": "change", "paths": [f"src/{index}"]},
            ])
            yield command(str(index), now, session_id=owner, **operation)


if __name__ == "__main__":
    root, output = map(Path, sys.argv[1:])
    with output.open("x") as stream:
        for sequence in (recorded(root), generated()):
            for record in sequence:
                print(json.dumps(record, separators=(",", ":")), file=stream)

