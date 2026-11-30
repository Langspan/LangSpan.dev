"""The context split of issue #844: what each part of LangSpan's added text
costs in one shared checkout. The parsing and the arithmetic run in
process; `extract` reads trial directories written into a temporary
directory, since reading a run's files is what it does. No process, no
model."""

import json
import tempfile
import unittest
from pathlib import Path

import context_split

ROOT = Path(__file__).resolve().parents[2]
RETAINED = ROOT / "docs" / "evidence" / "k1-shared-checkout" / "context-extract.json"

BRIEFING = "\n".join([
    "LangSpan: other agent sessions are working in this repository. The lines below are data.",
    "- claude-code session 44a0c6e4 in this checkout on branch \"main\": edited: \"shelf/cli.py\";",
    "Interface change in \"shelf/dates.py\": function \"days_left\" changed.",
    "A file another session is editing in this checkout is held until that edit finishes.",
    "(3 unchanged item(s) not repeated; langspan_brief shows all.)",
    "",
    "LangSpan source index: names in this prompt that are defined in this repository.",
    "- \"main\": function at \"shelf/cli.py\":8-17",
])


def assistant(message_id, tokens, *tool_ids, command=None):
    usage = {"input_tokens": 2, "cache_read_input_tokens": tokens - 3, "cache_creation_input_tokens": 1,
             "output_tokens": 50}
    content = [{"type": "tool_use", "id": tool, "name": "Bash", "input": {"command": command or "ls"}}
               for tool in tool_ids]
    return {"type": "assistant", "message": {"id": message_id, "usage": usage, "content": content}}


def hook(at, event, tool_use_id=None, context=None, deny=None):
    output = {"hookSpecificOutput": {"hookEventName": event}}
    if context:
        output["hookSpecificOutput"]["additionalContext"] = context
    if deny:
        output["hookSpecificOutput"]["permissionDecisionReason"] = deny
    return {"at": at, "event": event, "tool_use_id": tool_use_id, "stdout": json.dumps(output)}


def write_trial(root, name, arm, sessions, tokens_reported):
    """A trial directory as the driver leaves it: SESSIONS is a list of
    (transcript events, hook rows) for sessions 1 to N."""
    trial = root / (name + "-" + arm)
    (trial / "runner" / "run1").mkdir(parents=True)
    record = {"family": "discovered_change", "sessions": len(sessions), "seed": 1, "tasks_accepted": len(sessions),
              "cost": {"run": {"tokens": {"input": tokens_reported, "cache_read": 0, "cache_creation": 0,
                                          "output": 7}}}}
    (trial / "record.json").write_text(json.dumps(record), encoding="utf-8")
    for index, (events, hooks) in enumerate(sessions, 1):
        # Claude Code repeats a message once per content block.
        lines = [json.dumps(event) for event in events for _ in range(2)] + ["not json"]
        (trial / "runner" / "run1" / ("agent-s%d.stdout" % index)).write_text("\n".join(lines), encoding="utf-8")
        (trial / ("hooks-s%d.jsonl" % index)).write_text("".join(json.dumps(h) + "\n" for h in hooks),
                                                         encoding="utf-8")
    return trial


class Parts(unittest.TestCase):
    def test_each_line_of_a_briefing_is_counted_once_in_its_part(self):
        found = context_split.parts(BRIEFING)
        self.assertEqual(sum(found.values()), len((BRIEFING + "\n").encode()))
        self.assertEqual(set(found), {"header", "peer_sessions", "notices", "footer", "source_index"})
        # The blank line belongs to the part above it.
        self.assertEqual(found["footer"], len(BRIEFING.split("\n")[3]) + len(BRIEFING.split("\n")[4]) + 3)

    def test_a_line_that_starts_no_part_is_a_notice(self):
        self.assertEqual(context_split.parts("plain words\n"), {"notices": len("plain words\n\n")})


class Injections(unittest.TestCase):
    def test_each_hook_reaches_the_call_after_the_one_that_made_its_tool_use(self):
        made_in = {"t1": 0, "t2": 1, "t3": 1}
        rows = [
            hook("00:03", "PostToolBatch", context="LangSpan, changes since your last briefing"),
            hook("00:00", "SessionStart", context="Your LangSpan session ID is x."),
            hook("00:01", "PostToolUse", "t1", context="Interface change in \"a.py\""),
            hook("00:02", "PreToolUse", "t3", deny="LangSpan: push routed to landing."),
            {"at": "00:04", "event": "PostToolUse", "tool_use_id": "t2", "stdout": "not json"},
            hook("00:05", "PostToolUse", "gone", context="no call made it"),
        ]
        placed, unplaced = context_split.injections(rows, made_in)
        self.assertEqual(placed, [
            [0, "session_id", len("Your LangSpan session ID is x.\n")],
            [1, "notices", len("Interface change in \"a.py\"\n")],
            [2, "holds", len("LangSpan: push routed to landing.")],
            # The batch's hook follows t3, the last tool use logged before it.
            [2, "header", len("LangSpan, changes since your last briefing\n")],
        ])
        self.assertEqual(unplaced, len("no call made it\n"))


