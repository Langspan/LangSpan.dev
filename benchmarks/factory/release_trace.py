"""Verify the #1036 release chain from frozen public metadata and local Git objects."""
import argparse
from datetime import datetime
import json
from pathlib import Path
import subprocess

ROOT = Path(__file__).resolve().parents[2]
RECORD = ROOT / "docs/factory/pilot/onboarding.json"
REPO = "Langspan/LangSpan.dev"


def run(*argv):
    return subprocess.check_output(argv, cwd=ROOT, text=True).strip()


def api(path):
    return json.loads(run("gh", "api", f"repos/{REPO}/{path}"))


def public_metadata():
    issue = api("issues/1036")
    pr = api("pulls/1037")
    checks = api("actions/runs/46870781530")
    jobs = api("actions/runs/46870781530/jobs?per_page=100")
    if len(jobs["jobs"]) != jobs["total_count"]:
        raise ValueError("partial workflow job list")
    release = api("releases/tags/v0.36.0")
    if "Fixes #1036" not in pr["body"] or "31a9550a" not in pr["body"]:
        raise ValueError("promotion does not identify the issue and implementation")
    return dict(issue={"number": issue["number"], "created_at": issue["created_at"],
                       "closed_at": issue["closed_at"]},
                implementation=run("git", "rev-parse", "31a9550a^{commit}"),
                promotion={"number": pr["number"], "created_at": pr["created_at"],
                           "merged_at": pr["merged_at"], "merge": pr["merge_commit_sha"],
                           "head": pr["head"]["sha"]},
                checks={"id": checks["id"], "attempt": checks["run_attempt"],
                        "head": checks["head_sha"],
                        "platforms": {j["name"]: {k: j[k] for k in ("id", "conclusion", "completed_at")}
                                      for j in jobs["jobs"] if j["name"] in ("Linux", "macOS")}},
                release={"id": release["id"], "published_at": release["published_at"],
                         "tag": release["tag_name"], "draft": release["draft"],
                         "prerelease": release["prerelease"],
                         "commit": run("git", "rev-parse", "v0.36.0^{commit}"),
                         "asset_count": len(release["assets"])})


def ancestry(older, newer):
    result = subprocess.run(["git", "merge-base", "--is-ancestor", older, newer], cwd=ROOT)
    if result.returncode not in (0, 1):
        raise RuntimeError("missing Git objects or incomplete history")
    return result.returncode == 0


def seconds(start, end):
    utc = lambda value: datetime.fromisoformat(value.replace("Z", "+00:00"))
    return int((utc(end) - utc(start)).total_seconds())


def verify(data):
    pr, ci, release = data["promotion"], data["checks"], data["release"]
    landing, tag = data["implementation"], release["tag"]
    paths = run("git", "diff-tree", "--no-commit-id", "-r", "--name-only", landing).splitlines()
    if not paths:
        raise ValueError("empty landing")
    for path in paths:
        if run("git", "rev-parse", f"{landing}:{path}") != run("git", "rev-parse", f"{tag}:{path}"):
            raise ValueError(f"released content differs at {path}")
    if not (ci["head"] == pr["head"] and ancestry(landing, ci["head"])
            and run("git", "rev-parse", ci["head"] + "^{tree}") == run("git", "rev-parse", pr["merge"] + "^{tree}")
            and ancestry(pr["merge"], tag) and not ancestry(pr["merge"], "v0.35.0")
            and release["commit"] == run("git", "rev-parse", tag + "^{commit}")
            and not release["draft"] and not release["prerelease"] and release["asset_count"] > 0):
        raise ValueError("incomplete or inconsistent release path")
    platforms = ci["platforms"]
    if set(platforms) != {"Linux", "macOS"} or any(
            p["conclusion"] != "success" or seconds(p["completed_at"], release["published_at"]) < 0
            for p in platforms.values()):
        raise ValueError("missing platform check before publication")
    return {"preserved_landing_paths": len(paths), "landing_commit_in_release": ancestry(landing, tag),
            "issue_to_publication_s": seconds(data["issue"]["created_at"], release["published_at"]),
            "promotion_merge_to_publication_s": seconds(pr["merged_at"], release["published_at"]),
            "platforms_complete_at_merge": sorted(name for name, p in platforms.items()
                                                  if seconds(p["completed_at"], pr["merged_at"]) >= 0)}


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--refresh", action="store_true", help="read public GitHub metadata and compare to the frozen inputs")
    args = parser.parse_args()
    frozen = json.loads(RECORD.read_text())
    if args.refresh and public_metadata() != frozen:
        raise SystemExit("public metadata differs from the frozen inputs")
    print(json.dumps(verify(frozen), sort_keys=True))
