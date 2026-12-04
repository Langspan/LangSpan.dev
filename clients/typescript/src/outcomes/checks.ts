// Outcomes: automatic checks; checks and test results; landings and
// landing turns (`Outcome` in `crates/langspan-core/src/outcome.rs`, in its
// order).

import type {
  AutoCheck,
  CheckRecord,
  CheckView,
  FlakyTest,
  Landing,
  ListedExample,
  QueuedLanding,
  Turn,
  Swarm,
  WakeWorkspace,
} from "../records.ts";
import type { LedgerTask } from "../values.ts";

export interface AutoCheckOutcome {
  type: "auto_check";
  check: AutoCheck;
}

export interface AutoCheckDisabledOutcome {
  type: "auto_check_disabled";
  workspace_id: string;
}

export interface TaskLedgerOutcome {
  type: "task_ledger";
  tasks: LedgerTask[];
  next?: string;
}

export interface SwarmOutcome {
  type: "swarm";
  swarm: Swarm;
}

/** Wake in the workspace after a wake command (ADR 0049). */
export interface WakeOutcome {
  type: "wake";
  workspace_id: string;
  wake: WakeWorkspace;
}

export interface CheckRecordedOutcome {
  type: "check_recorded";
  check: CheckRecord;
}

export interface ChecksOutcome {
  type: "checks";
  checks: CheckView[];
}

/** Known-flaky tests, newest flip first; `more` when some were left out. */
export interface FlakyTestsOutcome {
  type: "flaky_tests";
  workspace_id: string;
  tests: FlakyTest[];
  more?: boolean;
}

/** `forgotten` is false when nothing was learned about the test. */
export interface FlakyTestForgottenOutcome {
  type: "flaky_test_forgotten";
  workspace_id: string;
  test: string;
  forgotten: boolean;
}

/** The workspace's worked examples, newest first. */
export interface ExamplesOutcome {
  type: "examples";
  workspace_id: string;
  examples: ListedExample[];
}

/** `retired` is false when no kept example has that ID. */
export interface ExampleRetiredOutcome {
  type: "example_retired";
  workspace_id: string;
  example_id: string;
  retired: boolean;
}

/** `shown` is false when the example is gone or was offered before. */
export interface ExampleShownOutcome {
  type: "example_shown";
  session_id: string;
  example_id: string;
  shown: boolean;
}

/**
 * `ready` only when a passing check of that name exists for exactly the tree
 * asked about. `reason` says what is missing otherwise.
 */
export interface ReadinessOutcome {
  type: "readiness";
  ready: boolean;
  reason: string;
  check: CheckRecord | null;
}

export interface LandedOutcome {
  type: "landed";
  landing: Landing;
}

/** The caller holds the turn. */
export interface TurnOutcome {
  type: "turn";
  turn: Turn;
}

/**
 * Another landing holds the turn; nothing was taken. `held_ms` is how long
 * it has held it.
 */
export interface TurnBusyOutcome {
  type: "turn_busy";
  holder: Turn;
  held_ms: number;
}

/**
 * The caller is waiting for the turn, at `position` (1 is next). `waiting`
 * is the whole line, first first.
 */
export interface TurnWaitingOutcome {
  type: "turn_waiting";
  position: number;
  holder: Turn | null;
  held_ms: number | null;
  waiting: QueuedLanding[];
}

/**
 * The caller neither has the turn nor is waiting for it: the queue is full,
 * or the caller did not ask to wait and others are in line.
 */
export interface TurnUnavailableOutcome {
  type: "turn_unavailable";
  holder: Turn | null;
  held_ms: number | null;
  waiting: QueuedLanding[];
  queue_full: boolean;
}

/** Who holds a target's push turn and who waits for it, first first. */
export interface TurnQueueOutcome {
  type: "turn_queue";
  holder: Turn | null;
  held_ms: number | null;
  waiting: QueuedLanding[];
}

/** `left` is false when the landing was not waiting. */
export interface TurnQueueLeftOutcome {
  type: "turn_queue_left";
  ticket: string;
  left: boolean;
}

/**
 * `released` is false when the turn was not held by `turn_id`: it had
 * already ended.
 */
export interface TurnReleasedOutcome {
  type: "turn_released";
  turn_id: string;
  released: boolean;
}
