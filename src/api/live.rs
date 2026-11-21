use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};

#[cfg(test)]
use serde::Serialize;
use serde_json::{Value, json};
use tokio::sync::broadcast;

#[cfg(test)]
const EVENT_BUFFER_CAPACITY: usize = 2048;

#[cfg(test)]
#[derive(Debug, Clone)]
struct PresenceState {
    name: String,
    access_level: i64,
    online: bool,
}

struct LiveHub {
    publication: Mutex<()>,
    private_events: Mutex<HashMap<String, broadcast::Sender<Arc<String>>>>,
    sequence: AtomicU64,
}

#[derive(Debug, Clone)]
struct LiveEnvelope {
    recipient_uid: Option<String>,
    text: String,
}

impl LiveHub {
    fn new() -> Self {
        Self {
            publication: Mutex::new(()),
            private_events: Mutex::new(HashMap::new()),
            sequence: AtomicU64::new(0),
        }
    }

    #[cfg(test)]
    fn subscribe_private(&self, uid: &str) -> broadcast::Receiver<Arc<String>> {
        self.private_events
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry(uid.to_owned())
            .or_insert_with(|| broadcast::channel(EVENT_BUFFER_CAPACITY).0)
            .subscribe()
    }

    #[cfg(test)]
    fn prune_private(&self, uid: &str) {
        let mut channels = self
            .private_events
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if channels
            .get(uid)
            .is_some_and(|sender| sender.receiver_count() == 0)
        {
            channels.remove(uid);
        }
    }

    fn dispatch(&self, envelope: LiveEnvelope) {
        let channels = self
            .private_events
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        // Recipient identity chooses the private queue; only the serialized
        // frame belongs in that queue. Public fanout shares the same bytes.
        let text = Arc::new(envelope.text);
        if let Some(recipient) = envelope.recipient_uid.as_deref() {
            if let Some(sender) = channels.get(recipient) {
                let _ = sender.send(text);
            }
        } else {
            // One ordered stream per account contains public invalidations AND
            // its private messages. Selecting two independent receiver queues
            // can reorder events, letting a newer private event overtake an
            // older record change. Share the payload; do not duplicate JSON.
            for sender in channels.values() {
                let _ = sender.send(text.clone());
            }
        }
    }
}

static LIVE_HUB: OnceLock<LiveHub> = OnceLock::new();

fn hub() -> &'static LiveHub {
    LIVE_HUB.get_or_init(LiveHub::new)
}

fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(i64::MAX as u128) as i64
}

#[cfg(test)]
fn access_name(access_level: i64) -> &'static str {
    match access_level {
        0 => "Administrator",
        1 => "Manager",
        2 => "Editor",
        3 => "Viewer",
        _ => "Unknown",
    }
}

/// Publish a small invalidation/change event after the authoritative database
/// transaction has committed. WebSocket messages are notifications, not the
/// source of truth; clients may always re-fetch through the normal MX API.
pub fn publish_live_event(event_type: &str, actor_uid: Option<&str>, payload: Value) {
    publish_event(None, event_type, actor_uid, payload);
}

/// Publish a private real-time event. Only the recipient's local channel gets
/// this envelope; each WebSocket also checks it before any JSON is written
/// to the client, so private notification/message payloads are never exposed
/// to other signed-in users.
pub fn publish_user_event(
    recipient_uid: &str,
    event_type: &str,
    actor_uid: Option<&str>,
    payload: Value,
) {
    publish_event(
        Some(recipient_uid.to_string()),
        event_type,
        actor_uid,
        payload,
    );
}

