//! Zero-network in-process relay mode (single-user bus).
//!
//! `InternalRelay` is backed by the same `LocalRelayHub` policy engine as the
//! networked modes, so allowlist enforcement, roles, and validation behave
//! identically. Routed envelopes are published to a `tokio::sync::broadcast`
//! channel for observers and to an `mpsc` inbox for the local identity.

use crate::protocol::{
    Envelope, JoinPolicy, LocalRelayHub, RelayError, RelayMessage, RelayStatusSnapshot, Role,
    PROTOCOL_VERSION,
};
use std::sync::{Arc, Mutex, MutexGuard};
use tokio::sync::{broadcast, mpsc};

const EVENT_CHANNEL_CAPACITY: usize = 256;

struct InternalRelayInner {
    hub: Mutex<LocalRelayHub>,
    local_identity: String,
    events: broadcast::Sender<Envelope>,
    inbox_tx: mpsc::UnboundedSender<Envelope>,
    inbox: tokio::sync::Mutex<mpsc::UnboundedReceiver<Envelope>>,
}

/// Cloneable handle to an in-process single-user relay bus.
#[derive(Clone)]
pub struct InternalRelay {
    inner: Arc<InternalRelayInner>,
}

impl InternalRelay {
    /// Create an internal relay with a random local join code and the local
    /// identity registered as `Role::Main`.
    pub fn new(local_identity: impl Into<String>) -> Self {
        Self::with_hub(
            LocalRelayHub::with_random_code("internal-relay", JoinPolicy::Open, 16),
            local_identity,
        )
    }

    /// Create an internal relay around an existing hub. The local identity is
    /// always seated as a member (internal mode is the single-user host path).
    pub fn with_hub(mut hub: LocalRelayHub, local_identity: impl Into<String>) -> Self {
        let local_identity = local_identity.into();
        if !hub.is_member(&local_identity) {
            let _ = hub.seat_takeover(&local_identity, Role::Main);
        }
        let (events, _) = broadcast::channel(EVENT_CHANNEL_CAPACITY);
        let (inbox_tx, inbox_rx) = mpsc::unbounded_channel();
        Self {
            inner: Arc::new(InternalRelayInner {
                hub: Mutex::new(hub),
                local_identity,
                events,
                inbox_tx,
                inbox: tokio::sync::Mutex::new(inbox_rx),
            }),
        }
    }

    pub fn local_identity(&self) -> &str {
        &self.inner.local_identity
    }

    pub fn join_code(&self) -> String {
        lock_hub(&self.inner.hub).join_code().to_owned()
    }

    pub fn status_snapshot(&self) -> RelayStatusSnapshot {
        lock_hub(&self.inner.hub).status_snapshot()
    }

    pub fn member_count(&self) -> usize {
        lock_hub(&self.inner.hub).member_count()
    }

    pub fn hub_guard(&self) -> MutexGuard<'_, LocalRelayHub> {
        lock_hub(&self.inner.hub)
    }

    /// Subscribe to every envelope produced by the relay (routed messages and
    /// direct replies).
    pub fn subscribe(&self) -> broadcast::Receiver<Envelope> {
        self.inner.events.subscribe()
    }

    /// Await the next envelope addressed to the local identity.
    pub async fn recv(&self) -> Option<Envelope> {
        self.inner.inbox.lock().await.recv().await
    }

    /// Non-blocking local inbox drain helper for synchronous callers.
    pub fn try_recv(&self) -> Option<Envelope> {
        let mut inbox = self.inner.inbox.try_lock().ok()?;
        inbox.try_recv().ok()
    }

    /// Send an envelope through the hub. All outputs are published to the bus
    /// and returned to the caller.
    pub fn send(&self, envelope: Envelope) -> Vec<Envelope> {
        let outputs = {
            let mut hub = lock_hub(&self.inner.hub);
            hub.handle(envelope)
        };
        self.publish_outputs(outputs)
    }

    /// Alias for [`InternalRelay::send`].
    pub fn handle(&self, envelope: Envelope) -> Vec<Envelope> {
        self.send(envelope)
    }

    /// Register an identity on the in-process bus using the relay join code.
    pub fn register(&self, identity: &str, role: Role) -> Vec<Envelope> {
        let join_code = self.join_code();
        self.send(Envelope {
            protocol_version: PROTOCOL_VERSION,
            from: identity.to_owned(),
            to: None,
            message: RelayMessage::Register {
                identity: identity.to_owned(),
                role,
                join_code,
            },
        })
    }

    pub fn approve(&self, request_id: &str) -> Result<Vec<Envelope>, RelayError> {
        let outputs = {
            let mut hub = lock_hub(&self.inner.hub);
            hub.approve(request_id)?
        };
        Ok(self.publish_outputs(outputs))
    }

    pub fn trust_pending(&self, request_id: &str) -> Result<Vec<Envelope>, RelayError> {
        let outputs = {
            let mut hub = lock_hub(&self.inner.hub);
            hub.trust_pending(request_id)?
        };
        Ok(self.publish_outputs(outputs))
    }

    pub fn deny(&self, request_id: &str) -> Result<Vec<Envelope>, RelayError> {
        let outputs = {
            let mut hub = lock_hub(&self.inner.hub);
            hub.deny(request_id)?
        };
        Ok(self.publish_outputs(outputs))
    }

    pub fn rotate_join_code(&self) -> String {
        lock_hub(&self.inner.hub).rotate_join_code()
    }

    pub fn set_policy(&self, policy: JoinPolicy) {
        lock_hub(&self.inner.hub).set_policy(policy);
    }

    pub fn ban_identity(&self, identity: &str) {
        lock_hub(&self.inner.hub).ban_identity(identity);
    }

    pub fn unban_identity(&self, identity: &str) {
        lock_hub(&self.inner.hub).unban_identity(identity);
    }

    pub fn kick_identity(&self, identity: &str) -> bool {
        lock_hub(&self.inner.hub).kick_identity(identity)
    }

    fn publish_outputs(&self, outputs: Vec<Envelope>) -> Vec<Envelope> {
        for envelope in &outputs {
            let _ = self.inner.events.send(envelope.clone());
            if envelope.to.as_deref() == Some(self.inner.local_identity.as_str()) {
                let _ = self.inner.inbox_tx.send(envelope.clone());
            }
        }
        outputs
    }
}

