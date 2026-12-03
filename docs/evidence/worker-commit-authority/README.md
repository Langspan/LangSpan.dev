# Who can turn on Codex worker commits?

[Issue #981](https://github.com/Langspan/LangSpan.dev/issues/981) requires the
owner to control unattended commits for one registered linked worktree and one
exact local branch ([ADR 0062](../../adr/0062-codex-worker-commit-permission.md)).

## Initial trunk review (`20fe7a24`)

[ADR 0039](../../adr/0039-caller-authority.md) uses an out-of-band file in the
coordinator's state directory as the owner's control. It assumes the worker
can reach the socket but cannot write the state directory. The daemon reads
`config.json` again for each owner-grant request. Its `owner_grants` switch
applies to every owner-grant command from every same-user client. Neither that
switch nor a session ID supplied on the socket establishes the narrower
authority required here.

At `20fe7a24`, the [Codex launcher](../../../src/dispatch/host.rs) canonicalized
the checkout, the per-worktree Git directory and the common Git directory, added
filesystem write access to both Git directories, and placed the state directory
in the Unix socket allowlist. Its preflight probed temporary-file creation in
each Git directory, but it did not reject a state directory inside the writable
checkout or verify that the sandbox denied writes to the policy directory.

## Slice 1 enforcement (policy store and boundary checks)

Slice 1 of [issue #981](https://github.com/Langspan/LangSpan.dev/issues/981)
adds the owner-control precondition and policy store without turning on
unattended commit execution:

- **Owner-only policy store (`STATE_DIR/worker-commit-policy.json`).**
  `langspan dispatch worker-commit enable|disable|status` records default-off
  grants keyed by exact `(canonical_worktree_root, refs/heads/<branch>)` in an
  owner-only (`0600`) file written atomically through
  `crate::fs::local::replace_private`. Relative paths, symbolic links, hard
  links, widened modes, detached `HEAD` and non-local refs fail closed. No MCP
  tool or coordinator socket command exposes or edits this policy.
- **Live revocation on disk.** `is_worker_commit_allowed` re-reads
  `worker-commit-policy.json` from disk on every check without caching, so
  `langspan dispatch worker-commit disable` revokes the grant immediately.
  Both owner commands hold the same file lock while reading and replacing the
  grants, so concurrent changes preserve revocations.
- **Static and dynamic sandbox boundary checks.** Before enabling a grant or
  starting an enrolled Codex worker, `src/dispatch/host.rs` canonicalizes the
  state directory, policy path and every ancestor directory and refuses
  enrollment if any of them equals or lies inside a sandbox writable root
  (checkout root, per-worktree Git directory, common Git directory, or any
  configured writable path). When a worktree and local branch are enrolled,
  the Codex preflight also runs a policy-boundary probe under the same
  `langspan-dispatch` profile to confirm the sandbox denies creating, modifying
  and unlinking a probe file in the state directory. After preflight, an
  enrolled worker stays paused until the confined channel passes native verification.

## Reproduce the native sandbox probe

On macOS, use a disposable linked worktree and an owner-only state directory
outside the checkout and sandbox temporary directory. The test runs the
installed `codex sandbox` with the dispatch profile. It checks a new file, a
sentinel file and the response from the sandboxed probe. It requires no model
call or owner grant.

```sh
case_dir=$(mktemp -d "$HOME/langspan-policy-test.XXXXXXXX")
mkdir -m 700 "$case_dir/state" "$case_dir/codex"
git init -qb base "$case_dir/repo"
git -C "$case_dir/repo" -c user.name=Fixture -c user.email=fixture@example.invalid \
    -c commit.gpgsign=false commit --allow-empty -qm base
git -C "$case_dir/repo" worktree add -qb worker "$case_dir/worker"
CODEX_HOME="$case_dir/codex" LANGSPAN_TEST_WORKTREE="$case_dir/worker" \
    LANGSPAN_TEST_STATE="$case_dir/state" cargo test --locked --lib \
    native_codex_policy_boundary_on_a_linked_worktree -- --ignored
```

## Recover a request interrupted during publication

Before changing the branch, the writer synchronizes a private receipt with
the request digest, original parent, proposed tree and proposed commit. Git
records a request-specific marker in the reflog with the branch update.
After a restart, a matching commit and marker recover the published SHA even
if the dispatcher missed the reply. The parent can read this evidence after
the job expires. The original interactive commit and the worker commit both
identify the session for the existing landing and peer-revert checks.

If the writer stopped before recording the index reconciliation result, a
retry reports `reconciliation_unknown` with the SHA. If only a prepared
receipt survives, a retry reports `publication_unknown` and leaves the
branch alone. A missing or expired reflog can limit recovery. The mere
presence of the proposed Git object does not establish publication.

```sh
cargo test --locked --lib retry_recovers_the_sha_after_interruption_immediately_after_ref_update
```

The test exits a child publisher immediately after its ref update and reads
the receipt in the surviving parent. It also checks an interruption before
the ref update, including when another request later publishes the same
content.

## What remains pending before rollout

The native sandbox probe covers the policy directory alone. The linked
checkout test in [ADR 0062](../../adr/0062-codex-worker-commit-permission.md#release-evidence-and-rollout-gates)
still requires an enrolled Codex worker, a trusted record of its edits,
recovery of the committed SHA after interruption, and proof that a peer's
work and the shared staging area survive.


### Native session identity probe

On December 3, 2026, a local macOS run started Codex CLI 0.172.0 with
`codex app-server --listen stdio://`, an empty private `CODEX_HOME` and a
disposable Git checkout. The parent sent `initialize`, `initialized` and
`thread/start` with the checkout, `sandbox: "workspace-write"`,
`approvalPolicy: "never"` and `ephemeral: true`. The response included a
thread ID, the requested working directory, `workspaceWrite` and `never`.
The run ended before a model turn. It establishes a way for the launcher to
learn the host's thread ID before the worker gets a prompt.

A second run used the same native host with a deterministic model fixture on
loopback. The fixture requested one patch in a disposable linked checkout.
Codex reported `item/completed` on the parent-owned connection. Its thread
and turn IDs matched the ones the parent started. Its `fileChange` item
reported `completed`, the updated path and the one hunk the worker applied.
A pre-existing edit elsewhere in the same file survived and was absent from the
reported hunk.
A follow-up held the first turn open after its patch and started a second
Codex process with a separate private profile in the same linked checkout.
Both turns edited distinct hunks of the same file. Each host reported its own
thread ID and only its own removed and added line. After both exited, both
edits and the pre-existing owner edit were present. The model responses were
deterministic, and both workers used the real Codex host and patch tool.

Run the [native patch probe](native_patch.py) to repeat the overlapping turns:

```sh
python3 -IB docs/evidence/worker-commit-authority/native_patch.py
```

For comparison, `codex exec --json` with the same native host and patch
reported a thread ID, path and update kind. Its file-change items omitted the
diff. Reading that stream alone would identify the worker's file but would
also admit an unobserved edit in the file if the publisher claimed the whole
file.

The probe requires Python, Git, Codex and `zstd` for compressed model requests.
It starts each Codex process with a private profile and sends model requests to loopback.
The queued commit publisher still needs to bind these host records to exact
owned lines, including overlapping edits. The existing hook's caller-supplied
session ID and the dispatcher's generated job ID cannot establish it. Shell
writes also need positive attribution before the publisher can include them.

### Candidate worker verification

The candidate dispatcher opens a private connection to the Codex app server
and checks its thread, turn, checkout and reported sandbox before accepting
file changes. It applies each reported patch at its recorded line positions
against the Git parent. Before signing or moving the branch, it compares the
result with the proposed tree, including file modes and the complete list of
changed paths. A changed preimage requires manual verification.

The native commit fixture starts two real Codex processes, an isolated
coordinator and a loopback model. It checks the resulting commit, the other
worker's edit, an owner edit, the staged patch and the remote refs. Run it
with the CLI and lib test executable built from the same candidate:

```sh
python3 -IB docs/evidence/worker-commit-authority/native_worker.py --cli /path/to/langspan --unit /path/to/langspan-lib-test
```

Dispatch stays paused pending a successful native commit fixture and review.
