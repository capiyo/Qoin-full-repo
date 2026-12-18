//! Native Exness Trader API client.
//!
//! Implements the documented Ed25519 request-signing protocol, account access-point
//! discovery, account/configuration/history reads, market-position submission and
//! the dedicated ticks WebSocket. Trading acknowledgements are asynchronous and are
//! reconciled through Exness operation status; global live dispatch remains gated.

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use axum::http::{HeaderName, HeaderValue};
use futures_util::{SinkExt, StreamExt};
use ed25519_dalek::{Signer, SigningKey};
use ed25519_dalek::pkcs8::DecodePrivateKey;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use async_trait::async_trait;
use std::{collections::{HashMap, HashSet}, sync::{Arc, OnceLock, RwLock}, time::{Duration, Instant, SystemTime, UNIX_EPOCH}};
use tokio::sync::{mpsc, Mutex};
use tokio_tungstenite::tungstenite::{client::IntoClientRequest, Message};
use tokio_tungstenite::connect_async;
use zeroize::Zeroize;

use crate::broker_env::BrokerCredentials;

const MAX_RESPONSE_BYTES: usize = 8 * 1024 * 1024;
static EXNESS_TICK_CACHE: OnceLock<RwLock<HashMap<(String, String, String), ExnessTick>>> = OnceLock::new();
static EXNESS_TICK_STREAMS: OnceLock<Mutex<HashMap<String, ExnessTickStreamState>>> = OnceLock::new();
static EXNESS_TRANSACTION_STREAMS: OnceLock<Mutex<HashMap<String, tokio::task::JoinHandle<()>>>> = OnceLock::new();

#[derive(Serialize)]
struct SignedPayload<'a> {
    api_key: &'a str,
    idempotency_key: &'a str,
    timestamp: i64,
    sign_version: u8,
    method: &'a str,
    path: &'a str,
    body_hash: &'a str,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExnessTick {
    pub instrument: String,
    pub bid: f64,
    pub ask: f64,
    pub observed_at_ms: i64,
}

struct ExnessTickStreamState {
    instruments: HashSet<String>,
    task: tokio::task::JoinHandle<()>,
}

fn json_number(value: Option<&Value>) -> Option<f64> {
    value.and_then(|value| value.as_f64().or_else(|| value.as_str().and_then(|raw| raw.parse::<f64>().ok())))
}

fn json_timestamp_ms(value: Option<&Value>) -> Option<i64> {
    let value = value?;
    if let Some(raw) = value.as_str() {
        if let Ok(parsed) = chrono::DateTime::parse_from_rfc3339(raw) {
            return Some(parsed.timestamp_millis());
        }
        if let Ok(number) = raw.parse::<i64>() {
            return Some(if number > 10_000_000_000 { number } else { number.saturating_mul(1000) });
        }
    }
    value.as_i64().map(|number| if number > 10_000_000_000 { number } else { number.saturating_mul(1000) })
}

fn parse_exness_tick(value: &Value) -> Option<ExnessTick> {
    let payload = value.get("data").or_else(|| value.get("tick"))
        .or_else(|| value.get("payload")).unwrap_or(value);
    let instrument = payload.get("instrument").or_else(|| payload.get("symbol"))
        .and_then(Value::as_str)?;
    let bid = json_number(payload.get("bid").or_else(|| payload.get("bid_price")))?;
    let ask = json_number(payload.get("ask").or_else(|| payload.get("ask_price")))?;
    let observed_at_ms = json_timestamp_ms(
        payload.get("timestamp").or_else(|| payload.get("event_time"))
            .or_else(|| payload.get("time")).or_else(|| payload.get("timestamp_ms"))
            .or_else(|| payload.get("time_ms"))
    )?;
    if validate_instrument(instrument).is_err() || !bid.is_finite() || !ask.is_finite()
        || bid <= 0.0 || ask < bid || observed_at_ms <= 0 {
        return None;
    }
    Some(ExnessTick { instrument: instrument.to_owned(), bid, ask, observed_at_ms })
}

#[derive(Clone)]
pub struct ExnessApiClient {
    http: reqwest::Client,
    api_key: String,
    signing_key: SigningKey,
    account_id: String,
    discovery_base_url: String,
    payments_base_url: Option<String>,
    access_points: Arc<Mutex<HashMap<String, String>>>,
    limits_cache: Arc<Mutex<Option<(Instant, Value)>>>,
    tick_persistence: Option<(mongodb::Database, String)>,
}

impl Drop for ExnessApiClient {
    fn drop(&mut self) {
        self.api_key.zeroize();
    }
}

fn timestamp_ms() -> Result<i64, String> {
    let elapsed = SystemTime::now().duration_since(UNIX_EPOCH)
        .map_err(|_| "system clock is before Unix epoch".to_string())?;
    i64::try_from(elapsed.as_millis()).map_err(|_| "system timestamp overflow".into())
}

fn b64url(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

fn parse_signing_key(raw: &str) -> Result<SigningKey, String> {
    let compact = raw.trim();
    if compact.starts_with("-----BEGIN PRIVATE KEY-----") {
        return SigningKey::from_pkcs8_pem(compact)
            .map_err(|_| "Exness PKCS#8 Ed25519 private key is invalid".to_string());
    }
    if compact.len() != 128 || !compact.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("Exness private key must be the 128-character hex key from Key Management or an unencrypted PKCS#8 PEM Ed25519 key".into());
    }
    let mut bytes = [0u8; 64];
    for (index, chunk) in compact.as_bytes().chunks_exact(2).enumerate() {
        let pair = std::str::from_utf8(chunk).map_err(|_| "invalid Exness private key encoding")?;
        bytes[index] = u8::from_str_radix(pair, 16).map_err(|_| "invalid Exness private key encoding")?;
    }
    let mut seed = [0u8; 32];
    seed.copy_from_slice(&bytes[..32]);
    let key = SigningKey::from_bytes(&seed);
    if key.verifying_key().to_bytes().as_slice() != &bytes[32..] {
        return Err("Exness private signing key public half does not match its seed".into());
    }
    Ok(key)
}

fn validate_origin(raw: &str, label: &str) -> Result<String, String> {
    let parsed = url::Url::parse(raw.trim())
        .map_err(|_| format!("{label} must be an absolute HTTPS origin"))?;
    let host = parsed.host_str().ok_or_else(|| format!("{label} must include a host"))?;
    let host_lower = host.to_ascii_lowercase();
    let private_ip = host.parse::<std::net::IpAddr>().ok().is_some_and(|ip| match ip {
        std::net::IpAddr::V4(value) => value.is_private() || value.is_loopback() || value.is_link_local()
            || value.is_unspecified() || value.is_broadcast() || value.is_multicast(),
        std::net::IpAddr::V6(value) => value.is_loopback() || value.is_unspecified() || value.is_unique_local()
            || value.is_unicast_link_local() || value.is_multicast(),
    });
    if parsed.scheme() != "https" || private_ip || host_lower == "localhost"
        || host_lower.ends_with(".localhost") || host_lower.ends_with(".local")
        || host_lower.ends_with(".internal") || host_lower.ends_with(".test")
        || host_lower.ends_with(".invalid") || host_lower.ends_with(".example")
        || !parsed.username().is_empty() || parsed.password().is_some()
        || !matches!(parsed.path(), "" | "/") || parsed.query().is_some() || parsed.fragment().is_some()
    {
        return Err(format!("{label} must be HTTPS without credentials, path, query or fragment"));
    }
    Ok(parsed.origin().ascii_serialization())
}

