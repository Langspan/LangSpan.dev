
import type {
  Conflict,
  History,
  InterfaceNotice,
  Collision,
  CollisionList,
  LiveTrouble,
  Message,
  MessageStatus,
  Note,
  PolicyRow,
  PushReason,
  Recall,
  Recap,
  RecordedDecision,
  RefusalCount,
  Report,
  ShownMessage,
  StatusLine,
  Today,
  TrailView,
  UsageTotals,
} from "../records.ts";

export interface InterfaceObservedOutcome {
  type: "interface_observed";
  notice: InterfaceNotice;
}

/**
 * How many files of another worktree were added to the notice's `elsewhere`;
 * zero when every one was already listed or it is full.
 */
export interface InterfaceDependentsObservedOutcome {
  type: "interface_dependents_observed";
  notice_id: string;
  added: number;
}

export interface RememberedOutcome {
  type: "remembered";
  note: Note;
}

/** How many anchored notes an index pass moved to a new state. */
export interface NoteAnchorsObservedOutcome {
  type: "note_anchors_observed";
  changed: number;
}

export interface DecidedOutcome {
  type: "decided";
  decision: RecordedDecision;
}

export interface DecisionsOutcome {
  type: "decisions";
  decisions: RecordedDecision[];
}

export interface ForgottenOutcome {
  type: "forgotten";
  note_id: string;
  removed: boolean;
}

export interface MessageSentOutcome {
  type: "message_sent";
  message: Message;
  /** For a message to files or a name: the sessions that would receive it now. */
  now_concerned?: string[];
  /** For a message sent with `now`: whether it was pushed, and if not why; capability `push_messages`. */
  pushed?: boolean;
  reason?: PushReason;
}

/**
 * `acknowledged` is false when the message was not owed to the session:
 * already acknowledged, dropped, or never addressed to it.
 */
export interface MessageAcknowledgedOutcome {
  type: "message_acknowledged";
  message_id: string;
  acknowledged: boolean;
}

export interface MessageOutputConfirmedOutcome {
  type: "message_output_confirmed";
  session_id: string;
  confirmed: number;
}

export interface MessageShownOutcome {
  type: "message_shown";
  message: ShownMessage;
}

export interface MessageStatusOutcome {
  type: "message_status";
  status: MessageStatus;
}

/**
 * Sessions that were still owed it and now are not, and sessions that had
 * received it and will be told to disregard it.
 */
export interface MessageRetractedOutcome {
  type: "message_retracted";
  message_id: string;
  withdrawn_unread: string[];
  told_to_disregard: string[];
}

export interface RecapOutcome {
  type: "recap";
  recap: Recap;
}

export interface TrailsOutcome {
  type: "trails";
  workspace_id: string;
  trails: TrailView[];
  omitted?: number;
}

export interface RecallOutcome {
  type: "recall";
  recall: Recall;
}

export interface HistoryOutcome {
  type: "history";
  history: History;
}

export interface TodayOutcome {
  type: "today";
  today: Today;
}

export interface CollisionsOutcome {
  type: "collisions";
  workspace_id: string;
  list: CollisionList;
}

/** The collision as it now stands; one already closed is returned as it is and nothing is recorded. */
export interface CollisionResolvedOutcome {
  type: "collision_resolved";
  collision: Collision;
}

export interface GitTroubleOutcome {
  type: "git_trouble";
  live: LiveTrouble;
}

export interface ReportOutcome {
  type: "report";
  report: Report;
}

export interface CountOutcome {
  type: "count";
  count: RefusalCount;
}

export interface UsageOutcome {
  type: "usage";
  usage: UsageTotals;
}

export interface StatusLineOutcome {
  type: "status_line";
  line: StatusLine;
}

export interface RefusalRecordedOutcome {
  type: "refusal_recorded";
  session_id: string;
}

export interface PolicyOutcome {
  type: "policy";
  workspace_id: string;
  rows: PolicyRow[];
}

export interface HoldersOutcome {
  type: "holders";
  holders: Conflict[];
}

export interface WaitRecordedOutcome {
  type: "wait_recorded";
  session_id: string;
}

export interface UsageRecordedOutcome {
  type: "usage_recorded";
  session_id: string;
}

export interface StateSummaryOutcome {
  type: "state_summary";
  summary: {
    active: number;
    waiting: number;
    needs_human: number;
    total: number;
    settled: number;
    snoozed: number;
    collisions_avoided_today: number;
    shipped_today: number;
    broken_builds_today: number;
    usage_pct?: number;
  };
}
