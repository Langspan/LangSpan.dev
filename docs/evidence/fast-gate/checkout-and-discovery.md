# Gate checkout and test discovery

On 4 December 2026, five paired trials on the owner's 12-core Apple M6
measured Git's part of preparing a checkout. The median fell from 2.815 s
to 0.081 s. Each trial ended on the same commit with a clean working tree.
The timings cover checkout, cleanup on reuse, and verification of HEAD and
status. They exclude Cargo, gate execution, and LangSpan's registration and
locking steps.

| Pair | Fresh checkout, s | Reused checkout, s | Starting 1-minute load, fresh / reused |
| --- | ---: | ---: | --- |
| 1 | 9.2176 | 0.1054 | 5.49 / 5.58 |
| 2 | 3.9082 | 0.0484 | 5.58 / 5.58 |
| 3 | 2.8151 | 0.0814 | 6.25 / 6.07 |
| 4 | 1.6321 | 0.0732 | 6.07 / 6.07 |
| 5 | 1.7524 | 0.0864 | 6.07 / 6.07 |

The input was a local bare clone. Commit `66b4741232b9` changes one line
in `src/cli/live/tests.rs` from its parent `c18e45349d3f`. Odd pairs ran
fresh first. Each fresh trial ran `git worktree add -q --detach` at a new
path. Each reuse trial started at the parent at one stable path, checked
out the candidate with `git checkout -q --force --detach`, and ran
`git clean -ffdxq`. Both read `git rev-parse HEAD` and checked empty
porcelain status including ignored and untracked files and submodules.
All ten trials passed. Fresh ranged from 1.6321 to 9.2176 s and reuse from
0.0484 to 0.1054 s.

## Where nextest spent time

With the original target layout, Rust 1.100.0 and nextest 0.9.152,
`cargo nextest list --workspace --locked --message-format json` listed
3,669 tests across 272 binaries, including 41 ignored. This shared checkout
contained concurrent changes. Cargo reported 15 min 36 s, including time
waiting for its build lock. The command returned after 1,013.8 s.
Polling Cargo's completion line at 100 ms intervals put 76.5 s after the
build. During that interval, process samples showed nextest starting pairs
of libtest processes for the same binaries.

Five more listings reused the same Cargo metadata and binary paths with
`cargo nextest list --binaries-metadata BINARIES --cargo-metadata METADATA
--message-format json`. Every listing matched the first on binary ID,
test name and ignored flag. Times were 3.322, 1.032, 1.022, 1.243 and
1.080 s (median 1.080 s). Starting loads were 5.24, 5.24, 5.24, 7.46 and
7.46. This measures the cost of discovery with warm executables. The
operating-system cost of starting each freshly linked executable has yet
to be isolated. These listings executed zero tests.

## Debug information

The original `landing` test executable occupied 19,077,560 bytes. A focused
`cargo nextest list --locked --test landing --message-format json` with
`CARGO_PROFILE_DEV_DEBUG=line-tables-only` produced an 18,218,488-byte
executable. Both listed 49 cases. The line-tables run took 786.8 s,
including a Cargo build-lock wait, with one-minute load averages of 9.15
at the start and 7.82 at the end. This trial does not establish a build
time improvement.

## Single-harness trial

An opt-in target named `it` included each of the root package's 185 test
targets as a module under its Cargo target name, including the directory
target `properties`. On macOS, nextest listed 1,799 cases in the resulting
executable. Removing the added module prefix matched every original binary,
test name and ignored flag. Both layouts listed 37 ignored root cases.
The first executable occupied 180,669,024 bytes. The build and list took
646.1 s including the shared build-lock wait. The one-minute load went
from 5.68 to 8.68.

Two standalone tests that launch their own executable passed before the
move. In the prototype the coordinator supervisor failed because its
child never started. The promisor-object parent passed even though its
exact child selector ran zero tests. Qualifying the fixture names and
checking the successful children's pass counts made three focused macOS
cases pass in both layouts. The Linux process-identity fixture also uses
this selection and still needs a Linux run.

The full executed counts and five paired one-line build timings remain
open. Switching all workers to the new target also requires migrating
CI's fast filter, shard weights, benchmark and Windows commands, and the
release fixture commands that select a binary or an exact test name.
