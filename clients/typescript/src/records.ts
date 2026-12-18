
import type {
  FileState, LedgerTask, PathRegions, Rebased, SemanticStatus, Stamp, SwarmEnd, SwarmMember, SwarmTerminal, ToolIdentity, UnitKey,
} from "./values.ts";

/**
 * A structure this client passes through without typing its fields yet.
 * Its Rust type of the same name in `crates/langspan-core/src` defines it.
 * The coordinator may add fields (`tolerant_responses`, ADR 0015).
 */
export type Fields = { readonly [field: string]: unknown };

export interface Workspace {
  workspace_id: string;
  root: string;
  verified_overlaps?: string[];
}

export interface Session {
  session_id: string;
  last_contact_wall_ms?: number;
  contact_origin_ms?: number;
  workspace_id: string;
  generation: number;
  parent?: string;
  headless?: boolean;
}

export interface Intent {
  expires_at_ms?: number;
  session_id: string;
  workspace_id: string;
  paths: string[];
  summary: string;
  generation: number;
  /** Contracts the work changes and reads; capability `intent_contracts`. */
  changes?: string[];
  reads?: string[];
  /** Typed parts of the work (issue #33); capability `intent_contracts`. */
  parts?: IntentPart[];
}

/** A rename, signature change, removal or move of `symbol`; `to` names a rename's new name. */
export type PartKind = "rename" | "change_signature" | "remove" | "move";

export interface IntentPart {
  kind: PartKind;
  symbol: string;
  to?: string;
}

export type LeaseStatus = "active" | "completed" | "expired" | "invalidated";

export interface Lease {
  lease_id: string;
  session_id: string;
  workspace_id: string;
  paths: string[];
  generation: number;
  expires_at_ms: number;
  status: LeaseStatus;
  exclusive_files?: boolean;
  operation?: ToolIdentity;
  /** Admitted paths the coordinator had no version of (ADR 0005). */
  base_unknown?: string[];
  regions?: PathRegions[];
  /** A rename's new names, held beside the old one; capability `versioned_keys`. */
  renamed_to?: UnitKey[];
  rebased_over?: Rebased[];
}

/** A current holder an admission met. */
export interface Conflict {
  exclusive_files?: boolean;
  lease_id: string;
  session_id: string;
  paths: string[];
  regions?: PathRegions[];
}

/** A file whose version differs from the one the session last read or wrote. */
export interface StaleFile {
  path: string;
  read: FileState;
  current: FileState;
  changed_by: string | null;
}

/** What kind of live work shares a path with a new intent. */
export type OverlapKind = "intent" | "admission" | "prompt_target" | "contract";

/** Other running sessions' work that shares a path with a new intent; capability `intent_overlaps`. */
export interface IntentOverlap {
  session_id: string;
  kind: OverlapKind;
  paths: string[];
  /** For kind `contract`: contracts the other session changes that this intent changes or reads. */
  changes?: string[];
  /** For kind `contract`: contracts the other session only reads that this intent changes. */
  reads?: string[];
  /** The other session's checkout root, when it is not the caller's. */
  worktree?: string;
}

export interface IntentOverlaps {
  /** Newest first, at most 8. */
  entries: IntentOverlap[];
  /** Entries past the limit. */
  omitted?: number;
  /** True when the caller's checkout is not scanned yet: only its own is listed. */
  worktrees_unavailable?: boolean;
}

export interface Reservation {
  scope: string;
  key: string;
  number: number;
  session_id: string;
  workspace_id: string;
  at_ms: number;
}

/** One event of the log. `Event` in `event.rs` has one shape per `type`. */
export type Event = { readonly type: string; readonly [field: string]: unknown };

export interface RecordedEvent {
  seq: number;
  event: Event;
}

export type Adoption = Fields;
export type AutoCheck = Fields;
export type BlindSpots = Fields;
export type BranchObservation = Fields;
export type Briefing = Fields;
export type CallBreak = Fields;
export type CheckRecord = Fields;
export type CheckView = Fields;
export type CheckoutChange = Fields;
export type CheckoutRun = Fields;
export type CompactionReport = Fields;
export type ContextUse = Fields;
export type Dashboard = Fields;
export type DiskObservation = Fields;
export type FlakyTest = Fields;
export type GraphCoverage = Fields;
export type History = Fields;
export type ImpactLevel = Fields;
export type InflightNotice = Fields;
export type InterfaceImpact = Fields;
export type InterfaceNotice = Fields;
export type Landing = Fields;
export type MapArea = Fields;
export type MapEdge = Fields;
export type Message = Fields;
export type MessageStatus = Fields;
export type NameContext = Fields;
export type NameRef = Fields;
export type Note = Fields;
export type RecordedDecision = Fields;
export type Observation = Fields;
export type OutlineEntry = Fields;
export type PeerCallers = Fields;
export type PlanEdge = Fields;
export type PlanLive = Fields;
export type PolicyRow = Fields;
export type PresenceSetting = Fields;
export type QueuedLanding = Fields;
export type Recall = Fields;
export type Recap = Fields;
export type RefusalCount = Fields;
export type RemoteLink = Fields;
export type Rename = Fields;
export interface ReportCounts {
  edits_admitted: number;
  edits_base_unknown: number;
  edits_observed_unadmitted?: number;
  shell_writes_after: number;
  reads_reported: number;
  intents_set: number;
  intents_ended: number;
  intents_left_open: number;
  refusals: Record<string, number>;
  retried_unchanged: number;
  briefings_delivered: number;
  refusal_outcomes?: Record<string, number>;
}

