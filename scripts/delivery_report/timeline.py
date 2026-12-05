from datetime import datetime
from statistics import median


def millis(value):
    if value is None:
        return None
    instant = datetime.fromisoformat(value.replace("Z", "+00:00"))
    if instant.tzinfo is None:
        raise ValueError(f"include a UTC offset in {value}")
    return round(instant.timestamp() * 1000)


def observed(time, cutoff):
    return time if time is not None and time <= cutoff else None


def interval(start, end):
    if start is not None and end is not None and start <= end:
        return end - start
    return None


def summarize(values):
    known = [v for v in values if v is not None]
    return dict(median_ms=median(known) if known else None, known=len(known),
                unknown=len(values) - len(known))


def jobs_at(jobs, cutoff):
    rows = []
    for job in jobs:
        times = [job[k] for k in ("queued", "started", "finished") if job.get(k) is not None]
        if times and min(times) > cutoff:
            continue
        row = {**job, **{k: observed(job.get(k), cutoff) for k in ("queued", "started", "finished")}}
        if row["finished"] is None:
            row["result"] = "pending"
        row["runner_wait_ms"] = interval(row["queued"], row["started"])
        row["execution_ms"] = interval(row["started"], row["finished"])
        rows.append(row)
    return rows


def promotion(required, jobs, opened, merged, cutoff, closed=None, review_gates=None):
    merged = observed(merged, cutoff)
    end = min(t for t in (merged, closed, cutoff) if t is not None)
    rows = jobs_at(jobs, end)
    latest = {}
    for row in sorted(rows, key=lambda r: (r["queued"] or r["started"] or 0, r["attempt"])):
        latest[row["name"]] = row
    unmet = [name for name in required if name not in latest or
             latest[name]["result"] not in ("success", "skipped", "neutral")]
    completions = {n: latest[n]["finished"] for n in required if n not in unmet}
    green = max(completions.values()) if required and not unmet else None
    for name, at in (review_gates or {}).items():
        if observed(at, end) is None:
            unmet.append(name)
        else:
            completions[name] = at
    eligible = exclusive = None
    last = unmet
    if completions and not unmet:
        finishes = sorted(max(opened, at) for at in completions.values())
        eligible = finishes[-1]
        last = [n for n, at in completions.items() if at == max(completions.values())]
        exclusive = eligible - (finishes[-2] if len(finishes) > 1 else opened)
    return dict(eligible=eligible, last_requirement=last, unmet=unmet, last_green=green,
                exclusive_ms=exclusive, green_to_merge_ms=interval(green, merged),
                promotion_ms=interval(eligible, merged), green_wait_observed_ms=interval(green, end),
                jobs=jobs_at(jobs, cutoff))
