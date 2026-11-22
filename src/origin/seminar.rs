//! Private SFU access. The SFU's signaling and room-management HTTP ports
//! belong on the operator network. Browser signaling passes through Origin
//! so an SFU refresh token cannot bypass current PostgreSQL membership.
use jsonwebtoken::{Algorithm, DecodingKey, EncodingKey, Header, Validation, decode, encode};
use reqwest::{Client, Url};
use serde::{Deserialize, Serialize};
use std::{env, sync::LazyLock, time::Duration};
use uuid::Uuid;

pub(super) const PARTICIPANT_LIMIT: i64 = 100;

static CONFIG: LazyLock<Option<Config>> = LazyLock::new(|| {
    let raw_url = env::var("MX_ORIGIN_SFU_URL").ok()?;
    match Config::new(
        &raw_url,
        env::var("MX_ORIGIN_SFU_KEY").unwrap_or_default(),
        env::var("MX_ORIGIN_SFU_SECRET").unwrap_or_default(),
    ) {
        Some(config) => Some(config),
        None => {
            tracing::error!("Origin seminar disabled: invalid SFU URL or credentials");
            None
        }
    }
});

pub(super) fn config() -> Option<&'static Config> {
    CONFIG.as_ref()
}

pub(super) struct Config {
    upstream: Url,
    api_key: String,
    secret: String,
    http: Client,
}

#[derive(Clone, Copy)]
pub(super) struct Peer {
    pub room_uid: Uuid,
    pub peer_uid: Uuid,
}
#[derive(Serialize, Deserialize)]
struct Token {
    iss: String,
    sub: String,
    exp: i64,
    nbf: i64,
    video: Grant,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Grant {
    room: String,
    #[serde(default)]
    room_join: bool,
    #[serde(default)]
    room_admin: bool,
    #[serde(default)]
    can_publish: bool,
    #[serde(default)]
    can_subscribe: bool,
    #[serde(default)]
    can_publish_data: bool,
}

fn room_name(uid: Uuid) -> String {
    format!("mx-origin-{uid}")
}

impl Config {
    fn new(endpoint: &str, api_key: String, secret: String) -> Option<Self> {
        let upstream = Url::parse(endpoint).ok()?;
        if !matches!(upstream.scheme(), "ws" | "wss")
            || upstream.host().is_none()
            || !upstream.username().is_empty()
            || upstream.password().is_some()
            || upstream.path() != "/"
            || upstream.query().is_some()
            || upstream.fragment().is_some()
            || api_key.trim().is_empty()
            || secret.len() < 32
        {
            return None;
        }
        let http = Client::builder()
            .timeout(Duration::from_secs(3))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .ok()?;
        Some(Self {
            upstream,
            api_key,
            secret,
            http,
        })
    }

    fn sign(&self, identity: String, video: Grant, lifetime: i64) -> Option<String> {
        let now = chrono::Utc::now().timestamp();
        encode(
            &Header::new(Algorithm::HS256),
            &Token {
                iss: self.api_key.clone(),
                sub: identity,
                exp: now + lifetime,
                nbf: now - 5,
                video,
            },
            &EncodingKey::from_secret(self.secret.as_bytes()),
        )
        .ok()
    }

    pub(super) fn join_token(&self, peer: Peer, presenter: bool) -> Option<String> {
        self.sign(
            peer.peer_uid.to_string(),
            Grant {
                room: room_name(peer.room_uid),
                room_join: true,
                room_admin: false,
                can_publish: presenter,
                can_subscribe: true,
                can_publish_data: false,
            },
            300,
        )
    }

    pub(super) fn decode_peer(&self, token: &str) -> Option<Peer> {
        let mut rules = Validation::new(Algorithm::HS256);
        rules.validate_nbf = true;
        rules.leeway = 5;
        rules.set_issuer(&[&self.api_key]);
        rules.set_required_spec_claims(&["exp", "nbf", "iss", "sub"]);
        let claims = decode::<Token>(
            token,
            &DecodingKey::from_secret(self.secret.as_bytes()),
            &rules,
        )
        .ok()?
        .claims;
        if !claims.video.room_join || claims.video.room_admin {
            return None;
        }
        Some(Peer {
            peer_uid: Uuid::parse_str(&claims.sub).ok()?,
            room_uid: Uuid::parse_str(claims.video.room.strip_prefix("mx-origin-")?).ok()?,
        })
    }

    pub(super) fn signal_url(&self, v1: bool, query: &str, token: &str) -> Url {
        let mut url = self.upstream.clone();
        url.set_path(if v1 { "/rtc/v1" } else { "/rtc" });
        // Preserve the SDK protocol/reconnect fields and replace its ticket
        // with a freshly checked, least-privilege grant to this exact room.
        let mut incoming = url.clone();
        incoming.set_query(Some(query));
        url.query_pairs_mut()
            .extend_pairs(
                incoming
                    .query_pairs()
                    .filter(|(key, _)| key != "access_token"),
            )
            .append_pair("access_token", token);
        url
    }

    pub(super) async fn disconnect(&self, peer: Peer) -> bool {
        let room = room_name(peer.room_uid);
        let Some(token) = self.sign(
            "mx-origin".into(),
            Grant {
                room: room.clone(),
                room_join: false,
                room_admin: true,
                can_publish: false,
                can_subscribe: false,
                can_publish_data: false,
            },
            30,
        ) else {
            return false;
        };
        let mut url = self.upstream.clone();
        let scheme = if url.scheme() == "wss" {
            "https"
        } else {
            "http"
        };
        if url.set_scheme(scheme).is_err() {
            return false;
        }
        url.set_path("/twirp/livekit.RoomService/RemoveParticipant");
        let response = self
            .http
            .post(url)
            .bearer_auth(token)
            .json(&serde_json::json!({"room":room,"identity":peer.peer_uid.to_string()}))
            .send()
            .await;
        let Ok(response) = response else {
            return false;
        };
        if response.status().is_success() {
            return true;
        }
        response.status() == reqwest::StatusCode::NOT_FOUND
            && response
                .json::<serde_json::Value>()
                .await
                .is_ok_and(|error| error["code"] == "not_found")
    }
}