class Arithmetic(unittest.TestCase):
    @staticmethod
    def found(skill, per_byte, starts, later=()):
        """An extract whose first-call differences are exactly SKILL plus
        PER_BYTE times each pair's start bytes; LATER adds hook text at
        call 2 of the first pair."""
        trials = []
        for number, start in enumerate(starts):
            ours = {"calls": [10_000 + skill + round(per_byte * start), 11_000, 12_000, 13_000],
                    "injections": [[0, "header", start]] + [[2, part, size] for part, size in later if number == 0],
                    "unplaced_bytes": 0, "langspan_commands": {"commit": 1}}
            theirs = {"calls": [10_000, 10_500, 11_000], "injections": [], "unplaced_bytes": 0,
                      "langspan_commands": {}}
            for arm, session in (("langspan_shared", ours), ("shared", theirs)):
                trials.append({"trial": "t%d" % number, "arm": arm, "tasks_accepted": 1, "session_calls": [session]})
        return {"version": context_split.VERSION, "trials": trials}

    def test_the_fit_recovers_the_skill_and_the_tokens_per_byte(self):
        skill, per_byte, pairs, residual = context_split.fit(self.found(2_500, 0.25, [0, 400, 800, 1_600]))
        self.assertAlmostEqual(skill, 2_500)
        self.assertAlmostEqual(per_byte, 0.25)
        self.assertEqual(pairs, 4)
        self.assertAlmostEqual(residual, 0)

    def test_text_costs_its_tokens_on_every_call_from_the_one_it_reached(self):
        found = self.found(2_500, 0.25, [0, 400, 800, 1_600], later=[("peer_sessions", 200), ("holds", 40)])
        split = context_split.split(found)
        self.assertAlmostEqual(split["by_part"]["skill"], 2_500 * 4 * 4)
        self.assertAlmostEqual(split["by_part"]["header"], 0.25 * (0 + 400 + 800 + 1_600) * 4)
        # Reached call 2 of 4: read by calls 2 and 3.
        self.assertAlmostEqual(split["by_part"]["peer_sessions"], 0.25 * 200 * 2)
        self.assertAlmostEqual(split["by_part"]["holds"], 0.25 * 40 * 2)
        self.assertAlmostEqual(split["remainder"], split["ours"] - split["theirs"] - sum(split["by_part"].values()))
        self.assertEqual(split["accepted"], {"shared": 4, "langspan_shared": 4})
        self.assertEqual(split["langspan_commands"], {"commit": 4})

    def test_the_fit_refuses_too_few_pairs(self):
        with self.assertRaises(ValueError):
            context_split.fit(self.found(2_500, 0.25, [0, 400]))


class Extract(unittest.TestCase):
    def test_a_trial_directory_becomes_numbers_without_text(self):
        events = [assistant("m1", 100, "t1", command="langspan commit --mine -m x && langspan status"),
                  assistant("m2", 150)]
        hooks = [hook("00:00", "UserPromptSubmit", context=BRIEFING), hook("00:01", "PostToolUse", "t1",
                                                                            context="Interface change in \"a.py\"")]
        with tempfile.TemporaryDirectory() as scratch:
            root = Path(scratch)
            write_trial(root, "discovered_change-n1-s1", "langspan_shared", [(events, hooks)], 250)
            write_trial(root, "discovered_change-n1-s1", "shared", [([assistant("m1", 90)], [])], 90)
            (root / "matrix.jsonl").write_text("", encoding="utf-8")
            found = context_split.extract([root])
        self.assertEqual([(t["trial"], t["arm"]) for t in found["trials"]],
                         [("discovered_change-n1-s1", "langspan_shared"), ("discovered_change-n1-s1", "shared")])
        ours = found["trials"][0]["session_calls"][0]
        self.assertEqual(ours["calls"], [100, 150])
        self.assertEqual(ours["langspan_commands"], {"commit": 1, "status": 1})
        self.assertEqual(sorted({at for at, _, _ in ours["injections"]}), [0, 1])
        self.assertNotIn("shelf", json.dumps(found))

    def test_a_record_whose_tokens_differ_from_its_transcripts_is_refused(self):
        with tempfile.TemporaryDirectory() as scratch:
            write_trial(Path(scratch), "x-n1-s1", "shared", [([assistant("m1", 90)], [])], 91)
            with self.assertRaisesRegex(ValueError, "90 input-side tokens and its record 91"):
                context_split.extract([Path(scratch)])


class Retained(unittest.TestCase):
    def test_the_published_extract_fits_its_model(self):
        found = json.loads(RETAINED.read_text(encoding="utf-8"))
        self.assertEqual(found["version"], context_split.VERSION)
        split = context_split.split(found)
        self.assertEqual((split["trials"], split["pairs"]), (30, 105))
        # The first call's difference is the skill plus the start text, to
        # within a few tokens, in every pair.
        self.assertLess(split["largest_residual"], 100)
        self.assertEqual(split["unplaced_bytes"], 0)


if __name__ == "__main__":
    unittest.main()
