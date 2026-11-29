// Outcomes: intents and admissions; observed operations, files and
// branches; briefings, refused edits and source versions (`Outcome` in
// `crates/langspan-core/src/outcome.rs`, in its order).

import type {
  BranchObservation,
  Briefing,
  Conflict,
  DiskObservation,
  Intent,
  Lease,
  Observation,
  Reservation,
  StaleFile,
} from "../records.ts";
import type { KeyVersion, StaleKey, WrittenLines } from "../values.ts";

/** Other running sessions' work that shares a path with a new intent; capability `intent_overlaps`. */
export interface IntentOverlap {
  session_id: string;
  kind: "intent" | "admission" | "prompt_target";
  paths: string[];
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

export interface IntentOutcome {
  type: "intent";
  intent: Intent;
  /** Present when there is something to report; capability `intent_overlaps`. */
  overlaps?: IntentOverlaps;
}

export interface IntentEndedOutcome {
  type: "intent_ended";
  session_id: string;
}

/**
 * The number taken, and the other running sessions' claims of the same
 * counter, newest first.
 */
export interface ReservedOutcome {
  type: "reserved";
  reservation: Reservation;
  held: Reservation[];
}

export interface AdmittedOutcome {
  type: "admitted";
  lease: Lease;
}

export interface ConflictOutcome {
  type: "conflict";
  holders: Conflict[];
}

export interface CompletedOutcome {
  type: "completed";
  lease_id: string;
}

export interface ObservedOutcome {
  type: "observed";
  observation: Observation;
}

export interface DiskObservedOutcome {
  type: "disk_observed";
  observation: DiskObservation;
}

export interface BranchObservedOutcome {
  type: "branch_observed";
  observation: BranchObservation;
}

export interface BriefingOutcome {
  type: "briefing";
  briefing: Briefing;
}

/** Nothing was admitted: the session's view of these files is out of date. */
export interface StaleBaseOutcome {
  type: "stale_base";
  stale: StaleFile[];
  /** The written keys whose base is not current; capability `versioned_keys`. */
  keys?: StaleKey[];
}

/**
 * Nothing was admitted: the edit would change lines other live sessions
 * wrote recently, and this session has not read the file.
 */
export interface UnreadLinesOutcome {
  type: "unread_lines";
  lines: WrittenLines[];
}

export interface SourceObservedOutcome {
  type: "source_observed";
  session_id: string;
  files: number;
}

/** The versions a key report recorded; capability `versioned_keys`. */
export interface KeysReportedOutcome {
  type: "keys_reported";
  session_id: string;
  keys: KeyVersion[];
}
