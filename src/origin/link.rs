//! Direct N1 native client. No NOA v1 HTTP adapter, M1 or storage-root access.
//! Mutable calls are deliberately never automatically replayed after transport loss.
use n1_link::PoolId;
use n1_native_client::{Command, N1NativeClient, NativeClientError, Permissions, Response};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    path::Path,
    sync::{Arc, Mutex as StdMutex},
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    sync::{Mutex, OwnedSemaphorePermit, Semaphore},
};

#[derive(Debug)]
pub(crate) enum Error {
    Configuration(String),
    Upstream(u16),
    Interrupted,
    Busy,
    Contract(&'static str),
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Configuration(s) => write!(f, "N1 LINK configuration: {s}"),
            Self::Upstream(status) => write!(
                f,
                "N1 LINK returned status {status}; reconcile the existing object before retrying a write"
            ),
            Self::Interrupted => write!(
                f,
                "N1 LINK exchange interrupted; outcome may be unknown; preserve the existing identity"
            ),
            Self::Busy => write!(f, "N1 LINK connection admission is busy"),
            Self::Contract(s) => write!(f, "N1 LINK response failed validation: {s}"),
        }
    }
}
impl std::error::Error for Error {}
impl From<NativeClientError> for Error {
    fn from(error: NativeClientError) -> Self {
        match error {
            NativeClientError::Native { code, .. } => code
                .parse()
                .ok()
                .map(Self::Upstream)
                .unwrap_or(Self::Interrupted),
            _ => Self::Interrupted,
        }
    }
}

