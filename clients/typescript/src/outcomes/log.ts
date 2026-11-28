// Outcomes: state, the event log and Git state; remote publication and
// retention; the dashboard and the daemon's version; errors (`Outcome` in
// `crates/langspan-core/src/outcome.rs`, in its order).

import type {
  CompactionReport,
  Dashboard,
  RecordedEvent,
  RemoteLink,
  ScanSummary,
  SentPublication,
  State,
  StatusRecord,
  StatusSummary,
  WorkspaceGit,
} from "../records.ts";
import type { Publication } from "../values.ts";

/**
 * `state` is the bounded view of what matters now; `summary` says what it
 * counts instead of listing and what it left out to fit one frame. An answer
 * from a build before the summary has none.
 */
export interface StatusOutcome {
  type: "status";
  state: State;
  summary?: StatusSummary;
}

/**
 * One page of state records in a fixed order. `next` resumes after the last
 * of them; it is absent on the last page.
 */
export interface StatusRecordsOutcome {
  type: "status_records";
  records: StatusRecord[];
  next: string | null;
}

export interface EventsOutcome {
  type: "events";
  events: RecordedEvent[];
}

export interface ChangesOutcome {
  type: "changes";
  events: RecordedEvent[];
  scan: ScanSummary | null;
}

export interface WorkspaceGitOutcome {
  type: "workspace_git";
  git: WorkspaceGit;
}

export interface RemoteLinkOutcome {
  type: "remote_link";
  link: RemoteLink;
}

export interface RemoteDisabledOutcome {
  type: "remote_disabled";
  workspace_id: string;
}

export interface RemoteOutboxOutcome {
  type: "remote_outbox";
  publication: Publication;
  signature: string;
  changed: boolean;
}

/**
 * Newest first. `more` is true when older records were left out to keep the
 * answer within one frame.
 */
export interface RemoteSentOutcome {
  type: "remote_sent";
  sent: SentPublication[];
  more: boolean;
  since_ms?: number;
}

/** What a compaction removed, or with `applied` false would remove. */
export interface CompactionOutcome {
  type: "compaction";
  report: CompactionReport;
}

/**
 * `accepted` is false for a publication that is not newer than the one
 * already held: a replay, or one that arrived out of order.
 */
export interface RemoteObservedOutcome {
  type: "remote_observed";
  participant: string;
  accepted: boolean;
}

export interface DashboardOutcome {
  type: "dashboard";
  dashboard: Dashboard;
}

/** The answer to `Command::Version`. */
export interface VersionOutcome {
  type: "version";
  version: string;
  pid: number;
}

export interface ErrorOutcome {
  type: "error";
  code: string;
  message: string;
}
