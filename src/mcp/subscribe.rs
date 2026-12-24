//! Resource subscriptions: `notifications/resources/updated` for an activity
//! resource while events arrive, at most once every `UPDATE_EVERY` (issue #59).
//!
//! A notification carries only the URI. The client reads the resource again
//! when it wants the content, so a subscription delivers and acknowledges
//! nothing.

use std::time::Duration;

use langspan_core::{Command, Outcome};
use rmcp::model::ResourceUpdatedNotificationParam;

use super::McpAdapter;
use crate::process::bounded::wait_for_deadline_async;

/// The shortest time between two updates for one resource.
pub(super) const UPDATE_EVERY: Duration = Duration::from_secs(5);

impl McpAdapter {
    /// The sequence number of the newest event, 0 for none: gallop to a
    /// number with no event after it, then halve. The daemon has no query
    /// for it, and the answer is a few small reads, not a pass over the log.
    pub(super) async fn head_seq(&self) -> Result<u64, serde_json::Value> {
        // Invariant: an event exists after `low` (or `low` is 0), and none
        // exists after `high`.
        let (mut low, mut high) = (0_u64, 1_u64);
        while self.has_events_after(high).await? {
            low = high;
            high = high.saturating_mul(2);
        }
        while high - low > 1 {
            let middle = low + (high - low) / 2;
            if self.has_events_after(middle).await? {
                low = middle;
            } else {
                high = middle;
            }
        }
        Ok(if self.has_events_after(low).await? {
            high
        } else {
            low
        })
    }

    async fn has_events_after(&self, after: u64) -> Result<bool, serde_json::Value> {
        let command = Command::Events { after, limit: 1 };
        match self.ask("mcp-activity".into(), command).await?.outcome {
            Outcome::Events { events } => Ok(!events.is_empty()),
            other => Err(super::unexpected_activity(&other)),
        }
    }

    /// Tell `peer` that `uri` was updated, once per `UPDATE_EVERY` at most,
    /// while events arrive and the client stays subscribed.
    pub(super) async fn notify_while_subscribed(
        self,
        uri: String,
        peer: rmcp::Peer<rmcp::RoleServer>,
    ) {
        let every =
            crate::text::test_setting::at_most("LANGSPAN_TEST_ACTIVITY_EVERY_MS", UPDATE_EVERY);
        let mut seen = self.head_seq().await.unwrap_or(0);
        loop {
            wait_for_deadline_async(tokio::time::Instant::now() + every).await;
            if !self.subscribed.lock().is_ok_and(|s| s.contains(&uri)) {
                return;
            }
            let Ok(head) = self.head_seq().await else {
                continue;
            };
            if head != seen {
                seen = head;
                if peer
                    .notify_resource_updated(ResourceUpdatedNotificationParam::new(uri.clone()))
                    .await
                    .is_err()
                {
                    return;
                }
            }
        }
    }
}

#[test]
fn a_client_is_told_at_most_every_five_seconds() {
    assert_eq!(UPDATE_EVERY, Duration::from_secs(5));
}
