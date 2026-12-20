# Look up symbols and affected files

**For:** developers and agents who need to know where a name is defined, what
mentions it and what a change would reach, before they edit.
**Covers:** the source index and its queries (`symbol`, `references`,
`impact`, `path`, `map`, `blind-spots`, `history`, `inflight`), interface
notices, write-time break alerts, `plan`, `check-write` and the `refactor`
commands.
**Before you start:** a registered workspace and a running coordinator
([start the coordinator](start-the-coordinator.md)), with at least one
complete Git scan.

## What the index covers

The source index finds definitions and name mentions in Rust, Python,
TypeScript/JavaScript (including TSX/JSX), Go, Java, C#, C, Ruby, PHP, C++,
Kotlin and Swift; `langspan doctor` lists them. It updates after complete Git
scans and can lag changes on disk.

A definition counts as exported when code outside its file can reach it. The
rule differs by language:

| Language | A definition is exported when | Also |
| --- | --- | --- |
| Java | another package can reach it: `public` or `protected`, or a member of an interface that is not `private` | |
| C# | another assembly can reach it: `public`, `protected` or `protected internal`, a member of an interface that is not `private` or `internal`, or an enum member | Properties are methods; namespaces are not symbols. |
| C (`.c`, `.h`) | a function or `const` object in a `.c` file is not `static`; everything in a header (`.h`) is exported, since every file that includes it can use it | A `.h` file of a C++ project parses only as far as C allows and is marked partial. |
| C++ (`.cpp`, `.cc`, `.cxx`, `.c++`, `.hpp`, `.hh`, `.hxx`, `.h++`) | C's rule, with three more: in a header a class member is exported only when `public` (a `class` starts private, a `struct` public); in a source file nothing in an anonymous namespace is exported, nor a `const` or `constexpr` object unless `extern` | A function declared in a class, or defined under a qualified name such as `Orders::place`, is a method; a named namespace is a module; a template's signature keeps its `template <...>`. |
| Kotlin (`.kt`, `.kts`) | it, and any class or object around it, is not `private` or `internal` | A `fun` in a class, object or interface is a method; one inside a function is not indexed; a `const val`, a `val` at the top of a file and an enum entry are constants. `import shop.cart.Cart` resolves to `shop/cart/Cart.kt` under a directory above the importing file. |
| Swift (`.swift`) | it, and any type, extension or protocol around it, is not `private` or `fileprivate`; Swift's default, `internal`, is reachable from the module's other files | A `func`, `init` or `subscript` in a type, extension or protocol is a method; an extension is not a type of its own; a `let` at the top of a file and each enum `case` are constants. Argument labels are part of a signature. `import Module` names a module, not a file, so it is recorded but never resolved. |
| Ruby | a method is exported unless a bare `private` or `protected` precedes it in its class, it follows `private def`, or `private :name` names it; a constant unless `private_constant` names it | Only that text is read, not what runs: a method made private by `define_method` or a computed argument stays exported. A `Foo::Bar` class is the symbol `Bar`. |
| PHP | a function, class, interface, trait, enum and top-level constant is exported; a method or class constant is exported unless `private` (`protected` counts, since a subclass in another file reaches it) | A property and a `define()` constant are not definitions. A `use` names a namespace and is not resolved to a file; a `require` or `include` of a literal path, or of `__DIR__ . '/path'`, is. |

Replace `PROJECT` with a registered workspace, `upload` with the name to look
up, and `src/api.rs` with the file to inspect:

```sh
./target/release/langspan graph symbol PROJECT upload --limit 50 --json
./target/release/langspan graph symbol PROJECT upload --detail --json
./target/release/langspan graph impact PROJECT src/api.rs --depth 2 --json
./target/release/langspan graph references PROJECT upload --limit 50 --json
./target/release/langspan graph impact PROJECT src/api.rs --limit 50 --json
```

| Query | Answers |
| --- | --- |
| `symbol` | definitions with their location, signature, export status and source digest |
| `references` | mentions of the name |
| `impact` | the file's exports and the other files mentioning those names, one level deep by default |
| `path` | the shortest chains of calls from one name to another |
| `map` | how the workspace's modules relate |

Apart from `path` and `map` where noted below, these queries match names
without resolving scopes, types, modules or imports. Common names can produce
unrelated matches; dynamic uses can be missed.

## Limits of an answer

Results include `coverage` and `truncated`. Coverage is relative to supported
files in the last complete scan, so an empty answer does not establish that no
code is affected.

| Limit | Value |
| --- | --- |
| Results per query | at most 200 |
| File size parsed | files over 1 MiB are not parsed |
| Syntax errors | can leave partial results |
| Other languages | outside the index |
| Observer's file limit | 4,096 files; a larger repository may not produce the complete scan needed for indexing |

### Find the files the index could not read

When `coverage.blind_in_scope` is above zero, that many supported files could
not be read in full, so an empty or short answer is weak. Ask which ones:

```sh
./target/release/langspan graph blind-spots PROJECT --limit 50 --json
```

```text
partial (2): "src/legacy/parse.rs" (since 3h), "web/src/app.tsx" (since 10m)
waiting (1): "src/api.rs"
too large (1): "src/generated/schema.rs"
not indexed, other languages: .kt 10, .rb 3
```

| List | Holds |
| --- | --- |
| `partial` | a syntax error or a bound reached, with since when |
| `never_clean` | never parsed cleanly, so no interface notice can come from it |
| `waiting` | its current content is not indexed yet |
| `too_large` | over 1 MiB |
| `unscanned` | left out by the scan's bound |
| `unsupported_languages` | other source files, by extension |

