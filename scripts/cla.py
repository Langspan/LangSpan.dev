"""Records CLA signatures from a pull request's comments and decides its CLA status.

.github/workflows/cla.yml runs this for every pull request, forks included,
and for every new comment on one. The workflow fetches the pull request, its
commits and its comments with `gh api` into files; this script reads them,
records each new signature on the `cla-signatures` branch of REMOTE, and
prints the commit status to post (JSON with state, context, description and
target_url) on stdout.

A signature is a comment whose whole text is SIGN_LINE, by the pull
request's author or one of its commits' authors. It is stored by GitHub
account id, with the login, the comment's URL, the time and the CLA version
(the `Version N` line of CLA.md). The status passes when the pull request's
author and every commit's author have signed this version or are exempt:
GitHub bot accounts, the maintainers (an author who opened the pull request
as the repository's owner or an organization member, or a repository admin
who opened a pull request from the same repository) and the logins in
--exempt (the repository variable CLA_EXEMPT, for a maintainer's commits in
someone else's pull request). A commit whose author email belongs to no
GitHub account fails it, since nobody could sign for it, unless a maintainer
opened the pull request and so answers for its commits.

A commit's author is only the email Git recorded, which anyone can set, so
the pull request's author, whom GitHub authenticated, must be covered too.

Usage: cla.py --pull FILE --commits FILE --comments FILE --cla CLA.md
              --work DIR --remote URL [--exempt LOGINS] [--branch NAME]
              [--opener-permission FILE]
--opener-permission holds GitHub's authenticated collaborator permission
response for the opener, or JSON null when that response is unavailable.
--commits and --comments hold one JSON object per line: the commits of
`gh api --paginate repos/R/compare/BASE...HEAD --jq '.commits[]'` (the pull
request's own commits endpoint stops at 250) and the comments of `gh api
--paginate repos/R/issues/N/comments --jq '.[]'`. LOGINS are separated by commas or spaces. DIR is an empty
or missing directory for the signatures branch's clone. Exit 0 with a status
printed, or 1 with the error on stderr and nothing printed, so a required
check stays unset and blocks.
"""

import argparse
import json
import os
import re
import subprocess
import sys

SIGN_LINE = "I have read and agree to the LangSpan Individual Contributor License Agreement."
CONTEXT = "CLA"
TARGET_URL = "https://github.com/Langspan/LangSpan.dev/blob/main/CLA.md"
SIGNATURES = "signatures.json"
LOGIN = re.compile(r"^[A-Za-z0-9](?:[A-Za-z0-9-]{0,38})(?:\[bot\])?$")
VERSION = re.compile(r"^Version (\d+)\b", re.MULTILINE)
INPUT_BYTES = 64 * 1024 * 1024
PUSH_TRIES = 5
GIT_TIMEOUT_S = 60
DESCRIPTION_CHARS = 140
# The pull request's author_association values of a maintainer.
MAINTAINER = {"OWNER", "MEMBER"}
COMMITTER = ["-c", "user.name=github-actions[bot]",
             "-c", "user.email=41898282+github-actions[bot]@users.noreply.github.com"]


class Failure(Exception):
    pass


def read_text(path):
    with open(path, encoding="utf-8") as f:
        text = f.read(INPUT_BYTES + 1)
    if len(text) > INPUT_BYTES:
        raise Failure(f"{path} is larger than {INPUT_BYTES} bytes")
    return text


def json_lines(path):
    return [json.loads(line) for line in read_text(path).splitlines() if line.strip()]


def account(user):
    """(id, login, is_bot) of a GitHub user object, or None for no account."""
    if not isinstance(user, dict):
        return None
    login, uid = user.get("login"), user.get("id")
    if not isinstance(login, str) or not LOGIN.match(login):
        raise Failure(f"GitHub returned an unexpected login {login!r}")
    if not isinstance(uid, int) or isinstance(uid, bool):
        raise Failure(f"GitHub returned an unexpected id for {login}")
    return uid, login, user.get("type") == "Bot"


