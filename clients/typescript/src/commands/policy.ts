// Commands: refusals, the conflict policy and waits (`CommandWire` in
// `crates/langspan-core/src/command.rs`, in its order).

import type {
  HeldRename,
  ObservedFile,
  PathRegions,
  Policy,
  PolicyCase,
  RefusalKind,
  WaitResult,
} from "../values.ts";
import type { TokenCounts } from "../records.ts";

/** A refusal the hook decided itself, such as a held commit. */
export interface RecordRefusalCommand {
  op: "record_refusal";
  session_id: string;
  kind: RefusalKind;
  paths: string[];
  peer_session_id?: string;
  /** The names a `rename_held` refusal held; absent for other kinds. */
  renamed?: HeldRename[];
}

/** Read-only: the policy table in effect for a workspace. */
export interface PolicyCommand {
  op: "policy";
  workspace_id: string;
}

/** The owner sets the policy for a case; fixed cases are refused. */
export interface SetPolicyCommand {
  op: "set_policy";
  workspace_id: string;
  case: PolicyCase;
  policy: Policy;
  wait_ms?: number;
}

/** Read-only: the current holders an admission of `paths` would meet. */
export interface HoldersCommand {
  op: "holders";
  session_id: string;
  paths: string[];
  base?: ObservedFile[];
  regions?: PathRegions[];
}

/** A hook's wait for a current holder and how it ended. */
export interface RecordWaitCommand {
  op: "record_wait";
  session_id: string;
  paths: string[];
  holder_session_id?: string;
  waited_ms: number;
  result: WaitResult;
  changed?: ObservedFile[];
  input_digest?: string;
}

/** One turn's token counts from the host's transcript; capability `usage`. */
export interface RecordUsageCommand {
  op: "record_usage";
  session_id: string;
  model?: string | null;
  tokens: TokenCounts;
}
