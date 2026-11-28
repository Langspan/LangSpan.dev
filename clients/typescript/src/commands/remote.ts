// Commands: remote publication (`CommandWire` in
// `crates/langspan-core/src/command.rs`, in its order).

import type { Publication } from "../values.ts";

export interface RemoteEnableCommand {
  op: "remote_enable";
  workspace_id: string;
  remote: string;
  participant: string;
  name: string;
  share_task: boolean;
  publish_as_branch?: boolean;
  /** Messages sent with `remote` leave the machine (ADR 0041). */
  share_messages?: boolean;
}

export interface RemoteDisableCommand {
  op: "remote_disable";
  workspace_id: string;
}

/** Read-only: what this workspace would publish next. */
export interface RemoteOutboxCommand {
  op: "remote_outbox";
  workspace_id: string;
}

/** The publication was pushed; `payload` is the exact `state.json` pushed. */
export interface RemotePublishedCommand {
  op: "remote_published";
  workspace_id: string;
  sequence: number;
  signature: string;
  payload?: string;
  published_at_ms?: number;
  as_branch?: boolean;
}

/** Read-only: the latest publications that left, newest first. */
export interface RemoteSentCommand {
  op: "remote_sent";
  workspace_id: string;
  limit: number;
}

export interface ObserveRemoteCommand {
  op: "observe_remote";
  workspace_id: string;
  publication: Publication;
}

/** The teammate's ref is gone from the remote. */
export interface ForgetRemoteCommand {
  op: "forget_remote";
  workspace_id: string;
  participant: string;
}

export interface RemoteWithdrawnCommand {
  op: "remote_withdrawn";
  workspace_id: string;
}