def cla_version(path):
    found = VERSION.search(read_text(path))
    if not found:
        raise Failure(f"{path} has no 'Version N' line")
    return int(found.group(1))


def exempt_logins(text):
    names = set()
    for name in re.split(r"[\s,]+", text.strip()):
        if not name:
            continue
        if not LOGIN.match(name):
            raise Failure(f"--exempt holds {name!r}, which is not a GitHub login")
        names.add(name.lower())
    return names


def is_signing(body):
    return isinstance(body, str) and body.strip() == SIGN_LINE


def git(work, *args, check=True):
    done = subprocess.run(["git", "-C", work, *args], capture_output=True, text=True,
                          timeout=GIT_TIMEOUT_S, check=False)
    if check and done.returncode != 0:
        raise Failure(f"git {' '.join(args[:2])} failed: {done.stderr.strip()[:500]}")
    return done


def load(work, remote, branch):
    """Fetch the signatures branch into WORK, or start it; return the signatures."""
    if not os.path.isdir(os.path.join(work, ".git")):
        os.makedirs(work, exist_ok=True)
        git(work, "init", "-q")
    listed = git(work, "ls-remote", "--exit-code", remote, f"refs/heads/{branch}", check=False)
    if listed.returncode == 2:
        # The first signature starts the branch, with no history of main's.
        git(work, "symbolic-ref", "HEAD", f"refs/heads/{branch}")
        git(work, "update-ref", "-d", f"refs/heads/{branch}")
        git(work, "rm", "-rqf", "--ignore-unmatch", ".")
        return []
    if listed.returncode != 0:
        raise Failure(f"git ls-remote {remote} failed: {listed.stderr.strip()[:500]}")
    git(work, "fetch", "-q", remote, f"refs/heads/{branch}")
    git(work, "checkout", "-q", "-B", branch, "FETCH_HEAD")
    path = os.path.join(work, SIGNATURES)
    if not os.path.exists(path):
        return []
    stored = json.loads(read_text(path))
    if not isinstance(stored, list) or not all(
            isinstance(s, dict) and isinstance(s.get("id"), int) for s in stored):
        raise Failure(f"{SIGNATURES} on {branch} is not a JSON list of signatures with ids; "
                      "repair the branch by hand")
    return stored


def signed_ids(signatures, version):
    return {s.get("id") for s in signatures if s.get("cla_version") == version}


def new_signatures(comments, participants, signed, version, number):
    found = {}
    for comment in comments:
        who = account(comment.get("user"))
        if not who or who[2] or who[0] not in participants or who[0] in signed:
            continue
        if not is_signing(comment.get("body")) or who[0] in found:
            continue
        url = comment.get("html_url")
        found[who[0]] = {
            "id": who[0],
            "login": who[1],
            "cla_version": version,
            "pull_request": number,
            "comment": url if isinstance(url, str) else None,
            "signed_at": comment.get("created_at"),
        }
    return list(found.values())


def record(work, remote, branch, signatures, added):
    path = os.path.join(work, SIGNATURES)
    merged = sorted(signatures + added, key=lambda s: (str(s.get("login")).lower(), s["id"]))
    with open(path, "w", encoding="utf-8") as f:
        f.write("[\n" + ",\n".join(json.dumps(s, sort_keys=True) for s in merged) + "\n]\n")
    git(work, "add", SIGNATURES)
    logins = ", ".join(s["login"] for s in added)
    git(work, *COMMITTER, "commit", "-q", "-m", f"CLA signed by {logins}")
    return git(work, "push", "-q", remote, f"HEAD:refs/heads/{branch}", check=False)


