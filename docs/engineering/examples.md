# Engineering examples

A good and a bad example for each principle in the [catalog](catalog.md),
from the knowledge system draft and its sources. The definitions stay in
the pages the catalog links to; this page only illustrates them. Each
skill's examples apply these to its task.

## Good and bad examples

| ID | Good | Bad |
| --- | --- | --- |
| UX-001 | Retry a timed-out request with its original identity; offer undo for a reversible action. | Extend an expired lease, revive revoked authority or admit a conflicting edit. |
| UX-002 | Distinct feedback that doesn't block, after a confirmed landing or recovery. | Freezing input, delaying execution or celebrating every event. |
| UX-003 | A genuinely blocked operation is unmistakable. | Flashing all routine activity, or relying on color alone. |
| UX-004 | Show the actual holder, queue stage, elapsed time and running check. | Fake progress, or a faster spinner presented as faster execution. |
| UX-005 | Show a requested selection as pending and correct it on failure. | Announcing an unconfirmed write, push or release as complete. |
| UX-006 | Mark the coordinator snapshot stale, keep safe reads, and show GitHub data as unavailable on its own. | Disabling admission safety, or making up missing metrics. |
| UX-007 | Show the setup plan first, the full configuration on demand, and the evidence from a landing on request. | Dumping every option at once, or hiding a risk until too late. |
| UX-008 | Name a view "Refusals" and say why an edit was held. | Vague navigation such as "Solutions", or an opaque ID as the only label. |
| SYS-001 | An eligible queued landing gets a turn after the earlier holder releases. | Blocking all work so nothing can conflict. |
| SYS-002 | A fixed order for acquiring resources, bounded waits and recovery. | Two agents each holding what the other needs, waiting forever. |
| SYS-003 | Acknowledge a durable change at its authoritative boundary, and test readers and retries. | Confirming success while the next authoritative read can return the old state. |
| VER-001 | Check the expected and executed cases, the assertions, missing observations and shard coverage. | "All tests passed" with zero tests; "no errors" with logging off. |
| EXE-001 | Investigate removing whole categories of work to reach 100×. | Stopping at a convenient 10% and calling the stretch goal met. |
| EXE-002 | Profile, batch transactions, measure behavior and latency again, keep only improvements. | Tweaking random functions and keeping every change. |
| EXE-003 | Measure identical workloads and known behaviors, defined before implementation. Run the same guidance-off setup twice to find the noise floor, and count a rule as helping only when it beats it. | Writing the criteria after seeing the candidate's output. |
| EXE-004 | After a failed micro-optimization, investigate I/O, scheduling and architecture. | Repeating one failed strategy, or claiming success from effort. |
| EXE-005 | A reviewer tests a stale read and a lost acknowledgment. | Asking the implementing agent to agree with itself. |
| EXE-006 | Replace 20 redundant calls with one suitable operation. | Optimizing one call while keeping avoidable repetition. |
| EXE-007 | Remove a duplicate implementation, with differential checks. | Deleting required behavior to meet a line-count target. |
| EXE-008 | Extract defects from issues, commits, incidents, rollbacks and failed CI runs. | Counting a regression as covered without reproducing it. |
| EXE-009 | Test repeated requests, ordering and concurrent state transitions. | Assuming the happy path, or treating a finite run as universal proof. |
| EXE-010 | Explore as though a proof or a large improvement exists, then challenge it. | Declaring the hypothesis true before verifying it. |
| EXE-011 | Trace a delivery claim to its check, tree and release, from raw events. | Reasoning from a summary nobody can reconstruct. |
| EXE-012 | After hook tests timed out under gate load, the shared harness passes the largest budget, so every suite that starts the hook through it inherits that budget. | A line in `AGENTS.md` asking agents to avoid the mistake while the code still allows it. |
| EXE-013 | A second gate overwrote the first failure log. Record the two-run case on #1250 and show operators where to save the log until that test passes. | Claim that every landing retains its log because an issue asks for it. |
| VER-002 | A known contract, a reference revision, an independent model or an approved example. | Setting the expected result to whatever the new code returns. |
| VER-003 | Run the old code and keep its outputs for representative cases. | Rewriting the production code and its tests together with no reference. |
| VER-004 | Replay identical inputs against both admission implementations. | Comparing different workloads, or ignoring a divergence. |
| VER-005 | Assert that a retry can't produce a second durable effect. | Testing only hand-picked happy paths, or a property too weak to fail. |
| VER-006 | Remove a safety guard in a disposable copy and watch a test fail. | Treating passing tests or line coverage as proof that tests detect defects. |
| VER-007 | Fix the code, and explain a legitimate contract or test change separately. | Changing a failing expected value without a reason. |
| VER-008 | Compare against an independent specification, a third implementation or an invariant. | Two implementations reuse one flawed checker, and their agreement is called proof. |
| VER-009 | Periodic reports of correctness and performance changes on the same workload. | Comparing only the final version, or discarding bad runs. |
| VER-010 | Keep the reference and discard a slower or unsound candidate. | Shipping a large flawed rewrite because many agents worked on it. |
| VER-011 | A protected baseline kept apart from ordinary development tests. | An agent edits protected tests, policy and code, then approves itself. |
| VER-012 | A 301-test run shortened to the failing test, its error, the summary counts and a path to the full log. | The first and last lines of a long log, with the one failure in the middle cut out. |
| DES-001 | Explain the response curve and how often the interaction happens. | Asking for generic polish and accepting decorative gradients. |
| DES-002 | An instant command palette, used hundreds of times a day. | Animating routine navigation over and over. |
| DES-003 | Escape dismisses the inspector and restores focus on the keypress. | Waiting for a 150 ms exit before returning control. |
| DES-004 | A fast-start transition that settles. | An ease-in exit that seems to hang on dismissal. |
| DES-005 | A brief menu transition, and a longer one for a rare onboarding moment. | A 400 ms default for frequent controls. |
| DES-006 | A popover emerges from the control that opened it. | A menu that appears unrelated to its trigger. |
| DES-007 | A popover starts at scale 0.95 with an opacity transition. | Growing every menu from zero. |
| DES-008 | A subtle pressed state on pointer-down, or immediate terminal focus. | No feedback until the action finishes. |
| DES-009 | With reduced motion, drop translation and scale, and keep a gentle fade or an immediate update. | Removing meaningful feedback, or forcing movement. |
| DES-010 | Explicit opacity and transform transitions. | `transition: all` moving things nobody meant to animate. |
| DES-011 | A calm notice that deliberately uses a longer transition. | Applying every number blindly, or ignoring defaults without a reason. |
| DES-012 | Naming pop-in, stagger, morph or rubber-banding. | Adding a bounce because the prompt said "premium". |
| DES-013 | Selectable live variants with the same content. | Four colors of one unexamined design. |
| DES-014 | Testing on a phone and a slow terminal, not only the developer's Mac. | Assuming smoothness because a flagship laptop renders it. |
| DES-015 | Hover effects only on devices that hover; inputs sized so the browser doesn't zoom. | Sticky hover, or disabling pinch zoom to hide a zoom problem. |
| DES-016 | A 90-character item, zero items, one item, 100 agents and a resize mid-refresh. | Testing only perfect demo data. |
| DES-017 | Recording Escape in slow motion and blocking the regression. | Declaring polish because skills are installed or tests are green. |
| DES-018 | An agent builds alternatives; a person chooses where taste matters. | Outsourcing all thinking and accepting the first output. |
| DES-019 | "Escape animates; close it at once; it is pressed constantly." | Generic feedback such as "feels cheap". |
| DES-020 | Consistent timing, origin, focus, wording and feedback. | Treating each small issue as irrelevant. |
| REV-001 | Deep fault-path tests on admission; a rendered check on copy. | The same shallow review for everything, or blanket bureaucracy. |
| REV-002 | The reviewer records a first concern and a counterexample. | The reviewer repeats the implementer's narrative. |
| REV-003 | Stop and reconsider the architecture and tests when findings recur. | Looping forever, or waiving critical defects at the limit. |
| REV-004 | Deduplicate recurring classes of bug without losing unresolved concerns. | Restarting from scratch every round, or ignoring changed dependencies. |
| REV-005 | Recheck a changed candidate and report missing coverage. | Attaching unrelated or stale green checks. |
| REV-006 | A test that fails on the historical fault and passes on the fix. | A test that couldn't have caught the original failure. |
| REV-007 | Challenge both the code and the tests' power to detect defects. | Consensus between models called proof. |
| REV-008 | GitHub or an approved policy enforces approval bound to the revision. | An agent vote replaces a human review, or a stale approval is reused. |
| REV-009 | Link the accepted change, the tested tree and the release. | Counting agent sessions, tokens or pull requests as delivered value. |
| REV-010 | A new review filter is run on twenty known bugs and twenty safe look-alikes, and the bugs it dropped are counted. | A reviewer that reports no false alarms, praised without checking how many real bugs it held back. |
| TUI-001 | Extend the Live inspector from existing coordinator records. | A competing browser interface for the same task, without evidence. |
| TUI-002 | Escape closes the inspector at once; selection survives refresh. | Motion or a refresh that steals focus or delays input. |
| TUI-003 | A current block is clearly set apart from an old refusal. | A blocked landing buried among counts. |
| TUI-004 | Read, held, re-read, saved, each with its observed evidence. | Isolated events, and both edits assumed preserved without proof. |
| TUI-005 | Emphasis on a confirmed outcome that doesn't block and reads well with motion off. | Decorative loops, or animated frequent navigation. |
| TUI-006 | A real two-agent run with its recorded provenance. | A made-up action, or an unrelated held run and release shown as one sequence. |
| STO-001 | Open on two agents touching the same code and end on the saved file. | A feature list, or a release graph implied to follow from a held edit. |
| PAR-001 | Group 200 failing tests by root cause and assign the independent groups. | 200 workers for 200 symptoms of one defect. |
| PAR-002 | One worker fixes the framework's breaking change; rerun and repartition. | Every worker fixes the same first failure. |
| PAR-003 | A lead assigns ownership and acceptance criteria. Its only tools start workers in the background and send messages, so it stays free to answer. | A flat swarm negotiating one shared lock over and over. A lead told to delegate "when appropriate" that does the work itself. |
| PAR-004 | A coordinator ledger with authoritative ownership and evidence. A message's ID leads to its thread, the thread to its worker and the worker to its report. | Relying on agents to remember the whole project. |
| PAR-005 | A transactional claim with a bounded lease, fenced where needed. | Locking a to-do file while doing the work. |
| PAR-006 | Separate branches or worktrees with explicit integration dependencies. | Assuming isolation removes semantic conflicts. |
| PAR-007 | Compile most files with a known-good compiler and distinct subsets with the candidate. | Every worker debugs the same monolithic build. |
| PAR-008 | Split a proof obligation into smaller statements, each with a checker. | Splitting arbitrary lines, or duplicating work to keep workers busy. |
| PAR-009 | A fixed statement checked by Lean; tests that check protected behavior. A short worker report that names the check it ran and links the evidence on the pull request. | An agent reports itself done, or changes the tests to pass. A lead reports all five bugs fixed while none of the maintainers' test groups passes. |
| PAR-010 | Pilot representative tasks before scaling. | Adding workers while verified progress has stalled. |
| PAR-011 | Compare one, three and five workers on equivalent work. | Maximizing concurrent agents regardless of tokens or throughput. |
| PAR-012 | An explicit worker ceiling and progress checkpoints. A separate check that each worker is making real progress. | Hundreds of agents reviewing reports with no end condition. A session that loops for an hour and looks busy. |
| PAR-013 | One design owner with bounded prototypes and a person's decision. One quiet trigger that reports a new CI failure with its evidence and otherwise stays silent. | Many agents independently redesigning the same checkout flow. A person copying updates between five agent tabs. |
| PAR-014 | Code drops a bot that isn't on the allowlist and passes a review comment straight to the worker that owns the pull request. | A model reads every chat and CI message to decide whether any of it matters. |
| PAR-015 | Start a worker on the stronger model for a hard bug; append a briefing after the conversation so far; send the same MCP tool list in every request. | `/model` mid-run, a compact out of nerves, a date at the top of the instructions or a tool list that changes when a lease is taken. |
| PAR-016 | On a 12-core machine, share one build cache and run at most about four heavy builds at once. | Each worker recompiles the same dependencies in its own build folder. |
| ORG-001 | Make the store's single write path the only way to change state, then add the lint that refuses SQL elsewhere. | Write a skill that asks agents to use the store correctly while any module can still run SQL. |
| ORG-002 | Remove the deprecated helper and its callers, after a ratchet stops new calls to it. | Mark the helper deprecated in a comment and leave its callers for the next agent to copy. |
| ORG-003 | Product code starts `git` only through `src/git.rs`, which applies a deadline and bounds the output. | Each module calls `Command::new("git")` with its own timeout, or none. |
| ORG-004 | A module-dependency rule refuses an import from the adapters into the core. | An `AGENTS.md` line asking agents not to import adapters into the core. |
| ORG-005 | A test waits on the event that shows the daemon is ready. | `sleep(Duration::from_secs(2))` before the assertion, with a comment saying the daemon needs time. |
| ORG-006 | Rename `check2` to `check_landing_tree` and delete the comment that explained it. | A comment above a retry loop explaining why the loop is needed. |
| ORG-007 | "Indexing can panic: use `.get(i)` and handle the missing element", with the file and line. | "Check failed", which leaves the agent to guess, suppress the check or work around it. |
| ORG-008 | A recording of the changed Live view, its state chart and the test counts, reviewed together. | Reading every line of a large diff to infer what the screen now does. |
| ORG-009 | Drive the changed TUI flow in tmux and compare the captured screen with the requested behavior. | Calling a change done because it compiles and its unit tests pass. |
| ORG-010 | A request, its test and its review all say "Refusals view", the name on screen. | One change calls the view "blocked edits", its test "denials" and the docs "holds". |
| ORG-011 | Turn a verification skill's five manual steps into `scripts/test-integrity.py counts`, with its own test. | Five steps of instructions every agent re-reads and re-types differently. |
| ORG-012 | A TLA+ model of two landings and a moving `main`, with a configuration that removes a guard and must fail. | Calling the landing queue correct after one green run of a race test. |
| ORG-013 | A chart of the setup guide's states, reviewed beside a recording, finds a screen with no way back. | Reviewing setup screen by screen with no picture of how they connect. |
| ORG-014 | A crew plan that sets aside about 70% of its tokens for tests, runtime checks and review artifacts. | Spending nearly every token on implementation and verifying at the end if budget remains. |
| ORG-015 | Dispatch automates a loop that already lands accepted changes by hand at a known repair rate. | Automating a loop whose changes are often reverted, which produces more reverts faster. |
| ORG-016 | After a release, an agent installs it, runs the quickstart as a user and opens a pull request for a broken step. | Waiting for users to report what the release broke. |

