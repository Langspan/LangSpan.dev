// Every command a coordinator answers with one answer, as `Command` in
// `crates/langspan-core/src/command.rs` decodes it. test/rust-source.test.ts
// checks each one, field by field, against that enum.

import type {
  TaskAddCommand,
  TaskUpdateCommand,
  TaskListCommand,
  SwarmStartCommand,
  SwarmAddCommand,
  SwarmEndCommand,
  SwarmGetCommand,
  ObserveSwarmCommand,
  SwarmAttachCommand,
  SwarmStopCommand,
  ObserveSessionWaitingCommand,
  WorkspaceRegisterCommand,
  WorkspaceListCommand,
  WorkspaceMoveCommand,
  WorkspaceRemoveCommand,
  SessionRegisterCommand,
  ObserveSessionLivenessCommand,
  SessionResumeCommand,
  SessionSeenCommand,
  RecordContextCommand,
  ForgetToldCommand,
  ConfirmToldCommand,
} from "./sessions.ts";
import type {
  IntentPlanCommand,
  IntentSetCommand,
  IntentEndCommand,
  ReserveCommand,
  AdmitCommand,
  AdmitExpectedCommand,
  AdmitToolCommand,
  ObserveSourceCommand,
  ReportKeysCommand,
  CompleteCommand,
  ObserveCommand,
  ObserveToolCommand,
  ObserveDiskCommand,
  ObserveBranchCommand,
  ObserveWorkspaceGitCommand,
  RecordGitTroubleCommand,
} from "./admission.ts";
import type {
  RemoteEnableCommand,
  RemoteDisableCommand,
  RemoteOutboxCommand,
  RemotePublishedCommand,
  RemoteSentCommand,
  ObserveRemoteCommand,
  ForgetRemoteCommand,
  RemoteWithdrawnCommand,
} from "./remote.ts";
import type {
  RecordCheckCommand,
  FlakyTestsCommand,
  ForgetFlakyTestCommand,
  ExamplesCommand,
  RetireExampleCommand,
  ShowExampleCommand,
  AutoCheckEnableCommand,
  AutoCheckDisableCommand,
  WakeEnableCommand,
  WakeDisableCommand,
  ObserveWakeCommand,
  WakeAttachCommand,
  WakeAnswerCommand,
  CheckStatusCommand,
  LandingReadinessCommand,
  RecordLandingCommand,
  TakeTurnCommand,
  ReleaseTurnCommand,
  LeaveTurnQueueCommand,
  TurnQueueCommand,
} from "./checks.ts";
import type {
  ObserveInterfaceCommand,
  ObserveInterfaceDependentsCommand,
  RememberCommand,
  ObserveNoteAnchorsCommand,
  ForgetCommand,
  DecideCommand,
  DecisionsCommand,
  SendMessageCommand,
  AckMessageCommand,
  ConfirmMessageOutputCommand,
  ShowMessageCommand,
  MessageStatusCommand,
  HandoffCommand,
  RetractMessageCommand,
} from "./notes.ts";
import type {
  ObserveScanCommand,
  ObserveCheckoutCommand,
  ObserveCheckoutRunCommand,
  ObserveUncoordinatedCommand,
  ObserveHostsCommand,
} from "./scans.ts";
import type {
  RecapCommand,
  TrailsCommand,
  RecallCommand,
  HistoryCommand,
  TodayCommand,
  GitTroubleCommand,
  CollisionResolveCommand,
  CollisionsCommand,
  ReportCommand,
  CountCommand,
  UsageCommand,
  StatusLineCommand,
  StatusCommand,
  StatusRecordsCommand,
  DashboardCommand,
  VersionCommand,
  EventsCommand,
  ChangesCommand,
  CompactCommand,
} from "./reads.ts";
import type {
  RecordRefusalCommand,
  PolicyCommand,
  SetPolicyCommand,
  HoldersCommand,
  RecordWaitCommand,
  RecordUsageCommand,
} from "./policy.ts";
import type {
  GraphSymbolCommand,
  GraphReferencesCommand,
  GraphImpactCommand,
  GraphBlindSpotsCommand,
  GraphPathCommand,
  GraphMapCommand,
  PlanWorkCommand,
  GraphContextCommand,
  GraphInflightCommand,
  GraphExportCommand,
  GraphImportCommand,
  CheckWriteCommand,
  CheckCallsCommand,
  AcknowledgeInterfaceCommand,
  BetweenStepsCommand,
  InterfaceShownCommand,
  OutlineReadCommand,
} from "./graph.ts";
import type {
  SessionPromptCommand,
  SetPromptTargetsCommand,
  ObservePresenceCommand,
  SetPresenceCommand,
  SessionEndCommand,
  SessionStopCommand,
  ObserveToolBatchCommand,
  BriefCommand,
  AdoptCommand,
} from "./turns.ts";

