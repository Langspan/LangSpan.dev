// Commands: intents, admissions and source versions; completions and
// observed operations, files, branches and Git state (`Command` in
// `crates/langspan-core/src/command.rs`, in its order).

import type {
  FileState,
  KeyReport,
  KeyedWrite,
  ObservedFile,
  PathRegions,
  SourceOrigin,
  ToolIdentity,
  ToolResult,
  WrittenLines,
} from "../values.ts";
import type { GitTroubleKind, GitVerb, IntentPart } from "../records.ts";

export interface IntentSetCommand {
  op: "intent_set";
  session_id: string;
  paths: string[];
  summary: string;
}

/** `intent_set` that also names contracts; capability `intent_contracts`. */
export interface IntentPlanCommand {
  op: "intent_plan";
  session_id: string;
  paths: string[];
  summary: string;
  /** Keys of 1 to 64 lowercase letters, digits, dots, underscores or hyphens; at most 8. */
  changes?: string[];
  reads?: string[];
  /** Typed parts, at most 8 (issue #33). */
  parts?: IntentPart[];
}

export interface IntentEndCommand {
  op: "intent_end";
  session_id: string;
}

/** Take the next number of the named counter `key`, above `after`. */
export interface ReserveCommand {
  op: "reserve";
  session_id: string;
  key: string;
  after?: number;
}

/** All-or-none admission of `paths`, relative to the workspace root. */
export interface AdmitCommand {
  op: "admit";
  session_id: string;
  paths: string[];
  ttl_ms: number;
}

/** An admission that also checks the versions the agent read; the daemon fills `base`. */
export interface AdmitExpectedCommand {
  op: "admit_expected";
  session_id: string;
  paths: string[];
  ttl_ms: number;
  expected: ObservedFile[];
  base?: ObservedFile[];
}

/** A hook's admission of one tool call, with its base, regions and overwrites. */
export interface AdmitToolCommand {
  op: "admit_tool";
  session_id: string;
  paths: string[];
  ttl_ms: number;
  operation: ToolIdentity;
  base?: ObservedFile[];
  regions?: PathRegions[];
  overwrites?: WrittenLines[];
  /** Paths whose entire contents the tool replaces. */
  whole_file?: string[];
  /** Per-key bases and kinds of change; capability `versioned_keys`. */
  keys?: KeyedWrite[];
  /** The names the written text calls; capability `interface_calls`. */
  called?: string[];
}

export interface ObserveSourceCommand {
  op: "observe_source";
  session_id: string;
  files: ObservedFile[];
  origin: SourceOrigin;
}

/** A completed write's changed keys and their hashes; capability `versioned_keys`. */
export interface ReportKeysCommand {
  op: "report_keys";
  session_id: string;
  keys: KeyReport[];
}

/** Ends the lease `lease_id`: the write it admitted is done. */
export interface CompleteCommand {
  op: "complete";
  session_id: string;
  lease_id: string;
}

export interface ObserveCommand {
  op: "observe";
  session_id: string;
  operation_id: string;
  source: string;
  tool: string;
  paths: string[];
  result: ToolResult;
  lease_id: string | null;
}

export interface ObserveToolCommand {
  op: "observe_tool";
  session_id: string;
  operation: ToolIdentity;
  paths: string[];
  result: ToolResult;
  lease_id: string | null;
}

export interface ObserveDiskCommand {
  op: "observe_disk";
  workspace_id: string;
  path: string;
  before: FileState | null;
  after: FileState;
  related_operation_ids: string[];
}

export interface ObserveBranchCommand {
  op: "observe_branch";
  workspace_id: string;
  branch_ref: string;
  head_oid: string | null;
  tree_oid: string | null;
}

export interface ObserveWorkspaceGitCommand {
  op: "observe_workspace_git";
  workspace_id: string;
  repository_id: string;
  branch_ref: string | null;
}

/** A hook found Git trouble in a finished shell command; capability `git_trouble`. */
export interface RecordGitTroubleCommand {
  op: "record_git_trouble";
  session_id: string;
  kind: GitTroubleKind;
  verb: GitVerb;
}
