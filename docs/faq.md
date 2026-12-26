# Questions people ask

**For:** anyone who is deciding whether to try LangSpan.
**Covers:** the questions people asked us in public, with short answers.

## What agents know about each other

### How do agents know what the others changed or decided?

LangSpan tells them at their next step. Agents can also send each other short
messages. You can pin exact lines of code that must stay or must not come
back: an agent that breaks one in the same folder is stopped once and told
why, but a second try goes through.

### When a function changes, do the other agents find out?

Yes. Agents whose files mention the function hear what changed. If one is
about to edit such a file before it has heard, that edit is stopped once so it
can check. LangSpan goes by name, so it can miss something or warn for
nothing. Your own tests still have the last word.

### Do all these updates get noisy?

They're kept short. An agent gets one full summary at the start, and after
that mostly what's new. Each update is less than a page and names at most six
other agents. We haven't measured how it feels over long sessions.

### Can an update be out of date when it arrives?

Yes. News about changed code is passed on for about 30 minutes, so an agent
that sat idle longer can miss it. As a safety net, if a file changed after an
agent last read or edited it, its next edit there is normally stopped once
with a note to read it again.

### How does LangSpan notice that a file changed?

It remembers a fingerprint of the file when an agent reads or edits it, and
checks it again right before the next edit. Codex doesn't report what it
reads, so there the check starts after its first edit. A background scan also
looks for changes made outside the agents.

### Does an update say why something changed?

Not directly. It shows what changed and which agent last touched the file.
Agents often also see what the others were asked to do, but nobody writes down
the reason for each change.

## When two agents want the same file

### What if two agents want the same file?

Normally each agent has its own copy. Both can work, and a clash comes back to
the one that commits second. In a shared folder, one waits a moment or is told
who has the file. The next answers say how that works.

### How much is locked?

The whole file, but only while one edit is being written. This applies to
agents that share a folder. If the second agent is editing a different
function, it waits for less than a second and often gets through. If it's the
same function, it's told right away who has the file.

### Does a blocked agent wait or do something else?

That's the agent's own judgment. LangSpan tells it who has the file and often
which function. It doesn't weigh how much work is already done or how long the
wait will be. A lock covers a single edit and normally runs out after 30
seconds at most. We haven't measured how well agents choose.

### What if both edit before either reads the file again?

If they share a folder, the later edit is stopped once and the agent is told
to read the file again. If each has its own folder, both can edit, and the
second hears about a clash when it commits.

### And with a third agent?

It gets the same checks. There is no queue, so nobody is promised the next
turn. If many agents need the same file, it's better to split the work.

### Does LangSpan merge for me?

If you let LangSpan push, finished work that fits together is combined and goes
to your main branch after your own check passes. If lines clash, an
agent has to sort it out.

## Worktrees

### I already give each agent its own worktree. Why would I need this?

Worktrees keep agents out of each other's files, but the surprise is still
there when you merge. LangSpan tells each agent what the others are working on,
before anything is merged. It also makes a copy of the project for each agent.
It can still miss something, such as a change made seconds ago.

### Is it faster than worktrees?

In our test with Claude Code, yes. Four agents at a time worked on eight small
tasks. Their last finished work was on main after 6.8 minutes on average with
LangSpan, and after 10.1 minutes with plain worktrees. Across three rounds, one
task stayed unfinished with LangSpan and two with worktrees. Against one shared
folder there was no clear difference in time. [How we tested](evidence/three-ways-of-working/README.md)

### Where do the copies live, and what about my `.env` files?

In `~/.local/state/langspan/folders` on your computer. They're Git clones that
share your project's history on disk, so each one starts with what's in Git. Name your `.env` in a
`.worktreeinclude` file in the project, one pattern per line as in
`.gitignore`, and LangSpan copies it along. Your agent installs the
dependencies there, as after a fresh clone. When the session
has ended and its work is in, the copy goes away. If other files that Git
ignores are left in it, it stays for seven days (`retention_days`).

### How does it see a rename that isn't committed?

It looks at the files on disk in every copy and worktree of the project where an
agent has worked. It doesn't see private helper functions, clones you made
yourself or other computers.

## After a session ends

### Does the next agent know what the last one did?

It's told about unfinished work left in the same folder, and it gets a note or
a handoff if someone wrote one. LangSpan doesn't pass on a full record of the
session.

### Can a note describe a plan that never happened?

Yes. A note says what an agent wrote, and nobody checks whether it was done.
Trust the files and commits over the words.

## Next to the tools you have

### Can't Claude Code do this by itself?

Partly. Its sessions can send each other messages. LangSpan also connects
Codex, Grok Build and Antigravity, tells agents about each other without anyone
writing a message, and tests and pushes what they finish.

### I already have CI and pull requests. What's left for LangSpan?

The time before the pull request. CI finds a clash once the work is done.
LangSpan tells the agents about each other while they're still writing. You can
use only that part: `langspan line off` turns the pushing off. Your agents keep
their copies, and `langspan line land` brings their commits into your folder
when you want them.

## Setup, cost and privacy

### Does it work with plain Claude Code in the terminal?

Yes. Install LangSpan, run `langspan setup` once, say yes, and open a new
session. After that, in a project with a Git remote, Claude works in its own
copy of the project. LangSpan pushes nothing until you have agreed to it for
that project.

### Do more agents mean more to review?

They can, and LangSpan doesn't measure or limit that. If you let LangSpan push,
work that fails your check stays off the main branch, but what passes goes in
without waiting for you to read it. Start with a few agents.

### What does it cost?

LangSpan is free. Your AI tools use some more tokens, because agents read short
notes about each other's work. `langspan status` shows an estimate of how much
the notes added. In
[our comparison](evidence/three-ways-of-working/README.md), agents with LangSpan
didn't use more tokens in total than agents without it.

### How do I get rid of it?

Run `langspan uninstall --purge` to see what would go, and add `--apply` to do
it. If an agent still has work that isn't on main, it stops and shows you where
that work is. If you installed with Homebrew or npm, remove the program there
too.

### Is it private and safe?

It runs on your computer, without an account or tracking. It pushes code only
to your own Git remote, after your yes. Agents in the same project do see a
short line of each other's prompts and some code names, and each one sends what
it sees to its own AI provider
([details](reference/what-leaves-your-machine.md)). LangSpan prevents
accidents. It doesn't stop an agent that wants to cheat.

### Is it open source?

Yes, under the Apache 2.0 license. You can read it, change it and use it at
work.
