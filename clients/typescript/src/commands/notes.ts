// Commands: interface changes and notes; messages (`Command` in
// `crates/langspan-core/src/command.rs`, in its order).

import type { InterfaceChange, ToSymbol } from "../values.ts";

export interface ObserveInterfaceCommand {
  op: "observe_interface";
  workspace_id: string;
  path: string;
  changes: InterfaceChange[];
  dependents: string[];
}

/** Internal to the daemon's scan. */
export interface ObserveInterfaceDependentsCommand {
  op: "observe_interface_dependents";
  notice_workspace_id: string;
  notice_id: string;
  workspace_id: string;
  paths: string[];
}

/** Keep a note; `symbol` anchors it to one indexed definition. */
export interface RememberCommand {
  op: "remember";
  workspace_id: string;
  author: string | null;
  text: string;
  paths: string[];
  symbol?: string;
  tags?: string[];
}

export interface ObserveNoteAnchorsCommand {
  op: "observe_note_anchors";
  workspace_id: string;
}

export interface ForgetCommand {
  op: "forget";
  workspace_id: string;
  note_id: string;
}

/** A standing decision: lines of the named files that must stay or must not come back. */
export interface DecideCommand {
  op: "decide";
  workspace_id: string;
  author: string | null;
  text: string;
  paths: string[];
  keep?: string[];
  avoid?: string[];
}

/** Read-only: the workspace's standing decisions, newest first. */
export interface DecisionsCommand {
  op: "decisions";
  workspace_id: string;
}

/** One line to a session (`to`), or to every other one; `from` null is the owner. */
export interface SendMessageCommand {
  op: "send_message";
  workspace_id: string;
  from: string | null;
  to: string | null;
  text: string;
  paths: string[];
  /** Tell each session concerned with one of these files at its briefings; capability `message_paths`. */
  to_paths?: string[];
  /** Tell the sessions working on a name; the coordinator fills `files` from its index. Capability `message_paths`. */
  to_symbol?: ToSymbol;
  /** Publish it to the sessions on other machines too; capability `remote_messages`. */
  remote?: boolean;
  /** Where `from` came from: `shell_hook`, `given` or `mcp`; capability `sender_source`. */
  sender_source?: string;
  /** Push it into the recipient's running session at once; needs `to`. Capability `push_messages`. */
  now?: boolean;
}

export interface AckMessageCommand {
  op: "ack_message";
  session_id: string;
  message_id: string;
  /** The session's `langspan mcp` process pushed it; capability `push_messages`. */
  pushed?: boolean;
}

/** Confirm the messages written to the host from a delivering brief. Capability `output_receipts`. */
export interface ConfirmMessageOutputCommand {
  op: "confirm_message_output";
  session_id: string;
  brief_id: string;
  message_ids: string[];
  inflight_keys?: string[];
}

/** Read-only: one message as it was sent. */
export interface ShowMessageCommand {
  op: "show_message";
  workspace_id: string;
  message_id: string;
}

/** Read-only: who was given a sent message. */
export interface MessageStatusCommand {
  op: "message_status";
  workspace_id: string;
  from?: string;
  message_id?: string;
}

/** Leave one line for the next other session of this session's workspace. */
export interface HandoffCommand {
  op: "handoff";
  session_id: string;
  text: string;
  paths: string[];
}

/** Withdraw a message; `message_id` null is the newest one `from` sent. */
export interface RetractMessageCommand {
  op: "retract_message";
  workspace_id: string;
  from: string | null;
  message_id: string | null;
}