impl ExnessApiClient {
    pub fn from_credentials(
        credentials: &BrokerCredentials,
        account_id: &str,
    ) -> Result<Self, String> {
        let account_id = account_id.trim();
        if account_id.is_empty() || account_id.len() > 20 || !account_id.bytes().all(|b| b.is_ascii_digit()) {
            return Err("Exness account ID must contain 1 to 20 digits".into());
        }
        if !credentials.account_ids().iter().any(|configured| configured.as_str() == account_id) {
            return Err("Exness account ID is not in the server-side allowlist".into());
        }
        let api_key = credentials.api_key().ok_or_else(|| "Exness API key identifier is not configured".to_string())?;
        let private_key = credentials.api_secret().ok_or_else(|| "Exness private signing key is not configured".to_string())?;
        let gateway = credentials.base_url().ok_or_else(|| "Exness Gateway host from the Key Management DNS widget is not configured".to_string())?;
        if api_key.trim().is_empty() {
            return Err("Exness API key identifier is empty".into());
        }
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(12))
            .redirect(reqwest::redirect::Policy::none())
            .build().map_err(|_| "could not initialize Exness HTTP client")?;
        Ok(Self {
            http,
            api_key: api_key.to_owned(),
            signing_key: parse_signing_key(private_key)?,
            account_id: account_id.to_owned(),
            discovery_base_url: validate_origin(gateway, "Exness discovery base URL")?,
            payments_base_url: credentials.payments_base_url().map(|value| validate_origin(value, "Exness Payments API base URL")).transpose()?,
            access_points: Arc::new(Mutex::new(HashMap::new())),
            limits_cache: Arc::new(Mutex::new(None)),
            tick_persistence: None,
        })
    }

    /// Attach authenticated owner context before starting a durable live tick stream.
    pub fn with_tick_persistence(mut self, database: mongodb::Database, owner_uid: &str) -> Result<Self, String> {
        let owner_uid = owner_uid.trim();
        if owner_uid.is_empty() || owner_uid.len() > 256 { return Err("verified owner identity is required for Exness tick persistence".into()); }
        self.tick_persistence = Some((database, owner_uid.to_owned()));
        Ok(self)
    }

    /// Persist an idempotency reservation before any mutating Exness request.
    /// A repeated key is never dispatched again; callers must reconcile the
    /// existing record because a previous network failure may have been ambiguous.
    async fn reserve_operation(&self, action: &str, idempotency_key: &str) -> Result<(), String> {
        if action.trim().is_empty() || idempotency_key.len() < 5 || idempotency_key.len() > 128
            || !idempotency_key.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-' | b'~')) {
            return Err("invalid Exness operation action or idempotency key".into());
        }
        let (database, owner_uid) = self.tick_persistence.as_ref()
            .ok_or_else(|| "Exness trading requires an authenticated durable operation journal".to_string())?;
        let operations = database.collection::<mongodb::bson::Document>("broker_operations");
        operations.create_index(
            mongodb::IndexModel::builder()
                .keys(mongodb::bson::doc! { "owner_uid": 1, "broker_id": 1, "account_id": 1, "idempotency_key": 1 })
                .options(mongodb::options::IndexOptions::builder().unique(true).build())
                .build(),
            None,
        ).await.map_err(|_| "Exness operation idempotency index is unavailable; trading is blocked".to_string())?;
        let now = timestamp_ms()?;
        let identity = format!("{owner_uid}:exness:{}:{idempotency_key}", self.account_id);
        let id = format!("{:x}", Sha256::digest(identity.as_bytes()));
        let record = mongodb::bson::doc! {
            "_id": id, "owner_uid": owner_uid, "broker_id": "exness",
            "account_id": &self.account_id, "idempotency_key": idempotency_key,
            "action": action, "status": "dispatch_reserved",
            "created_at_ms": now, "updated_at_ms": now,
        };
        operations.insert_one(record, None).await.map_err(|_| {
            "Exness idempotency key is already reserved or the operation journal is unavailable; reconcile it instead of resubmitting".to_string()
        })?;
        Ok(())
    }

    async fn record_operation_ack(
        &self, idempotency_key: &str, action: &str, payload: &Value,
    ) -> Result<String, String> {
        let (database, owner_uid) = self.tick_persistence.as_ref()
            .ok_or_else(|| "Exness operation journal is unavailable".to_string())?;
        let operation_id = payload.get("operation_id")
            .or_else(|| payload.get("data").and_then(|data| data.get("operation_id")))
            .and_then(|value| value.as_str().map(str::to_owned)
                .or_else(|| value.as_u64().map(|number| number.to_string())))
            .unwrap_or_default();
        let now = timestamp_ms()?;
        let raw = mongodb::bson::to_bson(payload)
            .map_err(|_| "Exness acknowledgement could not be encoded for the operation journal".to_string())?;
        let result = database.collection::<mongodb::bson::Document>("broker_operations").update_one(
            mongodb::bson::doc! {
                "owner_uid": owner_uid, "broker_id": "exness", "account_id": &self.account_id,
                "idempotency_key": idempotency_key, "action": action, "status": "dispatch_reserved"
            },
            mongodb::bson::doc! { "$set": {
                "status": if operation_id.is_empty() || operation_id.len() > 20 || !operation_id.bytes().all(|byte| byte.is_ascii_digit()) { "acknowledgement_unresolved" } else { "accepted" },
                "provider_operation_id": &operation_id, "provider_acknowledgement": raw,
                "updated_at_ms": now
            } },
            None,
        ).await.map_err(|_| "Exness acknowledgement could not be persisted; execution outcome requires reconciliation".to_string())?;
        if result.matched_count != 1 {
            return Err("Exness acknowledgement has no matching durable dispatch reservation; outcome requires manual reconciliation".into());
        }
        if operation_id.is_empty() || operation_id.len() > 20
            || !operation_id.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err("Exness acknowledgement omitted a valid numeric operation ID; outcome is unresolved and must not be resubmitted".into());
        }
        Ok(operation_id)
    }

    async fn mark_operation_state(&self, operation_id: &str, status: &str, payload: Option<&Value>) -> Result<(), String> {
        let (database, owner_uid) = self.tick_persistence.as_ref()
            .ok_or_else(|| "Exness operation journal is unavailable".to_string())?;
        let mut fields = mongodb::bson::doc! { "status": status, "updated_at_ms": timestamp_ms()? };
        if let Some(payload) = payload {
            fields.insert("provider_operation_status", mongodb::bson::to_bson(payload)
                .map_err(|_| "Exness operation status could not be encoded".to_string())?);
        }
        let result = database.collection::<mongodb::bson::Document>("broker_operations").update_one(
            mongodb::bson::doc! {
                "owner_uid": owner_uid, "broker_id": "exness", "account_id": &self.account_id,
                "provider_operation_id": operation_id
            },
            mongodb::bson::doc! { "$set": fields },
            None,
        ).await.map_err(|_| "Exness operation state could not be persisted".to_string())?;
        if result.matched_count != 1 {
            return Err("Exness operation status has no owner-scoped journal record".into());
        }
        Ok(())
    }

    async fn mark_operation_state_by_key(&self, idempotency_key: &str, status: &str) -> Result<(), String> {
        let (database, owner_uid) = self.tick_persistence.as_ref()
            .ok_or_else(|| "Exness operation journal is unavailable".to_string())?;
        let result = database.collection::<mongodb::bson::Document>("broker_operations").update_one(
            mongodb::bson::doc! {
                "owner_uid": owner_uid, "broker_id": "exness", "account_id": &self.account_id,
                "idempotency_key": idempotency_key, "status": "dispatch_reserved"
            },
            mongodb::bson::doc! { "$set": {
                "status": status, "updated_at_ms": timestamp_ms()?
            } },
            None,
        ).await.map_err(|_| "Exness ambiguous operation state could not be persisted".to_string())?;
        if result.matched_count != 1 {
            return Err("Exness ambiguous operation has no matching durable reservation".into());
        }
        Ok(())
    }

    async fn persist_live_tick(&self, tick: &ExnessTick) -> Result<(), String> {
        let (database, owner_uid) = self.tick_persistence.as_ref().ok_or_else(|| "Exness tick persistence is not configured for an authenticated owner".to_string())?;
        validate_instrument(&tick.instrument)?;
        if !tick.bid.is_finite() || !tick.ask.is_finite() || tick.bid <= 0.0 || tick.ask < tick.bid || tick.observed_at_ms <= 0 {
            return Err("Exness tick failed price or timestamp validation".into());
        }
        let received_at_ms = timestamp_ms()?;
        let age_ms = received_at_ms.saturating_sub(tick.observed_at_ms);
        if age_ms < -5_000 || age_ms > 30_000 {
            tracing::warn!(account_id=%self.account_id, instrument=%tick.instrument, age_ms,
                "Rejected Exness tick outside accepted provider timestamp window");
            return Ok(());
        }
        let collection = database.collection::<mongodb::bson::Document>("broker_market_ticks");
        let latest = collection.find_one(
            mongodb::bson::doc! { "owner_uid": owner_uid, "broker_id": "exness", "account_id": &self.account_id, "instrument": &tick.instrument },
            mongodb::options::FindOneOptions::builder().sort(mongodb::bson::doc! { "provider_timestamp_ms": -1 }).build()
        ).await.map_err(|_| "MongoDB could not read the latest Exness tick watermark".to_string())?;
        if latest.as_ref().and_then(|row| row.get_i64("provider_timestamp_ms").ok()).is_some_and(|last| tick.observed_at_ms <= last) {
            tracing::debug!(account_id=%self.account_id, instrument=%tick.instrument,
                provider_timestamp_ms=tick.observed_at_ms, "Rejected duplicate or out-of-order Exness tick");
            return Ok(());
        }
        let source = format!("exness:{}:{}:{}:{:.12}:{:.12}", self.account_id, tick.instrument, tick.observed_at_ms, tick.bid, tick.ask);
        let source_hash = format!("{:x}", Sha256::digest(source.as_bytes()));
        let document = mongodb::bson::doc! {
            "_id": source_hash, "owner_uid": owner_uid, "broker_id": "exness", "account_id": &self.account_id,
            "instrument": &tick.instrument, "bid": tick.bid, "ask": tick.ask,
            "provider_timestamp_ms": tick.observed_at_ms, "received_at_ms": received_at_ms,
            "received_at": mongodb::bson::DateTime::from_millis(received_at_ms),
            "source_identity": source, "source": "exness_trader_api_websocket"
        };
        collection.insert_one(document, None).await.map_err(|_| "MongoDB failed to persist an Exness tick; live quote evidence is unavailable".to_string())?;
        // Publish only after durable persistence succeeds.
        let cache = EXNESS_TICK_CACHE.get_or_init(|| RwLock::new(HashMap::new()));
        cache.write().map_err(|_| "Exness tick cache lock is poisoned")?
            .insert((owner_uid.clone(), self.account_id.clone(), tick.instrument.clone()), tick.clone());
        Ok(())
    }

    fn signed_request_headers(        &self, method: &str, path: &str, idempotency_key: &str, body: &[u8],
    ) -> Result<reqwest::header::HeaderMap, String> {
        if !matches!(method, "GET" | "POST" | "PATCH" | "DELETE")
            || !path.starts_with('/') || path.starts_with("//")
            || idempotency_key.len() > 128
            || (!idempotency_key.is_empty() && (idempotency_key.len() < 5
                || !idempotency_key.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b,b'.'|b'_'|b'-'|b'~'))))
            || (method == "GET" && !idempotency_key.is_empty())
            || (method != "GET" && idempotency_key.is_empty())
        {
            return Err("invalid Exness signed request method, path or idempotency key".into());
        }
        let timestamp = timestamp_ms()?;
        let body_hash = b64url(&Sha256::digest(body));
        let payload = SignedPayload {
            api_key: &self.api_key,
            idempotency_key,
            timestamp,
            sign_version: 1,
            method,
            path,
            body_hash: &body_hash,
        };
        let payload_bytes = serde_json::to_vec(&payload)
            .map_err(|_| "could not serialize Exness signed request".to_string())?;
        let data = b64url(&payload_bytes);
        let signature = b64url(&self.signing_key.sign(&payload_bytes).to_bytes());
        let mut headers = reqwest::header::HeaderMap::new();
        for (name, value) in [
            ("EXN-API-KEY", self.api_key.clone()),
            ("EXN-IDEMPOTENCY-KEY", idempotency_key.to_owned()),
            ("EXN-TIMESTAMP", timestamp.to_string()),
            ("EXN-SIGN-VERSION", "1".into()),
            ("EXN-DATA", data),
            ("EXN-SIGN", signature),
        ] {
            headers.insert(
                reqwest::header::HeaderName::from_bytes(name.as_bytes()).map_err(|_| "invalid Exness header name")?,
                reqwest::header::HeaderValue::from_str(&value).map_err(|_| "invalid Exness signed header value")?,
            );
        }
        Ok(headers)
    }

    fn signed_get_headers(&self, path: &str) -> Result<reqwest::header::HeaderMap, String> {
        self.signed_request_headers("GET", path, "", &[])
    }

    async fn get_json_at(&self, origin: &str, path: &str) -> Result<Value, String> {
        if !path.starts_with('/') || path.starts_with("//") {
            return Err("Exness request path must be an absolute API path".into());
        }
        let headers = self.signed_get_headers(path)?;
        let url = format!("{}{}", origin.trim_end_matches('/'), path);
        let response = self.http.get(&url).headers(headers).send().await
            .map_err(|error| format!("Exness request transport failed: {error}"))?;
        let status = response.status();
        let bytes = response.bytes().await
            .map_err(|error| format!("Exness response read failed: {error}"))?;
        if bytes.len() > MAX_RESPONSE_BYTES {
            return Err("Exness response exceeded the 8 MiB safety limit".into());
        }
        if !status.is_success() {
            let detail: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
            let code = detail.get("error_message").and_then(Value::as_str)
                .or_else(|| detail.get("code").and_then(Value::as_i64).map(|_| "provider_error"));
            return Err(format!("Exness API returned HTTP {} ({})", status.as_u16(), code.unwrap_or("unknown_error")));
        }
        serde_json::from_slice(&bytes).map_err(|_| "Exness API returned invalid JSON".into())
    }

    async fn request_json_at(
        &self, origin: &str, method: reqwest::Method, path: &str,
        body: Option<Value>, idempotency_key: &str,
    ) -> Result<Value, String> {
        if !path.starts_with('/') || path.starts_with("//") {
            return Err("Exness request path must be an absolute API path".into());
        }
        let body_bytes = body.as_ref().map(serde_json::to_vec).transpose()
            .map_err(|_| "could not serialize Exness request body".to_string())?
            .unwrap_or_default();
        let headers = self.signed_request_headers(
            method.as_str(), path, idempotency_key, &body_bytes,
        )?;
        let url = format!("{}{}", origin.trim_end_matches('/'), path);
        let mut request = self.http.request(method, &url).headers(headers)
            .header(reqwest::header::ACCEPT, "application/json");
        if body.is_some() {
            request = request.header(reqwest::header::CONTENT_TYPE, "application/json").body(body_bytes);
        }
        let response = request.send().await
            .map_err(|error| format!("Exness request transport failed: {error}"))?;
        let status = response.status();
        let bytes = response.bytes().await
            .map_err(|error| format!("Exness response read failed: {error}"))?;
        if bytes.len() > MAX_RESPONSE_BYTES {
            return Err("Exness response exceeded the 8 MiB safety limit".into());
        }
        let payload: Value = serde_json::from_slice(&bytes)
            .map_err(|_| "Exness API returned invalid JSON".to_string())?;
        if !status.is_success() {
            let code = payload.get("error_message").and_then(Value::as_str)
                .unwrap_or("unknown_error");
            return Err(format!("Exness API returned HTTP {} ({code})", status.as_u16()));
        }
        Ok(payload)
    }

    pub async fn open_position(
        &self, body: Value, idempotency_key: &str,
    ) -> Result<Value, String> {
        if !body.get("client_request_id").and_then(Value::as_str)
            .is_some_and(|value| !value.trim().is_empty() && value.len() <= 128) {
            return Err("Exness position requests require a stable client_request_id for transaction-event reconciliation".into());
        }
        // The account event stream must be live before any mutating request.
        self.ensure_transaction_stream().await?;
        let origin = self.resolve_access_point().await?;
        self.reserve_operation("open_position", idempotency_key).await?;
        let acknowledgement = match self.request_json_at(
            &origin, reqwest::Method::POST,
            &format!("/v1/trading/accounts/{}/positions", self.account_id),
            Some(body), idempotency_key,
        ).await {
            Ok(value) => value,
            Err(error) => {
                self.mark_operation_state_by_key(idempotency_key, "submission_unknown").await?;
                return Err(format!("Exness submission outcome is ambiguous or rejected ({error}); reconcile before any retry"));
            }
        };
        self.record_operation_ack(idempotency_key, "open_position", &acknowledgement).await?;
        Ok(acknowledgement)
    }

    /// Close all or part of an owner-verified open position. Exness returns an
    /// asynchronous ACK; final execution is delivered through the transaction stream.
    pub async fn close_position(
        &self, position_id: &str, volume: Option<rust_decimal::Decimal>, idempotency_key: &str,
    ) -> Result<Value, String> {
        if position_id.is_empty() || position_id.len() > 20
            || !position_id.bytes().all(|byte| byte.is_ascii_digit())
            || idempotency_key.len() < 5 || idempotency_key.len() > 128
            || !idempotency_key.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-' | b'~'))
            || volume.is_some_and(|quantity| quantity <= rust_decimal::Decimal::ZERO)
        {
            return Err("invalid Exness position close identity, volume or idempotency key".into());
        }
        self.ensure_transaction_stream().await?;
        let origin = self.resolve_access_point().await?;
        self.reserve_operation("close_position", idempotency_key).await?;
        let base_path = format!("/v1/trading/accounts/{}/positions/{position_id}", self.account_id);
        let path = if let Some(quantity) = volume {
            let mut query = url::form_urlencoded::Serializer::new(String::new());
            query.append_pair("volume", &quantity.normalize().to_string());
            format!("{base_path}?{}", query.finish())
        } else {
            base_path
        };
        let acknowledgement = match self.request_json_at(&origin, reqwest::Method::DELETE, &path, None, idempotency_key).await {
            Ok(value) => value,
            Err(error) => {
                self.mark_operation_state_by_key(idempotency_key, "submission_unknown").await?;
                return Err(format!("Exness close outcome is ambiguous or rejected ({error}); reconcile before any retry"));
            }
        };
        self.record_operation_ack(idempotency_key, "close_position", &acknowledgement).await?;
        Ok(acknowledgement)
    }

    /// Amend an active Exness order, including the SLTP order attached to a position.
    pub async fn modify_active_order(
        &self, order_id: &str, body: Value, idempotency_key: &str,
    ) -> Result<Value, String> {
        if order_id.is_empty() || order_id.len() > 20
            || !order_id.bytes().all(|byte| byte.is_ascii_digit())
            || idempotency_key.len() < 5 || idempotency_key.len() > 128
            || !idempotency_key.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-' | b'~'))
            || !body.as_object().is_some_and(|fields| {
                ["price", "stop_loss_price", "take_profit_price"].iter().any(|field| fields.contains_key(*field))
            })
        {
            return Err("invalid Exness order amendment identity, body or idempotency key".into());
        }
        self.ensure_transaction_stream().await?;
        let origin = self.resolve_access_point().await?;
        self.reserve_operation("modify_active_order", idempotency_key).await?;
        let acknowledgement = match self.request_json_at(
            &origin, reqwest::Method::PATCH,
            &format!("/v1/trading/accounts/{}/orders/{order_id}", self.account_id),
            Some(body), idempotency_key,
        ).await {
            Ok(value) => value,
            Err(error) => {
                self.mark_operation_state_by_key(idempotency_key, "submission_unknown").await?;
                return Err(format!("Exness amendment outcome is ambiguous or rejected ({error}); reconcile before any retry"));
            }
        };
        self.record_operation_ack(idempotency_key, "modify_active_order", &acknowledgement).await?;
        Ok(acknowledgement)
    }

    pub async fn get_operation_status(&self, operation_id: &str) -> Result<Value, String> {
        if operation_id.is_empty() || operation_id.len() > 20
            || !operation_id.bytes().all(|b| b.is_ascii_digit()) {
            return Err("invalid Exness operation ID".into());
        }
        let origin = self.resolve_access_point().await?;
        self.get_json_at(&origin, &format!(
            "/v1/trading/accounts/{}/operations/{operation_id}", self.account_id
        )).await
    }

    /// Resolve an asynchronous Exness operation without ever resubmitting it.
    /// Timeout and unknown provider states are surfaced as ambiguous outcomes.
    pub async fn wait_for_operation(
        &self,
        operation_id: &str,
        timeout: Duration,
    ) -> Result<Value, String> {
        if timeout.is_zero() || timeout > Duration::from_secs(120) {
            return Err("Exness operation polling timeout must be between 1ms and 120s".into());
        }
        let deadline = tokio::time::Instant::now() + timeout;
        let mut delay = Duration::from_millis(250);
        loop {
            let payload = self.get_operation_status(operation_id).await?;
            let status = payload.get("status")
                .or_else(|| payload.get("data").and_then(|data| data.get("status")))
                .and_then(Value::as_str)
                .map(|value| value.trim().to_ascii_lowercase())
                .ok_or_else(|| "Exness operation response omitted its authoritative status; outcome requires reconciliation".to_string())?;
            match status.as_str() {
                "confirmed" | "completed" | "executed" | "filled" => {
                    self.mark_operation_state(operation_id, "confirmed", Some(&payload)).await?;
                    return Ok(payload);
                }
                "rejected" | "failed" | "cancelled" | "canceled" => {
                    self.mark_operation_state(operation_id, &status, Some(&payload)).await?;
                    return Err(format!("Exness operation was definitively {status}"));
                }
                "pending" | "processing" | "accepted" | "in_progress" => {
                    self.mark_operation_state(operation_id, "pending", Some(&payload)).await?;
                }
                _ => {
                    self.mark_operation_state(operation_id, "reconciliation_required", Some(&payload)).await?;
                    return Err(format!("Exness returned unknown operation state '{status}'; outcome requires reconciliation"));
                }
            }
            let now = tokio::time::Instant::now();
            if now >= deadline {
                return Err("Exness operation remains pending at the polling deadline; outcome is ambiguous and must be reconciled without resubmission".into());
            }
            tokio::time::sleep(delay.min(deadline.saturating_duration_since(now))).await;
            delay = (delay * 2).min(Duration::from_secs(2));
        }
    }

    pub fn latest_cached_tick(&self, instrument: &str, max_age_ms: i64) -> Result<ExnessTick, String> {
        validate_instrument(instrument)?;
        let cache = EXNESS_TICK_CACHE.get_or_init(|| RwLock::new(HashMap::new()));
        let owner_uid = self.tick_persistence.as_ref().map(|(_, owner)| owner.as_str()).unwrap_or("unscoped");
        let tick = cache.read().map_err(|_| "Exness tick cache lock is poisoned")?
            .get(&(owner_uid.to_owned(), self.account_id.clone(), instrument.to_owned())).cloned()
            .ok_or_else(|| "no streamed Exness quote is available for this instrument".to_string())?;
        let age = timestamp_ms()?.saturating_sub(tick.observed_at_ms);
        if age < 0 || age > max_age_ms {
            return Err("latest Exness quote is stale".into());
        }
        Ok(tick)
    }

    /// Ensure one account-scoped provider WebSocket is running for this instrument.
    /// The stream task is shared by quote requests; callers only wait for its cache.
    pub async fn ensure_tick_stream(&self, instrument: &str) -> Result<(), String> {
        self.ensure_tick_streams(&[instrument.to_owned()]).await
    }

    /// Reconcile one account's complete desired symbol set onto a single
    /// provider WebSocket. A newly discovered symbol replaces the old socket
    /// with the union, so subscriptions grow dynamically without per-symbol
    /// connection fan-out.
    pub async fn ensure_tick_streams(&self, requested: &[String]) -> Result<(), String> {
        let owner_uid = self.tick_persistence.as_ref().map(|(_, owner)| owner.as_str())
            .ok_or_else(|| "Exness tick stream requires authenticated owner-scoped persistence".to_string())?;
        let key = format!("{}:{}", owner_uid, self.account_id);
        let streams = EXNESS_TICK_STREAMS.get_or_init(|| Mutex::new(HashMap::new()));
        let mut streams = streams.lock().await;
        let previous_instruments = streams.get(&key)
            .map(|state| state.instruments.clone())
            .unwrap_or_default();
        let instruments = reconcile_tick_subscription(&previous_instruments, requested)?;
        if instruments == previous_instruments
            && streams.get(&key).is_some_and(|state| !state.task.is_finished())
        {
            return Ok(());
        }
        if let Some(previous) = streams.remove(&key) {
            previous.task.abort();
        }
        let (database, _) = self.tick_persistence.as_ref()
            .ok_or_else(|| "Exness tick stream requires owner-scoped MongoDB persistence".to_string())?;
        let ticks = database.collection::<mongodb::bson::Document>("broker_market_ticks");
        ticks.create_index(mongodb::IndexModel::builder()
            .keys(mongodb::bson::doc! { "owner_uid": 1, "broker_id": 1, "account_id": 1, "instrument": 1, "provider_timestamp_ms": -1 })
            .build(), None).await.map_err(|_| "could not create Exness tick history lookup index".to_string())?;
        ticks.create_index(mongodb::IndexModel::builder()
            .keys(mongodb::bson::doc! { "received_at": 1 })
            .options(mongodb::options::IndexOptions::builder()
                .expire_after(Some(std::time::Duration::from_secs(30 * 24 * 60 * 60))).build())
            .build(), None).await.map_err(|_| "could not create Exness tick retention index".to_string())?;
        let (sender, mut receiver) = mpsc::channel(256);
        let persistence_client = self.clone();
        let drain = tokio::spawn(async move {
            while let Some(tick) = receiver.recv().await {
                if let Err(error) = persistence_client.persist_live_tick(&tick).await {
                    tracing::error!(account_id=%persistence_client.account_id, instrument=%tick.instrument, error=%error, "Exness tick persistence failed; stopping evidence stream");
                    break;
                }
            }
        });
        let client = self.clone();
        let mut subscribed_instruments = instruments.iter().cloned().collect::<Vec<_>>();
        subscribed_instruments.sort();
        let task_instruments = subscribed_instruments.clone();
        let task = tokio::spawn(async move {
            let result = client.stream_ticks_once(&task_instruments, sender).await;
            let _ = drain.await;
            if let Err(error) = result {
                tracing::warn!(account_id=%client.account_id, instruments=task_instruments.len(),
                    error=%error, "Exness account live tick stream stopped");
            }
        });
        streams.insert(key, ExnessTickStreamState { instruments, task });
        Ok(())
    }

    /// Start the account-scoped transaction stream before dispatch. The readiness
    /// acknowledgement confirms the signed WebSocket and subscription were sent.
    pub async fn ensure_transaction_stream(&self) -> Result<(), String> {
        let (database, owner_uid) = self.tick_persistence.as_ref()
            .ok_or_else(|| "Exness transaction stream requires authenticated MongoDB context".to_string())?;
        let key = format!("{}:{}", owner_uid, self.account_id);
        let streams = EXNESS_TRANSACTION_STREAMS.get_or_init(|| Mutex::new(HashMap::new()));
        let mut streams = streams.lock().await;
        if streams.get(&key).is_some_and(|task| !task.is_finished()) { return Ok(()); }
        if let Some(task) = streams.remove(&key) { task.abort(); }
        let collection = database.collection::<mongodb::bson::Document>("broker_execution_events");
        collection.create_index(mongodb::IndexModel::builder()
            .keys(mongodb::bson::doc! { "owner_uid": 1, "broker_id": 1, "account_id": 1, "client_request_id": 1 })
            .build(), None).await.map_err(|_| "could not create Exness transaction event index".to_string())?;
        collection.create_index(mongodb::IndexModel::builder()
            .keys(mongodb::bson::doc! { "received_at": 1 })
            .options(mongodb::options::IndexOptions::builder()
                .expire_after(Some(Duration::from_secs(180 * 24 * 60 * 60))).build())
            .build(), None).await.map_err(|_| "could not create Exness transaction event retention index".to_string())?;
        let (ready_tx, ready_rx) = tokio::sync::oneshot::channel();
        let client = self.clone();
        let task = tokio::spawn(async move {
            if let Err(error) = client.stream_transactions_once(ready_tx).await {
                tracing::error!(account_id=%client.account_id, error=%error, "Exness transaction event stream stopped; order fills remain unverified");
            }
        });
        streams.insert(key, task);
        match tokio::time::timeout(Duration::from_secs(5), ready_rx).await {
            Ok(Ok(Ok(()))) => Ok(()),
            Ok(Ok(Err(error))) => Err(error),
            Ok(Err(_)) => Err("Exness transaction stream ended before subscription readiness".into()),
            Err(_) => Err("timed out waiting for Exness transaction subscription readiness".into()),
        }
    }

    async fn stream_transactions_once(&self, ready: tokio::sync::oneshot::Sender<Result<(), String>>) -> Result<(), String> {
        let (database, owner_uid) = self.tick_persistence.as_ref()
            .ok_or_else(|| "Exness transaction stream has no authenticated persistence context".to_string())?;
        let path = format!("/v1/server-events/accounts/{}/ws/events", self.account_id);
        let headers = self.signed_get_headers(&path)?;
        let origin = self.resolve_access_point().await?;
        let mut ws_url = url::Url::parse(&origin).map_err(|_| "invalid Exness access point")?;
        ws_url.set_scheme("wss").map_err(|_| "could not set secure WebSocket scheme")?;
        ws_url.set_path(&path);
        ws_url.set_query(None);
        let mut request = ws_url.as_str().into_client_request().map_err(|_| "could not construct Exness transaction WebSocket request")?;
        for (name, value) in headers.iter() { request.headers_mut().insert(name.clone(), value.clone()); }
        request.headers_mut().insert(axum::http::header::USER_AGENT, HeaderValue::from_static("Funspot/1.0"));
        request.headers_mut().insert(HeaderName::from_static("sec-websocket-protocol"), HeaderValue::from_static("exness-ws-protocol"));
        let (mut socket, _) = match connect_async(request).await {
            Ok(value) => value,
            Err(error) => { let message = format!("Exness transaction WebSocket connection failed: {error}"); let _ = ready.send(Err(message.clone())); return Err(message); }
        };
        let subscription = serde_json::json!({
            "id": format!("qoin-transactions-{}", timestamp_ms()?),
            "subscribe": {"event":"transactions"}
        });
        if let Err(error) = socket.send(Message::Text(subscription.to_string().into())).await {
            let message = format!("Exness transaction subscription failed: {error}");
            let _ = ready.send(Err(message.clone())); return Err(message);
        }
        let mut ready = Some(ready);
        while let Some(message) = socket.next().await {
            match message.map_err(|error| format!("Exness transaction stream failed: {error}"))? {
                Message::Text(text) => {
                    let value: Value = serde_json::from_str(&text).map_err(|_| "Exness transaction stream returned invalid JSON".to_string())?;
                    if value.get("error_message").is_some() || value.get("error").is_some() {
                        let message = "Exness transaction stream returned a subscription error".to_string();
                        if let Some(sender) = ready.take() { let _ = sender.send(Err(message.clone())); }
                        return Err(message);
                    }
                    let event_type = value.get("event_type").and_then(Value::as_str).unwrap_or_default();
                    let subscription_ready = event_type == "trading_state_snapshot";
                    if !matches!(event_type, "transaction_event" | "trading_state_snapshot") { continue; }
                    let client_request_id = value.get("client_request_id").and_then(Value::as_str).unwrap_or_default();
                    let operation_id = value.get("operation_id").and_then(Value::as_str).unwrap_or_default();
                    let event_json = serde_json::to_vec(&value).map_err(|_| "could not serialize Exness transaction event".to_string())?;
                    let event_hash = format!("{:x}", Sha256::digest(&event_json));
                    // Keep each finalized event separately; one operation may contain multiple fills/events.
                    let event_id = format!("{}:{}:{}", owner_uid, self.account_id, event_hash);
                    let raw = mongodb::bson::to_bson(&value).map_err(|_| "Exness transaction event could not be encoded for MongoDB".to_string())?;
                    let received_at_ms = timestamp_ms()?;
                    let events = database.collection::<mongodb::bson::Document>("broker_execution_events");
                    events.update_one(mongodb::bson::doc! { "_id": &event_id }, mongodb::bson::doc! { "$set": {
                        "owner_uid": owner_uid, "broker_id": "exness", "account_id": &self.account_id,
                        "event_type": event_type, "client_request_id": client_request_id,
                        "operation_id": operation_id, "provider_event": raw, "received_at_ms": received_at_ms,
                        "received_at": mongodb::bson::DateTime::from_millis(received_at_ms),
                        "source": "exness_server_events_transactions"
                    } }, mongodb::options::UpdateOptions::builder().upsert(true).build()).await
                        .map_err(|_| "MongoDB could not persist Exness transaction event; fill reconciliation is unavailable".to_string())?;
                    if subscription_ready {
                        if let Some(sender) = ready.take() { let _ = sender.send(Ok(())); }
                    }
                    if event_type == "transaction_event" && !client_request_id.is_empty() {
                        let payload = value.get("payload").cloned().unwrap_or(Value::Null);
                        let payload_bson = mongodb::bson::to_bson(&payload).map_err(|_| "Exness transaction payload could not be encoded".to_string())?;
                        let orders = database.collection::<mongodb::bson::Document>("orders");
                        let update = orders.update_one(mongodb::bson::doc! {
                            "owner_uid": owner_uid, "client_order_id": client_request_id, "broker_id": "exness", "account_id": &self.account_id
                        }, mongodb::bson::doc! { "$set": {
                            "broker_transaction_event": payload_bson, "broker_transaction_event_type": event_type,
                            "provider_operation_id": operation_id, "broker_transaction_event_received_at_ms": received_at_ms
                        } }, None).await.map_err(|_| "MongoDB could not attach Exness transaction event to its owner order".to_string())?;
                        if update.matched_count == 0 {
                            tracing::warn!(account_id=%self.account_id, client_request_id=%client_request_id,
                                "Exness transaction event persisted without a matching owner order; it cannot verify an application fill");
                        }
                    }
                }
                Message::Ping(payload) => socket.send(Message::Pong(payload)).await.map_err(|error| format!("Exness transaction WebSocket pong failed: {error}"))?,
                Message::Close(_) => return Err("Exness transaction stream closed by provider".into()),
                _ => {}
            }
        }
        Err("Exness transaction stream ended unexpectedly".into())
    }

    pub async fn invalidate_access_point(&self) {
        self.access_points.lock().await.remove(&self.account_id);
    }

    async fn resolve_access_point(&self) -> Result<String, String> {
        if let Some(found) = self.access_points.lock().await.get(&self.account_id).cloned() {
            return Ok(found);
        }
        let path = format!("/v1/trading/access-point?account_id={}", self.account_id);
        let response = self.get_json_at(&self.discovery_base_url, &path).await?;
        let raw = response.get("access_point").and_then(Value::as_str)
            .ok_or_else(|| "Exness access-point discovery response omitted access_point".to_string())?;
        let access_point = validate_origin(raw, "Exness account access point")?;
        self.access_points.lock().await.insert(self.account_id.clone(), access_point.clone());
        Ok(access_point)
    }

    pub async fn get_limits(&self) -> Result<Value, String> {
        if let Some((observed_at, cached)) = self.limits_cache.lock().await.as_ref() {
            if observed_at.elapsed() < Duration::from_secs(300) {
                return Ok(cached.clone());
            }
        }
        let origin = self.resolve_access_point().await?;
        let limits = self.get_json_at(&origin, &format!(
            "/v1/configuration/accounts/{}/limits", self.account_id
        )).await?;
        *self.limits_cache.lock().await = Some((Instant::now(), limits.clone()));
        Ok(limits)
    }

    pub async fn get_account_details(&self) -> Result<Value, String> {
        let origin = self.resolve_access_point().await?;
        self.get_json_at(&origin, &format!("/v1/configuration/accounts/{}/account", self.account_id)).await
    }

    pub async fn get_snapshot(&self) -> Result<Value, String> {
        let origin = self.resolve_access_point().await?;
        self.get_json_at(&origin, &format!(
            "/v1/trading/accounts/{}/snapshot", self.account_id
        )).await
    }

    fn payments_origin(&self) -> Result<&str, String> {
        self.payments_base_url.as_deref()
            .ok_or_else(|| "Exness Payments API host is not configured; obtain it from Exness API onboarding".to_string())
    }

    fn validate_payment_account_id(account_id: &str) -> Result<(), String> {
        if account_id.is_empty() || account_id.len() > 32
            || !account_id.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err("Exness payment account number must contain 1 to 32 digits".into());
        }
        Ok(())
    }

    /// Reads the transferable balance from an Exness Payments API account.
    pub async fn get_payment_account_balance(&self, account_id: &str) -> Result<Value, String> {
        Self::validate_payment_account_id(account_id)?;
        let origin = self.payments_origin()?;
        self.get_json_at(origin, &format!("/v1/accounts/{account_id}/balance")).await
    }

    /// Moves funds between two accounts owned by this Exness client.
    /// Exness only supports its own platform accounts here; third-party terminal
    /// accounts are rejected by the provider and must never be treated as funded.
    pub async fn create_internal_transfer(
        &self,
        source_account: &str,
        destination_account: &str,
        amount: &str,
        idempotency_key: &str,
    ) -> Result<Value, String> {
        Self::validate_payment_account_id(source_account)?;
        Self::validate_payment_account_id(destination_account)?;
        if source_account == destination_account {
            return Err("Exness transfer source and destination must be different accounts".into());
        }
        let parsed_amount = rust_decimal::Decimal::from_str_exact(amount)
            .map_err(|_| "Exness transfer amount must be a positive decimal string".to_string())?;
        if parsed_amount <= rust_decimal::Decimal::ZERO || parsed_amount.scale() > 8 {
            return Err("Exness transfer amount must be positive with at most 8 decimal places".into());
        }
        let uuid_shape = idempotency_key.len() == 36
            && idempotency_key.bytes().enumerate().all(|(index, byte)| {
                if matches!(index, 8 | 13 | 18 | 23) { byte == b'-' }
                else { byte.is_ascii_hexdigit() }
            });
        if !uuid_shape {
            return Err("Exness transfer idempotency key must be a UUID".into());
        }
        let body = serde_json::json!({
            "destination_type":"own_account",
            "source_account":source_account,
            "destination_account":destination_account,
            "amount":parsed_amount.normalize().to_string()
        });
        let origin = self.payments_origin()?;
        self.request_json_at(
            origin,
            reqwest::Method::POST,
            "/v1/transfers",
            Some(body),
            idempotency_key,
        ).await
    }

    pub async fn get_internal_transfer_status(&self, transfer_id: &str) -> Result<Value, String> {
        if transfer_id.is_empty() || transfer_id.len() > 20
            || !transfer_id.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err("Exness transfer ID must be the numeric ID returned by Exness".into());
        }
        let origin = self.payments_origin()?;
        self.get_json_at(origin, &format!("/v1/transfers/{transfer_id}")).await
    }

    /// Returns every account deal in a bounded UTC interval. The API's opaque
    /// cursor is followed without altering it; exceeding the hard page cap fails
    /// closed so callers never mistake a partial daily-loss ledger for a full one.
    pub async fn get_deals_since(&self, from_ms: i64, to_ms: i64) -> Result<Vec<Value>, String> {
        if from_ms <= 0 || to_ms <= from_ms || to_ms > timestamp_ms()? {
            return Err("invalid Exness deal-history interval".into());
        }
        let limits = self.get_limits().await?;
        let limits_payload = limits.get("data").unwrap_or(&limits);
        let limits_object = limits_payload.get("limits").unwrap_or(limits_payload);
        let rest_limits = limits_object.get("rest").unwrap_or(limits_object);
        let methods = rest_limits.get("methods").and_then(Value::as_array)
            .ok_or_else(||"Exness API limits omitted REST method constraints".to_string())?;
        let method = methods.iter().find(|item| {
            item.get("api_operation_id").and_then(Value::as_str) == Some("getDealsHistory")
                || item.get("path").and_then(Value::as_str).is_some_and(|path|path.ends_with("/deals"))
        }).ok_or_else(||"Exness API limits omitted getDealsHistory constraints".to_string())?;
        let method_limits = method.get("limits")
            .ok_or_else(||"Exness did not publish safe deal-history age/range limits".to_string())?;
        let rate_limit = method.get("rate_limit")
            .ok_or_else(||"Exness did not publish getDealsHistory rate limits".to_string())?;
        let request_limit = rate_limit.get("limit").and_then(Value::as_u64)
            .filter(|value|*value>0).ok_or_else(||"Exness getDealsHistory request limit is invalid".to_string())?;
        let window_seconds = rate_limit.get("window_seconds").and_then(Value::as_u64)
            .filter(|value|*value>0).ok_or_else(||"Exness getDealsHistory rate window is invalid".to_string())?;
        let max_pages = usize::try_from(request_limit.min(100))
            .map_err(|_|"Exness getDealsHistory page limit overflow".to_string())?;
        let _rate_window_seconds = window_seconds;
        let read_days = |field: &str| -> Result<f64, String> {
            let value = method_limits.get(field)
                .and_then(Value::as_f64)
                .or_else(||method_limits.get(field).and_then(Value::as_str).and_then(|raw|raw.parse::<f64>().ok()))
                .ok_or_else(||format!("Exness deal-history limit {field} is unavailable"))?;
            if !value.is_finite() || value <= 0.0 {
                return Err(format!("Exness deal-history limit {field} is invalid"));
            }
            Ok(value)
        };
        let history_age_days = read_days("history_age_days")?;
        let history_range_days = read_days("history_range_days")?;
        let now = timestamp_ms()?;
        let requested_age_days = (now.saturating_sub(from_ms)) as f64 / 86_400_000.0;
        let requested_range_days = (to_ms.saturating_sub(from_ms)) as f64 / 86_400_000.0;
        if requested_age_days > history_age_days || requested_range_days > history_range_days {
            return Err("Exness account history limits do not cover the complete UTC-day risk window".into());
        }
        let from = chrono::DateTime::<chrono::Utc>::from_timestamp_millis(from_ms)
            .ok_or_else(|| "invalid Exness deal-history start time".to_string())?
            .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let to = chrono::DateTime::<chrono::Utc>::from_timestamp_millis(to_ms)
            .ok_or_else(|| "invalid Exness deal-history end time".to_string())?
            .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let origin = self.resolve_access_point().await?;
        let mut cursor: Option<String> = None;
        let mut deals = Vec::new();
        for _ in 0..max_pages {
            let path = if let Some(cursor_value) = cursor.as_deref() {
                let mut query = url::form_urlencoded::Serializer::new(String::new());
                query.append_pair("cursor", cursor_value);
                query.append_pair("limit", "200");
                format!("/v1/history/accounts/{}/deals?{}", self.account_id, query.finish())
            } else {
                let mut query = url::form_urlencoded::Serializer::new(String::new());
                query.append_pair("from", &from);
                query.append_pair("to", &to);
                query.append_pair("limit", "200");
                format!("/v1/history/accounts/{}/deals?{}", self.account_id, query.finish())
            };
            let payload = self.get_json_at(&origin, &path).await?;
            let items = payload.get("items").and_then(Value::as_array)
                .ok_or_else(|| "Exness deal-history response omitted items".to_string())?;
            for item in items {
                deals.push(item.get("deal").cloned().unwrap_or_else(|| item.clone()));
            }
            cursor = payload.get("next_cursor").and_then(Value::as_str)
                .filter(|value| !value.is_empty()).map(str::to_owned);
            let has_more = payload.get("has_more").and_then(Value::as_bool).unwrap_or(false);
            if has_more && cursor.is_none() {
                return Err("Exness deal history indicated more pages without a continuation cursor".into());
            }
            if cursor.is_none() { return Ok(deals); }
        }
        Err("Exness deal history exceeded the account-specific request budget or the 20,000-record safety limit".into())
    }

    pub async fn get_instruments(&self) -> Result<Vec<String>, String> {
        let origin = self.resolve_access_point().await?;
        let response = self.get_json_at(&origin, &format!("/v1/configuration/accounts/{}/instruments", self.account_id)).await?;
        let values = response.get("instruments").and_then(Value::as_array)
            .ok_or_else(|| "Exness instrument response omitted instruments".to_string())?;
        let mut instruments = Vec::with_capacity(values.len());
        for value in values {
            let symbol = value.as_str().ok_or_else(|| "Exness instrument list contains a non-string value".to_string())?;
            if symbol.is_empty() || symbol.len() > 11
                || !symbol.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
            {
                return Err("Exness instrument list contains an invalid symbol".into());
            }
            instruments.push(symbol.to_owned());
        }
        instruments.sort();
        instruments.dedup();
        Ok(instruments)
    }

    pub async fn get_instrument_conditions(&self, instrument: &str) -> Result<Value, String> {
        validate_instrument(instrument)?;
        let origin = self.resolve_access_point().await?;
        self.get_json_at(&origin, &format!(
            "/v1/configuration/accounts/{}/instruments/{}/conditions", self.account_id, instrument
        )).await
    }

    pub async fn get_candles(
        &self,
        instrument: &str,
        timeframe: &str,
        from: &str,
        to: Option<&str>,
        count: Option<i32>,
        price_type: &str,
    ) -> Result<Vec<Value>, String> {
        validate_instrument(instrument)?;
        if !matches!(timeframe, "S1"|"S5"|"S15"|"M1"|"M3"|"M5"|"M10"|"M15"|"M30"|"H1"|"H2"|"H4"|"D1"|"W1"|"MN") {
            return Err("unsupported Exness candle timeframe".into());
        }
        if !matches!(price_type, "bid"|"ask"|"both") {
            return Err("price_type must be bid, ask, or both".into());
        }
        if from.trim().is_empty() || from.len() > 40 || to.is_some_and(|value| value.len() > 40) {
            return Err("candle range timestamps are required and must be bounded".into());
        }
        if to.is_some() == count.is_some() {
            return Err("specify exactly one of to or count".into());
        }
        if count.is_some_and(|value| value == 0 || !(-1000..=1000).contains(&value)) {
            return Err("candle count must be between -1000 and 1000, excluding zero".into());
        }
        let limits = self.get_limits().await?;
        let candle_method_limits = limits.get("limits").and_then(|value| value.get("rest"))
            .and_then(|value| value.get("methods")).and_then(Value::as_array)
            .and_then(|methods| methods.iter().find(|method| {
                method.get("path").and_then(Value::as_str)
                    .is_some_and(|path| path.ends_with("/candles"))
            }))
            .and_then(|method| method.get("limits"));
        let candle_limit = candle_method_limits
            .and_then(|value| value.get("max_candles_per_request"))
            .and_then(Value::as_i64)
            .and_then(|value| i32::try_from(value).ok())
            .filter(|value| *value > 0)
            .ok_or_else(|| "Exness account limits omitted max_candles_per_request".to_string())?;
        if count.is_some_and(|value| value.abs() > candle_limit) {
            return Err(format!("requested candle count exceeds the account limit of {candle_limit}"));
        }
        let from_time = chrono::DateTime::parse_from_rfc3339(from)
            .map_err(|_| "from must be an RFC3339 timestamp with timezone")?;
        let now_seconds = chrono::Utc::now().timestamp();
        if let Some(max_age_days) = candle_method_limits.and_then(|value| value.get("history_age_days")).and_then(Value::as_i64) {
            if now_seconds.saturating_sub(from_time.timestamp()) > max_age_days.saturating_mul(86_400) {
                return Err(format!("requested candle history is older than the account limit of {max_age_days} days"));
            }
        }
        if let Some(to_value) = to {
            let to_time = chrono::DateTime::parse_from_rfc3339(to_value)
                .map_err(|_| "to must be an RFC3339 timestamp with timezone")?;
            if to_time <= from_time {
                return Err("candle from timestamp must be earlier than to".into());
            }
            let range_seconds = to_time.timestamp() - from_time.timestamp();
            if let Some(max_days) = candle_method_limits.and_then(|value| value.get("history_range_days")).and_then(Value::as_i64) {
                if range_seconds > max_days.saturating_mul(86_400) {
                    return Err(format!("requested candle range exceeds the account history range limit of {max_days} days"));
                }
            }
            let interval_seconds = match timeframe {
                "S1" => 1_i64, "S5" => 5, "S15" => 15, "M1" => 60, "M3" => 180,
                "M5" => 300, "M10" => 600, "M15" => 900, "M30" => 1800,
                "H1" => 3600, "H2" => 7200, "H4" => 14400, "D1" => 86400,
                "W1" => 604800, "MN" => 2592000, _ => 60,
            };
            let requested = (to_time.timestamp() - from_time.timestamp() + interval_seconds - 1) / interval_seconds;
            if requested > i64::from(candle_limit) {
                return Err(format!("requested candle range exceeds the account limit of {candle_limit}"));
            }
        }
        let query = {
            let mut serializer = url::form_urlencoded::Serializer::new(String::new());
            serializer.append_pair("instrument", instrument);
            serializer.append_pair("price_type", price_type);
            serializer.append_pair("timeframe", timeframe);
            serializer.append_pair("from", from);
            if let Some(to) = to { serializer.append_pair("to", to); }
            if let Some(count) = count { serializer.append_pair("count", &count.to_string()); }
            serializer.finish()
        };
        let path = format!("/v1/market-data/accounts/{}/candles?{}", self.account_id, query);
        let origin = self.resolve_access_point().await?;
        let response = self.get_json_at(&origin, &path).await?;
        response.get("candles").and_then(Value::as_array).cloned()
            .ok_or_else(|| "Exness candle response omitted candles".into())
    }

    pub async fn stream_ticks_once(
        &self,
        instruments: &[String],
        sender: mpsc::Sender<ExnessTick>,
    ) -> Result<(), String> {
        if instruments.is_empty() || instruments.len() > 100 {
            return Err("Exness tick subscription requires 1 to 100 instruments".into());
        }
        for instrument in instruments { validate_instrument(instrument)?; }
        let origin = self.resolve_access_point().await?;
        let account_path = format!("/v1/server-events/accounts/{}/ws/ticks", self.account_id);
        let headers = self.signed_get_headers(&account_path)?;
        let mut ws_url = url::Url::parse(&origin).map_err(|_| "invalid Exness access point")?;
        ws_url.set_scheme("wss").map_err(|_| "could not set secure WebSocket scheme")?;
        ws_url.set_path(&account_path);
        ws_url.set_query(None);
        let mut request = ws_url.as_str().into_client_request()
            .map_err(|_| "could not construct Exness WebSocket request")?;
        for (name, value) in headers.iter() {
            request.headers_mut().insert(name.clone(), value.clone());
        }
        request.headers_mut().insert(
            HeaderName::from_static("sec-websocket-protocol"),
            HeaderValue::from_static("exness-ws-protocol"),
        );
        let (mut socket, _) = connect_async(request).await
            .map_err(|error| format!("Exness tick WebSocket connection failed: {error}"))?;
        let subscription = serde_json::json!({
            "id": format!("qoin-ticks-{}", timestamp_ms()?),
            "subscribe": {"event":"ticks","instruments":instruments}
        });
        socket.send(Message::Text(subscription.to_string().into())).await
            .map_err(|error| format!("Exness tick subscription failed: {error}"))?;
        while let Some(message) = socket.next().await {
            match message.map_err(|error| format!("Exness tick stream failed: {error}"))? {
                Message::Text(text) => {
                    let value: Value = serde_json::from_str(&text)
                        .map_err(|_| "Exness tick stream returned invalid JSON".to_string())?;
                    if value.get("error_message").is_some() || value.get("error").is_some() {
                        return Err("Exness tick stream returned a subscription error".into());
                    }
                    if let Some(tick) = parse_exness_tick(&value) {
                        if !instruments.iter().any(|instrument| instrument == &tick.instrument) { continue; }
                        // The receiver persists the tick before publishing it to the quote cache.
                        sender.send(tick).await.map_err(|_| "Qoin tick receiver closed".to_string())?;
                    }
                }
                Message::Ping(payload) => socket.send(Message::Pong(payload)).await
                    .map_err(|error| format!("Exness WebSocket pong failed: {error}"))?,
                Message::Close(_) => return Err("Exness tick stream closed by provider".into()),
                _ => {}
            }
        }
        Err("Exness tick stream ended unexpectedly".into())
    }
}

