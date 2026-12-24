# ADR 0062: Workspace permission for unattended Codex worker commits

**Status:** Removed, 23 December 2026, with the dispatched workers it served
([ADR 0059](0059-dispatch-agents-from-an-issue-queue.md)). No LangSpan
process commits on a sandboxed worker's request any more, and a grant left in
`worker-commit-policy.json` permits nothing. A whole `langspan uninstall
--apply` removes that file. [ADR 0026](0026-commit-guard-and-commit-mine.md)
governs every commit.
Accepted (2 December 2026, by the owner, on
[issue #981](https://github.com/Langspan/LangSpan.dev/issues/981)). Extends
[ADR 0026](0026-commit-guard-and-commit-mine.md) (commit guard and
`commit --mine`), [ADR 0039](0039-caller-authority.md) (caller authority), and
[ADR 0059](0059-dispatch-agents-from-an-issue-queue.md) (dispatching agents
from an issue queue; Codex host choice in
[issue #977](https://github.com/Langspan/LangSpan.dev/issues/977)).
Before its removal, the released permission model was to stay in effect
until the implementation ships, the real linked-checkout verification passes,
and the owner turns the permission on for a workspace and local branch.

## Context

Dispatched Codex workers run under Codex's `workspace-write` sandbox in a
shared checkout or linked worktree ([ADR 0059](0059-dispatch-agents-from-an-issue-queue.md)).
After a worker finishes its edits and tests, it needs a local commit SHA to
hand to normal LangSpan landing ([ADR 0007](0007-check-evidence-integration-and-landing.md),
[ADR 0054](0054-landing-gate-declared-in-the-repository.md)) without requiring
an owner prompt on every routine commit.

Two straightforward shortcuts violate least privilege:

- **Widening the sandbox to Git metadata.** Giving a sandboxed worker direct
  write access to the linked worktree's Git directory and the shared common Git
  directory lets the worker edit hooks, repository configuration, arbitrary
  refs, or objects that belong to other sessions.
- **Accepting commits over the ordinary coordinator socket.** On the ordinary
  coordinator socket, any same-user client can connect and supply any session
  ID ([ADR 0039](0039-caller-authority.md)). Turning on `"owner_grants": true`
  in `config.json` also enables every other owner-grant command for every
  same-user client.

This record defines one narrow, explicit, revocable workspace permission
("Codex can commit its own edits") for one registered workspace and its local
work branch.

## Decision

### Owner opt-in and immediate revocation

- **Explicit opt-in, off by default.** The permission is `off` for every
  workspace and branch until the owner turns it on for one registered workspace
  and one exact local work branch.
- **Controlled outside the worker.** The owner turns the permission on and
  revokes it from outside the worker. No MCP tool, hook, or wire command
  reachable by a confined worker can enable or widen it.
- **Immediate revocation.** Turning the permission off prevents further
  commits at once, including from workers already running. The trusted writer
  rechecks revocation at publish time, immediately before updating the branch
  ref.
- **No broad grants or prompt automation.** Keep `"owner_grants": true`
  ([ADR 0039](0039-caller-authority.md)) and host approval-prompt automation
  out of this mechanism. Enabling this workspace permission grants no other
  owner-grant command, and LangSpan never automates or clicks through host
  approval prompts.
- **Default dispatch preserved; no privileged retry.** When the capability is
  absent or off, dispatch keeps its existing behavior. A sandbox denial inside
  a worker never triggers an automatic retry through a more privileged process.

### One typed operation, launch binding, and confined channel

- **One typed commit operation.** The trusted writer exposes a single typed
  commit operation for one live, enrolled dispatch job. The worker supplies
  only a commit message and an optional list of in-workspace paths as a filter.
- **Trusted-side authority.** The trusted side determines the session, source
  tree, parent commit, target branch ref, and resulting tree. Caller-supplied
  session IDs, branch names, parent SHAs, or out-of-workspace paths never
  select authority or target scope.
- **Immutable job binding at launch.** When dispatch launches an enrolled
  worker, the trusted side binds the job record to five immutable values:
  1. the registered workspace,
  2. the canonical linked-worktree identity (canonical worktree root, per-worktree
     Git directory, and common Git directory),
  3. the exact local work branch (`refs/heads/<branch>`),
  4. the host (`codex`), and
  5. the worker's session identity.
- **Why the ordinary socket is insufficient.** Connecting to the ordinary
  coordinator socket, matching the owner's effective user ID (`SO_PEERCRED` or
  `getpeereid`), and naming a session ID do not prove that a request came from
  one enrolled dispatch job ([ADR 0039](0039-caller-authority.md)). Another
  same-user process or peer session can claim the same session ID there.
- **Mandatory launch gates.** Starting a worker with this capability requires
  both:
  1. explicit job enrollment under an active owner opt-in for that workspace
     and exact local branch, and
  2. a verified, confined request channel bound exclusively to that enrolled
     worker.
- **Blocker on missing enforcement.** If dispatch cannot enforce either
  enrollment or the verified, confined request channel, it refuses to start the
  worker with this capability. It never falls back to the ordinary coordinator
  socket or widens sandbox write access.

### Stricter ADR 0026 ownership and exact-hunk policy

The trusted writer reuses the line-level ownership and exact-hunk checks from
[ADR 0026](0026-commit-guard-and-commit-mine.md) (`commit --mine`) with a
stricter policy for unattended commits:

- **Positive attribution required.** Every committed line or file must have
  positive attribution through a trusted host record (the line journal bound to
  that worker's live session).
- **Path filter never claims unobserved lines.** Naming paths in the optional
  filter narrows which of the worker's own attributed changes are committed.
  Interactive `commit --mine -m MSG PATH...` claiming of unobserved lines
  (`claimed`) is excluded.
- **No adoption.** Session adoption (`langspan adopt`,
  [ADR 0028](0028-line-ownership.md)) is excluded. An enrolled worker commits
  only lines positively attributed to its own session, never lines adopted from
  an ended session.
- **No hold override.** Unattended commits never override a stale-peer hold or
  a live-peer revert hold ([ADR 0026](0026-commit-guard-and-commit-mine.md)) by
  retrying.
- **No shared staging takeover.** Unattended commits never take another
  session's staged work from the shared Git index.
- **Recoverable conflict on ambiguity.** When attribution is ambiguous—such as
  an unsplit mixed hunk, an unknown-owner hunk in requested scope, a contested
  file without exact attribution, or missing journal history—the operation
  commits nothing and returns a recoverable conflict naming the conflicting
  paths, lines, and reasons.
- **Unrelated work stays untouched.** Changes outside what the worker requested
  and positively owns—peer lines, unobserved lines, other working-tree edits,
  and the shared staging area—remain untouched.

### Immutable commit binding and safe execution

- **Immutable commit binding.** Each commit attempt binds to the immutable
  proposed Git tree object, cleaned commit message, and starting `HEAD` SHA
  computed from the worker's positively attributed hunks.
- **Signing and mandatory hooks respected.** The commit path honors configured
  Git commit signing (`commit.gpgSign`) and mandatory repository commit hooks
  (`pre-commit`, `prepare-commit-msg`, `commit-msg`, as in
  [ADR 0026](0026-commit-guard-and-commit-mine.md)).
- **No privilege escalation for repository-controlled checks.**
  Repository-controlled hooks, clean and smudge filters, diff drivers, and
  external Git tools must never gain the trusted writer's rights. Any check
  that cannot run safely outside the trusted writer's privilege boundary, or
  that mutates the proposed tree, private index, or commit message, invalidates
  the attempt and commits nothing.
- **Narrow trusted write surface.** The trusted writer's mutations are
  restricted to four steps:
  1. writing verified local Git objects for the bound tree and commit,
  2. populating and removing a private temporary index (`GIT_INDEX_FILE`),
  3. updating the single bound local branch ref (`refs/heads/<branch>`), and
  4. running the existing [ADR 0026](0026-commit-guard-and-commit-mine.md)
     owned-hunk reconciliation on the shared index for the committed owned
     hunks.
- **Capabilities denied to the worker.** The worker receives zero direct Git
  metadata write access, no general command runner, no arbitrary ref updates
  (no other branches, tags, or `HEAD` retargeting), no `git push` or remote
  fetch, and no remote credentials.

### Serialization, compare-and-swap, bounded retry, idempotency, and reconciliation

- **Serialized publish and expected-HEAD CAS.** The trusted side serializes
  publish attempts for the repository and branch, then updates the bound branch
  ref with a compare-and-swap against the starting `HEAD`
  (`git update-ref REF NEW EXPECTED_HEAD`).
- **Publish-time revocation check.** Immediately before updating the branch
  ref, the trusted side rechecks that the owner opt-in is still active and the
  enrolled job is still live and unexpired.
- **Bounded retry on race.** If another commit moves `HEAD` before the ref
  update, nothing is published. The trusted side recomputes positive ownership
  and exact-hunk patches against the current working tree and new `HEAD`,
  rebinds the immutable proposed tree and message, and retries within strict
  bounds. If attribution becomes ambiguous or the retry bound is reached, it
  stops with nothing committed and returns a recoverable conflict.
- **Idempotent request ID and SHA recovery.** Each request carries a request
  ID. The trusted side durably records the resulting commit SHA against the
  enrolled job and request ID. If a timeout or process restart interrupts the
  response after the branch ref moves, replaying the same request ID recovers
  the recorded SHA without creating a duplicate commit. Reusing a recorded
  request ID with a different payload fails with an error.
- **Explicit post-commit reconciliation errors.** If the branch ref moved and
  the commit succeeded, but reconciling the worker's owned hunks into the
  shared index fails afterwards, the error reports the reconciliation failure
  together with the committed SHA so the worker and parent session do not lose
  the commit or re-commit it.

## STRIDE threat analysis

The new boundary is a confined Codex worker requesting a local Git commit from
a more privileged trusted writer over a per-job channel.

| Threat | Assessment and controls |
| --- | --- |
| Spoofing | Any same-user client on the ordinary coordinator socket can claim any session ID ([ADR 0039](0039-caller-authority.md)), so ordinary socket access, same user ID, and caller-supplied session IDs are never accepted as proof of commit authority. The dispatcher enrolls each job at launch—binding workspace, canonical linked-worktree identity, exact local branch, host, and session—over a verified, confined request channel exclusive to that worker. Wrong-worker, ended, and expired grants are refused. |
| Tampering | A worker might try to commit peer lines, unobserved lines, another session's staged work, or paths outside its workspace; a repository hook, filter, or tool might try to alter the proposed tree or message between verification and publish; or concurrent edits might cause a time-of-check-to-time-of-use swap. Controls: positive attribution through trusted host records bound to that worker; path filters never claim unobserved lines; adoption, hold overrides, and shared-index takeover excluded; exact-hunk verification; immutable binding to proposed tree, message, and starting `HEAD`; repository hooks, filters, and tools never run with the trusted writer's rights, and any unsafe or mutating check invalidates the attempt; serialized publish with expected-HEAD compare-and-swap and bounded recomputation on race. |
| Repudiation | Unattended commits occur without an owner watching. Controls: record owner opt-in and revocation outside the worker, launch-time job enrollment (workspace, worktree identity, branch, host, session), durable request-ID-to-SHA commit records, post-commit reconciliation failures with the committed SHA, and normal Git commit authorship and signing. |
| Information disclosure | Conflict responses, Git stderr, or channel metadata could leak peer file contents or secrets. Controls: no remote credentials in the worker or trusted commit path; conflict errors name only paths, line numbers, and session IDs, never peer line content; Git stderr stays bounded and redacted (`git::said`, [ADR 0026](0026-commit-guard-and-commit-mine.md)); the request channel uses owner-only confinement bound to the enrolled job. |
| Denial of service | A looping worker or concurrent branch churn could trigger unbounded retries or duplicate commits across timeouts and restarts. Controls: serialized publish attempts, strict retry bounds on `HEAD` races, durable idempotent request IDs that return the recorded SHA without duplicate commits, existing ADR 0026 diff and file bounds, and immediate owner revocation that stops already-running workers from committing further. |
| Elevation of privilege | A sandboxed worker could try to use the trusted writer as a confused deputy to gain Git metadata write access, run arbitrary commands or repository hooks with the owner's rights, update other refs, push to remotes, turn on broad `owner_grants`, or bypass a sandbox refusal. Controls: one typed commit operation for one bound local branch; owner opt-in set outside the worker and kept separate from `owner_grants` and approval-prompt automation; zero direct Git metadata write access, command runner, arbitrary ref updates, push, or remote credentials; sandbox denials never trigger a privileged retry; launch is blocked if enrollment or channel confinement cannot be enforced; repository-controlled hooks, filters, and tools never run with the trusted writer's rights. |

The threat model
records this boundary in the same commit.

## Release evidence and rollout gates

Before this capability ships or dispatch resumes with unattended Codex commits:

1. **Real linked-checkout run.** Run on a real linked checkout with Codex
   `workspace-write` and two overlapping sessions.
2. **Unattended commit and SHA recovery.** Demonstrate that an enrolled Codex
   worker commits its own lines without prompting and that its parent session
   recovers the local commit SHA for normal LangSpan landing.
3. **Preservation checks.** Demonstrate that peer lines, unobserved lines, the
   shared staging area, and remote refs are preserved unchanged.
4. **Enforcement checks.** Verify refusal of wrong-worker grants and expired
   grants, immediate blocking after revoking a live grant for an already-running
   worker, safe handling of concurrent changes during publish, and idempotent
   request replay returning the recorded SHA without a duplicate commit.
5. **Rollout gate.** Keep dispatch paused until the product implementation
   ships, the real linked-checkout run passes with retained evidence, and the
   owner explicitly turns the permission on for the target workspace and branch.

**Amended 4 December 2026.** The worker-commit evidence identifies the tested
candidate, linked checkout and revoked-grant run. Record the shipped version and
the owner's enrollment separately. Verify revocation at publication and replay at
the typed writer. Revisit if a restarted or revoked worker can publish an
additional commit.
That evidence left the tree on 23 December 2026 with `langspan dispatch`; it is in
the Git history of `docs/evidence/worker-commit-authority/`.

## Alternatives considered

- **Granting direct Git metadata write access in Codex's sandbox profile.**
  Simpler to wire, but gives the sandboxed worker direct write access to
  `.git/hooks`, `.git/config`, arbitrary refs, and shared objects across
  worktrees. Rejected.
- **Reusing the ordinary coordinator socket with `owner_grants` and a
  caller-supplied session ID.** Any same-user process could impersonate the
  worker or invoke unrelated owner grants ([ADR 0039](0039-caller-authority.md)).
  Rejected.
- **Automating host approval prompts.** Weakens host consent boundaries and
  approves broad shell commands instead of one typed commit operation.
  Rejected.
- **Reusing interactive `commit --mine` defaults unattended.** Path-based
  unobserved-line claiming (`claimed`), session adoption, and retry-to-override
  holds rely on interactive judgment and could sweep in peer or owner work.
  Rejected in favor of the stricter positive-attribution policy.

## Consequences

- The currently released permission model stays in effect until implementation
  lands, the real linked-checkout evidence is retained, and the owner turns the
  setting on for a workspace and branch.
- Implementation proceeds in separate commits referencing
  [issue #981](https://github.com/Langspan/LangSpan.dev/issues/981): opt-in and
  enrollment state, confined request channel and trusted writer, dispatch
  integration, and real linked-checkout verification.
- A repository whose mandatory commit hooks or filters cannot run safely
  outside the trusted writer's privilege boundary will see unattended worker
  commits invalidated rather than run with elevated rights.
