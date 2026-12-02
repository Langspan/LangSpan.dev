// Commands: prompts, presence and a session's turns; briefings and adoption
// (`Command` in `crates/langspan-core/src/command.rs`, in its order).

import type { PresenceKind, TrailFacts } from "../values.ts";

export interface SessionPromptCommand {
  op: "session_prompt";
  session_id: string;
  summary: string;
  line_digests?: string[];
}

/** Where the definitions the session's prompt named are. Paths only. */
export interface SetPromptTargetsCommand {
  op: "set_prompt_targets";
  session_id: string;
  paths: string[];
}

/** Paths a search or shell command looked at, never the pattern or command. */
export interface ObservePresenceCommand {
  op: "observe_presence";
  session_id: string;
  kind: PresenceKind;
  paths: string[];
}

export interface SetPresenceCommand {
  op: "set_presence";
  session_id: string;
  shown: boolean;
  window_ms: number;
}

export interface SessionEndCommand {
  op: "session_end";
  session_id: string;
  trail?: TrailFacts;
}

/** The session finished a reply: complete what its tool calls still hold. */
export interface SessionStopCommand {
  op: "session_stop";
  session_id: string;
  failure?: string;
  prompt_id?: string;
}

export interface ObserveToolBatchCommand {
  op: "observe_tool_batch";
  session_id: string;
  operation_ids: string[];
  calls: number;
}

/** The session's briefing; `deliver` when it is placed in the session's context. */
export interface BriefCommand {
  op: "brief";
  session_id: string;
  max_peers: number;
  deliver: boolean;
  mid_turn?: boolean;
  recent?: boolean;
  recent_window_ms?: number;
  mcp?: boolean;
  left?: string[];
  changes_only?: boolean;
  confirm?: boolean;
  /** Keep offered messages pending until their output is confirmed. Capability `output_receipts`. */
  confirm_messages?: boolean;
  confirm_inflight?: boolean;
  /** The client shows teammates' messages from other machines; capability `remote_messages`. */
  remote_messages?: boolean;
}

export interface AdoptCommand {
  op: "adopt";
  session_id: string;
  from: string;
  /** Adopt only when both sessions have the same task line, else `different_task`. */
  same_task?: boolean;
}
