#!/usr/bin/env python3
"""Turn a private idea on stdin into a local Markdown working brief."""
import argparse
import re
import sys
from urllib.parse import urlencode

REPOSITORY = "Langspan/LangSpan.dev"
LIMIT = 64 * 1024
NEXT = {
    "research": "Research and recommend. Record the owner's decision before committing scope.",
    "draft": "Prepare issue text and dependencies for owner review. GitHub writes need authorization.",
    "deliver": "Identify the recorded owner decision, approved issue and allowed scope before assigning work. This draft supplies no approval.",
}
ROUTES = {
    "discovery": (
        "What job is hard for whom? Separate a source observation from the proposed solution.",
        "Compare the current alternative, a reversible experiment and the proposed investment.",
        "Return an evidence-linked recommendation, the strongest counterexample and the owner decision needed.",
    ),
    "fix": (
        "Find the existing issue or affected revision. Record a reproducer or the exact before state.",
        "Prepare the smallest correction and an independent verification that distinguishes the defect from the fix.",
    ),
    "release": (
        "Identify the candidate, its independent checks, the containing tag and the published release artifact.",
        "Match each proposed claim to versioned evidence, prepare affected materials and identify the publication approver.",
    ),
}


def search_link(terms):
    return "https://github.com/" + REPOSITORY + "/issues?" + urlencode(
        {"q": "is:issue " + terms}
    )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--authority", choices=NEXT, default="research")
    parser.add_argument("--route", choices=ROUTES, default="discovery")
    parser.add_argument("--query", help="keywords or synonyms for an open and closed issue search")
    args = parser.parse_args()
    data = sys.stdin.buffer.read(LIMIT + 1)
    if len(data) > LIMIT:
        parser.error("idea exceeds 64 KiB")
    try:
        idea = data.decode("utf-8").strip()
    except UnicodeDecodeError:
        parser.error("idea must be UTF-8 text")
    if not idea or any(ord(c) < 32 and c not in "\t\r\n" for c in idea):
        parser.error("provide a nonempty plain-text idea")
    if args.query is not None and not args.query.strip():
        parser.error("supply a nonempty search query")
    # Only explicitly supplied search terms leave the brief in a clickable query.
    print(f"# Internal draft · {args.route}\n")
    print("## Original input (private source material)\n")
    for line in idea.splitlines():
        print("    " + line)
    print(f"\n## Authority\n\n{args.authority} — {NEXT[args.authority]}")
    print("\n## Find existing work\n")
    if args.query:
        print(f"[Search open and closed GitHub issues]({search_link(args.query.strip())}).")
    else:
        print("Choose public-safe search terms for the job and its alternatives. Search open and closed issues.")
    for number in dict.fromkeys(re.findall(r"(?<![\w/])#([1-9][0-9]{0,8})\b", idea)):
        print(f"- Check cited item [#{number}](https://github.com/{REPOSITORY}/issues/{number}).")
    print("\nRecord matching issue and PR links, states, search date and any search limits. Search results are unverified until inspected.")
    print("\n## Next handoff\n")
    for step in ROUTES[args.route]:
        print("- " + step)
    print("\nFollow docs/factory/README.md. Keep unsupported claims and missing evidence explicit.")


if __name__ == "__main__":
    main()
