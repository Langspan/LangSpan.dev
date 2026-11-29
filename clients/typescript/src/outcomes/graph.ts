// Outcomes: scans, hosts, checkouts and uncoordinated changes; the source
// graph and write checks; interface notices, outlines and what is told
// between steps (`Outcome` in `crates/langspan-core/src/outcome.rs`, in its
// order).

import type {
  BlindSpots,
  CallBreak,
  CheckoutChange,
  CheckoutRun,
  GraphCoverage,
  ImpactLevel,
  InflightNotice,
  InterfaceImpact,
  MapArea,
  MapEdge,
  NameContext,
  NameRef,
  OutlineEntry,
  PeerCallers,
  PlanEdge,
  PlanLive,
  Rename,
  ScanFailure,
  SymbolPath,
  SymbolRef,
  WriteCheck,
} from "../records.ts";

export interface ScanObservedOutcome {
  type: "scan_observed";
  workspace_id: string;
  failed: boolean;
}

/** The hosts held as not installed after a host check. */
export interface HostsObservedOutcome {
  type: "hosts_observed";
  not_installed: string[];
}

export interface CheckoutObservedOutcome {
  type: "checkout_observed";
  change: CheckoutChange;
}

export interface CheckoutRunObservedOutcome {
  type: "checkout_run_observed";
  run: CheckoutRun;
}

/**
 * The Codex sessions named and the files kept; both empty when every change
 * was explained or nothing new was recorded.
 */
export interface UncoordinatedObservedOutcome {
  type: "uncoordinated_observed";
  sessions: string[];
  paths: string[];
}

/**
 * Every list is a name match bounded by the request's limit. `coverage` says
 * how much of the workspace was indexed when it was answered.
 */
export interface GraphOutcome {
  type: "graph";
  symbols: SymbolRef[];
  references: NameRef[];
  resolution?: string;
  coverage: GraphCoverage;
  truncated: boolean;
  levels?: ImpactLevel[];
  renamed?: Rename[];
}

/** Only names with at least one definition, in the order asked. */
export interface GraphContextOutcome {
  type: "graph_context";
  matches: NameContext[];
  coverage: GraphCoverage;
}

/**
 * What other worktrees have in flight that the workspace mentions, in
 * worktree, path and name order. `coverage` is the asking workspace's; a
 * worktree without a complete scan contributes nothing.
 */
export interface GraphInflightOutcome {
  type: "graph_inflight";
  inflight: InflightNotice[];
  coverage: GraphCoverage;
  truncated: boolean;
}

/**
 * The shortest chains of calls between two names (roadmap D3), at most
 * `MAX_PATHS`, in path and line order of their steps. Empty when none is
 * within the hops asked for. `edges_visited` counts what the search read;
 * `truncated` says a bound, the deadline or the chain limit cut it, so a
 * missing or longer chain may still exist.
 */
export interface GraphPathOutcome {
  type: "graph_path";
  from: string;
  to: string;
  max_hops: number;
  paths: SymbolPath[];
  edges_visited: number;
  coverage: GraphCoverage;
  truncated: boolean;
}

/**
 * The workspace's areas and the edges between them (roadmap D3), in area
 * order and then by count. `truncated`: some areas or edges are not listed.
 */
export interface GraphMapOutcome {
  type: "graph_map";
  depth: number;
  areas: MapArea[];
  edges: MapEdge[];
  coverage: GraphCoverage;
  truncated: boolean;
}

/**
 * Planned work split into groups that can run at once (roadmap B18).
 * `by_files_only`: no complete index scan, so units are joined by shared
 * files alone. `truncated`: a bound cut the mentions read.
 */
export interface PlanWorkOutcome {
  type: "plan_work";
  groups: string[][];
  edges: PlanEdge[];
  live: PlanLive[];
  coverage: GraphCoverage;
  by_files_only: boolean;
  truncated: boolean;
}

/** The source index was written to a file (roadmap D5). */
export interface GraphExportedOutcome {
  type: "graph_exported";
  workspace_id: string;
  files: number;
  partial_files: number;
  bytes: number;
}

/**
 * What an index import found, by file line (roadmap D5). Only `loaded` files
 * were written, and only when `applied`.
 */
export interface GraphImportedOutcome {
  type: "graph_imported";
  workspace_id: string;
  applied: boolean;
  loaded: number;
  different: number;
  kept: number;
  over_limits: number;
  malformed: number;
}

/**
 * `ready` is false when the index has no complete scan of the workspace:
 * nothing was checked.
 */
export interface CallBreaksOutcome {
  type: "call_breaks";
  breaks: CallBreak[];
  coverage: GraphCoverage;
  ready: boolean;
  callers?: PeerCallers[];
}

/** The answer to `CheckWrite` (roadmap B26). Nothing was recorded. */
export interface WriteCheckOutcome {
  type: "write_check";
  check: WriteCheck;
}

/**
 * Where the index cannot answer for the workspace's source (roadmap D8).
 * Each list is in path order and holds at most the request's limit; `totals`
 * has the full counts. Paths only, never content.
 */
export interface GraphBlindSpotsOutcome {
  type: "graph_blind_spots";
  blind_spots: BlindSpots;
  coverage: GraphCoverage;
  scan_failure?: ScanFailure;
  truncated: boolean;
}

export interface InterfaceAcknowledgedOutcome {
  type: "interface_acknowledged";
  session_id: string;
  notice_ids: string[];
}

/**
 * The answer to `OutlineRead` (roadmap A11). `outline` is present only when
 * the read is to be refused once with it; `skipped` says why it is not.
 * `definitions` is how many the index holds for the file: more than
 * `outline` lists when the daemon kept only the largest.
 */
export interface ReadOutlineOutcome {
  type: "read_outline";
  outline?: OutlineEntry[];
  definitions?: number;
  skipped?: string;
}

/**
 * What a session is told between its steps (issue #214). `open` is false
 * once the turn the asking watcher started in is over, or the session ended;
 * `stops` is the reference for its next ask.
 */
export interface BetweenStepsOutcome {
  type: "between_steps";
  session_id: string;
  open: boolean;
  stops: number;
  interface_changes?: InterfaceImpact[];
}