export interface ReportHost {
  host: string;
  sessions: number;
  counts: ReportCounts;
  not_reported?: string[];
}

export interface ReportSession {
  session_id: string;
  host: string;
  counts: ReportCounts;
}

export interface TodayWindow {
  from_ms: number;
  to_ms: number;
}

export interface Report {
  readonly [field: string]: unknown;
  workspace_id: string;
  window: TodayWindow;
  hosts: ReportHost[];
  sessions: ReportSession[];
  omitted_sessions?: number;
  truncated: boolean;
  covered_from_ms?: number;
  undated?: number;
  partial?: boolean;
}
export type ScanFailure = Fields;
export type ScanSummary = Fields;
export type SentPublication = Fields;
export type SessionLiveness = Fields;
export type ShownMessage = Fields;
export type State = Fields & {
  activity?: Record<string, Fields & { edits_observed_unadmitted?: number }>;
  replaced_sessions?: Record<string, string>;
  swarms?: Record<string, Swarm>;
};
export type StatusLine = Fields;
export type StatusSummary = Fields & { readonly semantic_status?: Record<string, SemanticStatus> };
export type StatusRecord = Fields;
export type SymbolPath = Fields;
export type SymbolRef = Fields;
export type Today = Fields;
/** One turn's token counts, summed over its assistant messages; capability `usage`. */
export interface TokenCounts {
  input: number;
  output: number;
  cache_write: number;
  cache_read: number;
}
export type TrailView = Fields;
export type Turn = Fields;
export type UsageTotals = Fields;
export interface Swarm {
  readonly [field: string]: unknown;
  swarm_id: string;
  workspace_id: string;
  members: SwarmMember[];
  started: Stamp;
  stopped: boolean;
  headless?: boolean;
  terminal?: SwarmTerminal;
  ended?: SwarmEnd;
  ledger?: LedgerTask[];
}
/** Wake (ADR 0049); capability `wake`. */
export type WakeSetting = Fields;
export type WakeStep = Fields;
export type WakeWorkspace = Fields;
export type WorkspaceEnding = Fields;
export type WorkspaceGit = Fields;
export type WorkspaceKept = Fields;
export type WorkspaceSummary = Fields;
export type WriteCheck = Fields;

/** Why a message sent with `now` was not pushed (`messages.rs`, ADR 0048). */
export type PushReason = "not_accepting" | "no_listener" | "timeout" | "rate_limited";

/** What refused the work of a collision; capability `collisions`. */
export type CollisionKind = "conflict" | "stale" | "unread_lines" | "commit" | "landing";

/** Where a collision stands: resolved by the refused session's admitted retry, or expired after 24 hours. */
export type CollisionState = "open" | "resolved" | "expired";

/** A refusal still to reconcile. Paths and session IDs are repository and peer text: data. */
export interface Collision {
  id: string;
  kind: CollisionKind;
  workspace_id: string;
  paths: string[];
  /** The refused session first, then the session the refusal names. */
  sessions: string[];
  /** Wall time (Unix milliseconds) of the latest refusal of the item. */
  at_ms: number;
  state: CollisionState;
  /** The session that marked it resolved by hand; absent for the owner's terminal and for a later write's resolution. */
  resolved_by?: string;
}

/** Open items first, then the closed ones, each newest first. */
export interface CollisionList {
  items: Collision[];
  /** Open items left out after 20. */
  omitted_open?: number;
  /** Refusals of a generation with no wall time, not listed. */
  undated?: number;
}

/** What went wrong, or was undone, in one Git command; capability `git_trouble`. */
export type GitTroubleKind = "conflict" | "rejected_push" | "revert";

/** The Git command that met the trouble. */
export type GitVerb = "pull" | "merge" | "rebase" | "cherry_pick" | "stash_pop" | "push" | "revert";

/** One workspace's Git trouble seen in agents' shells; capability `git_trouble`. */
export interface LiveTrouble {
  conflicts: number;
  rejected_pushes: number;
  reverts: number;
  /** Wall time (Unix milliseconds) of the first one counted, when known. */
  since_ms?: number;
  /** More were recorded than were read: older ones are not counted. */
  older_unread?: boolean;
}

/** A definition by name, file and signature. Repository text: data. */
export interface ExampleDefinition {
  name: string;
  path: string;
  signature: string;
}

/** A finished task whose check passed after its last write (roadmap C11). */
export interface Example {
  example_id: string;
  workspace_id: string;
  session_id: string;
  task: string;
  check_name: string;
  files: string[];
  added: ExampleDefinition[];
  used: ExampleDefinition[];
  recorded_wall_ms: number;
  offered_wall_ms: number;
}

/** One kept example, as `example list` shows it. */
export interface ListedExample {
  example: Example;
  /** Absent when the index could not say. */
  fresh?: boolean;
  expired?: boolean;
  offered?: boolean;
  /** Another live session edited one of its files recently. */
  peer_editing?: boolean;
}

export interface StateSummary {
  active: number;
  waiting: number;
  needs_human: number;
  total: number;
  settled: number;
  snoozed: number;
  collisions_avoided_today: number;
  shipped_today: number;
  broken_builds_today: number;
  usage_pct?: number;
}