fn reconcile_tick_subscription(
    existing: &HashSet<String>,
    requested: &[String],
) -> Result<HashSet<String>, String> {
    if requested.is_empty() || requested.len() > 100 {
        return Err("Exness tick subscription requires 1 to 100 instruments".into());
    }
    for instrument in requested { validate_instrument(instrument)?; }
    let requested_set = requested.iter().cloned().collect::<HashSet<_>>();
    let mut desired = existing.clone();
    desired.extend(requested_set.iter().cloned());
    // The provider caps each WebSocket subscription at 100 symbols. If the
    // catalogue is larger, rotate to the scanner's next bounded window instead
    // of permanently pinning the first 100 instruments.
    if desired.len() > 100 {
        desired = requested_set;
    }
    Ok(desired)
}

fn validate_instrument(instrument: &str) -> Result<(), String> {
    if instrument.is_empty() || instrument.len() > 11
        || !instrument.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    {
        return Err("invalid Exness instrument identifier".into());
    }
    Ok(())
}


/// Bounded candle-page adapter for Exness Forex history. Candles are fetched
/// in short intervals on demand and converted to quote-proxy observations;
/// no synthetic aggressor side, traded volume or order-book depth is invented.
fn exness_candle_limits(limits: &Value) -> Option<(u32, u64)> {
    let payload = limits.get("data").unwrap_or(limits);
    let limits_payload = payload.get("limits").unwrap_or(payload);
    let rest_limits = limits_payload.get("rest").unwrap_or(limits_payload);
    let methods = rest_limits.get("methods")?.as_array()?;
    let method = methods.iter().find(|item| {
        item.get("api_operation_id").and_then(Value::as_str)
            .is_some_and(|id| id.to_ascii_lowercase().contains("candle"))
            || item.get("path").and_then(Value::as_str)
                .is_some_and(|path| path.ends_with("/candles"))
    })?;
    let count = method.get("limits")?.get("max_candles_per_request")?.as_u64()?;
    let count = u32::try_from(count).ok().filter(|value| *value >= 2 && *value <= 10_000)?;
    let interval_for = |rate: &Value| -> Option<u64> {
        let limit = rate.get("limit")?.as_u64()?;
        let window_seconds = rate.get("window_seconds")?.as_f64()?;
        if limit == 0 || !window_seconds.is_finite() || window_seconds <= 0.0 { return None; }
        let milliseconds = (window_seconds * 1_000.0 / limit as f64).ceil();
        (milliseconds.is_finite() && milliseconds >= 1.0 && milliseconds <= 60_000.0)
            .then_some(milliseconds as u64)
    };
    let method_interval = interval_for(method.get("rate_limit")?)?;
    let global_interval = rest_limits.get("global_account_rate").and_then(interval_for).unwrap_or(1);
    Some((count, method_interval.max(global_interval)))
}

