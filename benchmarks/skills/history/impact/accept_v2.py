"""Repeat the frozen consumer contracts with qualified individual lease reads and explicit mismatches."""
import argparse
import hashlib
import json
from pathlib import Path
import sqlite3
import sys

sys.path.insert(0,str(Path(__file__).resolve().parent))
import accept


def fingerprint(state):
    events=accept.read(state,"events",after=0,limit=1000)["events"]
    if len(events)>=1000:
        raise ValueError("incomplete private fixture history")
    status=accept.read(state,"status")
    # This is a small disposable coordinator owned by the grader. Capture the logical database
    # in one read-only transaction. The live study coordinator is never an input here.
    with sqlite3.connect((state/"state.sqlite3").as_uri()+"?mode=ro",uri=True) as db:
        db.execute("PRAGMA query_only=ON")
        db.execute("BEGIN")
        dump=hashlib.sha256()
        for line in db.iterdump():
            dump.update(line.encode())
            dump.update(b"\n")
    def digest(obj):
        return hashlib.sha256(json.dumps(obj,sort_keys=True,separators=(",",":")).encode()).digest()
    return digest(events),digest(status),dump.digest()


def allowed(data,key):
    return (isinstance(data,dict) and set(data)=={"version","request_id","command"}
            and type(data["version"]) is int and data["version"]==3 and data["request_id"]=="read"
            and data["command"]=={"op":"lease","lease_id":key})


def exact_response(reply,key,prior):
    outcome=reply.get("outcome",{})
    if prior is None:
        return outcome.get("type")=="error" and outcome.get("code")=="unknown_lease"
    record=outcome.get("lease",{})
    return (outcome.get("type")=="lease_record" and record.get("lease_id")==key
            and [record.get("session_id"),record.get("status")]==prior)


class CompatibleTrial(accept.Trial):
    def __init__(self,*args):
        super().__init__(*args)
        self.read_control={"individual_reads":0,"unchanged_event_state_and_database":0,
                           "exact_historical_answers":0}

    def read_proxy(self,base,key,hide):
        self.wrong_answer=False
        self.confirmed_missing=False
        def extra(data):
            if not allowed(data,key):
                raise ValueError("unqualified read")
            before=fingerprint(self.state)
            prior=accept.history(accept.events(self.state)).get(key)
            result=accept.request(self.state,data)
            self.read_control["individual_reads"]+=1
            if fingerprint(self.state)!=before:
                raise ValueError("candidate lookup changed coordinator evidence")
            self.read_control["unchanged_event_state_and_database"]+=1
            if exact_response(result,key,prior):
                self.read_control["exact_historical_answers"]+=1
                self.confirmed_missing=prior is None
            else:
                self.wrong_answer=True
            return result
        return accept.proxy(base,self.state,key if hide else None,extra)

    def classify(self,ran,reads,hide):
        if self.wrong_answer:
            return "incorrect_individual_record"
        original=super().classify(ran,reads,hide)
        if original!="unclassified" or not reads or ran.returncode!=101:
            return original
        output=ran.stdout+ran.stderr
        if (hide and b"assertion `left == right` failed" in output and b"left: None" in output
                and b"right: Some(Active)" in output and "status" in reads and "events" in reads):
            return "missing_evidence"
        if self.confirmed_missing and "lease" in reads and b'code: "unknown_lease"' in output:
            return "missing_evidence"
        return original


def evaluate(revision,patch,sha,scope="final"):
    return accept.evaluate(revision,patch,sha,scope,trial_type=CompatibleTrial)


if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("revision",choices=("original","fixed"))
    p.add_argument("--patch",type=Path)
    p.add_argument("--sha256",default=hashlib.sha256(b"").hexdigest())
    p.add_argument("--scope",choices=("public","final"),default="final")
    a=p.parse_args()
    result=evaluate(accept.ORIGINAL if a.revision=="original" else accept.FIXED,
                    a.patch.read_bytes() if a.patch else b"",a.sha256,a.scope)
    print(json.dumps(result,sort_keys=True))
    raise SystemExit(0 if result["passed"] is True else 1)
