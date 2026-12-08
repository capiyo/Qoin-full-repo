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
use std::{collections::HashMap, sync::{Arc, OnceLock, RwLock}, time::{Duration, Instant, SystemTime, UNIX_EPOCH}};
use tokio::sync::{mpsc, Mutex};
use tokio_tungstenite::tungstenite::{client::IntoClientRequest, Message};
use tokio_tungstenite::connect_async;

use crate::broker_env::BrokerCredentials;

const MAX_RESPONSE_BYTES: usize = 8 * 1024 * 1024;
static EXNESS_TICK_CACHE: OnceLock<RwLock<HashMap<(String, String), ExnessTick>>> = OnceLock::new();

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
    if instrument.is_empty() || bid <= 0.0 || ask < bid || observed_at_ms <= 0 {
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
    access_points: Arc<Mutex<HashMap<String, String>>>,
    limits_cache: Arc<Mutex<Option<(Instant, Value)>>>,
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
            access_points: Arc::new(Mutex::new(HashMap::new())),
            limits_cache: Arc::new(Mutex::new(None)),
        })
    }

    fn signed_request_headers(
        &self, method: &str, path: &str, idempotency_key: &str, body: &[u8],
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
        let origin = self.resolve_access_point().await?;
        self.request_json_at(
            &origin, reqwest::Method::POST,
            &format!("/v1/trading/accounts/{}/positions", self.account_id),
            Some(body), idempotency_key,
        ).await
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

    pub fn latest_cached_tick(&self, instrument: &str, max_age_ms: i64) -> Result<ExnessTick, String> {
        validate_instrument(instrument)?;
        let cache = EXNESS_TICK_CACHE.get_or_init(|| RwLock::new(HashMap::new()));
        let tick = cache.read().map_err(|_| "Exness tick cache lock is poisoned")?
            .get(&(self.account_id.clone(), instrument.to_owned())).cloned()
            .ok_or_else(|| "no streamed Exness quote is available for this instrument".to_string())?;
        let age = timestamp_ms()?.saturating_sub(tick.observed_at_ms);
        if age < 0 || age > max_age_ms {
            return Err("latest Exness quote is stale".into());
        }
        Ok(tick)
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
                        let cache = EXNESS_TICK_CACHE.get_or_init(|| RwLock::new(HashMap::new()));
                        cache.write().map_err(|_| "Exness tick cache lock is poisoned")?
                            .insert((self.account_id.clone(), tick.instrument.clone()), tick.clone());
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

fn validate_instrument(instrument: &str) -> Result<(), String> {
    if instrument.is_empty() || instrument.len() > 11
        || !instrument.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    {
        return Err("invalid Exness instrument identifier".into());
    }
    Ok(())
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
use crate::handlers::{ensure_user_record, qoin_uid_from_headers};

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
    state: &crate::models::AppState,
    headers: &HeaderMap,
    account_id: &str,
) -> Result<ExnessApiClient, (StatusCode, &'static str)> {
    let owner_uid = qoin_uid_from_headers(state.identity_verifier.as_ref(), headers).await
        .map_err(|_| (StatusCode::UNAUTHORIZED, "valid Qoin sign-in is required"))?;
    ensure_user_record(&state.users, &owner_uid).await
        .map_err(|_| (StatusCode::SERVICE_UNAVAILABLE, "Qoin account is unavailable"))?;
    let mapped = state.broker_accounts.find_one(
        doc! {"owner_uid": &owner_uid, "broker_id":"exness", "account_id":account_id, "status":"active"},
        None
    ).await.map_err(|error| {
        tracing::error!(error=%error, "Exness account mapping lookup failed");
        (StatusCode::SERVICE_UNAVAILABLE, "broker account lookup is unavailable")
    })?;
    if mapped.is_none() || !state.broker_environment.account_authorized("exness", account_id) {
        return Err((StatusCode::FORBIDDEN, "Exness account is not linked to this Qoin user"));
    }
    let credentials = state.broker_environment.credentials("exness")
        .ok_or((StatusCode::SERVICE_UNAVAILABLE, "Exness API credentials are not configured"))?;
    ExnessApiClient::from_credentials(credentials, account_id)
        .map_err(|error| {
            tracing::error!(error=%error, "Exness client configuration rejected");
            (StatusCode::SERVICE_UNAVAILABLE, "Exness API configuration is incomplete or invalid")
        })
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
        "execution_adapter_available":true,
        "live_dispatch_enabled":false,
        "note":"Native signed Exness market-position adapter is registered when credentials are configured. Live dispatch remains blocked by the independent release approval, account readiness and operator kill-switch gates."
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
