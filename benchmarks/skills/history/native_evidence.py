"""Summarize native CLI result envelopes without publishing shell commands, text, or identities."""
import json
import re
from pathlib import Path


def observations(host,events):
    seen={}
    commands=[]
    usage={}
    rejected=[]
    for e in events:
        if host=="codex" and e.get("type")=="item.completed":
            item=e.get("item",{})
            if item.get("type")=="command_execution":
                commands.append((item.get("command",""),item.get("aggregated_output",""),item.get("exit_code")==0))
            if item.get("type") not in ("command_execution","file_change","agent_message","reasoning","todo_list","error"):
                rejected.append(item.get("type"))
        elif host=="claude":
            m=e.get("message",{})
            if e.get("type")=="assistant":
                fields=("input_tokens","cache_creation_input_tokens","cache_read_input_tokens","output_tokens")
                u=m.get("usage",{})
                if m.get("id") and all(isinstance(u.get(f),int) for f in fields):
                    usage[m["id"]]=max(usage.get(m["id"],0),sum(u[f] for f in fields))
                for b in m.get("content",[]):
                    if b.get("type")!="tool_use":continue
                    if b.get("name")!="Bash":rejected.append(b.get("name"))
                    seen[b.get("id")]=b.get("input",{}).get("command","")
            elif e.get("type")=="user":
                for b in m.get("content",[]):
                    if b.get("type")=="tool_result":
                        value=b.get("content","")
                        output=value if isinstance(value,str) else "\n".join(n.get("text","") for n in value if isinstance(n,dict))
                        commands.append((seen.get(b.get("tool_use_id"),""),output,not b.get("is_error",False)))
    attempts=passed=cases=finished=0; successful_commands=[]
    for cmd,out,ok in commands:
        match=re.search(r'\bcargo(?:\s+--?[^\s]+)*\s+(test|check|build)\b',cmd)
        if not match:continue
        attempts+=1
        finished+=int(bool(re.search(r"Finished .+ profile",out)))
        counts=[int(n) for n in re.findall(r'test result: ok\. (\d+) passed',out)]
        if ok and ((match[1]=="test" and sum(counts)>0) or
               (match[1] in ("check","build") and re.search(r'Finished .+ profile',out))):
            passed+=1;cases+=sum(counts);successful_commands.append(match[1])
    return dict(completed_tool_results=len(commands),rust_commands_with_result=attempts,
                successful_rust_commands=successful_commands,positive_rust_cases=cases,
                rust_finished_profile_outputs=finished,
                observed_other_tool_types=sorted(set(rejected)),
                observed_partial_tokens=sum(usage.values()) if usage else None)


def annotate(folder,row):
    if row["arm"]=="interactive_mechanics":
        summaries=[]
        for journal in sorted((folder/"host").glob("sessions/**/*.jsonl")):
            events=[json.loads(line) for line in journal.read_text().splitlines() if line]
            token=None;calls=set()
            for e in events:
                d=e.get("payload",{})
                if e.get("type")=="response_item" and d.get("type") in ("function_call","custom_tool_call"):
                    calls.add(d.get("call_id"))
                if d.get("type")=="token_count":
                    info=(d.get("info") or {}).get("total_token_usage") or {}
                    token=info.get("total_tokens",token)
            summaries.append(dict(calls=len(calls),last_reported_tokens=token))
        row["interactive_journals"]=summaries
        row["violations"]=["subagent observed despite disable option","more tool calls retained after cap observed"] if len(summaries)>1 else None
        p=row["phases"][0];p["tokens"]=None
        # A parent's total may include child context or work. Keep streams separate.
        p["known_tokens"]=max((x["last_reported_tokens"] or 0 for x in summaries),default=None)
        p["known_token_basis"]="largest retained session total; parent and child may overlap"
    else:
        events=json.loads((folder/"native-transcript.json").read_text())
        for phase,log in zip(row["phases"],events):
            evidence=observations(row["host"],log);phase["evidence"]=evidence
            phase["known_tokens"]=phase["tokens"] if phase["tokens"] is not None else evidence["observed_partial_tokens"]
            phase["known_token_basis"]="final reported total" if phase["tokens"] is not None else (
                "observed partial model usage" if phase["known_tokens"] is not None else "unavailable")
    return row