## Teaching examples

Everyday analogies from SRC-003 that make the vocabulary memorable:

- Coyote time: the grace for a late jump in platform games, Gmail's Undo
  Send, oversized tap targets and search that tolerates typos.
- Hitstop: about 0.1 seconds of pause in a game hit, a payment buzz, a list
  that bounces.
- Impact frame: one or two distinct frames, a screenshot flash, a genuine
  emergency banner.
- Perceived latency: two identical two-second waits, one blank and one with
  progress; placeholders; mirrors beside elevators.
- Optimistic UI: likes, sent messages shown at once, cards that move
  immediately, with undo and an explanation on failure.
- Graceful degradation: offline maps without traffic, an escalator that
  becomes stairs, playback that continues when recommendations fail.
- Progressive disclosure: one camera button, with advanced settings behind
  "Show more".
- Information scent: "Returns and refunds" rather than "Solutions", "Pricing"
  rather than "Plans", search results with helpful snippets.
- Liveness: a lift that never moves is safe and useless.
- Deadlock: four cars at a junction each waiting for the one on its right;
  two people each saying "after you".
- Linearizability: the last seat on a flight and a confirmed balance, against
  like counts that lag.
- Vacuous truth: "all my unicorns are purple" when there are none; five tests
  against zero; no errors with logging off.

From SRC-002: a research prompt for a decades-old graph problem assumed an
affirmative proof existed, asked for persistence past the first failed wave,
at least eight hours before stopping and adversarial agents throughout. It
illustrates EXE-004 and EXE-010; it is not a required time budget, and the
transcript doesn't name the problem.

From SRC-004: Armin Ronacher's practice of using an old implementation as
the characterization oracle, even without a large existing test suite,
illustrates VER-003.
