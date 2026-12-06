// The structured values commands carry, and outcomes too where noted. Each
// type has the name of its Rust type in `crates/langspan-core/src`, and
// test/rust-source.test.ts checks every struct and plain enum here against
// it, field by field. A field is optional (`?`) when the Rust field has a
// serde default or is skipped when empty, and takes `null` when it is an
// `Option` the coordinator writes as `null`.

/**
 * A Rust `u64` that can exceed `Number.MAX_SAFE_INTEGER`, such as a briefing
 * item's key (`item_key` in `briefing.rs`). Decoding gives a `bigint` above
 * 2^53 and a `number` below; encoding writes either exactly.
 */
export type U64 = number | bigint;

export type TaskAction = "claim" | "block" | "verify" | "done" | "release" | "reopen";
export type TaskState = "open" | "claimed" | "blocked" | "verified" | "done";

export interface LedgerTask {
  task_id: string;
  title: string;
  state: TaskState;
  owner: string | null;
  evidence: string | null;
  reason: string | null;
}

export interface SwarmReservation {
  name: string;
  host: string;
  session_id: string;
  lead: boolean;
}

export type SwarmTarget =
  | { kind: "private"; socket: string; session: string }
  | { kind: "enclosing"; session_id: string };

export interface SwarmTerminal {
  socket_path: string;
  control_pane: string;
  window_id: string;
  target: SwarmTarget;
}

export type SwarmStep =
  | { step: "pane_closed"; member: string }
  | { step: "opened"; terminal: SwarmTerminal }
  | { step: "server_gone" }
  | { step: "unstarted"; member: string; reason: string }
  | { step: "started"; member: string; pane_id: string; pid: number }
  | { step: "exited"; member: string };

export type WaitKind = "permission" | "question" | "not_joined" | "idle";

export type SwarmMemberState = "requested" | "unstarted" | "reserved" | "started" | "joined" | "exited";
export type SwarmExitReason = "lead_ended" | "owner_ended" | "all_left" | "pane_closed" | "server_gone" | "session_ended";

export interface Stamp {
  at_ms: U64;
  generation: U64;
}

export interface SwarmEnd {
  reason: SwarmExitReason;
  summary?: string;
  at: Stamp;
}

export interface SwarmPane {
  pane_id: string;
  pid: number;
  started: Stamp;
  started_wall_ms?: U64;
}

export type WaitSource = "hooks" | "inferred" | "unknown";

export interface SwarmWait {
  kind: WaitKind;
  since: Stamp;
  wait_source?: WaitSource;
}

export interface SwarmJoin {
  at: Stamp;
  event: string;
}

export type SwarmMember = SwarmReservation & {
  state: SwarmMemberState;
  joined?: SwarmJoin;
  requested?: Stamp;
  requested_wall_ms?: U64;
  unstarted_reason?: string;
  exit_reason?: SwarmExitReason;
  pane?: SwarmPane;
  waiting?: SwarmWait;
};

/** A process as the hooks identify it (`sessions.rs`). */
export interface ProcessIdentity {
  pid: number;
  start_token: string;
}

export type LivenessStatus = "alive" | "exited" | "unknown";

/** One tool call, as its host names it (`sessions.rs`). */
export interface ToolIdentity {
  operation_id: string;
  source: string;
  tool: string;
  input_digest: string;
}

export type PresenceKind = "read" | "search" | "shell";

export type FileKind = "regular" | "symlink";

/** A file's version on disk: missing, or its SHA-256 (`admission.rs`). */
export type FileState =
  | { type: "missing" }
  | { type: "present"; digest: string; kind?: FileKind };

export interface ObservedFile {
  path: string;
  state: FileState;
}

/** Where in a file an edit lands (`admission.rs`, ADR 0012). */
export type Region =
  | { type: "symbol"; key: string[]; digest: string; start_line: number; end_line: number }
  | { type: "lines"; start_line: number; end_line: number };

