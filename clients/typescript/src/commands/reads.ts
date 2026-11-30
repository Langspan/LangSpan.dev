// Commands: recaps, trails, recall and reports; reads of the state and the
// event log, the version and retention (`CommandWire` in
// `crates/langspan-core/src/command.rs`, in its order).

import type { SinceFrom } from "../values.ts";

/** Read-only: a bounded account of one workspace. */
export interface RecapCommand {
  op: "recap";
  workspace_id: string;
  tag?: string;
  since?: SinceFrom;
}

/** Read-only: the newest trails ended sessions left. */
export interface TrailsCommand {
  op: "trails";
  workspace_id: string;
  limit?: number;
}

/** Read-only: the notes that hold every word of `query`. */
export interface RecallCommand {
  op: "recall";
  workspace_id: string;
  query: string;
  path?: string;
  limit: number;
}

/** Read-only: the recorded interface changes of definitions named `name`. */
export interface HistoryCommand {
  op: "history";
  workspace_id: string;
  name: string;
  path?: string;
  limit: number;
  before_seq?: number;
}

/** Read-only: what happened since `from_ms` (Unix milliseconds). */
export interface TodayCommand {
  op: "today";
  workspace_id?: string;
  from_ms: number;
}

/** Read-only: the collisions of one workspace, refusals still to reconcile first; capability `collisions`. */
export interface CollisionsCommand {
  op: "collisions";
  workspace_id: string;
  /** Leave resolved and expired items out. */
  open_only?: boolean;
}

/** Mark one open collision resolved by hand; capability `collision_resolve`. */
export interface CollisionResolveCommand {
  op: "collision_resolve";
  workspace_id: string;
  /** The `id` a collisions list gave. */
  collision_id: string;
  /** The resolving session; absent for the owner's terminal. */
  session_id?: string;
}

/** Read-only: the Git trouble seen in one workspace's agents' shells; capability `git_trouble`. */
export interface GitTroubleCommand {
  op: "git_trouble";
  workspace_id: string;
}

/** Read-only: the coordination report of one workspace since `from_ms`. */
export interface ReportCommand {
  op: "report";
  workspace_id: string;
  from_ms: number;
}

/** Read-only: refusals in the local days starting at each of `days`. */
export interface CountCommand {
  op: "count";
  days: number[];
}

/** Read-only: the token counts recorded per session and model; capability `usage`. */
export interface UsageCommand {
  op: "usage";
  workspace_id?: string | null;
  from_ms?: number | null;
}

/** Read-only: the person's status line for the directory `root`. */
export interface StatusLineCommand {
  op: "status_line";
  root: string;
  from_ms: number;
}

export interface StatusCommand {
  op: "status";
}

export interface StatusRecordsCommand {
  op: "status_records";
  after?: string | null;
  page_bytes?: number | null;
}

export interface DashboardCommand {
  op: "dashboard";
}

export interface VersionCommand {
  op: "version";
}

/** One page of the event log after the sequence number `after`. */
export interface EventsCommand {
  op: "events";
  after: number;
  limit: number;
}

/** One page of one workspace's events after `after`. */
export interface ChangesCommand {
  op: "changes";
  workspace_id: string;
  after: number;
  limit: number;
}

/** Remove events older than `keep_days`; without `apply`, a dry run. */
export interface CompactCommand {
  op: "compact";
  keep_days: number;
  apply?: boolean;
}
