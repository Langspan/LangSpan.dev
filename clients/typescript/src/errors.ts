// The coordinator's error codes and the two errors the client throws.

/**
 * Every error code this coordinator build writes, sorted by name. The list
 * is `ErrorCode` in `crates/langspan-core/src/error_code.rs`; the tests pin
 * it to `crates/langspan-core/tests/golden/error_codes.txt`, which that
 * crate's own test pins to the enum. The usage guide's "Error codes" table
 * says what each one means.
 */
export const ERROR_CODES = [
  "adoption_chain",
  "adoption_changed",
  "already_adopted",
  "already_published",
  "already_retracted",
  "coordination_unavailable",
  "different_repository",
  "different_task",
  "event_too_large",
  "host_not_offered",
  "index_export_failed",
  "index_import_refused",
  "index_unavailable",
  "internal",
  "invalid_adoption",
  "invalid_alert",
  "invalid_away",
  "invalid_base",
  "invalid_batch",
  "invalid_branch_oids",
  "invalid_branch_ref",
  "invalid_calls",
  "invalid_check",
  "invalid_check_report",
  "invalid_checkout",
  "invalid_command",
  "invalid_conflict_table",
  "invalid_content_digest",
  "invalid_coverage",
  "invalid_cursor",
  "invalid_deadline",
  "invalid_digest",
  "invalid_event",
  "invalid_failure",
  "invalid_frame",
  "invalid_git_oid",
  "invalid_graph_context",
  "invalid_hosts",
  "invalid_id",
  "invalid_input_digest",
  "invalid_key",
  "invalid_landing",
  "invalid_left",
  "invalid_limit",
  "invalid_line_digests",
  "invalid_lines",
  "invalid_message",
  "invalid_move",
  "invalid_name",
  "invalid_note",
  "invalid_notice",
  "invalid_number",
  "invalid_overwrites",
  "invalid_participant",
  "invalid_path",
  "invalid_paths",
  "invalid_payload",
  "invalid_policy",
  "invalid_presence",
  "invalid_process_identity",
  "invalid_publication",
  "invalid_query",
  "invalid_reason",
  "invalid_refusal",
  "invalid_regions",
  "invalid_remote",
  "invalid_request",
  "invalid_request_id",
  "invalid_retention",
  "invalid_root",
  "invalid_sequence",
  "invalid_session",
  "invalid_subscription",
  "invalid_summary",
  "invalid_swarm",
  "invalid_symbol",
  "invalid_symbols",
  "invalid_tag",
  "invalid_task",
  "invalid_test_name",
  "invalid_test_results",
  "invalid_told",
  "invalid_ttl",
  "invalid_turn",
  "invalid_wait",
  "invalid_wake",
  "invalid_window",
  "invalid_workspace_verification",
  "lease_expired",
  "lease_id_reused",
  "lease_not_active",
  "lease_not_found",
  "message_not_kept",
  "message_secret_shape",
  "no_current_evidence",
  "not_checkout_top",
  "not_holder",
  "not_queued",
  "not_sender",
  "not_swarm_lead",
  "not_swarm_member",
  "old_root_exists",
  "old_root_missing",
  "other_workspace",
  "own_publication",
  "owner_grant_off",
  "policy_fixed",
  "presence_off",
  "process_identity_mismatch",
  "read_timeout",
  "receipt_unreadable",
  "recipient_not_found",
  "remote_messages_full",
  "remote_messages_off",
  "remote_messages_quota",
  "remote_messages_unsupported",
  "remote_not_enabled",
  "remote_sharing_on",
  "report_busy",
  "report_unavailable",
  "request_id_conflict",
  "response_too_large",
  "root_derived_id",
  "scope_unknown",
  "secret_in_command",
  "secret_in_test_name",
  "sender_not_in_workspace",
  "session_conflict",
  "session_ended",
  "session_live",
  "session_not_found",
  "session_replaced",
  "snapshot_mismatch",
  "stale_lease",
  "stale_liveness_observation",
  "stale_session",
  "status_part",
  "storage_error",
  "storage_operation",
  "subscriptions_full",
  "symbol_ambiguous",
  "symbol_not_found",
  "too_many_attempts",
  "too_many_inputs",
  "too_many_keys",
  "too_many_paths",
  "too_many_related_operations",
  "too_many_verified_overlaps",
  "turn_lost",
  "unknown_message",
  "unknown_notice",
  "unknown_session",
  "unknown_wake",
  "unknown_workspace",
  "unsupported_version",
  "wake_not_due",
  "workspace_busy",
  "workspace_changed",
  "workspace_conflict",
  "workspace_in_use",
  "workspace_not_found",
] as const;

/** A code of `ERROR_CODES`. */
export type ErrorCode = (typeof ERROR_CODES)[number];

/**
 * The coordinator refused the request. `code` is one of `ERROR_CODES`
 * unless a newer coordinator sent one this client doesn't know yet, so it
 * also admits any other string; `isKnownCode` tells them apart.
 */
export class CoordinatorError extends Error {
  readonly code: ErrorCode | (string & {});
  readonly requestId: string;
  constructor(code: string, message: string, requestId: string) {
    super(`${code}: ${message}`);
    this.name = "CoordinatorError";
    this.code = code;
    this.requestId = requestId;
  }
}

const known: ReadonlySet<string> = new Set(ERROR_CODES);

/** Whether `code` is one of this client's `ERROR_CODES`. */
export function isKnownCode(code: string): code is ErrorCode {
  return known.has(code);
}

/**
 * The coordinator could not be reached, or its answer was not a frame of
 * this protocol. A request may still have been recorded: retry with the
 * same request ID, never a new one. `requestId` is that ID when the error
 * belongs to a request: pass it as `SendOptions.requestId`.
 */
export class TransportError extends Error {
  readonly requestId: string | undefined;
  constructor(message: string, options?: { cause?: unknown; requestId?: string }) {
    super(message, options?.cause === undefined ? undefined : { cause: options.cause });
    this.name = "TransportError";
    this.requestId = options?.requestId;
  }
}
