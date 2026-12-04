// Every outcome a coordinator answers with, as `Outcome` in
// `crates/langspan-core/src/outcome.rs` encodes it. test/rust-source.test.ts
// checks each one, field by field, against that enum. A newer coordinator
// can answer with a `type` this list lacks; `isKnownOutcome` tells.

import type {
  WorkspaceOutcome,
  WorkspacesOutcome,
  WorkspaceMovedOutcome,
  WorkspaceRemovalOutcome,
  SessionOutcome,
  SessionLivenessOutcome,
  SessionSeenOutcome,
  ContextRecordedOutcome,
  ToldForgottenOutcome,
  ToldConfirmedOutcome,
  SessionPromptedOutcome,
  PromptTargetsOutcome,
  PresenceObservedOutcome,
  PresenceOutcome,
  SessionEndedOutcome,
  AdoptedOutcome,
  SessionStoppedOutcome,
  ToolBatchObservedOutcome,
} from "./sessions.ts";
import type {
  IntentOutcome,
  IntentEndedOutcome,
  ReservedOutcome,
  AdmittedOutcome,
  ConflictOutcome,
  CompletedOutcome,
  ObservedOutcome,
  DiskObservedOutcome,
  BranchObservedOutcome,
  GitTroubleRecordedOutcome,
  BriefingOutcome,
  StaleBaseOutcome,
  UnreadLinesOutcome,
  InterfaceHeldOutcome,
  SourceObservedOutcome,
  KeysReportedOutcome,
} from "./admission.ts";
import type {
  StatusOutcome,
  StatusRecordsOutcome,
  EventsOutcome,
  ChangesOutcome,
  WorkspaceGitOutcome,
  RemoteLinkOutcome,
  RemoteDisabledOutcome,
  RemoteOutboxOutcome,
  RemoteSentOutcome,
  CompactionOutcome,
  RemoteObservedOutcome,
  DashboardOutcome,
  VersionOutcome,
  ErrorOutcome,
} from "./log.ts";
import type {
  AutoCheckOutcome,
  AutoCheckDisabledOutcome,
  SwarmOutcome,
  TaskLedgerOutcome,
  WakeOutcome,
  CheckRecordedOutcome,
  ChecksOutcome,
  FlakyTestsOutcome,
  FlakyTestForgottenOutcome,
  ExamplesOutcome,
  ExampleRetiredOutcome,
  ExampleShownOutcome,
  ReadinessOutcome,
  LandedOutcome,
  TurnOutcome,
  TurnBusyOutcome,
  TurnWaitingOutcome,
  TurnUnavailableOutcome,
  TurnQueueOutcome,
  TurnQueueLeftOutcome,
  TurnReleasedOutcome,
} from "./checks.ts";
import type {
  InterfaceObservedOutcome,
  InterfaceDependentsObservedOutcome,
  RememberedOutcome,
  NoteAnchorsObservedOutcome,
  DecidedOutcome,
  DecisionsOutcome,
  ForgottenOutcome,
  MessageSentOutcome,
  MessageAcknowledgedOutcome,
  MessageOutputConfirmedOutcome,
  MessageShownOutcome,
  MessageStatusOutcome,
  MessageRetractedOutcome,
  RecapOutcome,
  TrailsOutcome,
  RecallOutcome,
  HistoryOutcome,
  TodayOutcome,
  GitTroubleOutcome,
  CollisionResolvedOutcome,
  CollisionsOutcome,
  ReportOutcome,
  CountOutcome,
  UsageOutcome,
  StatusLineOutcome,
  RefusalRecordedOutcome,
  PolicyOutcome,
  HoldersOutcome,
  WaitRecordedOutcome,
  UsageRecordedOutcome,
} from "./notes.ts";
import type {
  ScanObservedOutcome,
  HostsObservedOutcome,
  CheckoutObservedOutcome,
  CheckoutRunObservedOutcome,
  UncoordinatedObservedOutcome,
  GraphOutcome,
  GraphContextOutcome,
  GraphInflightOutcome,
  GraphPathOutcome,
  GraphMapOutcome,
  PlanWorkOutcome,
  GraphExportedOutcome,
  GraphImportedOutcome,
  CallBreaksOutcome,
  WriteCheckOutcome,
  GraphBlindSpotsOutcome,
  InterfaceAcknowledgedOutcome,
  ReadOutlineOutcome,
  BetweenStepsOutcome,
} from "./graph.ts";

