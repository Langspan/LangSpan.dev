// Commands: scans, checkouts, uncoordinated changes and hosts
// (`Command` in `crates/langspan-core/src/command.rs`, in its order).
// Most are sent by the daemon's own scan and hooks.

import type { ObservedFile, ScanCoverage } from "../values.ts";

/** The observer's latest attempt: `failure` null for a completed scan. */
export interface ObserveScanCommand {
  op: "observe_scan";
  workspace_id: string;
  failure: string | null;
  coverage?: ScanCoverage;
}

export interface ObserveCheckoutCommand {
  op: "observe_checkout";
  workspace_id: string;
  from_branch: string | null;
  to_branch: string | null;
  from_head: string | null;
  to_head: string | null;
  files: number;
}

/** A session's shell command ran a Git operation that changed its checkout. */
export interface ObserveCheckoutRunCommand {
  op: "observe_checkout_run";
  session_id: string;
  command?: string;
  to_branch: string | null;
  to_head: string | null;
  ran_ms: number;
  finished_ago_ms?: number;
  finished_clock_ms?: number;
  files_unchanged?: boolean;
}

export interface ObserveUncoordinatedCommand {
  op: "observe_uncoordinated";
  workspace_id: string;
  files: ObservedFile[];
  scanned_from_ms?: number;
}

/** Every host present now with no LangSpan install covering it. */
export interface ObserveHostsCommand {
  op: "observe_hosts";
  not_installed: string[];
}
