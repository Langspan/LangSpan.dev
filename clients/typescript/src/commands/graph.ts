// Commands: the source graph; write checks, interface alerts and outlines
// (`CommandWire` in `crates/langspan-core/src/command.rs`, in its order).
// The daemon answers these from its source index.

import type { CallSite, PlanUnit } from "../values.ts";

/** Read-only: where `name` is defined. */
export interface GraphSymbolCommand {
  op: "graph_symbol";
  workspace_id: string;
  name: string;
  limit: number;
  detail?: boolean;
  blind_in_scope?: boolean;
  rank?: boolean;
  session_id?: string;
  renamed?: boolean;
}

/** Read-only: where `name` is mentioned. */
export interface GraphReferencesCommand {
  op: "graph_references";
  workspace_id: string;
  name: string;
  limit: number;
  blind_in_scope?: boolean;
}

/** Read-only: what `path` exports and which files mention those names. */
export interface GraphImpactCommand {
  op: "graph_impact";
  workspace_id: string;
  path: string;
  limit: number;
  blind_in_scope?: boolean;
  depth?: number;
}

/** Read-only: the files the index cannot answer for. */
export interface GraphBlindSpotsCommand {
  op: "graph_blind_spots";
  workspace_id: string;
  limit: number;
}

export interface GraphPathCommand {
  op: "graph_path";
  workspace_id: string;
  from: string;
  to: string;
  max_hops?: number;
}

export interface GraphMapCommand {
  op: "graph_map";
  workspace_id: string;
  depth?: number;
}

/** Read-only: split planned `units` into groups that can run at once (roadmap B18). */
export interface PlanWorkCommand {
  op: "plan_work";
  workspace_id: string;
  units: PlanUnit[];
}

/** Read-only: definitions of each name and the files that mention it. */
export interface GraphContextCommand {
  op: "graph_context";
  workspace_id: string;
  names: string[];
  limit: number;
  rank?: boolean;
  session_id?: string;
  qualifiers?: string[];
}

/** Read-only: what other worktrees of the repository have in flight. */
export interface GraphInflightCommand {
  op: "graph_inflight";
  workspace_id: string;
}

export interface GraphExportCommand {
  op: "graph_export";
  workspace_id: string;
  path: string;
}

export interface GraphImportCommand {
  op: "graph_import";
  workspace_id: string;
  path: string;
  apply?: boolean;
}

export interface CheckWriteCommand {
  op: "check_write";
  session_id: string;
  paths: string[];
  symbols?: string[];
}

/** The calls among `calls` that no longer fit a peer's changed signature. */
export interface CheckCallsCommand {
  op: "check_calls";
  session_id: string;
  calls: CallSite[];
  renamed?: string[];
}

export interface AcknowledgeInterfaceCommand {
  op: "acknowledge_interface";
  session_id: string;
  notice_ids: string[];
}

/** The interface notices owed to a running session, between its steps. */
export interface BetweenStepsCommand {
  op: "between_steps";
  session_id: string;
  stops?: number;
  prompt_id?: string;
}

export interface InterfaceShownCommand {
  op: "interface_shown";
  session_id: string;
  notice_ids: string[];
}

/** A whole read of `path`, whose content has SHA-256 `digest`. */
export interface OutlineReadCommand {
  op: "outline_read";
  session_id: string;
  path: string;
  digest: string;
  lines: number;
  bytes: number;
}