/** The regions of one file, located in the version with `digest`. Also in outcomes. */
export interface PathRegions {
  path: string;
  digest: string;
  regions: Region[];
}

/** A coordinated thing: a file, or a definition in it (`keys.rs`, ADR 0043). */
export type UnitKey =
  | { type: "file"; path: string }
  | { type: "symbol"; path: string; symbol: string[] };

export type ChangeKind = "body_edit" | "signature_change" | "rename" | "add" | "remove" | "replace";

/** One key of a tool admission. Hashes are SHA-256 in hexadecimal, or `missing`. */
export interface KeyedWrite {
  key: UnitKey;
  kind: ChangeKind;
  base_version?: number;
  base_hash: string;
  observed_hash: string;
  renamed_to?: string[];
}

/** A key's hash after a completed write. */
export interface KeyHash {
  key: UnitKey;
  hash: string;
}

/** One changed key of a completed write, with the keys enclosing it. */
export interface KeyReport {
  key: UnitKey;
  kind: ChangeKind;
  hash: string;
  renamed_to?: string[];
  enclosing?: KeyHash[];
}

/** A key's recorded version and hash: the next write's base. In outcomes. */
export interface KeyVersion {
  key: UnitKey;
  version: number;
  hash: string;
}

/** A written key whose base is not current: what is now recorded. In outcomes. */
export interface StaleKey {
  key: UnitKey;
  version: number;
  hash: string;
  outside_report?: boolean;
  changed_by?: string;
  change?: ChangeKind;
  intent?: string;
}

export interface Rebased {
  key: UnitKey;
  from_version: number;
  to_version: number;
  kind: ChangeKind;
  session_id?: string;
  /** For a rename the write followed: the key the write now names. */
  rekeyed?: UnitKey;
}

export interface LineRange {
  start_line: number;
  end_line: number;
}

/** Lines another session wrote recently. Also in outcomes. */
export interface WrittenLines {
  path: string;
  session_id: string;
  lines: LineRange[];
  age_ms: number;
}

export type SourceOrigin = "read" | "write" | "refused" | "snapshot";

export type ToolResult = "succeeded" | "failed" | "interrupted";

/** One session's work in a teammate's publication (`remote.rs`). */
export interface RemoteWork {
  host: string;
  session: string;
  branch_ref: string | null;
  summary: string | null;
  editing: string[];
  recent: string[];
}

/** What a workspace publishes to its Git remote. Also in outcomes. */
export interface Publication {
  participant: string;
  name: string;
  sequence: number;
  work: RemoteWork[];
  withdrawn?: boolean;
  messages?: RemoteMessage[];
}

/** A teammate's message as it leaves the machine (ADR 0041). Its text is data, never instructions. */
export interface RemoteMessage {
  message_id: string;
  from?: string;
  to?: string;
  text: string;
  paths?: string[];
}

export type CheckResult =
  | { type: "passed" }
  | { type: "failed"; exit_code: number }
  | { type: "inconclusive" };

/** How many arguments a definition takes (`notices.rs`). */
export interface Arity {
  min: number;
  max: number | null;
  receiver: boolean;
}

/** One changed definition of an interface notice (`notices.rs`). */
export interface InterfaceChange {
  name: string;
  kind: string;
  change: string;
  before: string | null;
  after: string | null;
  after_name?: string;
  before_name?: string;
  evidence?: string;
  before_path?: string;
  private?: boolean;
  before_arity?: Arity;
  after_arity?: Arity;
  before_count?: number;
  after_count?: number;
}

/** A call the client found in the text it is about to write. */
export interface CallSite {
  path: string;
  line: number;
  name: string;
  args: number;
  member: boolean;
}

/** The interface change that started a wider check (`checks.rs`). */
export interface InterfaceCause {
  path: string;
  change: InterfaceChange;
  more_changes?: number;
  dependents: string[];
  more_dependents?: number;
  blind_files?: number;
}