fn extract_text_value(value: &Value, keys: &[&str]) -> Option<String> {
    fn visit(value: &Value, keys: &[&str], depth: u8) -> Option<String> {
        if depth == 0 {
            return None;
        }
        if let Some(object) = value.as_object() {
            for key in keys {
                if let Some(raw) = object.get(*key).and_then(Value::as_str) {
                    let value = raw.trim();
                    if !value.is_empty() {
                        return Some(value.to_owned());
                    }
                }
            }
            for child in object.values() {
                if let Some(value) = visit(child, keys, depth - 1) {
                    return Some(value);
                }
            }
        } else if let Some(array) = value.as_array() {
            for child in array {
                if let Some(value) = visit(child, keys, depth - 1) {
                    return Some(value);
                }
            }
        }
        None
    }
    visit(value, keys, 5)
}

fn extract_decimal_value(value: &Value, keys: &[&str]) -> Option<rust_decimal::Decimal> {
    fn visit(value: &Value, keys: &[&str], depth: u8) -> Option<rust_decimal::Decimal> {
        if depth == 0 {
            return None;
        }
        if let Some(object) = value.as_object() {
            for key in keys {
                let Some(raw) = object.get(*key) else { continue; };
                let text = raw
                    .as_str()
                    .map(str::to_owned)
                    .or_else(|| raw.as_number().map(ToString::to_string));
                if let Some(parsed) = text.and_then(|text| text.parse::<rust_decimal::Decimal>().ok())
                    .filter(|number| *number > rust_decimal::Decimal::ZERO)
                {
                    return Some(parsed);
                }
            }
            for child in object.values() {
                if let Some(number) = visit(child, keys, depth - 1) {
                    return Some(number);
                }
            }
        } else if let Some(array) = value.as_array() {
            for child in array {
                if let Some(number) = visit(child, keys, depth - 1) {
                    return Some(number);
                }
            }
        }
        None
    }
    visit(value, keys, 5)
}

fn extract_u32_value(value: &Value, keys: &[&str]) -> Option<u32> {
    fn visit(value: &Value, keys: &[&str], depth: u8) -> Option<u32> {
        if depth == 0 {
            return None;
        }
        if let Some(object) = value.as_object() {
            for key in keys {
                let Some(raw) = object.get(*key) else { continue; };
                let parsed = raw
                    .as_u64()
                    .and_then(|number| u32::try_from(number).ok())
                    .or_else(|| raw.as_str().and_then(|text| text.parse::<u32>().ok()));
                if let Some(number) = parsed {
                    return Some(number);
                }
            }
            for child in object.values() {
                if let Some(number) = visit(child, keys, depth - 1) {
                    return Some(number);
                }
            }
        } else if let Some(array) = value.as_array() {
            for child in array {
                if let Some(number) = visit(child, keys, depth - 1) {
                    return Some(number);
                }
            }
        }
        None
    }
    visit(value, keys, 5)
}

fn extract_currency_code(value: &Value, keys: &[&str]) -> Option<String> {
    fn visit(value: &Value, keys: &[&str], depth: u8) -> Option<String> {
        if depth == 0 { return None; }
        if let Some(object) = value.as_object() {
            for key in keys {
                if let Some(raw) = object.get(*key).and_then(Value::as_str) {
                    let code = raw.trim().to_ascii_uppercase();
                    if code.len() == 3 && code.bytes().all(|byte| byte.is_ascii_alphabetic()) {
                        return Some(code);
                    }
                }
            }
            for child in object.values() {
                if let Some(code) = visit(child, keys, depth - 1) { return Some(code); }
            }
        } else if let Some(array) = value.as_array() {
            for child in array {
                if let Some(code) = visit(child, keys, depth - 1) { return Some(code); }
            }
        }
        None
    }
    visit(value, keys, 5)
}

pub(crate) struct ExnessHistoricalCandleStream {
    client: ExnessApiClient,
    instrument: String,
    timeframe: String,
    bar_interval_ms: i64,
    request_interval: Duration,
    request_pacer: Arc<tokio::sync::Mutex<Option<Instant>>>,
    intervals: std::collections::VecDeque<(i64, i64)>,
    pending: std::collections::VecDeque<crate::models::MarketEvent>,
}

impl ExnessHistoricalCandleStream {
    pub(crate) fn new(
        client: ExnessApiClient,
        instrument: String,
        timeframe: String,
        from_ms: i64,
        to_ms: i64,
        max_candles_per_request: u32,
        request_interval_ms: u64,
        request_pacer: Arc<tokio::sync::Mutex<Option<Instant>>>,
    ) -> Result<Self, String> {
        if from_ms <= 0 || to_ms <= from_ms
            || !matches!(timeframe.as_str(), "M1" | "M5" | "M15" | "M30" | "H1" | "H4" | "D1")
        {
            return Err("Exness historical stream requires a supported timeframe and bounded range".into());
        }
        let interval_ms = match timeframe.as_str() {
            "M1" => 60_000_i64, "M5" => 300_000, "M15" => 900_000,
            "M30" => 1_800_000, "H1" => 3_600_000, "H4" => 14_400_000,
            "D1" => 86_400_000, _ => unreachable!(),
        };
        if !(2..=10_000).contains(&max_candles_per_request) {
            return Err("Exness configured candle limit must be between 2 and 10000".into());
        }
        let page_intervals = i64::from(max_candles_per_request - 1);
        let page_ms = interval_ms.saturating_mul(page_intervals);
        let mut intervals = std::collections::VecDeque::new();
        let mut cursor = from_ms;
        while cursor <= to_ms {
            let end = cursor.saturating_add(page_ms).min(to_ms);
            intervals.push_back((cursor, end));
            if end == to_ms { break; }
            cursor = end.saturating_add(1);
        }
        Ok(Self {
            client,
            instrument,
            timeframe,
            bar_interval_ms: interval_ms,
            request_interval: Duration::from_millis(request_interval_ms.max(1)),
            request_pacer,
            intervals,
            pending: std::collections::VecDeque::new(),
        })
    }