export type * from "./sessions.ts";
export type * from "./admission.ts";
export type * from "./remote.ts";
export type * from "./checks.ts";
export type * from "./notes.ts";
export type * from "./scans.ts";
export type * from "./reads.ts";
export type * from "./policy.ts";
export type * from "./graph.ts";
export type * from "./turns.ts";

/** Every `op` of wire version 10, sorted. */
export const OPS = [
  "ack_message",
  "acknowledge_interface",
  "admit",
  "admit_expected",
  "admit_tool",
  "adopt",
  "auto_check_disable",
  "auto_check_enable",
  "between_steps",
  "brief",
  "changes",
  "check_calls",
  "check_status",
  "check_write",
  "collision_resolve",
  "collisions",
  "compact",
  "complete",
  "confirm_message_output",
  "confirm_told",
  "count",
  "dashboard",
  "decide",
  "decisions",
  "events",
  "examples",
  "flaky_tests",
  "forget",
  "forget_flaky_test",
  "forget_remote",
  "forget_told",
  "git_trouble",
  "graph_blind_spots",
  "graph_context",
  "graph_export",
  "graph_impact",
  "graph_import",
  "graph_inflight",
  "graph_map",
  "graph_path",
  "graph_references",
  "graph_symbol",
  "handoff",
  "history",
  "holders",
  "intent_end",
  "intent_plan",
  "intent_set",
  "interface_shown",
  "landing_readiness",
  "leave_turn_queue",
  "message_status",
  "observe",
  "observe_branch",
  "observe_checkout",
  "observe_checkout_run",
  "observe_disk",
  "observe_hosts",
  "observe_interface",
  "observe_interface_dependents",
  "observe_note_anchors",
  "observe_presence",
  "observe_remote",
  "observe_scan",
  "observe_session_liveness",
  "observe_session_waiting",
  "observe_source",
  "observe_swarm",
  "observe_tool",
  "observe_tool_batch",
  "observe_uncoordinated",
  "observe_wake",
  "observe_workspace_git",
  "outline_read",
  "plan_work",
  "policy",
  "recall",
  "recap",
  "record_check",
  "record_context",
  "record_git_trouble",
  "record_landing",
  "record_refusal",
  "record_usage",
  "record_wait",
  "release_turn",
  "remember",
  "remote_disable",
  "remote_enable",
  "remote_outbox",
  "remote_published",
  "remote_sent",
  "remote_withdrawn",
  "report",
  "report_keys",
  "reserve",
  "retire_example",
  "retract_message",
  "send_message",
  "session_end",
  "session_prompt",
  "session_register",
  "session_resume",
  "session_seen",
  "session_stop",
  "set_policy",
  "set_presence",
  "set_prompt_targets",
  "show_example",
  "show_message",
  "status",
  "status_line",
  "status_records",
  "swarm_add",
  "swarm_attach",
  "swarm_end",
  "swarm_get",
  "swarm_start",
  "swarm_stop",
  "take_turn",
  "task_add",
  "task_list",
  "task_update",
  "today",
  "trails",
  "turn_queue",
  "usage",
  "version",
  "wake_answer",
  "wake_attach",
  "wake_disable",
  "wake_enable",
  "workspace_list",
  "workspace_move",
  "workspace_register",
  "workspace_remove",
] as const;

export type Op = (typeof OPS)[number];

