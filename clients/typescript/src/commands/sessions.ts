// Commands: workspaces and sessions (`CommandWire` in
// `crates/langspan-core/src/command.rs`, in its order).

import type { LivenessStatus, ProcessIdentity } from "../values.ts";

export interface WorkspaceRegisterCommand {
  op: "workspace_register";
  workspace_id: string;
  /** The checkout's absolute path. */
  root: string;
}

/** Read-only: one page of the registered workspaces, after the ID `after`. */
export interface WorkspaceListCommand {
  op: "workspace_list";
  after?: string | null;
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
  keys: number[];
}

/** These briefing items were placed in context: told. */
export interface ConfirmToldCommand {
  op: "confirm_told";
  session_id: string;
  keys: number[];
}