    fn candle_timestamp(row: &serde_json::Value) -> Option<i64> {
        let value = ["time_ms", "timestamp_ms", "time", "timestamp", "from", "t"]
            .iter().find_map(|key| row.get(*key))?;
        if let Some(raw) = value.as_str() {
            if let Ok(parsed) = chrono::DateTime::parse_from_rfc3339(raw) {
                return Some(parsed.timestamp_millis());
            }
            if let Ok(number) = raw.parse::<i64>() {
                return Some(if number > 10_000_000_000 { number } else { number.saturating_mul(1000) });
            }
        }
        value.as_i64().map(|number| {
            if number > 10_000_000_000 { number } else { number.saturating_mul(1000) }
        })
    }

    fn candle_number(value: Option<&serde_json::Value>) -> Option<f64> {
        value.and_then(|item| item.as_f64().or_else(|| {
            item.as_str().and_then(|raw| raw.parse::<f64>().ok())
        })).filter(|number| number.is_finite() && *number > 0.0)
    }

    fn close_value(row: &serde_json::Value, side: &str) -> Option<f64> {
        let value = row.get(side);
        Self::candle_number(value.and_then(|item| {
            item.get("close").or_else(|| item.get("c"))
                .or_else(|| item.as_array().and_then(|values| values.last())).or(Some(item))
        }))
    }

    async fn load_next_page(&mut self) -> Result<bool, String> {
        while let Some((from_ms, to_ms)) = self.intervals.pop_front() {
            // Provider candle timestamps identify bar opens. Shift the requested
            // open-time interval back one bar and timestamp each observation at
            // its close so the engine never consumes a candle before it completed.
            let request_from_ms = from_ms.saturating_sub(self.bar_interval_ms);
            let request_to_ms = to_ms.saturating_sub(self.bar_interval_ms).saturating_add(1);
            let from = chrono::DateTime::<chrono::Utc>::from_timestamp_millis(request_from_ms)
                .ok_or_else(|| "Exness page start timestamp is invalid".to_owned())?
                .to_rfc3339();
            let to = chrono::DateTime::<chrono::Utc>::from_timestamp_millis(request_to_ms)
                .ok_or_else(|| "Exness page end timestamp is invalid".to_owned())?
                .to_rfc3339();
            {
                let mut last_request = self.request_pacer.lock().await;
                if let Some(previous) = *last_request {
                    let elapsed = previous.elapsed();
                    if elapsed < self.request_interval {
                        tokio::time::sleep(self.request_interval - elapsed).await;
                    }
                }
                *last_request = Some(Instant::now());
            }
            let rows = self.client.get_candles(
                &self.instrument, &self.timeframe, &from, Some(&to), None, "both",
            ).await?;
            let mut events = Vec::with_capacity(rows.len());
            for (index, row) in rows.iter().enumerate() {
                let open_timestamp = Self::candle_timestamp(row)
                    .ok_or_else(|| format!("Exness candle {index} omitted a valid timestamp"))?;
                let timestamp = open_timestamp.saturating_add(self.bar_interval_ms);
                if timestamp < from_ms || timestamp > to_ms {
                    continue;
                }
                let bid = Self::close_value(row, "bid")
                    .or_else(|| Self::candle_number(row.get("bid_close")));
                let ask = Self::close_value(row, "ask")
                    .or_else(|| Self::candle_number(row.get("ask_close")));
                let close = Self::candle_number(row.get("close").or_else(|| row.get("c")));
                let valid_quote = matches!((bid, ask), (Some(bid), Some(ask)) if ask >= bid);
                let price = if valid_quote {
                    bid.zip(ask).map(|(bid, ask)| (bid + ask) / 2.0)
                } else {
                    close.or(bid).or(ask)
                };
                if price.is_none() {
                    return Err(format!("Exness candle {index} contains no usable close or bid/ask quote"));
                }
                events.push(crate::models::MarketEvent {
                    event_id: format!("exness-candle:{timestamp}"),
                    venue: "exness".into(),
                    symbol: self.instrument.clone(),
                    event_type: if valid_quote { "book" } else { "mark_price" }.into(),
                    ts_ms: timestamp,
                    price,
                    size: None,
                    side: None,
                    bid: if valid_quote { bid } else { None },
                    ask: if valid_quote { ask } else { None },
                    bid_size: None,
                    ask_size: None,
                    funding_rate: None,
                    open_interest: None,
                    liquidation_side: None,
                });
            }
            events.sort_by(|left, right| left.ts_ms.cmp(&right.ts_ms)
                .then_with(|| left.event_id.cmp(&right.event_id)));
            self.pending.extend(events);
            if !self.pending.is_empty() {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

#[async_trait]
impl crate::state_paced_backtest::HistoricalStream for ExnessHistoricalCandleStream {
    async fn next_event(&mut self) -> Result<Option<crate::models::MarketEvent>, String> {
        if let Some(event) = self.pending.pop_front() {
            return Ok(Some(event));
        }
        if !self.load_next_page().await? {
            return Ok(None);
        }
        Ok(self.pending.pop_front())
    }
}

#[derive(Debug, Deserialize)]
pub(crate) struct ExnessStatePacedBacktestRequest {
    pub(crate) account_id: String,
    pub(crate) instrument: String,
    pub(crate) asset_class: String,
    pub(crate) timeframe: Option<String>,
    pub(crate) from_ms: i64,
    pub(crate) to_ms: i64,
    pub(crate) max_events: Option<i64>,
    pub(crate) window_minutes: Option<u32>,
    pub(crate) initial_capital: Option<f64>,
    pub(crate) fee_bps: Option<f64>,
    pub(crate) slippage_bps: Option<f64>,
    pub(crate) latency_ms: Option<i64>,
    pub(crate) max_participation_rate: Option<f64>,
    pub(crate) market_impact_bps: Option<f64>,
}

pub(crate) async fn run_exness_state_paced_backtest(
    State(state): State<crate::models::AppState>,
    headers: HeaderMap,
    Json(request): Json<ExnessStatePacedBacktestRequest>,
) -> impl IntoResponse {
    let asset_class = request.asset_class.trim().to_ascii_lowercase();
    let instrument = request.instrument.trim().to_ascii_uppercase();
    let timeframe = request.timeframe.as_deref().unwrap_or("M1").trim().to_ascii_uppercase();
    let max_events = request.max_events.unwrap_or(250_000);
    let interval_ms = match timeframe.as_str() {
        "M1" => 60_000_i64, "M5" => 300_000, "M15" => 900_000,
        "M30" => 1_800_000, "H1" => 3_600_000, "H4" => 14_400_000,
        "D1" => 86_400_000, _ => 60_000,
    };
    let minimum_window_ms = interval_ms.saturating_mul(state.state_paced_config.min_observations as i64);
    let minimum_window_minutes = ((minimum_window_ms + 59_999) / 60_000) as u32;
    let window_minutes = request.window_minutes.unwrap_or(minimum_window_minutes);
    if i64::from(window_minutes) * 60_000 < minimum_window_ms || window_minutes > 43_200 {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({
            "error":format!("decision window must contain at least {} candles for this timeframe", state.state_paced_config.min_observations),
            "minimum_window_minutes":minimum_window_minutes
        })));
    }
    let mut state_paced_config = state.state_paced_config.clone();
    state_paced_config.window_ms = i64::from(window_minutes) * 60_000;
    state_paced_config.max_feed_gap_ms = interval_ms.saturating_mul(2);
    if asset_class != "forex" || instrument.is_empty() || instrument.len() > 11
        || !instrument.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
        || request.from_ms <= 0 || request.to_ms <= request.from_ms
        || !(1..=1_000_000).contains(&max_events)
    {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({
            "error":"Exness streaming supports Forex instruments with a positive bounded range and max_events 1..=1000000"
        })));
    }
    let owner_uid = match authenticated_owner_uid_or_backtest_worker(&state, &headers).await {
        Ok(uid) => uid,
        Err(status) => return (status, Json(serde_json::json!({"error":"valid Qoin sign-in is required"}))),
    };
    let client = match authorized_client(&state, &headers, &request.account_id).await {
        Ok(client) => client,
        Err((status, message)) => return (status, Json(serde_json::json!({"error":message}))),
    };
    let account_details = match client.get_account_details().await {
        Ok(value) => value,
        Err(error) => return (StatusCode::BAD_GATEWAY, Json(serde_json::json!({"error":format!("Exness account currency lookup failed: {error}")}))),
    };
    let account_currency = match extract_currency_code(
        &account_details, &["currency", "account_currency", "accountCurrency", "currency_code", "currencyCode"],
    ) {
        Some(value) => value,
        None => return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({"error":"Exness account currency could not be verified; backtest was stopped rather than assuming a currency"}))),
    };
    let candle_limits = match client.get_limits().await {
        Ok(value) => value,
        Err(error) => return (StatusCode::BAD_GATEWAY, Json(serde_json::json!({"error":format!("Exness candle limits lookup failed: {error}")}))),
    };
    let (max_candles_per_request, request_interval_ms) = match exness_candle_limits(&candle_limits) {
        Some(value) => value,
        None => return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({"error":"Exness API limits did not provide valid candle page and rate limits; refusing to guess provider limits"}))),
    };
    let request_pacer = Arc::new(tokio::sync::Mutex::new(None));
    let instrument_conditions = match client.get_instrument_conditions(&instrument).await {
        Ok(value) => value,
        Err(error) => return (StatusCode::BAD_GATEWAY, Json(serde_json::json!({"error":format!("Exness instrument currency lookup failed: {error}")}))),
    };
    let quote_currency = match extract_currency_code(
        &instrument_conditions, &["profit_currency", "profitCurrency", "currency_profit", "currencyProfit", "quote_currency", "quoteCurrency"],
    ) {
        Some(value) => value,
        None => return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({"error":"Exness instrument quote currency could not be verified; backtest was stopped rather than assuming a currency"}))),
    };
    if account_currency != quote_currency {
        return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({
            "error":"historical FX conversion is unavailable; the Exness account currency must match the instrument profit/quote currency",
            "account_currency":account_currency,
            "instrument_quote_currency":quote_currency
        })));
    }
    let category = extract_text_value(&instrument_conditions, &["category"])
        .unwrap_or_default();
    let base_currency = match extract_currency_code(&instrument_conditions, &["base_currency", "baseCurrency"]) {
        Some(value) => value,
        None => return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({
            "error":"Exness instrument base currency is unavailable; refusing to infer it from the symbol"
        }))),
    };
    let contract_multiplier = match extract_decimal_value(&instrument_conditions, &["contract_size", "contractSize"]) {
        Some(value) => value,
        None => return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({
            "error":"Exness instrument contract size is unavailable"
        }))),
    };
    let minimum_volume = match extract_decimal_value(&instrument_conditions, &["volume_min", "volumeMin"]) {
        Some(value) => value,
        None => return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({
            "error":"Exness instrument minimum volume is unavailable"
        }))),
    };
    let quantity_step = match extract_decimal_value(&instrument_conditions, &["volume_step", "volumeStep"]) {
        Some(value) => value,
        None => return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({
            "error":"Exness instrument volume step is unavailable"
        }))),
    };
    let point_digits = match extract_u32_value(&instrument_conditions, &["point_digits", "pointDigits"])
        .filter(|digits| *digits <= 12) {
        Some(value) => value,
        None => return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({
            "error":"Exness instrument price precision is unavailable or invalid"
        }))),
    };
    if !category.eq_ignore_ascii_case("Forex") {
        return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({
            "error":"Exness historical candle backtesting currently supports Forex instruments only",
            "provider_category":category
        })));
    }
    let proposed_definition = crate::market_instrument::InstrumentDefinition {
        instrument_id: format!("exness:{instrument}"),
        market_class: crate::market_instrument::MarketClass::Forex,
        venue_id: "exness".to_owned(),
        native_symbol: instrument.clone(),
        underlying_instrument_id: None,
        base_currency: Some(base_currency),
        quote_currency: quote_currency.clone(),
        settlement_currency: quote_currency.clone(),
        contract_multiplier,
        tick_size: rust_decimal::Decimal::new(1, point_digits),
        quantity_step,
        expiry_ts_ms: None,
        strike_price: None,
        option_right: None,
        settlement_type: None,
    };
    let canonical = match crate::state_paced_backtest::register_or_resolve_canonical_market_instrument(
        &state.market_instrument_definitions, proposed_definition,
    ).await {
        Ok(definition) => definition,
        Err(error) => return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({"error":error}))),
    };
    if canonical.market_class != crate::market_instrument::MarketClass::Forex
        || canonical.quote_currency != quote_currency
        || canonical.settlement_currency != account_currency
    {
        return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({
            "error":"canonical Exness instrument must be Forex and match the verified quote and settlement currencies",
            "canonical_market_class":canonical.market_class,
            "account_currency":account_currency,
            "provider_quote_currency":quote_currency
        })));
    }
    let contract_multiplier_f64 = match contract_multiplier.to_string().parse::<f64>()
        .ok().filter(|value| value.is_finite() && *value > 0.0) {
        Some(value) => value,
        None => return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({
            "error":"Exness contract size cannot be represented safely by the backtest simulator"
        }))),
    };
    let market_profile = match crate::state_paced_backtest::market_profile_for_definition(&canonical) {
        Ok(profile) => profile,
        Err(error) => return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({"error":error}))),
    };
    let metadata = crate::state_paced_backtest::WindowSourceMetadata {
        provider: "exness_account_historical_candles".into(),
        dataset_id: None,
        symbol: instrument.clone(),
        venue: "exness".into(),
        instrument_id: Some(canonical.instrument_id.clone()),
        market_profile: Some(market_profile),
        data_mode: crate::state_paced::BacktestDataMode::Proxy,
        range_start_ms: Some(request.from_ms),
        range_end_ms: Some(request.to_ms),
    };
    let captured_events = crate::state_paced_backtest::new_captured_event_buffer();
    let first_stream = match ExnessHistoricalCandleStream::new(
        client.clone(), instrument.clone(), timeframe.clone(), request.from_ms, request.to_ms,
        max_candles_per_request, request_interval_ms, request_pacer.clone(),
    ) {
        Ok(stream) => stream,
        Err(error) => return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":error}))),
    };
    let capturing_stream = crate::state_paced_backtest::CapturingHistoricalStream::new(
        first_stream, captured_events.clone(),
    );
    let mut source = match crate::state_paced_backtest::StreamingHistoricalWindowSource::new(
        metadata.clone(), capturing_stream, max_events,
    ) {
        Ok(source) => source,
        Err(error) => return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":error}))),
    };
    let mut result = match crate::state_paced_backtest::run_state_paced_backtest(
        &mut source, &state_paced_config, &state.signal_config,
        crate::state_paced::DEFAULT_MODEL_VERSION,
    ).await {
        Ok(result) => result,
        Err(error) => return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({"error":error}))),
    };
    if result.valid_windows < state_paced_config.min_valid_windows {
        return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({
            "error":"insufficient valid state-paced windows for a meaningful backtest",
            "valid_windows":result.valid_windows,
            "required_valid_windows":state_paced_config.min_valid_windows,
            "window_minutes":window_minutes
        })));
    }
    drop(source);
    let market_events = match crate::state_paced_backtest::take_captured_events(captured_events) {
        Ok(events) => events,
        Err(error) => return (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({"error":error}))),
    };
    let mut replay_events = Vec::with_capacity(market_events.len());
    for event in market_events {
        replay_events.push(crate::backtest::ReplayEvent {
            event_id:event.event_id, venue:event.venue, symbol:event.symbol,
            event_type:event.event_type, ts_ms:event.ts_ms,
            price:event.price.map(|price| price * contract_multiplier_f64), size:event.size,
            side:event.side,
            bid:event.bid.map(|price| price * contract_multiplier_f64),
            ask:event.ask.map(|price| price * contract_multiplier_f64),
            bid_size:event.bid_size, ask_size:event.ask_size, funding_rate:event.funding_rate,
            open_interest:event.open_interest, liquidation_side:event.liquidation_side,
        });
    }
    let mut execution = match crate::backtest::replay_with_state_paced_decisions(
        replay_events, &result.decisions, crate::state_paced::DEFAULT_MODEL_VERSION,
        request.initial_capital.unwrap_or(10_000.0), request.fee_bps.unwrap_or(10.0),
        request.slippage_bps.unwrap_or(5.0), request.latency_ms.unwrap_or(0),
        request.max_participation_rate.unwrap_or(0.10), request.market_impact_bps.unwrap_or(5.0),
    ) {
        Ok(value) => value,
        Err(error) => return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({"error":error}))),
    };
    for fill in &mut execution.fills {
        fill.price /= contract_multiplier_f64;
    }
    for point in &mut execution.equity_curve {
        point.mark_price /= contract_multiplier_f64;
    }
    execution.assumptions.push(format!(
        "Exness contract size {contract_multiplier} is applied to notional and PnL; simulator quantities are broker lots."
    ));
    if let Some(config) = result.run.config.as_object_mut() {
        config.insert("owner_uid".into(), serde_json::json!(owner_uid));
        config.insert("source_kind".into(), serde_json::json!("provider_historical_stream"));
        config.insert("asset_class".into(), serde_json::json!("forex"));
        config.insert("window_minutes".into(), serde_json::json!(window_minutes));
        config.insert("broker_id".into(), serde_json::json!("exness"));
        config.insert("account_id".into(), serde_json::json!(request.account_id));
        config.insert("account_currency".into(), serde_json::json!(account_currency));
        config.insert("instrument_quote_currency".into(), serde_json::json!(quote_currency));
        config.insert("timeframe".into(), serde_json::json!(request.timeframe.unwrap_or_else(|| "M1".into())));
        config.insert("max_candles_per_request".into(), serde_json::json!(max_candles_per_request));
        config.insert("provider_request_interval_ms".into(), serde_json::json!(request_interval_ms));
        config.insert("execution_assumptions".into(), serde_json::json!({
            "initial_capital":request.initial_capital.unwrap_or(10_000.0),
            "fee_bps":request.fee_bps.unwrap_or(10.0),
            "slippage_bps":request.slippage_bps.unwrap_or(5.0),
            "latency_ms":request.latency_ms.unwrap_or(0),
            "max_participation_rate":request.max_participation_rate.unwrap_or(0.10),
            "market_impact_bps":request.market_impact_bps.unwrap_or(5.0),
            "quote_only_fill_assumption":"without displayed depth, each quote observation fills at most max_participation_rate of the original target order; no depth is fabricated",
            "position_quantity_unit":"broker_lots",
            "contract_size":contract_multiplier,
            "minimum_volume":minimum_volume,
            "volume_step":quantity_step,
            "minimum_volume_and_step_enforcement":"reported from verified Exness conditions; order sizing is not yet rounded to broker lot increments",
            "price_tick_size":rust_decimal::Decimal::new(1, point_digits),
            "price_precision_digits":point_digits,
            "simulated_capital_currency":account_currency,
            "instrument_quote_currency":quote_currency,
            "broker_lot_step_and_margin":"lot minimum/step enforcement and margin are not modeled in this candle-proxy route",
            "commission_schedule":"Exness commission_settings are not applied; the configured fee_bps assumption is used",
            "price_tick_enforcement":"provider point_digits are recorded but simulated execution prices are not rounded to broker ticks",
            "swap_and_sessions":"historical swap/rollover charges and broker session calendar are not modeled",
            "margin_model":"1x cash-equivalent long/short exposure; leverage and margin calls are not modeled",
            "live_orders_submitted":false
        }));
    }
    result.run.aggregate_metrics["execution"] = serde_json::json!({
        "mode":"simulated_only","orders_submitted":false,"fills":execution.fills.len(),
        "trade_count":execution.trade_count,"initial_capital":execution.initial_capital,
        "final_equity":execution.final_equity,"net_pnl":execution.net_pnl,
        "net_return_pct":execution.net_return_pct,"max_drawdown_pct":execution.max_drawdown_pct,
        "sharpe_ratio":execution.sharpe_ratio,"win_rate_pct":execution.win_rate_pct,
        "profit_factor":execution.profit_factor,"fees_paid":execution.fees_paid,
        "slippage_paid":execution.slippage_paid,"market_impact_paid":execution.market_impact_paid
    });
    result.run.run_id = crate::state_paced_backtest::deterministic_backtest_run_id(
        &result.run.dataset_hash, &result.run.model_version, &result.run.config,
    );
    if crate::handlers::should_persist_backtest_run(&headers) {
    let persisted_fill_count = match crate::state_paced_backtest::persist_backtest_fills_once(
        &state.backtest_fills, &owner_uid, &result.run.run_id, &execution.fills,
    ).await {
        Ok(count) => count,
        Err(error) => {
            tracing::error!(error=%error,run_id=%result.run.run_id,"Exness streaming backtest fill persistence failed");
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"backtest fill persistence failed; result was not published"})));
        }
    };
    if persisted_fill_count != execution.fills.len() {
        tracing::error!(run_id=%result.run.run_id,expected=execution.fills.len(),persisted=persisted_fill_count,"Exness backtest fill persistence count mismatch");
        return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"backtest fill persistence verification failed"})));
    }
    if let Err(error) = crate::state_paced_backtest::persist_backtest_run_once(&state.backtest_runs, &result.run).await {
        tracing::error!(error=%error,run_id=%result.run.run_id,"Exness streaming backtest metadata persistence failed");
        return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"backtest run metadata persistence failed"})));
    }
    if let Err(error) = crate::state_paced_backtest::prune_backtest_runs(
        &state.backtest_runs, state.state_paced_config.backtest_retention,
    ).await {
        tracing::error!(error=%error,"state-paced backtest retention cleanup failed");
        return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"backtest run retention cleanup failed"})));
    }
    }
    let decisions_total_count = result.decisions.len();
    if result.decisions.len() > 5_000 {
        let remove_count = result.decisions.len() - 5_000;
        result.decisions.drain(0..remove_count);
    }
    let mut payload = serde_json::to_value(result).unwrap_or_default();
    if let Some(object) = payload.as_object_mut() {
        object.insert("decisions_total_count".into(), serde_json::json!(decisions_total_count));
        object.insert("decisions_truncated".into(), serde_json::json!(decisions_total_count > 5_000));
        object.insert("execution".into(), serde_json::json!({
            "mode":"simulated_only","orders_submitted":false,"fills":execution.fills.iter().rev().take(1_000).cloned().collect::<Vec<_>>(),
            "fills_total":execution.fills.len(),
            "fills_truncated":execution.fills.len() > 1_000,
            "equity_curve":execution.equity_curve,"final_equity":execution.final_equity,
            "net_pnl":execution.net_pnl,"net_return_pct":execution.net_return_pct,
            "max_drawdown_pct":execution.max_drawdown_pct,"trade_count":execution.trade_count,
            "win_rate_pct":execution.win_rate_pct,"profit_factor":execution.profit_factor,
            "fees_paid":execution.fees_paid,"slippage_paid":execution.slippage_paid,
            "assumptions":execution.assumptions
        }));
    }
    (StatusCode::OK, Json(payload))
}