export type * from "./sessions.ts";
export type * from "./admission.ts";
export type * from "./log.ts";
export type * from "./checks.ts";
export type * from "./notes.ts";
export type * from "./graph.ts";

/** Every outcome `type` of wire version 10, sorted. */
export const OUTCOME_TYPES = [
  "admitted",
  "adopted",
  "auto_check",
  "auto_check_disabled",
  "between_steps",
  "branch_observed",
  "briefing",
  "call_breaks",
  "changes",
  "check_recorded",
  "checkout_observed",
  "checkout_run_observed",
  "checks",
  "collision_resolved",
  "collisions",
  "compaction",
  "completed",
  "conflict",
  "context_recorded",
  "count",
  "dashboard",
  "decided",
  "decisions",
  "disk_observed",
  "error",
  "events",
  "example_retired",
  "example_shown",
  "examples",
  "flaky_test_forgotten",
  "flaky_tests",
  "forgotten",
  "git_trouble",
  "git_trouble_recorded",
  "graph",
  "graph_blind_spots",
  "graph_context",
  "graph_exported",
  "graph_imported",
  "graph_inflight",
  "graph_map",
  "graph_path",
  "history",
  "holders",
  "hosts_observed",
  "intent",
  "intent_ended",
  "interface_acknowledged",
  "interface_dependents_observed",
  "interface_held",
  "interface_observed",
  "keys_reported",
  "landed",
  "message_acknowledged",
  "message_output_confirmed",
  "message_retracted",
  "message_sent",
  "message_shown",
  "message_status",
  "note_anchors_observed",
  "observed",
  "plan_work",
  "policy",
  "presence",
  "presence_observed",
  "prompt_targets",
  "read_outline",
  "readiness",
  "recall",
  "recap",
  "refusal_recorded",
  "remembered",
  "remote_disabled",
  "remote_link",
  "remote_observed",
  "remote_outbox",
  "remote_sent",
  "report",
  "reserved",
  "scan_observed",
  "session",
  "session_ended",
  "session_liveness",
  "session_prompted",
  "session_seen",
  "session_stopped",
  "source_observed",
  "stale_base",
  "status",
  "status_line",
  "status_records",
  "swarm",
  "task_ledger",
  "today",
  "told_confirmed",
  "told_forgotten",
  "tool_batch_observed",
  "trails",
  "turn",
  "turn_busy",
  "turn_queue",
  "turn_queue_left",
  "turn_released",
  "turn_unavailable",
  "turn_waiting",
  "uncoordinated_observed",
  "unread_lines",
  "usage",
  "usage_recorded",
  "version",
  "wait_recorded",
  "wake",
  "workspace",
  "workspace_git",
  "workspace_moved",
  "workspace_removal",
  "workspaces",
  "write_check",
] as const;

export type OutcomeType = (typeof OUTCOME_TYPES)[number];