fn publish_event(
    recipient_uid: Option<String>,
    event_type: &str,
    actor_uid: Option<&str>,
    mut payload: Value,
) {
    // Broadcasts invalidate authenticated views; they are not an alternative
    // record API. Never put field values or file names in the shared transport.
    // A recipient re-fetches through current row AND field authorization, even
    // if permissions changed after the transaction that produced this event.
    if event_type == "record.fields.updated" {
        payload = json!({"record_uid":payload["record_uid"],"module_uid":payload["module_uid"],"record_revision":payload["record_revision"],"requires_refresh":true});
    } else if event_type == "attachment.created" || event_type == "attachment.deleted" {
        payload = json!({"record_uid":payload["record_uid"],"attachment_field_uid":payload["attachment_field_uid"]});
    }
    // Allocate sequence numbers and enqueue in the same publication order.
    // No database/network work is performed while this short lock is held.
    let _publication = hub().publication.lock().unwrap_or_else(|e| e.into_inner());
    let sequence = hub().sequence.fetch_add(1, Ordering::Relaxed) + 1;
    let body = json!({
        "type": event_type,
        "sequence": sequence,
        "at": now_millis(),
        "actor_uid": actor_uid,
        "payload": payload,
    });

    if let Ok(text) = serde_json::to_string(&body) {
        // It is valid for there to be no connected receivers.
        hub().dispatch(LiveEnvelope {
            recipient_uid,
            text,
        });
    }
}

#[cfg(test)]
#[derive(Debug, Serialize)]
struct PresenceAccount {
    uid: String,
    name: String,
    access_level: i64,
    access_name: String,
}

#[cfg(test)]
fn online_presence_accounts_from(
    presence: &HashMap<String, PresenceState>,
) -> Vec<PresenceAccount> {
    let mut accounts = presence
        .iter()
        .filter(|(_, state)| state.online)
        .map(|(uid, state)| PresenceAccount {
            uid: uid.clone(),
            name: state.name.clone(),
            access_level: state.access_level,
            access_name: access_name(state.access_level).to_string(),
        })
        .collect::<Vec<_>>();
    accounts.sort_by(|left, right| {
        left.name
            .to_ascii_lowercase()
            .cmp(&right.name.to_ascii_lowercase())
            .then_with(|| left.uid.cmp(&right.uid))
    });
    accounts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_delivery_does_not_visit_other_accounts_or_duplicate_payloads() {
        let h = LiveHub::new();
        let mut a = h.subscribe_private("a");
        let mut a_tab = h.subscribe_private("a");
        let mut b = h.subscribe_private("b");
        h.dispatch(LiveEnvelope {
            recipient_uid: Some("a".into()),
            text: "private payload".into(),
        });
        let first = a.try_recv().unwrap();
        let second = a_tab.try_recv().unwrap();
        assert!(Arc::ptr_eq(&first, &second));
        assert!(b.try_recv().is_err());
        for i in 0..100 {
            h.dispatch(LiveEnvelope {
                recipient_uid: None,
                text: format!("public-{i}"),
            });
            h.dispatch(LiveEnvelope {
                recipient_uid: Some("a".into()),
                text: format!("private-{i}"),
            });
        }
        for i in 0..100 {
            assert_eq!(*a.try_recv().unwrap(), format!("public-{i}"));
            assert_eq!(*a.try_recv().unwrap(), format!("private-{i}"));
            assert_eq!(*b.try_recv().unwrap(), format!("public-{i}"));
        }
        assert!(b.try_recv().is_err());
        drop(a);
        drop(a_tab);
        h.prune_private("a");
        assert!(!h.private_events.lock().unwrap().contains_key("a"));
        assert!(h.private_events.lock().unwrap().contains_key("b"));
    }

    #[test]
    fn presence_response_contains_only_online_accounts() {
        let presence = HashMap::from([
            (
                "offline-user".to_string(),
                PresenceState {
                    name: "Offline User".to_string(),
                    access_level: 2,
                    online: false,
                },
            ),
            (
                "online-user".to_string(),
                PresenceState {
                    name: "Online User".to_string(),
                    access_level: 1,
                    online: true,
                },
            ),
        ]);

        let accounts = online_presence_accounts_from(&presence);
        assert_eq!(accounts.len(), 1);
        assert_eq!(accounts[0].uid, "online-user");
        assert_eq!(accounts[0].name, "Online User");
    }
}