pub(crate) async fn get_latest_quote(
    State(state): State<crate::models::AppState>,
    Query(query): Query<ExnessInstrumentQuery>,
    headers: HeaderMap,
) -> impl IntoResponse {
    let client = match authorized_client(&state, &headers, &query.account_id).await {
        Ok(client) => client,
        Err((status, message)) => return (status, Json(serde_json::json!({"error":message}))),
    };
    match client.latest_cached_tick(&query.instrument, 5_000) {
        Ok(tick) => (StatusCode::OK, Json(serde_json::json!({
            "broker_id":"exness","account_id":query.account_id,
            "instrument":tick.instrument,"bid":tick.bid,"ask":tick.ask,
            "observed_at_ms":tick.observed_at_ms
        }))),
        Err(_) => (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
            "error":"no fresh Exness quote is cached; enable the account-scoped Exness tick stream"
        }))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_flat_and_enveloped_exness_ticks_with_numeric_or_rfc3339_times() {
        let flat = serde_json::json!({
            "instrument":"EURUSD","bid":"1.0800","ask":1.0802,"timestamp":"2026-12-01T10:00:00Z"
        });
        let tick = parse_exness_tick(&flat).unwrap();
        assert_eq!(tick.instrument, "EURUSD");
        assert_eq!(tick.bid, 1.08);
        assert!(tick.observed_at_ms > 0);

        let enveloped = serde_json::json!({
            "data":{"symbol":"XAUUSD","bid_price":2600.0,"ask_price":"2600.5","time_ms":1_765_000_000_000_i64}
        });
        let tick = parse_exness_tick(&enveloped).unwrap();
        assert_eq!(tick.instrument, "XAUUSD");
        assert_eq!(tick.ask, 2600.5);
        assert_eq!(tick.observed_at_ms, 1_765_000_000_000);
    }

    #[test]
    fn exness_signing_matches_documented_rfc8032_test_vector() {
        let key = parse_signing_key(
            "9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a"
        ).unwrap();
        let payload = br#"{"api_key":"exnsk-synthetic-example","idempotency_key":"","timestamp":1773656070123,"sign_version":1,"method":"GET","path":"/v1/trading/access-point?account_id=123456","body_hash":"47DEQpj8HBSa-_TImW-5JCeuQeRkm5NMpJWZG3hSuFU"}"#;
        assert_eq!(
            b64url(&key.sign(payload).to_bytes()),
            "l-H_Acia8YoTjKFMg-3fon3NOEX8TalNVA7c01DQ9dHb7pVBJC4y06qC-DbpETzh1KToiOprqEV6uzN3t69ICQ"
        );
    }

    #[test]
    fn private_key_parser_rejects_corrupt_public_half() {
        let mut raw = "9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a".to_string();
        raw.replace_range(128-2..128, "00");
        assert!(parse_signing_key(&raw).is_err());
    }

    #[test]
    fn instrument_identifiers_are_bounded_and_safe() {
        assert!(validate_instrument("EURUSD").is_ok());
        assert!(validate_instrument("../evil").is_err());
        assert!(validate_instrument("EURUSD?x=1").is_err());
    }
}


use axum::{extract::{Query, State}, http::{HeaderMap, StatusCode}, response::IntoResponse, Json};
use mongodb::bson::doc;
use crate::handlers::{authenticated_owner_uid_or_backtest_worker, ensure_user_record, qoin_uid_from_headers};

#[derive(Debug, Deserialize)]
pub(super) struct ExnessAccountQuery {
    account_id: String,
}

#[derive(Debug, Deserialize)]
pub(super) struct ExnessCandlesQuery {
    account_id: String,
    instrument: String,
    timeframe: String,
    from: String,
    to: Option<String>,
    count: Option<i32>,
    #[serde(default = "default_price_type")]
    price_type: String,
}

fn default_price_type() -> String { "both".into() }

async fn authorized_client(
    state: &crate::models::AppState, headers: &HeaderMap, account_id: &str,
) -> Result<ExnessApiClient, (StatusCode, &'static str)> {
    let owner_uid=authenticated_owner_uid_or_backtest_worker(state,headers).await
        .map_err(|_|(StatusCode::UNAUTHORIZED,"valid Funspot sign-in is required"))?;
    ensure_user_record(&state.users,&owner_uid).await
        .map_err(|_|(StatusCode::SERVICE_UNAVAILABLE,"Funspot account is unavailable"))?;
    let payload=crate::broker_credentials::load_user_credentials(
        &state.database,&owner_uid,"exness",account_id
    ).await.map_err(|_|(StatusCode::SERVICE_UNAVAILABLE,"connect and validate your own Exness API credentials first"))?;
    if payload.account_id!=account_id {
        return Err((StatusCode::FORBIDDEN,"Exness credentials do not authorize this account"));
    }
    let credentials=crate::broker_env::BrokerCredentials::from_user_exness_credentials(
        payload.api_key.clone(),payload.private_signing_key.clone(),payload.account_id.clone(),
        payload.trader_gateway.clone(),payload.payments_api_host.clone())
        .map_err(|_|(StatusCode::SERVICE_UNAVAILABLE,"stored Exness credential configuration is invalid"))?;
    ExnessApiClient::from_credentials(&credentials,account_id)
        .and_then(|client| client.with_tick_persistence(state.database.clone(), &owner_uid))
        .map_err(|_|(StatusCode::SERVICE_UNAVAILABLE,"Exness API configuration or tick persistence context is invalid"))
}

#[derive(Debug, Deserialize)]
pub(crate) struct BrokerCredentialDisconnectRequest {
    broker_id: String,
    account_id: Option<String>,
}

/// List only non-secret metadata for the authenticated user's linked broker credentials.
pub(crate) async fn list_broker_credentials(
    State(state):State<crate::models::AppState>,headers:HeaderMap,
)->impl IntoResponse {
    let owner_uid=match qoin_uid_from_headers(state.identity_verifier.as_ref(),&headers).await {
        Ok(uid)=>uid,Err(_)=>return (StatusCode::UNAUTHORIZED,Json(serde_json::json!({"error":"valid Funspot sign-in is required"}))),
    };
    let connections=state.database.collection::<mongodb::bson::Document>("broker_connections");
    let mut cursor=match connections.find(doc!{"owner_uid":&owner_uid},None).await {
        Ok(cursor)=>cursor,Err(_)=>return (StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"broker connection list is unavailable"}))),
    };
    let mut items=Vec::new();
    loop {
        let record=match futures_util::TryStreamExt::try_next(&mut cursor).await {
            Ok(Some(value))=>value,
            Ok(None)=>break,
            Err(_)=>return (StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"broker connection list could not be read"}))),
        };
        items.push(serde_json::json!({
            "broker_id":record.get_str("broker_id").unwrap_or(""),
            "account_id":record.get_str("account_id").unwrap_or(""),
            "status":record.get_str("status").unwrap_or("unknown"),
            "credential_version":record.get_i32("credential_version").unwrap_or(1),
        }));
    }
    (StatusCode::OK,Json(serde_json::json!({"connections":items})))
}

/// Revoke one linked account or all accounts for a provider. Revocation disables
/// trading mappings as well as the encrypted credential connection.
pub(crate) async fn disconnect_broker_credentials(
    State(state):State<crate::models::AppState>,headers:HeaderMap,
    Json(request):Json<BrokerCredentialDisconnectRequest>,
)->impl IntoResponse {
    let owner_uid=match qoin_uid_from_headers(state.identity_verifier.as_ref(),&headers).await {
        Ok(uid)=>uid,Err(_)=>return (StatusCode::UNAUTHORIZED,Json(serde_json::json!({"error":"valid Funspot sign-in is required"}))),
    };
    if request.broker_id.is_empty() || request.broker_id.len()>48
        || !request.broker_id.bytes().all(|byte|byte.is_ascii_lowercase()||byte.is_ascii_digit()||byte==b'_')
        || request.account_id.as_ref().is_some_and(|id|id.trim().is_empty()||id.len()>128)
    {
        return (StatusCode::BAD_REQUEST,Json(serde_json::json!({"error":"valid broker and optional account identifiers are required"})));
    }
    let mut filter=doc!{"owner_uid":&owner_uid,"broker_id":&request.broker_id};
    if let Some(account_id)=request.account_id.as_deref(){filter.insert("account_id",account_id);}
    let now=mongodb::bson::DateTime::now();
    let connections=state.database.collection::<mongodb::bson::Document>("broker_connections");
    let revoked=match connections.update_many(filter.clone(),doc!{"$set":{"status":"revoked","updated_at":now.clone()}},None).await {
        Ok(result)=>result.modified_count,Err(_)=>return (StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"broker credentials could not be revoked"}))),
    };
    let mappings=match state.broker_accounts.update_many(filter,doc!{"$set":{"status":"revoked","trading_enabled":false,"updated_at":now}},None).await {
        Ok(result)=>result.modified_count,Err(_)=>return (StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"broker account trading access could not be disabled"}))),
    };
    (StatusCode::OK,Json(serde_json::json!({"connected":false,"broker_id":request.broker_id,"revoked_connections":revoked,"disabled_accounts":mappings})))
}

#[derive(Debug, Deserialize)]
pub(crate) struct ExnessCredentialConnectRequest {
    sealed_credentials: crate::broker_credentials::SealedCredentialEnvelope,
}

pub(crate) async fn get_broker_credential_public_key() -> impl IntoResponse {
    match crate::broker_credentials::public_key_pem() {
        Ok(public_key_pem)=>(StatusCode::OK,Json(serde_json::json!({"algorithm":"RSA-OAEP-256+A256GCM","version":1,"public_key_pem":public_key_pem}))),
        Err(_)=>(StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"secure broker credential connections are not configured on this server"}))),
    }
}