pub(crate) struct Client {
    url: String,
    fragment: String,
    secret: String,
    tls: Option<Arc<rustls::ClientConfig>>,
    slots: Arc<Semaphore>,
    token: Mutex<Option<(String, Instant)>>,
    idle: Arc<StdMutex<Vec<Idle>>>,
}
struct Idle {
    client: N1NativeClient,
    expires: Instant,
}
pub(crate) struct Connection {
    client: Option<N1NativeClient>,
    idle: Arc<StdMutex<Vec<Idle>>>,
    expires: Instant,
    reusable: bool,
    _permit: OwnedSemaphorePermit,
}
impl Drop for Connection {
    fn drop(&mut self) {
        // A method poisons its lease BEFORE network I/O. Interrupted/cancelled
        // frames and partial streams can never return to another request.
        if self.reusable && self.expires > Instant::now() + Duration::from_secs(15) {
            if let Some(client) = self.client.take() {
                self.idle
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .push(Idle {
                        client,
                        expires: self.expires,
                    });
            }
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct Pool {
    pub id: PoolId,
    pub generation: u64,
    pub data_shards: u16,
    pub parity_shards: u16,
    pub block_bytes: u32,
    pub sealed: bool,
}
#[derive(Clone, Deserialize)]
pub(crate) struct Upload {
    pub object_key: String,
    pub total_bytes: u64,
    pub part_bytes: u64,
    pub parts: u64,
    pub durable: bool,
}

/// Bound parts to the native frame maximum and align before allocating an object.
pub(crate) fn geometry(total: u64, preferred: u64, pool: &Pool) -> Result<(u64, u64), Error> {
    if total > i64::MAX as u64 || pool.sealed || pool.data_shards == 0 || pool.block_bytes == 0 {
        return Err(Error::Configuration(
            "invalid object size or unavailable pool geometry".into(),
        ));
    }
    let stripe = u64::from(pool.data_shards)
        .checked_mul(u64::from(pool.block_bytes))
        .ok_or(Error::Contract("stripe overflow"))?;
    let maximum = (1024 * 1024 * 1024u64) / stripe * stripe;
    if maximum == 0 || preferred == 0 {
        return Err(Error::Configuration(
            "part preference must be positive and one stripe must fit the native body limit".into(),
        ));
    }
    let minimum = total.div_ceil(16_777_216);
    let minimum_aligned = minimum
        .div_ceil(stripe)
        .checked_mul(stripe)
        .ok_or(Error::Contract("part size overflow"))?;
    let part = ((preferred / stripe).max(1) * stripe)
        .max(minimum_aligned)
        .min(maximum);
    let count = total.div_ceil(part);
    if count > 16_777_216 {
        return Err(Error::Configuration(
            "object exceeds native part-count capacity".into(),
        ));
    }
    Ok((part, count))
}

pub(crate) fn tls_with_ca(path: &Path) -> Result<Arc<rustls::ClientConfig>, Error> {
    let data = std::fs::read(path)
        .map_err(|_| Error::Configuration("cannot read private CA certificate file".into()))?;
    let mut roots = rustls::RootCertStore::empty();
    let mut count = 0;
    for cert in rustls::pki_types::CertificateDer::pem_slice_iter(&data) {
        roots
            .add(cert.map_err(|_| Error::Configuration("invalid PEM certificate".into()))?)
            .map_err(|_| Error::Configuration("invalid CA certificate".into()))?;
        count += 1;
    }
    if count == 0 {
        return Err(Error::Configuration(
            "CA file contains no certificates".into(),
        ));
    }
    Ok(Arc::new(
        rustls::ClientConfig::builder_with_provider(Arc::new(
            rustls::crypto::ring::default_provider(),
        ))
        .with_safe_default_protocol_versions()
        .map_err(|_| Error::Configuration("TLS versions unavailable".into()))?
        .with_root_certificates(roots)
        .with_no_client_auth(),
    ))
}
use rustls::pki_types::pem::PemObject;

impl Client {
    pub(crate) fn new(
        url: String,
        fragment: String,
        secret: String,
        ca: Option<&Path>,
        connections: usize,
    ) -> Result<Self, Error> {
        let address = n1_native_client::parse_native_address(&url).map_err(|_| {
            Error::Configuration("use n1s://host:port, or n1:// on loopback only".into())
        })?;
        if !address.tls && !matches!(address.host.as_str(), "127.0.0.1" | "::1") {
            return Err(Error::Configuration(
                "plaintext N1 connections are restricted to explicit loopback addresses".into(),
            ));
        }
        if fragment.trim().is_empty() || secret.is_empty() || !(1..=64).contains(&connections) {
            return Err(Error::Configuration(
                "fragment, secret and 1–64 connection slots are required".into(),
            ));
        }
        let tls = ca.map(tls_with_ca).transpose()?;
        Ok(Self {
            url,
            fragment,
            secret,
            tls,
            slots: Arc::new(Semaphore::new(connections)),
            token: Mutex::new(None),
            idle: Arc::new(StdMutex::new(Vec::new())),
        })
    }
    pub(crate) async fn connect(&self) -> Result<Connection, Error> {
        let permit =
            tokio::time::timeout(Duration::from_secs(10), self.slots.clone().acquire_owned())
                .await
                .map_err(|_| Error::Busy)?
                .map_err(|_| Error::Busy)?;
        loop {
            let cached = { self.idle.lock().unwrap_or_else(|e| e.into_inner()).pop() };
            let Some(mut cached) = cached else { break };
            if cached.expires <= Instant::now() + Duration::from_secs(15) {
                continue;
            }
            // Validate an idle socket with a read-only frame. A stale socket
            // can be replaced here; no application mutation has been sent and
            // no failed write is automatically replayed.
            match tokio::time::timeout(Duration::from_secs(1), cached.client.control(Command::Ping))
                .await
            {
                Ok(Ok(reply)) => {
                    let ping = value(reply)?;
                    if ping["noa"] != 2
                        || ping["native_protocol"] != "n1/1"
                        || ping["placement"] != "LINK-v1"
                    {
                        return Err(Error::Contract("idle peer is not N1 LINK native NOA v2"));
                    }
                    return Ok(self.lease(cached.client, permit, cached.expires));
                }
                Ok(Err(e @ NativeClientError::Native { .. })) => return Err(e.into()),
                Ok(Err(_)) | Err(_) => break,
            }
        }
        let mut client = N1NativeClient::connect_with_tls(&self.url, self.tls.clone()).await?;
        // The common cached-bearer path must not serialize every connection's
        // network round trip behind the token-cache mutex. Only initial login
        // or refresh needs that single-flight ownership.
        let existing = {
            let cache = self.token.lock().await;
            cache
                .as_ref()
                .filter(|(_, expiry)| *expiry > Instant::now() + Duration::from_secs(15))
                .map(|(token, expiry)| (token.clone(), *expiry))
        };
        if let Some((token, expiry)) = existing {
            match client.auth_bearer(token.clone()).await {
                Ok(_) => {
                    return Ok(self.lease(client, permit, expiry));
                }
                Err(NativeClientError::Native { code, .. }) if code == "401" => {
                    let mut cache = self.token.lock().await;
                    // Another connection may already have refreshed it. An
                    // old 401 must not invalidate that newer credential.
                    if cache.as_ref().is_some_and(|(current, _)| *current == token) {
                        *cache = None;
                    }
                }
                Err(error) => return Err(error.into()),
            }
        }
        let mut cached = self.token.lock().await;
        if let Some((token, expiry)) = cached
            .as_ref()
            .filter(|(_, expiry)| *expiry > Instant::now() + Duration::from_secs(15))
        {
            let expiry = *expiry;
            match client.auth_bearer(token.clone()).await {
                Ok(_) => {
                    return Ok(self.lease(client, permit, expiry));
                }
                Err(NativeClientError::Native { code, .. }) if code == "401" => {
                    *cached = None;
                }
                Err(error) => return Err(error.into()),
            }
        }
        let result = client
            .control(Command::Login {
                fragment: self.fragment.clone(),
                secret: self.secret.clone(),
                permissions: Some(Permissions {
                    read: true,
                    write: true,
                    delete: true,
                    repair: false,
                }),
                ttl_seconds: Some(300),
            })
            .await?;
        let value = value(result)?;
        let token = value["token"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or(Error::Contract("missing access token"))?
            .to_owned();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|_| Error::Contract("clock precedes Unix epoch"))?
            .as_secs();
        let seconds = value["session"]["exp"]
            .as_u64()
            .ok_or(Error::Contract("missing token expiry"))?
            .saturating_sub(now)
            .min(300);
        if seconds <= 15 {
            return Err(Error::Contract("token expires too soon"));
        }
        let expiry = Instant::now() + Duration::from_secs(seconds);
        *cached = Some((token, expiry));
        Ok(self.lease(client, permit, expiry))
    }
    fn lease(
        &self,
        client: N1NativeClient,
        permit: OwnedSemaphorePermit,
        expires: Instant,
    ) -> Connection {
        Connection {
            client: Some(client),
            idle: self.idle.clone(),
            expires,
            reusable: true,
            _permit: permit,
        }
    }
    pub(crate) async fn inspect(&self) -> Result<Value, Error> {
        let mut connection = self.connect().await?;
        let ping = connection.control(Command::Ping).await?;
        if ping["noa"].as_u64() != Some(2)
            || ping["native_protocol"] != "n1/1"
            || ping["placement"] != "LINK-v1"
        {
            return Err(Error::Contract("peer is not N1 LINK native NOA v2"));
        }
        let pools = connection.control(Command::Pools).await?;
        let parsed: Vec<Pool> = serde_json::from_value(pools["pools"].clone())
            .map_err(|_| Error::Contract("invalid pool inventory"))?;
        Ok(serde_json::json!({"peer": ping,"pools": parsed,"read_only_probe": true}))
    }
}
fn value(response: Response) -> Result<Value, Error> {
    response
        .result
        .ok_or(Error::Contract("missing control result"))
}
impl Connection {
    pub(crate) async fn control(&mut self, command: Command) -> Result<Value, Error> {
        self.reusable = false;
        let response = self
            .client
            .as_mut()
            .expect("native connection owns its client")
            .control(command)
            .await;
        match response {
            Ok(response) => {
                let result = value(response);
                self.reusable = result.is_ok();
                result
            }
            Err(e @ NativeClientError::Native { .. }) => {
                // The pinned SDK verifies ID, zero body length and complete
                // error framing before returning Native. Auth failures discard
                // this session; other complete control refusals retain framing.
                self.reusable =
                    matches!(&e,NativeClientError::Native{code,..} if code!="401"&&code!="403");
                Err(e.into())
            }
            Err(e) => Err(e.into()),
        }
    }
    pub(crate) async fn begin(
        &mut self,
        pool: &Pool,
        size: u64,
        preferred: u64,
    ) -> Result<Upload, Error> {
        let (part_bytes, parts) = geometry(size, preferred, pool)?;
        let result = self
            .control(Command::UploadInit {
                pool: Some(pool.id),
                total_bytes: size,
                part_bytes,
                durable: true,
                ttl_seconds: 7 * 86400,
            })
            .await?;
        self.reusable = false;
        let upload: Upload =
            serde_json::from_value(result).map_err(|_| Error::Contract("invalid allocation"))?;
        let identity = n1_link::ObjectKey::inspect(&upload.object_key)
            .map_err(|_| Error::Contract("malformed LINK identity"))?;
        if identity.pool != pool.id
            || identity.generation != pool.generation
            || upload.total_bytes != size
            || upload.part_bytes != part_bytes
            || upload.parts != parts
            || !upload.durable
        {
            return Err(Error::Contract(
                "allocation differs from requested durable geometry",
            ));
        }
        self.reusable = true;
        Ok(upload)
    }
    pub(crate) async fn write<R: AsyncRead + Unpin>(
        &mut self,
        upload: &Upload,
        index: u64,
        source: &mut R,
    ) -> Result<(), Error> {
        if index >= upload.parts || upload.part_bytes == 0 {
            return Err(Error::Contract("invalid part index"));
        }
        let offset = index
            .checked_mul(upload.part_bytes)
            .ok_or(Error::Contract("offset overflow"))?;
        let length = upload
            .total_bytes
            .saturating_sub(offset)
            .min(upload.part_bytes);
        self.reusable = false;
        let result = value(
            self.client
                .as_mut()
                .expect("native connection owns its client")
                .write_at(upload.object_key.clone(), offset, length, source)
                .await?,
        )?;
        if result["offset"].as_u64() != Some(offset) || result["complete"] != true {
            return Err(Error::Contract(
                "part acknowledgement differs from submitted offset",
            ));
        }
        self.reusable = true;
        Ok(())
    }
    pub(crate) async fn put<R: AsyncRead + Unpin>(
        &mut self,
        upload: &Upload,
        source: &mut R,
    ) -> Result<(), Error> {
        self.reusable = false;
        let result = value(
            self.client
                .as_mut()
                .expect("native connection owns its client")
                .put(upload.object_key.clone(), upload.total_bytes, source)
                .await?,
        )?;
        if result["object_key"].as_str() != Some(upload.object_key.as_str())
            || result["total_bytes"].as_u64() != Some(upload.total_bytes)
        {
            return Err(Error::Contract("publication identity or length mismatch"));
        }
        self.reusable = true;
        Ok(())
    }
    pub(crate) async fn finalize(&mut self, upload: &Upload) -> Result<(), Error> {
        let result = self
            .control(Command::UploadFinalize {
                object_key: upload.object_key.clone(),
            })
            .await?;
        self.reusable = false;
        if result["object_key"].as_str() != Some(upload.object_key.as_str())
            || result["total_bytes"].as_u64() != Some(upload.total_bytes)
        {
            return Err(Error::Contract("finalization identity or length mismatch"));
        }
        self.reusable = true;
        Ok(())
    }
    pub(crate) async fn download<W: AsyncWrite + Unpin>(
        &mut self,
        key: String,
        offset: u64,
        length: Option<u64>,
        destination: &mut W,
    ) -> Result<u64, Error> {
        self.reusable = false;
        let (_, bytes) = self
            .client
            .as_mut()
            .expect("native connection owns its client")
            .download(key, offset, length, destination)
            .await?;
        self.reusable = true;
        Ok(bytes)
    }
    pub(crate) async fn purge(&mut self, key: String) -> Result<(), Error> {
        self.control(Command::ObjectDelete { object_key: key })
            .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn pool() -> Pool {
        Pool {
            id: PoolId([1; 16]),
            generation: 1,
            data_shards: 3,
            parity_shards: 1,
            block_bytes: 262144,
            sealed: false,
        }
    }
    #[test]
    fn part_geometry_is_aligned_bounded_and_handles_empty_objects() {
        let pool = pool();
        assert_eq!(geometry(1 << 30, 8 << 20, &pool).unwrap(), (7_864_320, 137));
        assert_eq!(geometry(0, 8 << 20, &pool).unwrap().1, 0);
        assert_eq!(geometry(7, 1, &pool).unwrap(), (786432, 1));
        assert!(geometry(1, u64::MAX, &pool).unwrap().0 <= 1024 * 1024 * 1024);
        assert!(geometry(u64::MAX, 8 << 20, &pool).is_err());
        let mut sealed = pool;
        sealed.sealed = true;
        assert!(geometry(1, 8 << 20, &sealed).is_err());
    }
    #[test]
    fn configuration_rejects_legacy_http_insecure_lan_and_empty_credentials() {
        for url in ["https://localhost:50001", "n1://192.168.0.12:19002"] {
            assert!(Client::new(url.into(), "root".into(), "test-secret".into(), None, 1).is_err());
        }
        assert!(
            Client::new(
                "n1://127.0.0.1:19002".into(),
                "root".into(),
                "test-secret".into(),
                None,
                1
            )
            .is_ok()
        );
        assert!(
            Client::new(
                "n1s://storage.example:19002".into(),
                "root".into(),
                "test-secret".into(),
                None,
                1
            )
            .is_ok()
        );
        assert!(
            Client::new(
                "n1://localhost:19002".into(),
                "".into(),
                "secret".into(),
                None,
                1
            )
            .is_err()
        );
    }
    #[test]
    fn upstream_errors_preserve_status_without_echoing_credentials_or_keys() {
        let error: Error = NativeClientError::Native {
            code: "507".into(),
            message: "private details".into(),
        }
        .into();
        assert!(matches!(error, Error::Upstream(507)));
        assert!(!error.to_string().contains("private details"));
    }
}
