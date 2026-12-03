# Who can turn on Codex worker commits?

[Issue #981](https://github.com/Langspan/LangSpan.dev/issues/981) requires the
owner to control unattended commits for one registered linked worktree and one
exact local branch. This source review covers trunk at `20fe7a24`.

[ADR 0039](../../adr/0039-caller-authority.md) uses an out-of-band file in the
coordinator's state directory as the owner's control. It assumes the worker
can reach the socket but cannot write the state directory. The daemon reads
`config.json` again for each owner-grant request. Its `owner_grants` switch
applies to every owner-grant command from every same-user client. Neither that
switch nor a session ID supplied on the socket establishes the narrower
authority required here.

The [Codex launcher](../../../src/dispatch/host.rs) canonicalizes the
checkout, the per-worktree Git directory and the common Git directory. It
starts with the workspace profile and adds filesystem write access to both
Git directories. The state directory appears in the Unix socket allowlist.
Before dispatch, the probe checks that it can create a temporary file in each
Git directory. It does not establish that the worker cannot change the
state directory. The profile construction takes the checkout and state paths
separately and does not reject a state directory within the writable checkout.
A successful probe therefore cannot establish who controls a permission stored
there.

**Precondition for owner opt-in.** For an enrolled worker, the launcher needs
to establish that its effective sandbox protects the policy file and the
directories through which the worker could replace it. That check must use
the resolved paths and the same permissions the worker receives. A writable
or unverifiable policy location must prevent enrollment. The existing
command-line test builds both a standalone checkout and a linked worktree and
compares the generated worker and probe profiles. It does not run the host or
verify this denial.

Once that boundary is established, the owner can record a default-off
permission for the registered physical worktree and exact local branch. The
trusted publisher must check the current permission immediately before the ref
update so that revocation also applies to a running job. Verification still
requires a live confined worker, a channel bound to that job, and a revoked
request leaving the branch unchanged. This review provides no native-host
evidence for those steps. Unattended commits under this permission remain
unavailable.