def store(work, remote, branch, comments, participants, version, number):
    """Record new signatures, retrying when another run pushed first."""
    for _ in range(PUSH_TRIES):
        signatures = load(work, remote, branch)
        signed = signed_ids(signatures, version)
        added = new_signatures(comments, participants, signed, version, number)
        if not added:
            return signed
        pushed = record(work, remote, branch, signatures, added)
        if pushed.returncode == 0:
            return signed | {s["id"] for s in added}
        print(f"cla: push to {branch} refused, trying again: {pushed.stderr.strip()[:300]}",
              file=sys.stderr)
    raise Failure(f"could not push to {branch} after {PUSH_TRIES} tries")


def opener_is_admin(pull, opener_id, permission):
    """Use the repository role only for pull requests from the same repository."""
    if not isinstance(permission, dict) or permission.get("permission") != "admin":
        return False
    user = permission.get("user")
    if not isinstance(user, dict) or type(user.get("id")) is not int or user["id"] != opener_id:
        return False
    base_repo = ((pull.get("base") or {}).get("repo") or {}).get("id")
    head_repo = ((pull.get("head") or {}).get("repo") or {}).get("id")
    return type(base_repo) is int and base_repo == head_repo


def decide(pull, commits, signed, exempt, permission):
    """The unsigned logins and the commits that have no GitHub account."""
    unsigned, no_account = [], []
    opener = account(pull.get("user"))
    maintainer = opener is not None and (
        pull.get("author_association") in MAINTAINER
        or opener_is_admin(pull, opener[0], permission)
    )
    if maintainer:
        signed = signed | {opener[0]}
    people = [opener]
    for c in commits:
        who = account(c.get("author"))
        if who is None and not maintainer:
            no_account.append(str(c.get("sha", ""))[:12])
        people.append(who)
    for who in people:
        if who is None:
            continue
        uid, login, bot = who
        if bot or uid in signed or login.lower() in exempt or login in unsigned:
            continue
        unsigned.append(login)
    return unsigned, no_account


def describe(unsigned, no_account):
    if not unsigned and not no_account:
        return "success", "Every author has signed the CLA or is exempt."
    parts = []
    if unsigned:
        parts.append("Not signed: " + ", ".join(unsigned) + ". To sign, comment the line in CLA.md.")
    if no_account:
        parts.append("No GitHub account for the author email of " + ", ".join(no_account) + ".")
    text = " ".join(parts)
    if len(text) > DESCRIPTION_CHARS:
        text = text[: DESCRIPTION_CHARS - 1] + "…"
    return "failure", text


def main(argv):
    p = argparse.ArgumentParser(description="Record CLA signatures and decide the CLA status.")
    for name in ["--pull", "--commits", "--comments", "--cla", "--work", "--remote"]:
        p.add_argument(name, required=True)
    p.add_argument("--exempt", default="")
    p.add_argument("--opener-permission")
    p.add_argument("--branch", default="cla-signatures")
    a = p.parse_args(argv)
    pull = json.loads(read_text(a.pull))
    permission = json.loads(read_text(a.opener_permission)) if a.opener_permission else None
    commits = json_lines(a.commits)
    comments = json_lines(a.comments)
    number = pull.get("number")
    if not isinstance(number, int):
        raise Failure("the pull request has no number")
    if pull.get("commits") != len(commits):
        raise Failure(f"the pull request has {pull.get('commits')} commits and {len(commits)} were "
                      "read, so some author went unchecked; run the check again")
    version = cla_version(a.cla)
    exempt = exempt_logins(a.exempt)
    participants = {who[0] for who in [account(pull.get("user"))]
                    + [account(c.get("author")) for c in commits] if who}
    signed = store(a.work, a.remote, a.branch, comments, participants, version, number)
    state, description = describe(*decide(pull, commits, signed, exempt, permission))
    print(json.dumps({"state": state, "context": CONTEXT, "description": description,
                      "target_url": TARGET_URL}))
    return 0


if __name__ == "__main__":
    try:
        sys.exit(main(sys.argv[1:]))
    except (Failure, OSError, ValueError, subprocess.TimeoutExpired) as e:
        print(f"cla: {e}", file=sys.stderr)
        sys.exit(1)