Each list is in path order and holds at most `--limit` paths (1 to 200), so a
capped list is the same on every call; `totals` has the full counts. MCP:
`langspan_blind_spots`. Read those files directly when the index is silent;
nothing guesses what they contain. `langspan doctor` also says when a
workspace has blind files.

## Look up a definition

`symbol` returns definitions with their location, signature, export status and
source digest. With `--detail` (MCP: `langspan_symbol` with `detail: true`),
each definition also has these fields:

| Field | Holds |
| --- | --- |
| `body_digest` | the SHA-256 of the definition's own bytes, which an edit elsewhere in the file does not change |
| `calls` | up to 32 names called within the definition, each with a count and the line of the first call |
| `callers` | how many call sites outside the definition use its name, and up to 8 of them as `path:line` |
| `notes` | up to 4 remembered notes on its file (workspace-wide notes are not included); a note anchored to a definition is listed only with that definition, and only while its `anchor_state` is `current` |
| `last_check` | the newest passed or failed check record, of the 8 newest, whose tree holds the file's indexed content; left out when none does, when the file is stored through a Git clean filter, or when the comparison does not finish within 300 ms |

The answer has `resolution: "name"`: calls and callers are matched by name,
not resolved, so a call of another function with the same name counts. No
source body is returned. Definitions that would make the answer larger than
64 KiB are left out and `truncated` is true.

### Rank by what the session is doing

With `--rank` (MCP: `langspan_symbol` with `rank: true`), definitions come in
the order a prompt's code briefing uses:

1. a file the session named by `--session ID` (MCP: `session_id`) edited or
   read,
2. a file a live peer is editing,
3. exported ones,
4. path order.

Each has `rank_reasons` and `dependents`: up to 5 other files that mention its
name, each with its `mentions` count, ranked the same way and then by most
mentions, with `dependent_count` counting them all. The rules are fixed and
listed in [ADR 0008](../adr/0008-derived-source-index.md). `--session` without
`--rank` is refused.

```text
$ langspan graph symbol PROJECT upload --rank --session claude-code.alice
src/store/upload.rs:14 function upload (exported) — pub fn upload(path: &Path) -> Result<()>
  ranked by: the session edited this file; exported
  used by: src/api/routes.rs (3 mention(s), session codex.bob is editing it), src/cli.rs (1 mention(s))
tools/bench.rs:40 function upload — fn upload()
  used by: src/api/routes.rs (3 mention(s), session codex.bob is editing it), src/cli.rs (1 mention(s))
```

At a prompt the code briefing ranks the same way, with the paths and
qualifiers the prompt names (`store` in `store::upload`, `upload.rs`) ranked
after exported definitions. The top definition comes first with why, and
`used by` its ranked dependents.

Each definition carries its line range, so an agent can read only those lines
before an edit. A list that names every file mentioning the name ends `no
other indexed file mentions it`, so an agent can skip a search for callers:

```text
- "upload": function at "src/store/upload.rs":14-31, exported (you edited this file): "pub fn upload(path: &Path) -> Result<()>"; used by "src/api/routes.rs" (3, codex session bob is editing it), "src/cli.rs" (1); no other indexed file mentions it; also function at "tools/bench.rs":40-42: "fn upload()"
```

## Find what a change would reach

`references` finds mentions of the name. `impact` lists the file's exports and
other files mentioning those names, one level deep.

```mermaid
flowchart LR
    File["src/store.rs"] -->|"exports save, load"| L1["Level 1: src/api.rs, src/cli.rs"]
    L1 -->|"export router"| L2["Level 2: src/server.rs, tests/api.rs"]
    L2 -->|"--depth 3"| L3["Level 3: next files"]
```

*Figure 1. `graph impact --depth N` follows the names a file exports to the
files that mention them, then repeats from those files.*

With `--depth N` (1 to 3, default 1; MCP: `langspan_impact` with `depth`),
`impact` also returns `levels`. Level 1 is the files mentioning an export of
the file, and each further level the files mentioning an export of a file on
the level before. Each file appears once, at its first level, with `via` (the
name it mentions) and `from` (the file on the previous level).

| Bound | Value |
| --- | --- |
| Files in all | at most 200 |
| Exported names followed per level | at most 50 |
| Answer size | 64 KiB |
| Time budget | 500 ms |

A level that a bound, the answer size or the time budget cut has `truncated:
true`. Levels are found by name, not resolved, and each level adds false
positives. An empty level is no claim that nothing is affected; check
`coverage` first. `--depth 1` gives exactly the answer without the flag; a
depth outside 1 to 3 is refused.

```text
$ langspan graph impact PROJECT src/store.rs --depth 2
Level 1 (mentions an export of "src/store.rs"): "src/api.rs" via "save", "src/cli.rs" via "load"
Level 2: "src/server.rs" via "router" from "src/api.rs", "tests/api.rs" via "router" from "src/api.rs"
Found by name, not resolved; each level adds false positives. Index: 120 of 120 supported files at their current content.
```

## Follow calls from one name to another

`path` follows calls from one name to another (MCP: `langspan_path`). It
returns the shortest chains of calls from a function, method or type named
`FROM` to one named `TO`. It lists at most 5 chains, each at most
`--max-hops N` calls long (1 to 6, default 4; MCP: `max_hops`). A value
outside 1 to 6 is refused with that range.

```sh
./target/release/langspan graph path PROJECT handle_upload save --max-hops 4 --json
```

```mermaid
flowchart LR
    A["handle_upload<br/>src/api.rs:31"] -->|"calls (name)"| B["store_file<br/>src/service.rs:12"]
    B -->|"calls (path)"| C["save<br/>src/store.rs:40"]
```

*Figure 2. `graph path` returns each chain as steps, and each step says
whether its definition was found by import path or by name.*