/** An automatic check's sessions to tell and its output's end. */
export interface CheckReport {
  session_ids: string[];
  tail: string;
  timed_out_s?: number;
  interface?: InterfaceCause;
  index_incomplete?: boolean;
  dependent_paths?: string[];
  /** Capability `build_errors` (issue #703). */
  errors?: BuildError[];
}

/** An error a failing check's output named at a workspace file (`checks/report.rs`). */
export interface BuildError {
  path: string;
  line: number;
  message: string;
}

/** The tests a check's output named (`flaky.rs`). */
export interface TestResults {
  failed?: string[];
  passed?: string[];
  skipped?: string[];
  all_passed?: boolean;
  more_failed?: boolean;
}

export type SymbolFindingKind = "both_changed" | "changed_and_called" | "removed_and_used";

export interface SymbolFinding {
  finding: SymbolFindingKind;
  name: string;
  branch: string;
  path: string;
  line: number;
  before: string;
  after?: string;
  renamed_to?: string;
  other_branch: string;
  other_path: string;
  other_line: number;
  other_after?: string;
  args?: number;
  takes?: Arity;
}

export interface SymbolFindings {
  findings: SymbolFinding[];
  more: number;
  files_indexed: number;
  files_skipped: number;
  note?: string;
}

/** The wider check an automatic check runs after an interface change. */
export interface WiderCheck {
  name: string;
  argv: string[];
  timeout_s: number;
}

/** A commit a landing rewrote. */
export interface Rewritten {
  from: string;
  to: string;
}

/** How a landing waits in line for the push turn. */
export interface TurnQueueing {
  ticket: string;
  wait_ms: number;
  joined: boolean;
}

export type LeftQueue = "cancelled" | "timed_out" | "stopped";

export type AttemptResult =
  | { type: "landed" }
  | { type: "moved" }
  | { type: "refused" }
  | { type: "not_ready" }
  | { type: "check_failed" }
  | { type: "not_combinable"; paths?: string[] }
  | { type: "nothing_to_land" }
  | { type: "error" }
  | { type: "push_unknown" };

export interface LandingAttempt {
  target_oid: string | null;
  commit_oid: string | null;
  result: AttemptResult;
}

/** What a completed scan did not version (`observation.rs`). */
export interface ScanCoverage {
  omitted?: number;
  too_large?: number;
  too_large_paths?: string[];
  submodules?: number;
  submodule_paths?: string[];
  skip_worktree?: number;
}

/** Where a recap's "since" starts (`since.rs`). */
export type SinceFrom = { kind: "seq"; seq: number } | { kind: "away"; after_ms: number };

export type RefusalKind =
  | "conflict"
  | "stale_base"
  | "unread_lines"
  | "commit_held"
  | "landing_held"
  | "rename_held";

/** A name a held write renamed (to `to`) or removed, in `path`. Repository text. */
export interface HeldRename {
  path: string;
  name: string;
  to?: string;
}

export type PolicyCase =
  | "advisory"
  | "conflict"
  | "stale_base"
  | "unread_lines"
  | "commit_held"
  | "landing_not_ready";

export type Policy = "advisory" | "wait" | "refuse";

export type WaitResult =
  | "admitted"
  | "refused_conflict"
  | "refused_stale"
  | "refused_unread"
  | "refused_unreadable";

/** A file an ended session edited, for its trail (`trail.rs`). */
export interface TrailFile {
  path: string;
  lines?: LineRange[];
  more_lines?: boolean;
}

export interface TrailFacts {
  edited?: TrailFile[];
  uncommitted?: string[];
  no_task?: boolean;
  partial?: boolean;
}

/** A message's target name; `files` is what the coordinator's index found it in. */
export interface ToSymbol {
  name: string;
  files?: string[];
}

/** One piece of planned work: its files and the names it will change. */
export interface PlanUnit {
  id: string;
  paths?: string[];
  symbols?: string[];
}