pub(crate) async fn connect_exness_credentials(
    State(state):State<crate::models::AppState>,headers:HeaderMap,Json(request):Json<ExnessCredentialConnectRequest>,
)->impl IntoResponse {
    let owner_uid=match qoin_uid_from_headers(state.identity_verifier.as_ref(),&headers).await{
        Ok(uid)=>uid,Err(_)=>return(StatusCode::UNAUTHORIZED,Json(serde_json::json!({"error":"valid Funspot sign-in is required"}))),
    };
    if ensure_user_record(&state.users,&owner_uid).await.is_err(){
        return(StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"Funspot account is unavailable"})));
    }
    if let Err(error)=crate::broker_credentials::validate_envelope_shape(&request.sealed_credentials){
        return(StatusCode::BAD_REQUEST,Json(serde_json::json!({"error":error})));
    }
    let payload=match crate::broker_credentials::decrypt_exness_credentials(&request.sealed_credentials){
        Ok(value)=>value,Err(_)=>return(StatusCode::BAD_REQUEST,Json(serde_json::json!({"error":"encrypted Exness credentials could not be opened; refresh the form and try again"}))),
    };
    let account_id=payload.account_id.clone();
    let credentials=match crate::broker_env::BrokerCredentials::from_user_exness_credentials(
        payload.api_key.clone(),payload.private_signing_key.clone(),payload.account_id.clone(),
        payload.trader_gateway.clone(),payload.payments_api_host.clone()){
        Ok(value)=>value,Err(error)=>return(StatusCode::BAD_REQUEST,Json(serde_json::json!({"error":error}))),
    };
    let client=match ExnessApiClient::from_credentials(&credentials,&account_id){
        Ok(value)=>value,Err(error)=>return(StatusCode::BAD_REQUEST,Json(serde_json::json!({"error":error}))),
    };
    let account=match client.get_account_details().await{
        Ok(value)=>value,Err(error)=>{
            tracing::warn!(error=%error,owner_uid=%owner_uid,"Exness credential validation failed");
            return(StatusCode::BAD_GATEWAY,Json(serde_json::json!({"error":"Exness rejected the credentials or account access; check API scopes and assigned Gateway host"})));
        }
    };
    let instruments=match client.get_instruments().await{
        Ok(value)=>value,Err(error)=>{
            tracing::warn!(error=%error,owner_uid=%owner_uid,"Exness instrument validation failed");
            return(StatusCode::BAD_GATEWAY,Json(serde_json::json!({"error":"Exness account authenticated but instrument access could not be verified"})));
        }
    };
    let settings=account.get("settings").cloned().unwrap_or_else(||account.clone());
    let trade_mode=settings.get("trade_mode").or_else(||account.get("trade_mode")).and_then(Value::as_str).unwrap_or("unknown").to_ascii_lowercase();
    let account_type=if trade_mode.contains("real")||trade_mode.contains("live"){"live"}else if trade_mode.contains("demo")||trade_mode.contains("trial"){"demo"}else{"unknown"};
    let currency=settings.get("currency").or_else(||account.get("currency")).and_then(Value::as_str).unwrap_or("").to_ascii_uppercase();
    let account_name=account.get("account_name").and_then(Value::as_str).unwrap_or("Exness account");
    let envelope=match mongodb::bson::to_document(&request.sealed_credentials){
        Ok(value)=>value,Err(_)=>return(StatusCode::INTERNAL_SERVER_ERROR,Json(serde_json::json!({"error":"credential envelope could not be stored"}))),
    };
    let connections=state.database.collection::<mongodb::bson::Document>("broker_connections");
    let record=doc!{"owner_uid":&owner_uid,"broker_id":"exness","account_id":&account_id,"status":"active",
        "credential_version":1,"encryption_algorithm":"RSA-OAEP-256+A256GCM","sealed_envelope":envelope,
        "validated_at":mongodb::bson::DateTime::now(),"updated_at":mongodb::bson::DateTime::now()};
    if connections.update_one(doc!{"owner_uid":&owner_uid,"broker_id":"exness","account_id":&account_id},doc!{"$set":record},
        Some(mongodb::options::UpdateOptions::builder().upsert(true).build())).await.is_err(){
        return(StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"encrypted broker credentials could not be saved"})));
    }
    let prior_mapping=match state.broker_accounts.find_one(doc!{"broker_id":"exness","account_id":&account_id},None).await {
        Ok(value)=>value,Err(_)=>return(StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"Exness account ownership lookup failed"}))),
    };
    if prior_mapping.as_ref().is_some_and(|record|record.get_str("owner_uid").ok().is_some_and(|uid|uid!=owner_uid)) {
        let _=connections.update_one(doc!{"owner_uid":&owner_uid,"broker_id":"exness","account_id":&account_id},
            doc!{"$set":{"status":"revoked","updated_at":mongodb::bson::DateTime::now()}},None).await;
        return(StatusCode::CONFLICT,Json(serde_json::json!({"error":"this Exness account is already linked to a different Funspot user"})));
    }
    let account_record=doc!{"owner_uid":&owner_uid,"broker_id":"exness","account_id":&account_id,
        "account_name":account_name,"account_type":account_type,"base_currency":&currency,
        "status":"active","trading_enabled":account_type=="live","credential_connection":"owner_encrypted",
        "updated_at":mongodb::bson::DateTime::now()};
    if state.broker_accounts.update_one(doc!{"broker_id":"exness","account_id":&account_id},doc!{"$set":account_record},
        Some(mongodb::options::UpdateOptions::builder().upsert(true).build())).await.is_err(){
        let _=connections.update_one(doc!{"owner_uid":&owner_uid,"broker_id":"exness","account_id":&account_id},
            doc!{"$set":{"status":"revoked","updated_at":mongodb::bson::DateTime::now()}},None).await;
        return(StatusCode::CONFLICT,Json(serde_json::json!({"error":"Exness account is already linked to another Funspot user or could not be mapped"})));
    }
    (StatusCode::OK,Json(serde_json::json!({"connected":true,"broker_id":"exness","account_id":account_id,
        "account_name":account_name,"account_type":account_type,"base_currency":currency,"instrument_count":instruments.len(),
        "message":"Exness credentials validated and stored encrypted for this Funspot account. Trading remains subject to separate funding and live-execution gates."})))
}


#[derive(Debug, Deserialize)]
struct BinanceSpotCredentialConnectRequest {
    sealed_credentials: crate::broker_credentials::SealedCredentialEnvelope,
}

/// Validate a user's Binance Spot API key against Binance, then store only the
/// browser-sealed envelope. The account ID is a one-way key fingerprint because
/// Binance's Spot account endpoint does not expose a stable account identifier.
pub(crate) async fn connect_binance_spot_credentials(
    State(state): State<crate::models::AppState>,
    headers: HeaderMap,
    Json(request): Json<BinanceSpotCredentialConnectRequest>,
) -> impl IntoResponse {
    let owner_uid = match qoin_uid_from_headers(state.identity_verifier.as_ref(), &headers).await {
        Ok(uid) => uid,
        Err(_) => return (StatusCode::UNAUTHORIZED, Json(serde_json::json!({"error":"valid Funspot sign-in is required"}))),
    };
    if ensure_user_record(&state.users, &owner_uid).await.is_err() {
        return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"Funspot account is unavailable"})));
    }
    if let Err(error) = crate::broker_credentials::validate_envelope_shape(&request.sealed_credentials) {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":error})));
    }
    let mut payload = match crate::broker_credentials::decrypt_exness_credentials(&request.sealed_credentials) {
        Ok(value) => value,
        Err(_) => return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"encrypted Binance credentials could not be opened"}))),
    };
    if payload.api_key.trim().is_empty() || payload.api_secret.trim().is_empty()
        || payload.api_key.len() > 256 || payload.api_secret.len() > 512
        || !payload.api_key.is_ascii() || !payload.api_secret.is_ascii()
    {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"a valid Binance API key and secret are required"})));
    }
    use hmac::{Hmac, Mac};
    let timestamp = chrono::Utc::now().timestamp_millis();
    let query = format!("timestamp={timestamp}&recvWindow=5000");
    let mut mac = match Hmac::<Sha256>::new_from_slice(payload.api_secret.as_bytes()) {
        Ok(value) => value,
        Err(_) => return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"Binance API secret is invalid"}))),
    };
    mac.update(query.as_bytes());
    let signature = hex::encode(mac.finalize().into_bytes());
    let url = format!("https://api.binance.com/api/v3/account?{query}&signature={signature}");
    let client = match reqwest::Client::builder()
        .https_only(true)
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(10))
        .redirect(reqwest::redirect::Policy::none())
        .build()
    {
        Ok(value) => value,
        Err(_) => return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"Binance validation client is unavailable"}))),
    };
    let response = match client.get(url).header("X-MBX-APIKEY", &payload.api_key).send().await {
        Ok(value) => value,
        Err(_) => return (StatusCode::BAD_GATEWAY, Json(serde_json::json!({"error":"Binance credential validation request failed"}))),
    };
    if !response.status().is_success() {
        return (StatusCode::BAD_GATEWAY, Json(serde_json::json!({"error":"Binance rejected the API key, secret, IP restrictions, or account permissions"})));
    }
    let account: Value = match response.json().await {
        Ok(value) => value,
        Err(_) => return (StatusCode::BAD_GATEWAY, Json(serde_json::json!({"error":"Binance returned an invalid account response"}))),
    };
    if account.get("canTrade").and_then(Value::as_bool) != Some(true) {
        return (StatusCode::FORBIDDEN, Json(serde_json::json!({"error":"Binance API key does not have Spot trading permission"})));
    }
    if account.get("permissions").and_then(Value::as_array).is_some_and(|permissions| {
        !permissions.iter().any(|permission| permission.as_str().is_some_and(|value| value.eq_ignore_ascii_case("SPOT")))
    }) {
        return (StatusCode::FORBIDDEN, Json(serde_json::json!({"error":"Binance API key is not permitted to trade Spot markets"})));
    }
    let fingerprint = hex::encode(Sha256::digest(payload.api_key.as_bytes()));
    let account_id = payload.account_id.clone();
    if account_id.trim().is_empty() || account_id.len() > 64
        || !account_id.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
    {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"a stable Binance account reference is required in the encrypted credential payload"})));
    }
    let connections = state.database.collection::<mongodb::bson::Document>("broker_connections");
    let same_key = match connections.find_one(doc!{
        "broker_id":"binance_spot", "credential_fingerprint":&fingerprint, "status":"active"
    }, None).await {
        Ok(value) => value,
        Err(_) => return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"Binance credential ownership lookup is unavailable"}))),
    };
    if same_key.as_ref().is_some_and(|record| {
        record.get_str("owner_uid").ok().is_some_and(|uid| uid != owner_uid)
            || record.get_str("account_id").ok().is_some_and(|id| id != account_id)
    }) {
        return (StatusCode::CONFLICT, Json(serde_json::json!({"error":"this Binance API key is already linked to a different account or Funspot user"})));
    }

    let accounts = state.broker_accounts.clone();
    let existing = match accounts.find_one(doc!{"broker_id":"binance_spot","account_id":&account_id}, None).await {
        Ok(value) => value,
        Err(_) => return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"Binance account ownership lookup is unavailable"}))),
    };
    if existing.as_ref().is_some_and(|record| record.get_str("owner_uid").ok().is_some_and(|uid| uid != owner_uid)) {
        return (StatusCode::CONFLICT, Json(serde_json::json!({"error":"this Binance API key is already linked to another Funspot user"})));
    }
    let envelope = match mongodb::bson::to_document(&request.sealed_credentials) {
        Ok(value) => value,
        Err(_) => return (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({"error":"encrypted credentials could not be stored"}))),
    };
    let now = mongodb::bson::DateTime::now();
    let connection_record = doc!{
        "owner_uid":&owner_uid, "broker_id":"binance_spot", "account_id":&account_id,
        "credential_fingerprint":&fingerprint,
        "status":"active", "credential_version":1, "encryption_algorithm":"RSA-OAEP-256+A256GCM",
        "sealed_envelope":envelope, "validated_at":now.clone(), "updated_at":now
    };
    if connections.update_one(
        doc!{"owner_uid":&owner_uid,"broker_id":"binance_spot","account_id":&account_id},
        doc!{"$set":connection_record},
        Some(mongodb::options::UpdateOptions::builder().upsert(true).build()),
    ).await.is_err() {
        return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"encrypted Binance credentials could not be saved"})));
    }
    let account_record = doc!{
        "owner_uid":&owner_uid, "broker_id":"binance_spot", "account_id":&account_id,
        "account_name":"Binance Spot", "account_type":"live", "base_currency":"USDT",
        "status":"active", "trading_enabled":false, "credential_connection":"owner_encrypted",
        "updated_at":now
    };
    if accounts.update_one(
        doc!{"broker_id":"binance_spot","account_id":&account_id},
        doc!{"$set":account_record},
        Some(mongodb::options::UpdateOptions::builder().upsert(true).build()),
    ).await.is_err() {
        let _ = connections.update_one(
            doc!{"owner_uid":&owner_uid,"broker_id":"binance_spot","account_id":&account_id},
            doc!{"$set":{"status":"revoked","updated_at":mongodb::bson::DateTime::now()}}, None,
        ).await;
        return (StatusCode::CONFLICT, Json(serde_json::json!({"error":"Binance account mapping failed; credential connection was revoked"})));
    }
    (StatusCode::OK, Json(serde_json::json!({
        "connected":true, "broker_id":"binance_spot", "account_id":account_id,
        "account_name":"Binance Spot", "account_type":"live", "base_currency":"USDT",
        "trading_enabled":false,
        "message":"Binance Spot credentials validated and stored encrypted. Trading remains disabled pending separate risk and execution verification."
    })))
}

pub(crate) async fn disconnect_exness_credentials(
    State(state):State<crate::models::AppState>,headers:HeaderMap,
)->impl IntoResponse{
    let owner_uid=match qoin_uid_from_headers(state.identity_verifier.as_ref(),&headers).await{
        Ok(uid)=>uid,Err(_)=>return(StatusCode::UNAUTHORIZED,Json(serde_json::json!({"error":"valid Funspot sign-in is required"}))),
    };
    let connections=state.database.collection::<mongodb::bson::Document>("broker_connections");
    if connections.update_one(doc!{"owner_uid":&owner_uid,"broker_id":"exness"},
        doc!{"$set":{"status":"revoked","updated_at":mongodb::bson::DateTime::now()}},None).await.is_err(){
        return(StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"Exness connection could not be revoked"})));
    }
    let _=state.broker_accounts.update_many(doc!{"owner_uid":&owner_uid,"broker_id":"exness"},
        doc!{"$set":{"status":"revoked","trading_enabled":false,"updated_at":mongodb::bson::DateTime::now()}},None).await;
    (StatusCode::OK,Json(serde_json::json!({"connected":false,"broker_id":"exness"})))
}

#[derive(Debug, Deserialize)]
pub(super) struct ExnessTransferRequest {
    source_account: String,
    destination_account: String,
    amount: String,
    idempotency_key: String,
    confirm_transfer: bool,
}

#[derive(Debug, Deserialize)]
pub(super) struct ExnessTransferStatusQuery {
    account_id: String,
    transfer_id: String,
}

fn transfer_destination_account(record: &mongodb::bson::Document) -> Option<&str> {
    record.get_str("destination_account").ok()
        .filter(|account_id| !account_id.trim().is_empty())
}

async fn authorize_exness_account_for_owner(
    state: &crate::models::AppState,
    owner_uid: &str,
    account_id: &str,
) -> Result<(), (StatusCode, &'static str)> {
    let mapped = state.broker_accounts.find_one(
        doc! {"owner_uid":owner_uid,"broker_id":"exness","account_id":account_id,"status":"active"},
        None
    ).await.map_err(|error| {
        tracing::error!(error=%error,"Exness transfer account ownership lookup failed");
        (StatusCode::SERVICE_UNAVAILABLE,"Exness account ownership lookup is unavailable")
    })?;
    if mapped.is_none() {
        return Err((StatusCode::FORBIDDEN,"Both Exness transfer accounts must be linked to this signed-in user"));
    }
    let connections=state.database.collection::<mongodb::bson::Document>("broker_connections");
    let connected=connections.find_one(doc!{"owner_uid":owner_uid,"broker_id":"exness","account_id":account_id,"status":"active"},None)
        .await.map_err(|_|(StatusCode::SERVICE_UNAVAILABLE,"Exness credential connection lookup is unavailable"))?;
    if connected.is_none() {
        return Err((StatusCode::FORBIDDEN,"Both Exness transfer accounts need validated credentials linked to this user"));
    }
    Ok(())
}