fn lock_hub(mutex: &Mutex<LocalRelayHub>) -> MutexGuard<'_, LocalRelayHub> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn envelope(from: &str, to: Option<&str>, message: RelayMessage) -> Envelope {
        Envelope {
            protocol_version: PROTOCOL_VERSION,
            from: from.to_owned(),
            to: to.map(str::to_owned),
            message,
        }
    }

    #[tokio::test]
    async fn single_user_routing_and_allowlist() {
        let relay = InternalRelay::new("local");
        assert_eq!(relay.local_identity(), "local");
        assert_eq!(relay.member_count(), 1);
        assert!(matches!(
            relay.status_snapshot().members[0].role,
            Role::Main
        ));

        let registered = relay.register("alt1", Role::Alt);
        assert!(matches!(
            registered[0].message,
            RelayMessage::Registered { .. }
        ));
        assert_eq!(relay.member_count(), 2);

        let mut events = relay.subscribe();

        // Direct reply is delivered to the local inbox and broadcast bus.
        let replies = relay.send(envelope(
            "local",
            None,
            RelayMessage::Heartbeat {
                field: Some("clover".to_owned()),
            },
        ));
        assert!(matches!(
            replies[0].message,
            RelayMessage::Ack { ref request_id } if request_id == "heartbeat"
        ));
        let inbox = tokio::time::timeout(std::time::Duration::from_secs(1), relay.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(inbox.message, replies[0].message);
        let bus_event = events.recv().await.unwrap();
        assert_eq!(bus_event.message, replies[0].message);

        // Targeted command to a peer routes onto the bus and not the local inbox.
        let routed = relay.send(envelope(
            "local",
            Some("alt1"),
            RelayMessage::Command {
                action: "pause".to_owned(),
            },
        ));
        assert_eq!(routed.len(), 1);
        assert_eq!(routed[0].to.as_deref(), Some("alt1"));
        let event = events.recv().await.unwrap();
        assert_eq!(event.to.as_deref(), Some("alt1"));
        assert!(relay.try_recv().is_none());

        // Peer broadcast reaches the local identity.
        let broadcast = relay.send(envelope(
            "alt1",
            None,
            RelayMessage::FieldRedirect {
                field: "dandelion".to_owned(),
                reason: "booster".to_owned(),
            },
        ));
        assert_eq!(broadcast.len(), 1);
        assert_eq!(broadcast[0].to.as_deref(), Some("local"));
        let local_msg = tokio::time::timeout(std::time::Duration::from_secs(1), relay.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(
            local_msg.message,
            RelayMessage::FieldRedirect { .. }
        ));

        // Bad command is rejected before routing.
        let rejected = relay.send(envelope(
            "local",
            None,
            RelayMessage::Command {
                action: "exec".to_owned(),
            },
        ));
        assert!(matches!(
            rejected[0].message,
            RelayMessage::Error { ref code, .. } if code == "invalid_action"
        ));

        // Typed coordination messages work on the in-process bus too.
        let status_ack = relay.send(envelope(
            "local",
            None,
            RelayMessage::SetRole { role: Role::Search },
        ));
        assert_eq!(
            status_ack[0].message,
            RelayMessage::SetRoleAck {
                role: Role::Search,
                ok: true
            }
        );

        relay.kick_identity("alt1");
        assert_eq!(relay.member_count(), 1);
        relay.ban_identity("alt1");
        assert_eq!(relay.status_snapshot().banned_identities, vec!["alt1"]);
        relay.unban_identity("alt1");
        assert!(relay.status_snapshot().banned_identities.is_empty());
    }

    #[tokio::test]
    async fn approval_policy_and_code_rotation_work_in_process() {
        let hub = LocalRelayHub::with_random_code("internal-approval", JoinPolicy::Approval, 4);
        let relay = InternalRelay::with_hub(hub, "host");
        let code = relay.join_code();

        let pending = relay.register("guest", Role::Alt);
        assert!(matches!(
            pending[0].message,
            RelayMessage::PendingApproval { .. }
        ));
        let request_id = match &pending[0].message {
            RelayMessage::PendingApproval { request_id } => request_id.clone(),
            other => panic!("unexpected reply: {other:?}"),
        };
        let approved = relay.approve(&request_id).unwrap();
        assert!(matches!(
            approved[0].message,
            RelayMessage::Registered { .. }
        ));
        assert_eq!(relay.member_count(), 2);

        let rotated = relay.rotate_join_code();
        assert_ne!(rotated, code);
        assert!(relay.status_snapshot().join_code == rotated);
    }
}
