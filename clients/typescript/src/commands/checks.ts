// Commands: checks and test results; landings and landing turns
// (`CommandWire` in `crates/langspan-core/src/command.rs`, in its order).

import type {
  CheckReport,
  CheckResult,
  LandingAttempt,
  LeftQueue,
  Rewritten,
  SymbolFindings,
  TestResults,
  TurnQueueing,
  WiderCheck,
} from "../values.ts";
import type { WakeSetting, WakeStep } from "../records.ts";

export interface RecordCheckCommand {
  op: "record_check";
  workspace_id: string;
  name: string;
  command: string;
  tree_oid: string;
  head_oid: string | null;
  inputs: string[];
  result: CheckResult;
  duration_ms: number;
  report?: CheckReport;
  tests?: TestResults;
  rerun?: TestResults;
  writes_before?: number;
  command_id?: string;
  symbol_findings?: SymbolFindings;
}

/** Read-only: the tests known to flip on unchanged code. */
export interface FlakyTestsCommand {
  op: "flaky_tests";
  workspace_id: string;
  name?: string;
}

export interface ForgetFlakyTestCommand {
  op: "forget_flaky_test";
  workspace_id: string;
  name?: string;
  test: string;
}

/** Read-only: the workspace's worked examples (roadmap C11). */
export interface ExamplesCommand {
  op: "examples";
  workspace_id: string;
  session_id?: string;
}

/** Retire a worked example: it is offered no more. */
export interface RetireExampleCommand {
  op: "retire_example";
  workspace_id: string;
  example_id: string;
}

/** The session's briefing offered it the worked example. */
export interface ShowExampleCommand {
  op: "show_example";
  session_id: string;
  example_id: string;
}

/** Run `argv` automatically after a session's writes, as check `name`. */
export interface AutoCheckEnableCommand {
  op: "auto_check_enable";
  workspace_id: string;
  name: string;
  argv: string[];
  timeout_s: number;
  on_interface_change?: WiderCheck;
}

export interface AutoCheckDisableCommand {
  op: "auto_check_disable";
  workspace_id: string;
}

/** Start the host headless for an owner message nobody took (ADR 0049). */
export interface WakeEnableCommand {
  op: "wake_enable";
  workspace_id: string;
  setting: WakeSetting;
}

export interface WakeDisableCommand {
  op: "wake_disable";
  workspace_id: string;
}

/** The coordinator's wake worker reporting one step of a wake. */
export interface ObserveWakeCommand {
  op: "observe_wake";
  workspace_id: string;
  wake_id: string;
  step: WakeStep;
}

/** A starting session names the wake that started its host. */
export interface WakeAttachCommand {
  op: "wake_attach";
  session_id: string;
  wake_id: string;
}

/** A woken session's final reply: what its wake answers the owner. */
export interface WakeAnswerCommand {
  op: "wake_answer";
  session_id: string;
  text: string;
}

/** Read-only: every check record and whether it applies to `tree_oid`. */
export interface CheckStatusCommand {
  op: "check_status";
  workspace_id: string;
  tree_oid: string | null;
}

/** Read-only: may `tree_oid` be landed on the strength of check `name`? */
export interface LandingReadinessCommand {
  op: "landing_readiness";
  workspace_id: string;
  name: string;
  tree_oid: string;
}

export interface RecordLandingCommand {
  op: "record_landing";
  workspace_id: string;
  onto: string;
  commit_oid: string;
  tree_oid: string;
  inputs: string[];
  check_id: string;
  rebased?: Rewritten[];
  adapted?: string[];
}

/** Take the push turn for `onto`, or with `queue` wait in line for it. */
export interface TakeTurnCommand {
  op: "take_turn";
  workspace_id: string;
  onto: string;
  session_id: string | null;
  ttl_ms: number;
  turn_id?: string;
  queue?: TurnQueueing;
}

export interface ReleaseTurnCommand {
  op: "release_turn";
  workspace_id: string;
  onto: string;
  turn_id: string;
  attempts: LandingAttempt[];
}

export interface LeaveTurnQueueCommand {
  op: "leave_turn_queue";
  workspace_id: string;
  onto: string;
  ticket: string;
  reason: LeftQueue;
}

/** Read-only: who holds `onto`'s push turn and who waits for it. */
export interface TurnQueueCommand {
  op: "turn_queue";
  workspace_id: string;
  onto: string;
}
