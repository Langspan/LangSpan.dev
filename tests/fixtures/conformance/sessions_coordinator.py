"""A second coordinator, written from docs/protocol/README.md and sharing no
code with LangSpan, behind the conformance suite's adapter contract
("Conformance suite" there). It registers workspaces and sessions and
records liveness; it refuses every other command. tests/conformance_suite.rs
replays the vectors against it: `sessions.json` passes, and a vector that
needs admission fails at its first `admit`.

Standard library only. Run with `python3 -I -B`.
"""
import json
import re
import sys


def error(code, message):
    return {"type": "error", "code": code, "message": message}


class Coordinator:
    def __init__(self, log):
        self.seq = len(log)
        self.generation = [e["event"]["generation"] for e in log if e["event"]["type"] == "booted"][-1]
        self.workspaces = {}
        self.sessions = {}
        self.receipts = {}

    def decide(self, command, now_ms):
        """The outcome, and the event to log when the command succeeds."""
        op = command["op"]
        if op == "workspace_register":
            workspace = {"workspace_id": command["workspace_id"], "root": command["root"]}
            self.workspaces[workspace["workspace_id"]] = workspace
            return {"type": "workspace", "workspace": workspace}, {"type": "workspace_registered", "workspace": workspace}
        if op == "session_register":
            if command["workspace_id"] not in self.workspaces:
                return error("workspace_not_found", "register the workspace before its sessions"), None
            session = {
                "session_id": command["session_id"],
                "workspace_id": command["workspace_id"],
                "generation": self.generation,
            }
            self.sessions[session["session_id"]] = session
            return {"type": "session", "session": session}, {"type": "session_registered", "session": session}
        if op == "observe_session_liveness":
            if command["session_id"] not in self.sessions:
                return error("session_not_found", "register the session before observing it"), None
            liveness = {
                "session_id": command["session_id"],
                "process": command["process"],
                "status": command["status"],
                "observed_at_ms": now_ms,
                "generation": self.generation,
            }
            return {"type": "session_liveness", "liveness": liveness}, {
                "type": "session_liveness_observed",
                "liveness": liveness,
            }
        return error("invalid_request", "this coordinator does not have the command " + op), None

    def answer(self, now_ms, request):
        request_id, command = request["request_id"], request["command"]
        appended, replayed = [], False
        if not re.fullmatch(r"[A-Za-z0-9._-]{1,128}", request_id):
            outcome = error("invalid_request_id", "a request ID is 1 to 128 letters, digits, '.', '_' or '-'")
        elif request_id in self.receipts:
            recorded, outcome = self.receipts[request_id]
            replayed = recorded == command
            if not replayed:
                outcome = error("request_id_conflict", "this ID belongs to another command; use a new one")
        else:
            outcome, event = self.decide(command, now_ms)
            self.receipts[request_id] = (command, outcome)
            if event is not None:
                self.seq += 1
                appended.append({"seq": self.seq, "event": event})
        response = {
            "version": request["version"],
            "request_id": request_id,
            "replayed": replayed,
            "generation": self.generation,
            "lease_valid": None,
            "outcome": outcome,
        }
        return {"response": response, "log": appended}


def main():
    coordinator = Coordinator(json.loads(sys.stdin.readline())["log"])
    for line in sys.stdin:
        step = json.loads(line)
        print(json.dumps(coordinator.answer(step["now_ms"], step["request"])), flush=True)


if __name__ == "__main__":
    main()