pub(crate) async fn create_internal_transfer(
    State(state): State<crate::models::AppState>,
    headers: HeaderMap,
    Json(input): Json<ExnessTransferRequest>,
) -> impl IntoResponse {
    if !input.confirm_transfer {
        return (StatusCode::PRECONDITION_REQUIRED, Json(serde_json::json!({
            "error":"explicit transfer confirmation is required",
            "transfer_created":false
        })));
    }
    let owner_uid = match qoin_uid_from_headers(state.identity_verifier.as_ref(), &headers).await {
        Ok(uid) => uid,
        Err(_) => return (StatusCode::UNAUTHORIZED, Json(serde_json::json!({"error":"valid Funspot sign-in is required"}))),
    };
    if ensure_user_record(&state.users, &owner_uid).await.is_err() {
        return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"Funspot account is unavailable"})));
    }
    if input.source_account == input.destination_account
        || input.source_account.is_empty() || input.destination_account.is_empty()
        || input.source_account.len() > 32 || input.destination_account.len() > 32
        || !input.source_account.bytes().all(|b|b.is_ascii_digit())
        || !input.destination_account.bytes().all(|b|b.is_ascii_digit()) {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"valid, different Exness platform source and destination account numbers are required"})));
    }
    if !input.idempotency_key.is_ascii() || input.idempotency_key.len()!=36
        || !input.idempotency_key.bytes().enumerate().all(|(i,b)| {
            if matches!(i,8|13|18|23) { b==b'-' } else { b.is_ascii_hexdigit() }
        }) {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"idempotency_key must be a UUID"})));
    }
    if let Err((status,message)) = authorize_exness_account_for_owner(&state,&owner_uid,&input.source_account).await {
        return (status,Json(serde_json::json!({"error":message})));
    }
    if let Err((status,message)) = authorize_exness_account_for_owner(&state,&owner_uid,&input.destination_account).await {
        return (status,Json(serde_json::json!({"error":message})));
    }
    let amount = match rust_decimal::Decimal::from_str_exact(input.amount.trim()) {
        Ok(value) if value > rust_decimal::Decimal::ZERO && value.scale()<=8 => value.normalize().to_string(),
        _ => return (StatusCode::BAD_REQUEST,Json(serde_json::json!({"error":"amount must be a positive decimal with at most 8 decimal places"}))),
    };
    let transfers = state.database.collection::<mongodb::bson::Document>("exness_internal_transfers");
    if let Err(error)=transfers.create_index(
        mongodb::IndexModel::builder().keys(doc!{"owner_uid":1,"idempotency_key":1})
            .options(mongodb::options::IndexOptions::builder().unique(true).build()).build(),None
    ).await {
        tracing::error!(error=%error,"Exness transfer idempotency index unavailable");
        return (StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"transfer safety controls are unavailable"})));
    }
    let existing = match transfers.find_one(doc!{"owner_uid":&owner_uid,"idempotency_key":&input.idempotency_key},None).await {
        Ok(value)=>value,
        Err(_)=>return (StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"transfer idempotency lookup failed"}))),
    };
    if let Some(record)=existing {
        let same=record.get_str("source_account").ok()==Some(input.source_account.as_str())
            && record.get_str("destination_account").ok()==Some(input.destination_account.as_str())
            && record.get_str("amount").ok()==Some(amount.as_str());
        if !same {
            return (StatusCode::CONFLICT,Json(serde_json::json!({"error":"idempotency key is already bound to a different transfer request"})));
        }
        if let Ok(transfer_id)=record.get_str("transfer_id") {
            let client=match authorized_client(&state,&headers,&input.source_account).await {
                Ok(value)=>value,Err((status,message))=>return (status,Json(serde_json::json!({"error":message}))),
            };
            return match client.get_internal_transfer_status(transfer_id).await {
                Ok(status)=> (StatusCode::OK,Json(serde_json::json!({"transfer":status,"replayed":true}))),
                Err(_)=>(StatusCode::ACCEPTED,Json(serde_json::json!({"status":"unknown","transfer_id":transfer_id,"replayed":true,"message":"Check the Exness Personal Area before retrying; do not create a new transfer key."}))),
            };
        }
    } else if let Err(error)=transfers.insert_one(doc!{
        "owner_uid":&owner_uid,"broker_id":"exness","source_account":&input.source_account,
        "destination_account":&input.destination_account,"amount":&amount,
        "idempotency_key":&input.idempotency_key,"status":"submitting",
        "created_at":mongodb::bson::DateTime::now()
    },None).await {
        tracing::error!(error=%error,"Exness transfer intent persistence failed");
        return (StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"could not durably record transfer intent; no transfer was sent"})));
    }
    // The source account is the account debited by this transfer; use its
    // authenticated connection for the provider-side mutation.
    let client=match authorized_client(&state,&headers,&input.source_account).await {
        Ok(value)=>value,Err((status,message))=>return (status,Json(serde_json::json!({"error":message}))),
    };
    let result=client.create_internal_transfer(
        &input.source_account,&input.destination_account,&amount,&input.idempotency_key
    ).await;
    match result {
        Ok(receipt)=>{
            let transfer_id=receipt.get("transfer_id").and_then(Value::as_str).unwrap_or_default();
            let status=if transfer_id.is_empty(){"unknown"}else{"processing"};
            let _=transfers.update_one(doc!{"owner_uid":&owner_uid,"idempotency_key":&input.idempotency_key},
                doc!{"$set":{"status":status,"transfer_id":transfer_id,"provider_receipt":mongodb::bson::to_bson(&receipt).unwrap_or(mongodb::bson::Bson::Null),"updated_at":mongodb::bson::DateTime::now()}},None).await;
            (StatusCode::ACCEPTED,Json(serde_json::json!({
                "broker_id":"exness","source_account":input.source_account,
                "destination_account":input.destination_account,"amount":amount,
                "transfer_id":transfer_id,"status":status,
                "message":"Transfer created by Exness; funds are not considered available for trading until Exness reports done and the destination balance is verified."
            })))
        }
        Err(error)=>{
            tracing::warn!(error=%error,owner_uid=%owner_uid,"Exness internal transfer outcome requires reconciliation");
            let _=transfers.update_one(doc!{"owner_uid":&owner_uid,"idempotency_key":&input.idempotency_key},
                doc!{"$set":{"status":"unknown","updated_at":mongodb::bson::DateTime::now()}},None).await;
            (StatusCode::ACCEPTED,Json(serde_json::json!({
                "status":"unknown","idempotency_key":input.idempotency_key,
                "message":"Exness transfer outcome is not confirmed. Retry only with this same idempotency key and identical details, or reconcile in the Exness Personal Area."
            })))
        }
    }
}

pub(crate) async fn get_internal_transfer_status(
    State(state): State<crate::models::AppState>,
    Query(query): Query<ExnessTransferStatusQuery>,
    headers: HeaderMap,
) -> impl IntoResponse {
    let owner_uid=match qoin_uid_from_headers(state.identity_verifier.as_ref(),&headers).await {
        Ok(uid)=>uid,Err(_)=>return (StatusCode::UNAUTHORIZED,Json(serde_json::json!({"error":"valid Funspot sign-in is required"}))),
    };
    let transfers=state.database.collection::<mongodb::bson::Document>("exness_internal_transfers");
    let record=match transfers.find_one(doc!{"owner_uid":&owner_uid,"transfer_id":&query.transfer_id},None).await {
        Ok(Some(value))=>value,
        Ok(None)=>return (StatusCode::NOT_FOUND,Json(serde_json::json!({"error":"transfer not found for this user"}))),
        Err(_)=>return (StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"transfer lookup failed"}))),
    };
    let source_account=record.get_str("source_account").unwrap_or_default();
    let destination_account=match transfer_destination_account(&record) {
        Some(account_id)=>account_id,
        None=>return (StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"recorded transfer destination is unavailable; broker balance remains unverified"}))),
    };
    if query.account_id != source_account {
        return (StatusCode::FORBIDDEN,Json(serde_json::json!({"error":"transfer account does not match the recorded source"})));
    }
    let client=match authorized_client(&state,&headers,source_account).await {
        Ok(value)=>value,Err((status,message))=>return (status,Json(serde_json::json!({"error":message}))),
    };
    match client.get_internal_transfer_status(&query.transfer_id).await {
        Ok(provider_status)=>{
            let status=provider_status.get("status").and_then(Value::as_str).unwrap_or("unknown");
            let mut set=doc!{"status":status,"provider_status":mongodb::bson::to_bson(&provider_status).unwrap_or(mongodb::bson::Bson::Null),"updated_at":mongodb::bson::DateTime::now()};
            if status=="done" {
                // The transfer source balance is not evidence that the destination
                // received the funds. Verify the recorded destination account itself.
                let destination_client=match authorized_client(&state,&headers,destination_account).await {
                    Ok(value)=>Some(value),
                    Err((status,message))=>{
                        tracing::warn!(?status,error=%message,destination_account,
                            "Exness transfer completed but destination account authorization failed");
                        None
                    }
                };
                match destination_client {
                    Some(destination_client)=>match destination_client.get_payment_account_balance(destination_account).await {
                        Ok(balance)=>{
                            set.insert("broker_balance_verified",true);
                            set.insert("destination_balance",mongodb::bson::to_bson(&balance).unwrap_or(mongodb::bson::Bson::Null));
                            set.insert("balance_verified_account",destination_account);
                        }
                        Err(error)=>{
                            tracing::warn!(error=%error,destination_account,"Exness transfer completed but destination balance check failed");
                            set.insert("broker_balance_verified",false);
                        }
                    },
                    None=>{ set.insert("broker_balance_verified",false); },
                }
            }
            let _=transfers.update_one(doc!{"owner_uid":&owner_uid,"transfer_id":&query.transfer_id},
                doc!{"$set":set},None).await;
            (StatusCode::OK,Json(serde_json::json!({"transfer":provider_status})))
        }
        Err(_)=>(StatusCode::BAD_GATEWAY,Json(serde_json::json!({"error":"Exness transfer status could not be verified"}))),
    }
}

pub(crate) async fn get_connection(
    State(state): State<crate::models::AppState>,
    Query(query): Query<ExnessAccountQuery>,
    headers: HeaderMap,
) -> impl IntoResponse {
    let client = match authorized_client(&state, &headers, &query.account_id).await {
        Ok(client) => client,
        Err((status, message)) => return (status, Json(serde_json::json!({"error":message}))),
    };
    let account = match client.get_account_details().await {
        Ok(value) => value,
        Err(error) => {
            tracing::warn!(error=%error, "Exness account connection check failed");
            return (StatusCode::BAD_GATEWAY, Json(serde_json::json!({"error":"Exness account authentication or API access failed"})));
        }
    };
    let instruments = match client.get_instruments().await {
        Ok(values) => values,
        Err(error) => {
            tracing::warn!(error=%error, "Exness instrument discovery failed");
            return (StatusCode::BAD_GATEWAY, Json(serde_json::json!({"error":"Exness instrument discovery failed"})));
        }
    };
    let snapshot = match client.get_snapshot().await {
        Ok(value) => value,
        Err(error) => {
            tracing::info!(error=%error, "Exness trading snapshot unavailable for this account key");
            Value::Null
        }
    };
    let limits = match client.get_limits().await {
        Ok(value) => value,
        Err(error) => {
            tracing::info!(error=%error, "Exness account API limits are unavailable");
            Value::Null
        }
    };
    let settings = account.get("settings").cloned().unwrap_or_else(||account.clone());
    (StatusCode::OK, Json(serde_json::json!({
        "broker_id":"exness",
        "connected":true,
        "account_id":query.account_id,
        "account_name":account.get("account_name").cloned().unwrap_or(Value::Null),
        "account_currency":settings.get("currency").or_else(||account.get("currency")).cloned().unwrap_or(Value::Null),
        "trade_mode":settings.get("trade_mode").or_else(||account.get("trade_mode")).cloned().unwrap_or(Value::Null),
        "account_status":settings.get("account_status").or_else(||account.get("account_status")).cloned().unwrap_or(Value::Null),
        "account_details":account,
        "open_positions":snapshot.get("payload").unwrap_or(&snapshot).get("positions").and_then(Value::as_array).map(Vec::len).unwrap_or(0),
        "snapshot":snapshot,
        "api_limits":limits,
        "instrument_count":instruments.len(),
        "instruments":instruments,
        "execution_adapter_available":false,
        "native_order_operations_available":true,
        "live_dispatch_enabled":false,
        "note":"Native signed Exness order, close and amendment API methods exist, but the generic broker execution adapter is not yet registered. This account connection is not live-trading ready."
    })))
}

#[axum::debug_handler]
pub(crate) async fn get_candles(
    State(state): State<crate::models::AppState>,
    Query(query): Query<ExnessCandlesQuery>,
    headers: HeaderMap,
) -> impl IntoResponse {
    let client = match authorized_client(&state, &headers, &query.account_id).await {
        Ok(client) => client,
        Err((status, message)) => return (status, Json(serde_json::json!({"error":message}))),
    };
    match client.get_candles(
        &query.instrument, &query.timeframe, &query.from,
        query.to.as_deref(), query.count, &query.price_type
    ).await {
        Ok(candles) => (StatusCode::OK, Json(serde_json::json!({
            "broker_id":"exness", "account_id":query.account_id,
            "instrument":query.instrument, "timeframe":query.timeframe,
            "price_type":query.price_type, "candles":candles,
            "historical_only":true
        }))),
        Err(error) => {
            tracing::warn!(error=%error, "Exness candle history request failed");
            (StatusCode::BAD_GATEWAY, Json(serde_json::json!({"error":"Exness historical market data request failed"})))
        }
    }
}


#[derive(Debug, Deserialize)]
pub(super) struct ExnessInstrumentQuery {
    account_id: String,
    instrument: String,
}

pub(crate) async fn get_instrument_conditions(
    State(state): State<crate::models::AppState>,
    Query(query): Query<ExnessInstrumentQuery>,
    headers: HeaderMap,
) -> impl IntoResponse {
    let client = match authorized_client(&state, &headers, &query.account_id).await {
        Ok(client) => client,
        Err((status, message)) => return (status, Json(serde_json::json!({"error":message}))),
    };
    match client.get_instrument_conditions(&query.instrument).await {
        Ok(conditions) => (StatusCode::OK, Json(serde_json::json!({
            "broker_id":"exness","account_id":query.account_id,
            "instrument":query.instrument,"conditions":conditions
        }))),
        Err(error) => {
            tracing::warn!(error=%error, "Exness instrument condition lookup failed");
            (StatusCode::BAD_GATEWAY, Json(serde_json::json!({"error":"Exness instrument condition lookup failed"})))
        }
    }
}


#[cfg(test)]
mod exness_stream_currency_tests {
    use super::*;

    #[test]
    fn extracts_account_currency_from_nested_account_payload() {
        let payload = serde_json::json!({"data":{"account":{"currency":"usd"}}});
        assert_eq!(
            extract_currency_code(&payload, &["currency", "account_currency"]),
            Some("USD".to_owned())
        );
    }

    #[test]
    fn extracts_instrument_profit_currency_without_using_base_currency() {
        let payload = serde_json::json!({
            "data":{"instrument":{"baseCurrency":"EUR","profitCurrency":"USD"}}
        });
        assert_eq!(
            extract_currency_code(&payload, &["profit_currency", "profitCurrency", "currency_profit"]),
            Some("USD".to_owned())
        );
    }

    #[test]
    fn extracts_verified_exness_contract_volume_and_price_precision() {
        let conditions = serde_json::json!({
            "data":{"instrument":{
                "category":"Forex",
                "base_currency":"EUR",
                "quote_currency":"USD",
                "contract_size":"100000",
                "volume_min":"0.01",
                "volume_step":"0.01",
                "point_digits":5
            }}
        });
        assert_eq!(
            extract_text_value(&conditions, &["category"]),
            Some("Forex".to_owned())
        );
        assert_eq!(
            extract_currency_code(&conditions, &["base_currency", "baseCurrency"]),
            Some("EUR".to_owned())
        );
        assert_eq!(
            extract_decimal_value(&conditions, &["contract_size", "contractSize"]),
            Some("100000".parse().unwrap())
        );
        assert_eq!(
            extract_decimal_value(&conditions, &["volume_min", "volumeMin"]),
            Some("0.01".parse().unwrap())
        );
        assert_eq!(
            extract_decimal_value(&conditions, &["volume_step", "volumeStep"]),
            Some("0.01".parse().unwrap())
        );
        assert_eq!(
            extract_u32_value(&conditions, &["point_digits", "pointDigits"]),
            Some(5)
        );
    }

    #[test]
    fn refuses_missing_or_non_currency_values() {
        let payload = serde_json::json!({"data":{"currency":"USDT"}});
        assert_eq!(extract_currency_code(&payload, &["currency"]), None);
    }

    #[test]
    fn reads_dynamic_exness_candle_page_and_request_rate_limits() {
        let limits = serde_json::json!({
            "data":{"limits":{"rest":{
                "global_account_rate":{"limit":60,"window_seconds":60},
                "methods":[{
                    "api_operation_id":"getCandleHistory",
                    "rate_limit":{"limit":30,"window_seconds":60},
                    "limits":{"max_candles_per_request":500}
                }]
            }}}
        });
        assert_eq!(exness_candle_limits(&limits), Some((500, 2_000)));
    }
    
    #[test]
    fn account_tick_subscriptions_merge_and_rotate_with_provider_limit() {
        let existing = HashSet::from(["EURUSD".to_owned(), "GBPUSD".to_owned()]);
        let merged = reconcile_tick_subscription(&existing, &["USDJPY".to_owned()]).unwrap();
        assert_eq!(merged.len(), 3);
        assert!(merged.contains("EURUSD"));
        assert!(merged.contains("USDJPY"));

        let full = (0..100).map(|index| format!("S{index}")).collect::<HashSet<_>>();
        let rotated = reconcile_tick_subscription(&full, &["EURUSD".to_owned()]).unwrap();
        assert_eq!(rotated, HashSet::from(["EURUSD".to_owned()]));
        assert!(reconcile_tick_subscription(&HashSet::new(), &[]).is_err());
    }

    #[test]
    fn parses_valid_exness_tick_and_preserves_provider_timestamp() {
        let payload = serde_json::json!({"data":{"instrument":"EURUSD","bid":"1.08450","ask":"1.08462","timestamp_ms":1_800_000_000_000_i64}});
        let tick = parse_exness_tick(&payload).expect("valid provider tick");
        assert_eq!(tick.instrument, "EURUSD");
        assert_eq!(tick.bid, 1.08450);
        assert_eq!(tick.ask, 1.08462);
        assert_eq!(tick.observed_at_ms, 1_800_000_000_000_i64);
    }

    #[test]
    fn rejects_invalid_exness_tick_prices_and_symbols() {
        let crossed = serde_json::json!({"instrument":"EURUSD","bid":1.2,"ask":1.1,"timestamp_ms":1_800_000_000_000_i64});
        let nan = serde_json::json!({"instrument":"EURUSD","bid":"NaN","ask":1.1,"timestamp_ms":1_800_000_000_000_i64});
        let invalid_symbol = serde_json::json!({"instrument":"EUR/USD","bid":1.0,"ask":1.1,"timestamp_ms":1_800_000_000_000_i64});
        assert!(parse_exness_tick(&crossed).is_none());
        assert!(parse_exness_tick(&nan).is_none());
        assert!(parse_exness_tick(&invalid_symbol).is_none());
    }

    #[test]
    fn rejects_exness_tick_without_provider_timestamp() {
        let payload = serde_json::json!({"instrument":"EURUSD","bid":1.0,"ask":1.1});
        assert!(parse_exness_tick(&payload).is_none());
    }

    #[test]
    fn transfer_balance_verification_targets_the_recorded_destination() {
        let record = doc! {
            "source_account": "10001",
            "destination_account": "20002"
        };
        assert_eq!(transfer_destination_account(&record), Some("20002"));
        assert_eq!(transfer_destination_account(&doc!{"source_account":"10001"}), None);
        assert_eq!(transfer_destination_account(&doc!{"destination_account":""}), None);
    }

}