/** An answer's outcome, told apart by `type`. */
export type Outcome =
  | WorkspaceOutcome
  | WorkspacesOutcome
  | WorkspaceMovedOutcome
  | WorkspaceRemovalOutcome
  | SessionOutcome
  | SessionLivenessOutcome
  | SessionSeenOutcome
  | ContextRecordedOutcome
  | ToldForgottenOutcome
  | ToldConfirmedOutcome
  | SessionPromptedOutcome
  | PromptTargetsOutcome
  | PresenceObservedOutcome
  | PresenceOutcome
  | SessionEndedOutcome
  | AdoptedOutcome
  | SessionStoppedOutcome
  | ToolBatchObservedOutcome
  | IntentOutcome
  | IntentEndedOutcome
  | ReservedOutcome
  | AdmittedOutcome
  | ConflictOutcome
  | CompletedOutcome
  | ObservedOutcome
  | DiskObservedOutcome
  | BranchObservedOutcome
  | GitTroubleRecordedOutcome
  | BriefingOutcome
  | StaleBaseOutcome
  | UnreadLinesOutcome
  | InterfaceHeldOutcome
  | SourceObservedOutcome
  | KeysReportedOutcome
  | StatusOutcome
  | StatusRecordsOutcome
  | EventsOutcome
  | ChangesOutcome
  | WorkspaceGitOutcome
  | RemoteLinkOutcome
  | RemoteDisabledOutcome
  | RemoteOutboxOutcome
  | RemoteSentOutcome
  | CompactionOutcome
  | RemoteObservedOutcome
  | DashboardOutcome
  | VersionOutcome
  | ErrorOutcome
  | AutoCheckOutcome
  | AutoCheckDisabledOutcome
  | SwarmOutcome
  | TaskLedgerOutcome
  | WakeOutcome
  | CheckRecordedOutcome
  | ChecksOutcome
  | FlakyTestsOutcome
  | FlakyTestForgottenOutcome
  | ExamplesOutcome
  | ExampleRetiredOutcome
  | ExampleShownOutcome
  | ReadinessOutcome
  | LandedOutcome
  | TurnOutcome
  | TurnBusyOutcome
  | TurnWaitingOutcome
  | TurnUnavailableOutcome
  | TurnQueueOutcome
  | TurnQueueLeftOutcome
  | TurnReleasedOutcome
  | InterfaceObservedOutcome
  | InterfaceDependentsObservedOutcome
  | RememberedOutcome
  | NoteAnchorsObservedOutcome
  | DecidedOutcome
  | DecisionsOutcome
  | ForgottenOutcome
  | MessageSentOutcome
  | MessageAcknowledgedOutcome
  | MessageOutputConfirmedOutcome
  | MessageShownOutcome
  | MessageStatusOutcome
  | MessageRetractedOutcome
  | RecapOutcome
  | TrailsOutcome
  | RecallOutcome
  | HistoryOutcome
  | TodayOutcome
  | GitTroubleOutcome
  | CollisionResolvedOutcome
  | CollisionsOutcome
  | ReportOutcome
  | CountOutcome
  | UsageOutcome
  | StatusLineOutcome
  | RefusalRecordedOutcome
  | PolicyOutcome
  | HoldersOutcome
  | WaitRecordedOutcome
  | UsageRecordedOutcome
  | ScanObservedOutcome
  | HostsObservedOutcome
  | CheckoutObservedOutcome
  | CheckoutRunObservedOutcome
  | UncoordinatedObservedOutcome
  | GraphOutcome
  | GraphContextOutcome
  | GraphInflightOutcome
  | GraphPathOutcome
  | GraphMapOutcome
  | PlanWorkOutcome
  | GraphExportedOutcome
  | GraphImportedOutcome
  | CallBreaksOutcome
  | WriteCheckOutcome
  | GraphBlindSpotsOutcome
  | InterfaceAcknowledgedOutcome
  | ReadOutlineOutcome
  | BetweenStepsOutcome;

// `OUTCOME_TYPES` and `Outcome` name the same set; tsc fails here when they drift.
type Same<A, B> = [A] extends [B] ? ([B] extends [A] ? true : false) : false;
const typesMatchOutcomes: Same<OutcomeType, Outcome["type"]> = true;
void typesMatchOutcomes;

const known: ReadonlySet<string> = new Set(OUTCOME_TYPES);

/** Whether this client knows the outcome's `type`, and so its fields. */
export function isKnownOutcome(outcome: { type: string }): outcome is Outcome {
  return known.has(outcome.type);
}
