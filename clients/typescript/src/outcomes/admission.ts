
import type {
  BranchObservation,
  Briefing,
  Conflict,
  DiskObservation,
  Intent,
  IntentOverlaps,
  InterfaceImpact,
  Lease,
  Observation,
  Reservation,
  StaleFile,
} from "../records.ts";
import type { KeyVersion, SemanticEdge, SemanticStatus, StaleKey, SwarmReservation, SwarmWaitingMember, U64, WrittenLines } from "../values.ts";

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
  semantic_status?: SemanticStatus;
  holders: Conflict[];
}

export interface SemanticConflictOutcome {
  type: "semantic_conflict";
  semantic_status?: SemanticStatus;
  holder_session_id: string;
  symbol: string;
  edge: SemanticEdge;
  requestedScope: string;
  holderScope: string;
  retry_after_ms: U64;
  summary: string;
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

export interface GitTroubleRecordedOutcome {
  type: "git_trouble_recorded";
  session_id: string;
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

/**
 * Nothing was admitted: the write is to a file that mentions a name another
 * session changed, and this session had not been told. These notices are now
 * told, so the retry is admitted. Capability `interface_held`.
 */
export interface InterfaceHeldOutcome {
  type: "interface_held";
  changes: InterfaceImpact[];
}

export interface LeadWriteOutcome {
  type: "lead_write";
  swarm_id: string;
  paths: string[];
  workers: SwarmReservation[];
  waits?: SwarmWaitingMember[];
  starting?: SwarmReservation[];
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
