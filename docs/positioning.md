# Product positioning

What the README, the website and the GitHub description may say about LangSpan.
The [mission](mission.md) says what it is for.

## What to say

- **Tagline:** Put several coding agents on one feature. Get one working change.
- **What it does:** LangSpan tells agents what the others in the repository are
  changing, holds an edit that would overwrite another agent's work, commits
  each agent's own lines, and checks the result before it lands.
- **What it isn't:** a hosting provider, a CI replacement, a general agent
  launcher or a guarantee that work ships sooner. People keep their agents,
  Git and CI.

Name only the supported hosts: Claude Code, Codex, Grok Build and Antigravity.
Each one's limits are on its page under `docs/hosts/`.

## Glossary

| Term | Meaning |
| --- | --- |
| harness | The tool that runs an agent, such as Claude Code, Codex, Grok Build or Antigravity. |
| agent | One running instance of a coding agent. |
| swarm | The agents you start together on one task. |
| lead | The agent you give the task to. |
| briefing | A summary LangSpan gives an agent about relevant work in other sessions. |
| held edit | An edit a hook stops or delays because another session holds the file. |
| task ledger | A swarm's record of its tasks: who has each one and the evidence for its status. |
| landing | Checking the combined changes and pushing them to the target branch once they pass. |

Avoid "hive mind", because each agent keeps its own harness and context. Avoid
calling LangSpan an "orchestrator": the lead orchestrates the work and LangSpan
coordinates it.

## Claim boundaries

- State a number only when it was measured on the current version, with the
  hardware and the sample size. The README states none, and `gate-checks
  claims` refuses one.
- Say that LangSpan costs tokens. Never say that it lowers their use.
- A hold covers edits that go through an agent's hooks, for a short time. It
  doesn't show that two files agree in meaning.
- Matches are by name, not by resolved types or imports.
- LangSpan runs on one computer, without an account. Your agent's provider has
  its own data handling.
- An unattended test, a recorded run of a real agent and an illustration are
  three kinds of evidence. Say which one an example is.
- Announce nothing that isn't released. LangSpan is Apache-2.0: say "open
  source" and promise nothing about what stays free
  ([ADR 0057](adr/0057-open-core-and-an-optional-team-layer.md)).
- Credit the sources of the landing design: Anthropic's post on Scion,
  Mononoke and Sapling, and CarterT27/scion.
