import json
import os
import subprocess


def namespace(kind):
    branch = os.environ["QUEUE_BRANCH"].encode().hex()
    return f"langspan/queue/{branch}/{kind}/"


def matching(prefix):
    path = f"repos/{os.environ['GH_REPO']}/git/matching-refs/{prefix}"
    pages = json.loads(subprocess.check_output(
        ["gh", "api", path, "--paginate", "--slurp"], timeout=30))
    if not isinstance(pages, list) or not pages or not all(isinstance(page, list) for page in pages):
        raise ValueError(f"incomplete inventory of {prefix}")
    for page in pages:
        for row in page:
            if not row["ref"].startswith("refs/" + prefix) or row["object"]["type"] != "commit":
                raise ValueError(f"unexpected reference in {prefix}")
    return {row["ref"].removeprefix("refs/"): row["object"]["sha"]
            for page in pages for row in page}


def save(name, oid):
    path = f"repos/{os.environ['GH_REPO']}/git/refs"
    try:
        row = json.loads(subprocess.check_output(
            ["gh", "api", path, "-f", f"ref=refs/{name}", "-f", f"sha={oid}"], timeout=30))
        if row["ref"] == f"refs/{name}" and row["object"]["sha"] == oid:
            return
    except subprocess.SubprocessError:
        pass
    if matching(name).get(name) != oid:
        raise ValueError(f"could not confirm queue receipt {name}")


def key(entry):
    pr = entry["pullRequest"]
    return f"{int(pr['number'])}/{pr['id'].encode().hex()}/{entry['id'].encode().hex()}"


def pending():
    prefix = namespace("dequeue")
    for name, head in matching(prefix).items():
        number, pr, entry = name.removeprefix(prefix).split("/")
        yield {"id": bytes.fromhex(entry).decode(), "pullRequest": {
            "number": int(number), "id": bytes.fromhex(pr).decode(), "headRefOid": head}}


def requested(entry):
    save(namespace("dequeue") + key(entry), entry["pullRequest"]["headRefOid"])


def resolved(entry, outcome, oid):
    save(namespace(outcome) + key(entry), oid)
    name = namespace("dequeue") + key(entry)
    remove(name)


def remove(name):
    path = f"repos/{os.environ['GH_REPO']}/git/refs/{name}"
    try:
        subprocess.run(["gh", "api", path, "-X", "DELETE"], check=True, timeout=30)
    except subprocess.SubprocessError:
        if name in matching(name):
            raise
