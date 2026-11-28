// Outcomes: workspaces and sessions; prompts, presence and a session's
// turns (`Outcome` in `crates/langspan-core/src/outcome.rs`, in its order).

import type {
  Adoption,
  ContextUse,
  PresenceSetting,
  Session,
  SessionLiveness,
  Workspace,
  WorkspaceEnding,
  WorkspaceKept,
  WorkspaceSummary,
} from "../records.ts";

export interface WorkspaceOutcome {
  type: "workspace";
  workspace: Workspace;
}

export interface WorkspacesOutcome {
  type: "workspaces";
  workspaces: WorkspaceSummary[];
  next?: string;
}

export interface WorkspaceMovedOutcome {
  type: "workspace_moved";
  workspace: Workspace;
  from_root: string;
  kept: WorkspaceKept;
}

/** `applied` is false for a dry run: nothing ended. */
export interface WorkspaceRemovalOutcome {
  type: "workspace_removal";
  workspace_id: string;
  applied: boolean;
  ending: WorkspaceEnding;
}

export interface SessionOutcome {
  type: "session";
  session: Session;
}

export interface SessionLivenessOutcome {
  type: "session_liveness";
  liveness: SessionLiveness;
}

/**
 * The session's last recorded hook run, this one or one less than
 * `SESSION_SEEN_INTERVAL_MS` earlier.
 */
export interface SessionSeenOutcome {
  type: "session_seen";
  session_id: string;
  last_hook_ms: number;
}

/** What the session's hooks have added to its context so far. */
export interface ContextRecordedOutcome {
  type: "context_recorded";
  session_id: string;
  context: ContextUse;
}

/**
 * How many of the named items the session had been told and now has not;
 * zero when none was, and nothing is recorded.
 */
export interface ToldForgottenOutcome {
  type: "told_forgotten";
  session_id: string;
  forgotten: number;
}

/**
 * How many of the named items the hook placed are told now; zero when all
 * were already, and nothing is recorded (issue #531).
 */
export interface ToldConfirmedOutcome {
  type: "told_confirmed";
  session_id: string;
  confirmed: number;
}

export interface SessionPromptedOutcome {
  type: "session_prompted";
  session_id: string;
  shared_lines?: number;
}

export interface PromptTargetsOutcome {
  type: "prompt_targets";
  session_id: string;
  paths: string[];
}

export interface PresenceObservedOutcome {
  type: "presence_observed";
  session_id: string;
  paths: number;
}

export interface PresenceOutcome {
  type: "presence";
  session_id: string;
  setting: PresenceSetting;
}

export interface SessionEndedOutcome {
  type: "session_ended";
  session_id: string;
}

/**
 * `recorded` is false when this session had already adopted `from`: nothing
 * new was recorded, and the adapter may finish crediting the lines. `root`
 * is the workspace's, whose line journal holds them. `live` names `from`'s
 * subagents that have not ended: their lines (and their own subagents') stay
 * theirs. `earlier` names the sessions whose adoptions lead to `from`: an
 * adopter that ended before its lines were credited left them there, and
 * they are credited too. `kept` names subagents of `from` (or of an
 * `earlier` session) that another session adopted: their lines (and their
 * own subagents') are that session's to credit, so they stay where they are.
 */
export interface AdoptedOutcome {
  type: "adopted";
  adoption: Adoption;
  root: string;
  recorded: boolean;
  live?: string[];
  earlier?: string[];
  kept?: string[];
}

export interface SessionStoppedOutcome {
  type: "session_stopped";
  session_id: string;
  released: string[];
  wrote?: boolean;
}

export interface ToolBatchObservedOutcome {
  type: "tool_batch_observed";
  session_id: string;
  calls: number;
  wrote?: boolean;
}
