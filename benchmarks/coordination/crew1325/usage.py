import argparse
import json
from pathlib import Path
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import codex_agent


def counts(raw):
    if not isinstance(raw, dict):
        raise ValueError("missing Codex usage")
    parts = codex_agent.usage({"cache_write_input_tokens": 0, **raw})
    if parts is None:
        raise ValueError("invalid Codex token counts")
    inclusive = raw["input_tokens"]
    output = parts["output_tokens"]
    if raw.get("total_tokens", inclusive + output) != inclusive + output:
        raise ValueError("provider total differs from input plus output")
    return inclusive, parts["cache_read_input_tokens"], output


def thread_usage(events):
    identity = None
    source = None
    values = (0, 0, 0)
    seen = complete = gap = opened = task_usage = False
    for event in events:
        kind = event["type"]
        payload = event.get("payload", {})
        if kind in ("session_meta", "thread.started"):
            thread = event.get("thread_id") if kind == "thread.started" else payload.get("id")
            if identity or not isinstance(thread, str) or not thread:
                raise ValueError("expected one identified thread per transcript")
            identity, source = thread, kind
        elif kind == "event_msg" and payload.get("type") == "token_count":
            info = payload.get("info")
            if info is not None:
                current = counts(info["total_token_usage"])
                if source != "session_meta" or any(a < b for a, b in zip(current, values)):
                    raise ValueError("unexpected cumulative meter or counter reset")
                task_usage |= not seen or current != values
                seen, values = True, current
        elif kind == "turn.started":
            gap |= opened
            opened, complete = True, False
        elif kind in ("turn.completed", "turn.failed"):
            if source != "thread.started" or not opened:
                raise ValueError("meter without matching Codex turn")
            if event.get("usage") is not None:
                values = tuple(a + b for a, b in zip(values, counts(event["usage"])))
                seen = True
            complete = kind == "turn.completed" and event.get("usage") is not None
            gap |= not complete
            opened = False
        elif kind == "event_msg" and payload.get("type") in ("task_started", "task_complete", "turn_aborted"):
            state = payload["type"]
            if state == "task_started":
                gap |= opened
                task_usage = False
            if state == "task_complete" and not task_usage:
                gap = True
            gap |= state == "turn_aborted"
            opened, complete = state == "task_started", state == "task_complete"
    if not identity:
        raise ValueError("transcript lacks thread identity")
    return identity, dict(zip(("input", "cached_input", "output"), values),
                          complete=seen and complete and not gap)


def account(streams):
    threads = {}
    for stream in streams:
        identity, usage = thread_usage(stream)
        if identity in threads:
            raise ValueError("duplicate thread: use one usage source per thread")
        threads[identity] = usage
    if not threads:
        raise ValueError("no agent records supplied")
    totals = {k: sum(t[k] for t in threads.values()) for k in ("input", "cached_input", "output")}
    return dict(totals, total=totals["input"] + totals["output"], threads=threads,
                complete=all(t["complete"] for t in threads.values()), usd=None)


def read_usage(paths):
    def events(path):
        with path.open() as stream:
            for line in stream:
                yield json.loads(line)
    return account(events(path) for path in paths)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description="Sum one Codex transcript per participating thread.")
    parser.add_argument("transcripts", type=Path, nargs="+")
    print(json.dumps(read_usage(parser.parse_args().transcripts), indent=2))
