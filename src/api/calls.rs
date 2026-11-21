//! Preserved call request/configuration contracts. Shared state is PostgreSQL.
use crate::config::load_config::CONFIG;
use serde::Deserialize;
use serde_json::{Value, json};

pub(crate) const MAX_SIGNAL_BYTES: usize = 96 * 1024;
#[derive(Debug, Deserialize)]
pub struct JoinCallRequest {
    pub mode: String,
    pub session_uid: String,
}
#[derive(Debug, Deserialize)]
pub struct UpdateCallRequest {
    pub session_uid: String,
    pub audio_enabled: Option<bool>,
    pub video_enabled: Option<bool>,
    pub screen_sharing: Option<bool>,
}
#[derive(Debug, Deserialize)]
pub struct CallSignalRequest {
    pub recipient_uid: String,
    pub sender_session_uid: String,
    pub recipient_session_uid: String,
    pub kind: String,
    pub data: Value,
}
#[derive(Debug, Deserialize)]
pub struct LeaveCallRequest {
    pub session_uid: String,
}
pub(crate) fn valid_signal_data(data: &Value) -> bool {
    data.is_object() && serde_json::to_vec(data).is_ok_and(|v| v.len() <= MAX_SIGNAL_BYTES)
}
pub(crate) fn ice_servers() -> Vec<Value> {
    let mut servers = Vec::new();
    if !CONFIG.webrtc.stun_urls.is_empty() {
        servers.push(json!({"urls":CONFIG.webrtc.stun_urls}));
    }
    if !CONFIG.webrtc.turn_urls.is_empty() {
        let mut server = json!({"urls":CONFIG.webrtc.turn_urls});
        if !CONFIG.webrtc.turn_username.is_empty() {
            server["username"] = json!(CONFIG.webrtc.turn_username);
        }
        if !CONFIG.webrtc.turn_credential.is_empty() {
            server["credential"] = json!(CONFIG.webrtc.turn_credential);
        }
        servers.push(server);
    }
    servers
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn signaling_rejects_nonobjects_and_bounds_encoded_bytes() {
        assert!(valid_signal_data(
            &json!({"candidate":"candidate:1 1 UDP 1 127.0.0.1 1234 typ host"})
        ));
        assert!(!valid_signal_data(&json!("not-an-object")));
        assert!(!valid_signal_data(
            &json!({"sdp":"x".repeat(MAX_SIGNAL_BYTES+1)})
        ));
        assert!(!valid_signal_data(
            &json!({"sdp":"\\".repeat(MAX_SIGNAL_BYTES)})
        ));
    }
}
