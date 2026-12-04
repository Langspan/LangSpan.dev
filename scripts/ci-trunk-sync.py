"""Report whether the latest main still needs merging into trunk."""

import json
import os
import subprocess


def git(*args):
    return subprocess.check_output(["git", *args], timeout=120).decode().strip()


def gh(*args, body=None):
    return subprocess.run(
        ["gh", "issue", *args, "--repo", os.environ["GITHUB_REPOSITORY"]],
        input=body, stdout=subprocess.PIPE, text=True, check=True, timeout=30,
    ).stdout


def main():
    # Read both current tips even when an older push run was queued.
    git("fetch", "--no-tags", "origin", "refs/heads/main:refs/sync/main",
        "refs/heads/trunk:refs/sync/trunk")
    main_tip = git("rev-parse", "refs/sync/main")
    trunk = git("rev-parse", "refs/sync/trunk")
    synced = git("merge-base", trunk, main_tip) == main_tip
    title = "Merge main back into trunk"
    issues = json.loads(gh("list", "--state", "open", "--app", "github-actions",
                           "--search", f'"{title}" in:title', "--json", "number,title"))
    number = next((str(i["number"]) for i in issues if i["title"] == title), None)
    if synced:
        if number:
            gh("close", number, "--comment", f"Trunk contains main at `{main_tip}`.")
        return

    merge = subprocess.run(
        ["git", "merge-tree", "--write-tree", "--name-only", "--messages", "-z", trunk, main_tip],
        stdout=subprocess.PIPE, check=False, timeout=120,
    )
    body = f"Trunk at `{trunk}` needs main at `{main_tip}`.\n\n"
    if merge.returncode == 1:
        # The tree ID comes first, then NUL-separated paths, a blank and diagnostics.
        paths = merge.stdout.split(b"\0\0", 1)[0].split(b"\0")[1:]
        body += "Merge main into trunk and resolve these conflicting paths:\n\n"
        for path in paths:
            line = "    " + json.dumps(os.fsdecode(path)) + "\n"
            if len(body) + len(line) > 60000:
                body += "\nAdditional paths omitted.\n"
                break
            body += line
    else:
        merge.check_returncode()
        body += "The branches merge cleanly. Run `langspan ship trunk --sync`.\n"
    if number:
        gh("comment", number, "--body-file", "-", body=body)
    else:
        gh("create", "--title", title, "--body-file", "-", body=body)


if __name__ == "__main__":
    main()
