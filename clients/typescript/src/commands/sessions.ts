// Commands: workspaces and sessions (`Command` in
// `crates/langspan-core/src/command.rs`, in its order).

import type { SwarmReservation, SwarmStep, TaskAction, WaitKind } from "../values.ts";
import type { LivenessStatus, ProcessIdentity, U64 } from "../values.ts";

export interface TaskAddCommand {
  op: "task_add";
  session_id: string;
  title: string;
}

export interface TaskUpdateCommand {
  op: "task_update";
  session_id: string;
  task_id: string;
  action: TaskAction;
  evidence?: string;
  reason?: string;
}

export interface TaskListCommand {
  op: "task_list";
  session_id: string;
  after?: string;
}

export interface SwarmStartCommand {
  op: "swarm_start";
  swarm_id: string;
  workspace_id: string;
  members: SwarmReservation[];
}

export interface SwarmEndCommand {
  op: "swarm_end";
  swarm_id: string;
  by?: string;
  confirmed?: boolean;
  summary?: string;
}

export interface SwarmAddCommand {
  op: "swarm_add";
  swarm_id: string;
  by: string;
  host: string;
  session_id: string;
}

export interface ObserveSwarmCommand {
  op: "observe_swarm";
  swarm_id: string;
  step: SwarmStep;
}

export interface SwarmAttachCommand {
  op: "swarm_attach";
  session_id: string;
  swarm_id: string;
  member?: string;
  pane_id?: string;
  join_event?: string;
}

export interface SwarmGetCommand {
  op: "swarm_get";
  swarm_id?: string;
  workspace_id: string;
}

export interface SwarmStopCommand {
  op: "swarm_stop";
  swarm_id: string;
}

export interface ObserveSessionWaitingCommand {
  op: "observe_session_waiting";
  session_id: string;
  waiting: WaitKind | null;
  wait_source?: string;
}

export interface WorkspaceRegisterCommand {
  op: "workspace_register";
  workspace_id: string;
  /** The checkout's absolute path. */
  root: string;
}

/** Read-only: one page of the registered workspaces, after the ID `after`. */
export interface WorkspaceListCommand {
  op: "workspace_list";
  after?: string;
}

/** Rebind the workspace to `root`. An owner command. */
export interface WorkspaceMoveCommand {
  op: "workspace_move";
  workspace_id: string;
  root: string;
  switch?: boolean;
}

/** Take the workspace out of coordination; without `apply`, a dry run. */
export interface WorkspaceRemoveCommand {
  op: "workspace_remove";
  workspace_id: string;
  apply?: boolean;
}

export interface SessionRegisterCommand {
  op: "session_register";
  session_id: string;
  workspace_id: string;
  parent?: string;
  headless?: boolean;
}

/** Liveness never extends or releases a lease. */
export interface ObserveSessionLivenessCommand {
  op: "observe_session_liveness";
  session_id: string;
  process: ProcessIdentity;
  status: LivenessStatus;
}

/**
 * A resumed session's new process. The coordinator attaches it only after
 * it verifies that the bound process exited, and then ends the session's
 * active leases.
 */
export interface SessionResumeCommand {
  op: "session_resume";
  session_id: string;
  process: ProcessIdentity;
}

/** A hook run of the session reached the coordinator. */
export interface SessionSeenCommand {
  op: "session_seen";
  session_id: string;
}

/** The hook placed `bytes` of text in the session's context. A measurement. */
export interface RecordContextCommand {
  op: "record_context";
  session_id: string;
  bytes: number;
  turn?: boolean;
}

/** These briefing items could not be placed in context: no longer told. */
export interface ForgetToldCommand {
  op: "forget_told";
  session_id: string;
  keys: U64[];
}

/** These briefing items were placed in context: told. */
export interface ConfirmToldCommand {
  op: "confirm_told";
  session_id: string;
  keys: U64[];
}