/** A command of this coordinator, told apart by `op`. */
export type Command =
  | TaskAddCommand
  | TaskUpdateCommand
  | TaskListCommand
  | SwarmStartCommand
  | SwarmAddCommand
  | SwarmEndCommand
  | SwarmGetCommand
  | ObserveSwarmCommand
  | SwarmAttachCommand
  | SwarmStopCommand
  | ObserveSessionWaitingCommand
  | WorkspaceRegisterCommand
  | WorkspaceListCommand
  | WorkspaceMoveCommand
  | WorkspaceRemoveCommand
  | SessionRegisterCommand
  | ObserveSessionLivenessCommand
  | SessionResumeCommand
  | SessionSeenCommand
  | RecordContextCommand
  | ForgetToldCommand
  | ConfirmToldCommand
  | IntentSetCommand
  | IntentPlanCommand
  | IntentEndCommand
  | ReserveCommand
  | AdmitCommand
  | AdmitExpectedCommand
  | AdmitToolCommand
  | ObserveSourceCommand
  | ReportKeysCommand
  | CompleteCommand
  | ObserveCommand
  | ObserveToolCommand
  | ObserveDiskCommand
  | ObserveBranchCommand
  | ObserveWorkspaceGitCommand
  | RecordGitTroubleCommand
  | RemoteEnableCommand
  | RemoteDisableCommand
  | RemoteOutboxCommand
  | RemotePublishedCommand
  | RemoteSentCommand
  | ObserveRemoteCommand
  | ForgetRemoteCommand
  | RemoteWithdrawnCommand
  | RecordCheckCommand
  | FlakyTestsCommand
  | ForgetFlakyTestCommand
  | ExamplesCommand
  | RetireExampleCommand
  | ShowExampleCommand
  | AutoCheckEnableCommand
  | AutoCheckDisableCommand
  | WakeEnableCommand
  | WakeDisableCommand
  | ObserveWakeCommand
  | WakeAttachCommand
  | WakeAnswerCommand
  | CheckStatusCommand
  | LandingReadinessCommand
  | RecordLandingCommand
  | TakeTurnCommand
  | ReleaseTurnCommand
  | LeaveTurnQueueCommand
  | TurnQueueCommand
  | ObserveInterfaceCommand
  | ObserveInterfaceDependentsCommand
  | RememberCommand
  | ObserveNoteAnchorsCommand
  | ForgetCommand
  | DecideCommand
  | DecisionsCommand
  | SendMessageCommand
  | AckMessageCommand
  | ConfirmMessageOutputCommand
  | ShowMessageCommand
  | MessageStatusCommand
  | HandoffCommand
  | RetractMessageCommand
  | ObserveScanCommand
  | ObserveCheckoutCommand
  | ObserveCheckoutRunCommand
  | ObserveUncoordinatedCommand
  | ObserveHostsCommand
  | RecapCommand
  | TrailsCommand
  | RecallCommand
  | HistoryCommand
  | TodayCommand
  | GitTroubleCommand
  | CollisionResolveCommand
  | CollisionsCommand
  | ReportCommand
  | CountCommand
  | UsageCommand
  | StatusLineCommand
  | StatusCommand
  | StatusRecordsCommand
  | DashboardCommand
  | VersionCommand
  | EventsCommand
  | ChangesCommand
  | CompactCommand
  | RecordRefusalCommand
  | PolicyCommand
  | SetPolicyCommand
  | HoldersCommand
  | RecordWaitCommand
  | RecordUsageCommand
  | GraphSymbolCommand
  | GraphReferencesCommand
  | GraphImpactCommand
  | GraphBlindSpotsCommand
  | GraphPathCommand
  | GraphMapCommand
  | PlanWorkCommand
  | GraphContextCommand
  | GraphInflightCommand
  | GraphExportCommand
  | GraphImportCommand
  | CheckWriteCommand
  | CheckCallsCommand
  | AcknowledgeInterfaceCommand
  | BetweenStepsCommand
  | InterfaceShownCommand
  | OutlineReadCommand
  | SessionPromptCommand
  | SetPromptTargetsCommand
  | ObservePresenceCommand
  | SetPresenceCommand
  | SessionEndCommand
  | SessionStopCommand
  | ObserveToolBatchCommand
  | BriefCommand
  | AdoptCommand;

// `OPS` and `Command` name the same set; tsc fails here when they drift.
type Same<A, B> = [A] extends [B] ? ([B] extends [A] ? true : false) : false;
const opsMatchCommands: Same<Op, Command["op"]> = true;
void opsMatchCommands;