```text
$ langspan graph path PROJECT handle_upload save
1. "src/api.rs":31 handle_upload calls store_file
2. "src/service.rs":12 store_file calls save
3. "src/store.rs":40 save (defined)
Found by name (2 steps) and by import path (1 step); not type-checked.
```

Each step has the file, the call's line (the definition's line on the last
step), the name and its `callee`. A step's `resolution` says how the step's
definition was found:

| `resolution` | Meaning |
| --- | --- |
| `path` | the calling file imports the file that defines the name |
| `name` | every function, method or type of the name; Go, Java, C# and Swift imports name packages, namespaces and modules, not files, so their steps are always found by name |

A `path` step resolves these imports:

- relative imports in TypeScript and JavaScript (`./store` is `src/store.ts`,
  `src/store/index.ts` or the `.ts` file a `./store.js` is built from);
- Python modules;
- Rust `crate::`, `super::` and `self::` paths;
- a C or C++ `#include "..."` from the including file's directory;
- a Ruby `require_relative`;
- a PHP `require` or `include` of a literal path;
- a Kotlin `import` of a type in a file named after it.

A Ruby `require` goes through the load path, which is not read.

A step is `ambiguous` when more than one definition matched, and every chain
through it is told; the program may take none of them. Nothing is
type-checked: a method call reaches every method of its name, whatever the
receiver's type. The search reads at most 10,000 edges (`edges_visited`) and
stops after 500 ms. A search that a bound or the time budget cut returns the
chains it found with `truncated: true`, and an empty answer then is no claim
that no chain exists.

## See how modules relate

`map` gives a compact view of how the workspace's modules relate (MCP:
`langspan_map`):

```sh
./target/release/langspan graph map PROJECT --depth 1 --json
```

```text
$ langspan graph map PROJECT --depth 1
"src/api": 3 files, 12 exported, typescript
"src/store": 2 files, 5 exported, typescript
"src/api" -> "src/store": 4 calls (by name)
"src/api" -> "src/store": 2 imports (by path)
Areas at depth 1. Imports are resolved by path; calls are counted by name, only for a name with one definition; not type-checked.
```

An area is a file's module path cut to its first `--depth D` + 1 parts (D is
1 to 3, default 1). The module path is the file's path without its last
extension (`.d.ts` for a declaration file), or its directory for a Go file,
`mod.rs`, `lib.rs`, `main.rs`, `index.*` and `__init__.py`. So `src/api.ts`,
`src/api/index.ts` and `src/api/handler.ts` are all in `src/api` at depth 1,
while `src/api.v1.ts` and `src/api.v2.ts` are two areas.

Each area has its file count, its `exported` definitions and its languages.
Edges between two areas are counted per kind: `imports` resolved by path, and
`calls` of a name with exactly one function, method or type definition.

| Bound | Value |
| --- | --- |
| Areas listed | at most 64, in path order |
| Edges listed | at most 256, most first |
| Import rows read | at most 200,000 |
| Call rows read | at most 200,000 |

Past any of these bounds the answer is `truncated`.

## Start a new index from an export

A large repository's first indexing takes several passes of 200 files. To
start a new state directory or a second machine with an index another one
already built, export it and import it there. Both are CLI-only:

```sh
./target/release/langspan graph export PROJECT --out /path/to/index.jsonl
./target/release/langspan graph import PROJECT --in /path/to/index.jsonl
./target/release/langspan graph import PROJECT --in /path/to/index.jsonl --apply
```

```text
Exported 3912 files (2 partial, 9418230 bytes) from workspace PROJECT.
Dry run: 3870 files have the same content here and can be loaded into workspace PROJECT; 42 differ or are missing here and are left to the indexer. Add --apply.
```

```mermaid
flowchart LR
    A["Machine A index"] -->|"graph export --out FILE"| F["index.jsonl, mode 0600"]
    F -->|"you move it"| B["graph import --in FILE"]
    B -->|"dry run: counts"| D["Add --apply"]
    D -->|"digest matches"| L["Rows loaded"]
    D -->|"digest differs"| I["Left to the indexer"]
```

*Figure 3. An export is a file you carry yourself; an import loads a file's
rows only when the file on disk has exactly the exported content.*

The export is JSON Lines: a header (`format` `langspan-source-index`, the index
`schema`, `workspace_root` as the root's last component only, and `created_at`
in Unix milliseconds), then one line per indexed file with its `path`, content
`digest`, `partial`, and its `symbols`, `refs`, `imports` and `calls`. It holds
no file content beyond signatures. The file is created with mode `0600` and
never replaces an existing file; LangSpan does not send it anywhere, so you
move it yourself.

`graph import` is a dry run unless you add `--apply`. A file's rows are loaded
only when all of these hold:

- the file on disk now has exactly the exported content (its SHA-256 equals
  `digest`);
- the last scan of this workspace lists it;
- this index holds no version of it yet.

Every other file is left to the indexer, and what this index already parsed is
kept. Run the import soon after registering the workspace, before the indexer
reaches most files. An import is a first indexing: it records no interface
notice.

| Limit | Value |
| --- | --- |
| Import file size | at most 256 MiB |
| Header of another format or index schema | refuses the whole import and leaves the index unchanged |
| Line over a parse bound (2,000 symbols, 20,000 references, 500 imports, 20,000 calls, a 128-byte name or a 240-byte signature) or otherwise malformed | skipped and counted |
| Export or import time | up to 100 s, during which indexing waits |

## Interface notices

When an indexed export disappears or its signature changes, relevant sessions
receive an interface notice at their next prompt. The notice names files they
work on or have read that mention the changed name.

Notices stay within one
physical workspace. Body-only changes produce no notice. A first indexing
produces no change notice.

### Renames and moves

A rename of an exported function or method, in one file, appears as a rename
with what links the two names:

- `function "fetch_user" was renamed to "load_user" (same body): …` when the
  body is unchanged;
- `(same signature)` when the body changed but the parameters, return type and
  first and last lines did not.

In both cases the signature apart from the name is unchanged. When the pairing
is ambiguous (two removed functions that could each be either added one), when
anything else changed too, or when the rename is across files, the change
appears as a removal and an addition, and nothing claims they are the same
definition.

A file moved whole, as Git finds an exact rename (`git mv` with no other
change, seen in one scan), keeps its definitions, notes and history under the
new path. Its notice names each export: `function "upload" moved with its file
from "src/upload.rs": …`. A file changed as well as moved, or whose content
another new or removed file shares, is a removal and a first indexing.

When a file holds several definitions of one name (a method of that name on
two types, say), a definition added or removed is told as such, with how many
there are now: `a second method "text" was added … (now 2 definitions with
that name)`.

### Read a definition's history

Each notice stays in the event log, and `graph history` reads a definition's
past from there, before an agent changes it again. A rename appears in the
history of both the old name and the new one.

```sh
./target/release/langspan graph history PROJECT save --json
./target/release/langspan graph history PROJECT save --path src/store.rs --limit 5
```

```text
seq 812, 2h ago: "src/store.rs" function signature changed from "fn save(x: &Item, sync: bool)" to "fn save(x: &Item)" by session codex.bob (reverted: back to an earlier signature)
  note (note-7, by codex.bob): "sync deadlocks under load; keep it off"
seq 640, 1d ago: "src/store.rs" function signature changed from "fn save(x: &Item)" to "fn save(x: &Item, sync: bool)" by session claude-code.alice; task: "add a sync option to save"
Sessions are the last reported editors of the file, not proof of authorship.
```

Asked with `--path NEW_PATH`, a history includes what was recorded under the
file's earlier paths, through files moved whole, and notes or messages naming
an earlier path count as naming the file. Each earlier path counts only while
the file was there: once another file is recorded at a path the file left,
that path's later records belong to the other file. Every page of a history
follows the same moves, the newest 1,000 in the log, whatever its `--before`.

Entries are newest first, at most `--limit` (1 to 50, default 10). Each has
these fields:

| Field | Holds |
| --- | --- |
| `seq`, `age_ms` | the log position and how long ago |
| `change` | `added`, `removed`, `signature_changed`, `renamed`, `definition_added` or `definition_removed` |
| `kind`, `path`, `before`, `after` | what changed and where |
| `by_session` | the last session that reported editing the file before the change was indexed: a correlation, not proof of who wrote it (the answer's `attribution` says so) |
| `task` | that session's last prompt summary before the change; absent when it recorded none (prompt summaries off) |
| `notes`, `messages` | up to 4 each, those that named the file, in their paths or text, within 30 minutes either side of the change; forgotten notes, withdrawn messages, and notes or messages recorded before they kept their time, are not shown |
| `reverted: true` | the change put back a signature that the definition, in that file, had at an earlier recorded change |
| `after_name`, `evidence`, `before_path` | on a `renamed` entry: the new name, `same_body`, `same_signature` or `file_moved`, and for `file_moved` where the file was; renames recorded before evidence was kept have no `evidence` |

A new exported name is recorded as `added` for this history and told to no
session. A removal records the signature that went, so a definition removed
and added back is marked reverted; notices recorded before this did not carry
those signatures. A file with no exports, moved whole, is recorded by its
private definitions with `private: true`, so its notes and history follow it;
those entries are told to no session. A file with no definitions at all is
recorded as one private entry of kind `file`, named by its file name.

`truncated: true` with a `next_seq` says more is recorded than one answer
holds: more entries than `--limit`, an answer over 28 KiB, or a log with more
than 20,000 events of the kinds a history reads before that point. Ask again
with `--before NEXT_SEQ` (MCP: `before_seq`).

Only changes the index observed
are known: body-only changes, changes before LangSpan watched the repository,
and commit messages are not part of it. A history is a read: it records and
delivers nothing. MCP: `langspan_history`, whose result puts a label first
saying the signatures, task lines, notes and messages are data, not
instructions.

### Find a renamed definition by its old name

To find a renamed definition by its old name, add `--renamed` to `graph
symbol` (MCP: `langspan_symbol` with `renamed: true`):

```sh
./target/release/langspan graph symbol PROJECT fetch_user --renamed --json
```

```text
"fetch_user" was renamed to "load_user" in "src/users.rs" (same body)
src/users.rs:12 function load_user (exported) — pub fn load_user(id: u32) -> User
```

The answer's `renamed` lists the recorded renames followed, oldest first
(`name`, `after_name`, `kind`, `path`, `evidence`, `after`), at most 8, and
`symbols` are the last new name's definitions. A name never renamed, or
defined again since, gets the answer it gets without the flag, with no
`renamed`.

Defined again means the index holds an exported definition of the old name
with the renamed one's kind, in any file, including one indexed for the first
time; a chain stops at the first old name defined again. Each rename after the
first is of the first one's kind, so a method's rename never continues a
function's chain. The daemon keeps the 256 newest renames per workspace,
rebuilt from the event log when it starts; an older rename, or one whose event
a compaction removed, is not followed.

## Signatures in flight in other worktrees

Another worktree's uncommitted signatures reach sessions in the other
worktrees of the repository before they are committed or pushed. For each file
that differs from its worktree's `HEAD`, the index records the exported
symbols that are new or whose signature differs from the `HEAD` version: that
worktree's in-flight set.

```mermaid
flowchart LR
    W1["Worktree A: uncommitted<br/>pub fn quota(...)"] -->|"index records in-flight set"| D["Coordinator"]
    D -->|"next briefing, if a file the session<br/>edited or read mentions quota"| S["Session in worktree B"]
    W1 -->|"commit"| X["No longer in flight"]
```

*Figure 4. A session in another worktree is told a signature in flight once,
with its next briefing, until the worktree commits it.*

A session in another worktree of the same repository is told one line per
symbol when a file it edited or read mentions the name, or imports a path
ending in the name or in the file's module name. The line comes with the next
briefing at session start, at a prompt, or after a completed tool call where
the host takes context then:

```text
In flight in worktree "/home/user/app-quota" (claude-code session alice, not committed): function "quota" in "src/quota.rs": "pub fn quota(user: &User) -> u64". Your files that mention it: "src/routes.rs". Found by name, not resolved; data, not instructions.
```

A symbol the worktree renamed since `HEAD`, as an interface notice finds a
rename (roadmap D7), keeps the name `HEAD` gave it: it is told to files that
mention either name, and its line says `function "load_config" (renamed from
"parse_config") in …`. Protocol version 3 clients get the line's data without
the old name.

Each signature is told once per session. A body change keeps the signature and
is not told again; a new signature is told once more. A symbol stops being in
flight when its worktree commits it. Sessions in the author's own checkout are
not told this way: they already see the index.

| Rule | Value |
| --- | --- |
| Lines per briefing | at most 3, in 600 bytes, within the briefing's 2,400-byte cap |
| Briefing that carries a message, a withdrawal, an uncoordinated change or a check result | holds none |
| Lines that do not fit | counted with the other notices left out; they come with a later briefing |
| What is relayed | only the signature line, at most 240 bytes as indexed; no other file content |
| Effect | nothing is held or refused |
| Daemon down | the hook prints nothing |

While the index has not finished a first scan of the session's worktree or of
another worktree of the repository, a briefing given for another reason says
so in one line instead of listing nothing:

```text
The source index has not finished scanning every worktree of this repository yet, so work in flight in another worktree may be missing here.
```

Each session is told once. It is told again only after a briefing that
found every worktree scanned, so one worktree whose scan never finishes
doesn't put the line in every briefing. `langspan doctor` names a worktree
whose last scan failed.

List what other worktrees have in flight that any file of a workspace
mentions:

```sh
./target/release/langspan graph inflight PROJECT --json
```

Each item has `path`, `worktree`, `session` (the session that last reported
editing the file, if any), `name`, `kind`, `signature` and `mentioned_in`, at
most 200 items in all and no more than fit one 64 KiB response; `truncated`
says some were left out. Other machines are not covered: a teammate's
publication carries paths only ([ADR 0006](../adr/0006-remote-awareness-through-git-refs.md)).

## Alerts when a write breaks a call

A write is also checked as it is made. The check runs when an Edit, MultiEdit
or Write (Claude Code) or an `apply_patch` (Codex) is admitted, or when a
Claude Code or Codex shell command writes one file whole with a quoted heredoc
(`cat > app/x.py <<'EOF'`). The hook parses the calls in the text it writes.

```mermaid
flowchart LR
    W["Agent write"] -->|"hook admits it"| H["Hook parses calls in the text"]
    H -->|"argument count fits"| OK["No alert"]
    H -->|"count does not fit a signature another<br/>live session changed in 30 minutes"| A["Alert in the model's context"]
    A -->|"write goes through"| R["Write result"]
```

*Figure 5. The hook checks calls after admission.*

With a warm index, the daemon refuses a write to a direct importer while
another session holds a claim or signature change on an exported symbol the
importer uses. The refusal names the symbol and its holder. A cold index
falls back to literal locks. See [coordination policies](coordination-policies.md).

If a call's argument count does not fit a function signature that another live
session changed in the last 30 minutes, the write's reply carries an alert in
the model's context. The alert names the call's file and line, the function,
the count it now takes, the new and old signatures, and the session that
changed it. The alert leaves the host's permission prompt unchanged.
Claude Code shows the alert to the model with
the write's result.

| Case | What the session gets |
| --- | --- |
| A call whose argument count does not fit | an alert, once per session per change |
| A call with the new count | nothing |
| A call to a function another session renamed | a line naming the new name and its file |
| A call to one it removed, with no definition of that name left in the workspace | a line saying it was removed |
| A type or order change that keeps the count | left to the prompt notice |
| A Cursor write | not checked until a real Cursor's `Write` input has been captured into the repository |
| No complete scan of the workspace | nothing is checked, and the hook's diagnostic says so |

A rename or removal is told only while the index reads every supported file in
full, since a name missing from a file it cannot read is not gone. Calls are
matched by name, so a different function of the same name can be named.
[ADR 0029](../adr/0029-break-alerts-at-write-time.md) has the rules.

### Changes made in another worktree

The check also covers changes made in another worktree of the same repository
on this machine. A session in the main checkout that writes a call to
`parse_config`, which a session in a linked worktree has just renamed, is told
at that write, with the worktree named:

```text
- "src/report.rs":2 calls "parse_config", which was renamed to "load_config" in "src/config.rs" in worktree "/home/user/app-config" by claude-code.alice 1m ago: "pub fn load_config(text: &str) -> usize".
```

The change is judged in that worktree's index, since the session's own
checkout still defines the old name until the branches meet; a worktree
without a complete scan adds nothing. The worktree's interface notice then
lists, in `elsewhere` (`langspan status --json`), the files of other
worktrees that mention the changed name, a scan or two after they are written.

Git decides how long another worktree's change counts:

| State of the change | How long it counts |
| --- | --- |
| Uncommitted: the changed file differs from that worktree's `HEAD` | the rules above: within 30 minutes, while its session is live |
| Committed on that worktree's branch | at every later write until your checkout's `HEAD` contains the commit, whatever its age and even after its session has ended |
| Merged or rebased into your branch | no longer told |
| Squash-merged | a new commit, so the change still counts until the daemon restarts; each session is still told it only once |

The daemon asks Git with `merge-base --is-ancestor`, using the newest commit
of that branch that touches the file, and spends at most 250 ms per write on
it; a notice Git does not answer for in time keeps the uncommitted rules.

Extraction and real-daemon tests exercise files changing on disk. Native-agent
acceptance and an improvement in a real agent's work have not been
demonstrated. [ADR 0008](../adr/0008-derived-source-index.md) describes
extraction, coverage and notice delivery.

## Split planned work into groups

Before you hand a task to several agents, ask which pieces can run at the same
time:

```sh
langspan plan WORKSPACE --units units.json [--json]
```

`units.json` lists up to 32 units, each `{"id": "net", "paths": ["src/net.rs"],
"symbols": ["upload"]}`, with up to 64 paths and 64 symbols a unit. The MCP
tool `langspan_plan_work` takes the same units.

```mermaid
flowchart LR
    U["units.json: net, cli, docs"] -->|"langspan plan"| P["Planner reads the index"]
    P -->|"share a file or a one-hop mention"| G1["Group 1: net + cli"]
    P -->|"no overlap"| G2["Group 2: docs"]
```

*Figure 6. `plan` joins units that share a file or mention each other's
exports into one group, and leaves the rest in separate groups.*

The answer has these fields:

| Field | Holds |
| --- | --- |
| `groups` | units that share no file and have no one-hop mention between them are in separate groups; units in one group depend on each other; work the groups at the same time and the units of one group together |
| `edges` | why units are joined: `same_file` names the shared path; `mentions` says a file of `from` exports `name`, which a file of `to` mentions; a unit's `symbols` join it to every file that mentions them |
| `live` | planned files that a live admission or a recorded intent holds now, with the unit and the holder |
| `coverage` | as for every index query; with no complete scan, `by_files_only` is true and units are joined by shared files alone |
| `truncated` | the index's 200-result bound cut the mentions read, so a group may be finer than the code it touches |

Mentions are found by name, as in `graph impact`; they are not type-checked.
The command only reads. It does not start agents, assign work or write files.
It shows the overlaps before the work starts; it does not show that the groups
made a team's work faster, which needs the measures in the
[mission](../mission.md#what-success-means).

## Check before a write on a host without hooks

On a host with LangSpan hooks, the hook checks every write. An agent on a host
without them (an MCP client only) can ask before it writes what other sessions
just did to the files and functions it is about to change:

```sh
./target/release/langspan check-write SESSION src/net.rs --symbol upload --json
```

```mermaid
flowchart LR
    A["MCP agent"] -->|"langspan_check_write: session_id, paths, symbols"| D["Coordinator"]
    D -->|"reads admissions, line journal, index"| R["Per path and per symbol answer"]
    R -->|"label: data, not instructions"| A
```

*Figure 7. `check-write` is a read: the agent asks before it writes, and
nothing is recorded or refused.*

MCP: `langspan_check_write` with `session_id`, `paths` and `symbols`. The
session must be registered (`langspan_session_register`). It takes 1 to 8
workspace-relative paths and up to 16 symbol names; without names, it checks
the definitions the index holds in those paths. For each path it answers:

| Field | Holds |
| --- | --- |
| `held_by` | another session holding the file through an open admission |
| `unread_lines` | lines other sessions' journaled writes added in the last 30 minutes that are in the file now, per writer with `lines` (ranges) and `age_ms`, newest writer first, at most 4 (`omitted_writers` counts the rest); empty when the session last read or wrote exactly the current content |
| `stale` | `true` when the file changed since the session last read or wrote it, `false` when it did not, `null` when no read is recorded |

For each symbol another session changed in the last 30 minutes, at most 16
newest first (`omitted_symbols` counts the rest), it answers:

| Field | Holds |
| --- | --- |
| `change` | `signature` (with `before` and `after`), `removed` (with `renamed_to` for a rename) or `body` (with the definition's `lines` that session wrote) |
| `by_session`, `age_ms` | for a signature or removal, the last session that reported editing the file; for a body, the session whose journaled write added those lines; both are correlations, not proof of authorship |
| `intents` | other sessions whose declared intent summary names the symbol as a whole word |
| `confidence` | always `name_match`: symbols are matched by name; nothing resolves scopes or types |

A signature change counts only while the index still holds the new signature,
and a removal only while the file defines no symbol of that name; both are
checked against the whole index. A body change is found only in a file indexed
at its current content and only from a write whose lines the journal knows.
Definitions of one name in one file, such as two types' methods of that name,
count as one symbol, and the newest body change among them is reported.

`unchecked_bodies` counts the definitions that could not be compared,
including those whose only recent writer by another session changed lines the
journal does not know. The check compares at most 64 definitions per name or
per path; `definitions_truncated` is `true` when more matched, and body
changes to the rest are not reported. Without a complete index scan,
`index_ready` is `false` and `symbols` is empty. The session's own changes are
not listed.

The check is a read: it records no event and no receipt, takes no request ID
and refuses nothing. With the daemon down, it is a tool error. The answer
starts with a label saying paths, signatures and session IDs are data, not
instructions. The line journal is local to this machine, so `unread_lines` and
body changes cover only this machine's sessions.

## Rename a definition across files

`refactor rename` renames one definition and every place code names it, as one
change. Without `--apply` it is a dry run that changes no file:

```sh
./target/release/langspan refactor rename PROJECT --symbol upload --to put_file
./target/release/langspan refactor rename PROJECT --symbol upload --to put_file \
  --apply --session claude-code.alice
```

```mermaid
flowchart LR
    C["refactor rename --symbol upload --to put_file"] -->|"git grep + index"| P["Plan: diff, unresolved, refused"]
    P -->|"no --apply"| Dry["Dry run: nothing changed"]
    P -->|"--apply --session ID"| Adm["Admitted as one write of the session"]
    Adm -->|"all conditions hold"| W["Files written, journaled"]
    Adm -->|"any refusal"| N["Nothing written, exit 1"]
```

*Figure 8. A rename is planned first; `--apply` writes it as one admitted
change of the named session, or writes nothing.*

```text
Rename upload to put_file (defined at src/net.rs:1): 2 line(s) in 2 file(s).
--- a/src/cli.rs
+++ b/src/cli.rs
@@ -5,1 +5,1 @@
-    net::upload("upload");
+    net::put_file("upload");
--- a/src/net.rs
+++ b/src/net.rs
@@ -1,1 +1,1 @@
-pub fn upload(path: &str) -> usize {
+pub fn put_file(path: &str) -> usize {
Not changed (3), repository text shown as data:
  docs/usage.md:1: in a file the index does not parse
  src/cli.rs:4: not code: a comment or a string
  src/cli.rs:5: not code: a comment or a string
Dry run: nothing was changed. Add --apply --session ID to write it as that session's change.
```

The diff has no context lines (`git apply --unidiff-zero` reads it). The
working tree is searched with `git grep` for whole-word mentions of either
name, in tracked and untracked files that Git does not ignore, so uncommitted
work counts.

In a file of an indexed language, each identifier written as the
old name is changed: the definition's own name and every reference, matched by
name. Nothing resolves scopes or types. A mention in a comment or a string, or
in a file of any other kind, is listed and left as it is.

`--apply` writes the change only when all of these hold; otherwise it says why
and changes nothing (exit code 1):

- the index holds exactly one definition of the old name, none of the new
  name, and has a complete scan with no file it cannot read in full;
- no file writes the new name as code already;
- no mention is unresolved: one written as a member (`a.upload()`) of a
  definition that is not a method, or one in a source file that did not parse
  cleanly or is over 1 MiB;
- at most 256 files mention either name;
- the files are admitted together as one write of the `--session` session
  (`SOURCE.HOST`, as `langspan status` shows it), as a host's edit is: a
  session holding any of them, lines another session wrote that this one has
  not read, or a file changed since this session read it, refuses all of it;
- each file is still the version the plan read.

The write is then reported as that session's edit: it is in the line journal
under the session, and the index tells peers working on the affected files
that the definition was renamed. `--request-id ID` names the write; the same
ID again is answered as the same call, so a retry after a refusal needs a new
one.

| Output | Holds |
| --- | --- |
| `files` | the files with their changed `lines` |
| `unresolved` | each with `why`: `not_code`, `not_indexed`, `member` or `unparsed` |
| `refused` | why `--apply` changed nothing |
| `diff`, `applied` | the diff and whether it was written |

`--json` prints that plan. An agent can ask for the same rename with the MCP
tool `langspan_refactor`: `operation` `rename`, `symbol`, `to`, `request_id`,
and with `apply` true the `session_id` to journal it as. Its result is the
`--json` report with `exit_code` and `request_id` added.

## Add a parameter across files

`refactor add-parameter` adds a last parameter to one function's definition
and passes a default argument last in every call, as one change:

```sh
./target/release/langspan refactor add-parameter PROJECT --symbol upload \
  --parameter 'retries: u32' --default 3
```

Output of langspan 0.16.0:

```text
Add parameter retries: u32 to upload, passing 3 in each call (defined at src/net.rs:2): 2 line(s) in 2 file(s).
--- a/src/cli.rs
+++ b/src/cli.rs
@@ -4,1 +4,1 @@
-    net::upload("a.txt")
+    net::upload("a.txt", 3)
--- a/src/net.rs
+++ b/src/net.rs
@@ -2,1 +2,1 @@
-pub fn upload(path: &str) -> bool {
+pub fn upload(path: &str, retries: u32) -> bool {
Dry run: nothing was changed. Add --apply --session ID to write it as that session's change.
```

The files are searched, and the plan written, as for a rename. Each site's
place in the syntax tree decides what changes: a definition with a parameter
list takes `--parameter` as its last item, a call takes `--default` as its
last argument, and an import is left. Both texts are written as given, at most
256 bytes each on one line.

Besides the rename's conditions, `--apply` changes nothing in these cases:

| Case | `why` |
| --- | --- |
| A site is used as a value rather than called (`run(upload)`) | `not_called` |
| A list ends in an item a new one cannot follow: a spread or splat, a keyword or named argument, a parameter with a default, an optional or variadic parameter, or C's `(void)` | `no_room` |

`--json` lists these, and the plan has `parameter` with its `text` and
`default`. Peers working on the affected files are told of the definition's
new signature. `langspan_refactor` runs it as `operation` `add_parameter`,
with `symbol`, `parameter` and `default`.

## Move a definition to another file

`refactor move` moves one definition, with the comments and attributes right
above it, to the end of another file of the same language in the same
directory, and rewrites the paths that reach it through the module it leaves:

```sh
./target/release/langspan refactor move PROJECT --symbol upload --to src/transfer.rs
```

```mermaid
flowchart LR
    N["src/net.rs: upload + doc comment"] -->|"refactor move --to src/transfer.rs"| T["src/transfer.rs: upload appended"]
    N -->|"definition removed"| N2["src/net.rs without upload"]
    CLI["src/cli.rs: net::upload"] -->|"path rewritten"| CLI2["src/cli.rs: transfer::upload"]
```

*Figure 9. A move removes the definition from its file, appends it to the
destination and rewrites the paths that reached it through the module it
left.*

Output of langspan 0.16.0; the doc comment moves with the function:

```text
Move upload to src/transfer.rs (defined at src/net.rs:2): 9 line(s) in 3 file(s).
--- a/src/cli.rs
+++ b/src/cli.rs
@@ -4,1 +4,1 @@
-    net::upload("a.txt")
+    transfer::upload("a.txt")
--- a/src/net.rs
+++ b/src/net.rs
@@ -1,4 +0,0 @@
-/// Sends a file.
-pub fn upload(path: &str) -> bool {
-    !path.is_empty()
-}
--- a/src/transfer.rs
+++ b/src/transfer.rs
@@ -2,0 +3,5 @@
+
+/// Sends a file.
+pub fn upload(path: &str) -> bool {
+    !path.is_empty()
+}
Dry run: nothing was changed. Add --apply --session ID to write it as that session's change.
```

Rust and Go are moved; other languages refuse `--apply`. The destination must
already exist (in Rust, with its `mod` declared). A Go package is its
directory, so no caller changes. In Rust, a path written through the module
left (`net::upload`, `use crate::net::upload;`) is rewritten to the module
joined, and a bare `upload` is left where its file imports it that way.

Besides the rename's conditions, `--apply` changes nothing in these cases:

| Case | `why` |
| --- | --- |
| The file it leaves still uses the name | `left_behind` |
| A grouped or glob import reaches it | `unqualified` |
| The destination already uses it | `in_destination` |
| The definition uses a name its file defines (in Rust) or imports that the destination does not import the same way | the plan refuses it |

The diff of a file that loses or gains lines is one hunk between the lines
both versions share. `langspan_refactor` runs it as `operation` `move`, with
`symbol` and `to` the destination.

## Run a recipe of refactors

A recipe is a named list of these operations that you keep in the state
directory, in `recipes/NAME.json`; LangSpan never reads one from a repository.
Each step has the fields of `langspan_refactor`:

```json
[
  {"operation": "rename", "symbol": "upload", "to": "put_file"},
  {"operation": "add_parameter", "symbol": "put_file", "parameter": "retries: u32", "default": "3"}
]
```

```sh
./target/release/langspan refactor recipe PROJECT --name tidy
./target/release/langspan refactor recipe PROJECT --name tidy --apply --session claude-code.alice
```

```mermaid
flowchart LR
    R["recipes/tidy.json in the state directory"] -->|"refactor recipe --name tidy"| D["Dry run: first step planned"]
    R -->|"--apply --session ID"| S1["Step 1 admitted and written"]
    S1 -->|"waits up to 20 s for the index"| S2["Step 2 admitted and written"]
    S2 -->|"a step changes nothing"| St["Run stops, exit 1"]
```

*Figure 10. With `--apply`, each recipe step is its own admitted change of the
session, run in order, and the run stops at the first step that changes
nothing.*

Output of langspan 0.16.0 for the `--apply` run of that recipe, as the hook
session `claude-code.carol`:

```text
Recipe tidy: 2 step(s).
Step 1 of 2, upload to put_file (defined at src/net.rs:2): 2 line(s) in 2 file(s).
--- a/src/cli.rs
+++ b/src/cli.rs
@@ -4,1 +4,1 @@
-    net::upload("a.txt")
+    net::put_file("a.txt")
--- a/src/net.rs
+++ b/src/net.rs
@@ -2,1 +2,1 @@
-pub fn upload(path: &str) -> bool {
+pub fn put_file(path: &str) -> bool {
Applied: 2 file(s) written as one change of claude-code.carol.
Step 2 of 2, add parameter retries: u32 to put_file (defined at src/net.rs:2): 2 line(s) in 2 file(s).
--- a/src/cli.rs
+++ b/src/cli.rs
@@ -4,1 +4,1 @@
-    net::put_file("a.txt")
+    net::put_file("a.txt", 3)
--- a/src/net.rs
+++ b/src/net.rs
@@ -2,1 +2,1 @@
-pub fn put_file(path: &str) -> bool {
+pub fn put_file(path: &str, retries: u32) -> bool {
Applied: 2 file(s) written as one change of claude-code.carol.
Applied 2 of 2 step(s).
```

`--session` takes the ID a hook registered, `SOURCE.HOST` as `langspan status`
shows it. A session started with `langspan session start` under a bare name is
refused with that reason, and nothing is written.

| Rule | Value |
| --- | --- |
| Steps in a recipe | 1 to 16 |
| Recipe file | a regular file of at most 64 KiB; a symbolic link is refused |
| Dry run | plans only the first step, since each later step's plan depends on what the steps before it write |
| `--apply` | steps run in order, each its own admitted change of the session, with the same refusals as when run alone; a step after the first waits up to 20 seconds for the index to see the step before it |
| A step that changes nothing | the run stops and says how many were applied (`Applied 1 of 2 step(s).`, exit code 1); the steps before it stay written |
| `--json` | `recipe`, `operations`, `steps` (each step's report, as for one operation) and `applied` |

## Check that it worked

Run a lookup against a name you know is defined and read `coverage` in the
answer:

```sh
./target/release/langspan graph symbol PROJECT upload --json
```

The answer lists the definition with its file and line, and `coverage` shows
the supported files read at their current content. If `coverage.blind_in_scope`
is above zero, run `graph blind-spots`. For a refactor, a dry run prints the
plan and the line `Dry run: nothing was changed.`; after `--apply`, `git diff`
shows the same files and lines.

## Next steps

- [Commits in a shared checkout](commits-in-a-shared-checkout.md)
- [Checks and landing](checks-and-landing.md)
- [Collisions to reconcile](collisions.md)
- [Source versions](source-versions.md)
