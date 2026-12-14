//! Exness Trader API authentication and Gateway access-point discovery.
//!
//! This module deliberately does not submit orders. It implements the signed
//! request envelope and discovery handshake needed before a provider adapter
//! may be considered for registration. Gateway DNS is supplied by Exness Key
//! Management and is never guessed or defaulted.
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::time::{SystemTime, UNIX_EPOCH};

const SIGN_VERSION: u8 = 1;

#[derive(Clone)]
pub struct ExnessCredentials {
    pub api_key: String,
    /// 64-byte libsodium Ed25519 secret key, encoded as 128 hexadecimal chars.
    pub signing_secret_key_hex: String,
    /// Exact HTTPS Gateway origin supplied by Exness Key Management.
    pub gateway_origin: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignedHeaders {
    pub api_key: String,
    pub idempotency_key: String,
    pub timestamp_ms: String,
    pub sign_version: String,
    pub data: String,
    pub signature: String,
}

#[derive(Serialize)]
struct SigningEnvelope<'a> {
    api_key: &'a str,
    idempotency_key: &'a str,
    timestamp: i64,
    sign_version: u8,
    method: &'a str,
    path: &'a str,
    body_hash: String,
}

#[derive(Debug, Deserialize)]
pub struct AccessPointResponse {
    pub access_point: String,
}

#[derive(Debug, Clone)]
pub struct ExnessHttpResponse {
    pub status: u16,
    pub body: Vec<u8>,
}


#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExnessError {
    InvalidCredentials(&'static str),
    InvalidRequest(&'static str),
    Signing(String),
    Transport(String),
    HttpStatus(u16),
    InvalidGatewayResponse,
}

impl std::fmt::Display for ExnessError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidCredentials(message) => write!(f, "invalid Exness credentials: {message}"),
            Self::InvalidRequest(message) => write!(f, "invalid Exness request: {message}"),
            Self::Signing(message) => write!(f, "Exness request signing failed: {message}"),
            Self::Transport(message) => write!(f, "Exness transport failed: {message}"),
            Self::HttpStatus(status) => write!(f, "Exness Gateway returned HTTP {status}"),
            Self::InvalidGatewayResponse => write!(f, "Exness Gateway returned an invalid access point"),
        }
    }
}
impl std::error::Error for ExnessError {}

fn base64_url_no_pad(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut output = String::with_capacity((input.len() * 4 + 2) / 3);
    for chunk in input.chunks(3) {
        let a = chunk[0] as u32;
        let b = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let c = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let bits = (a << 16) | (b << 8) | c;
        output.push(TABLE[((bits >> 18) & 63) as usize] as char);
        output.push(TABLE[((bits >> 12) & 63) as usize] as char);
        if chunk.len() > 1 { output.push(TABLE[((bits >> 6) & 63) as usize] as char); }
        if chunk.len() > 2 { output.push(TABLE[(bits & 63) as usize] as char); }
    }
    output
}

fn decode_hex(input: &str) -> Result<Vec<u8>, ExnessError> {
    if input.len() % 2 != 0 || input.is_empty() || !input.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(ExnessError::InvalidCredentials("signing key must be hexadecimal"));
    }
    hex::decode(input).map_err(|_| ExnessError::InvalidCredentials("signing key must be hexadecimal"))
}

fn validate_path(path: &str) -> Result<(), ExnessError> {
    if !path.starts_with('/') || path.starts_with("//") || path.contains('#')
        || path.bytes().any(|b| b.is_ascii_control() || b == b' ')
    {
        return Err(ExnessError::InvalidRequest("path must be an exact absolute path without fragment or whitespace"));
    }
    let query = path.split_once('?').map(|(_, query)| query).unwrap_or("");
    let mut seen = std::collections::HashSet::new();
    for pair in query.split('&').filter(|pair| !pair.is_empty()) {
        let key = pair.split('=').next().unwrap_or("");
        if key.is_empty() || !seen.insert(key) {
            return Err(ExnessError::InvalidRequest("query parameter names must be non-empty and unique"));
        }
    }
    Ok(())
}

fn validate_idempotency(method: &str, key: &str) -> Result<(), ExnessError> {
    if method == "GET" {
        if !key.is_empty() {
            return Err(ExnessError::InvalidRequest("GET requests require an empty idempotency key"));
        }
        return Ok(());
    }
    if !(5..=128).contains(&key.len())
        || !key.bytes().all(|b| b.is_ascii_alphanumeric() || b". _-~".contains(&b) && b != b' ')
    {
        return Err(ExnessError::InvalidRequest("mutating requests require a 5-128 character idempotency key"));
    }
    Ok(())
}

fn now_ms() -> Result<i64, ExnessError> {
    let elapsed = SystemTime::now().duration_since(UNIX_EPOCH)
        .map_err(|_| ExnessError::InvalidRequest("system clock is before Unix epoch"))?;
    i64::try_from(elapsed.as_millis())
        .map_err(|_| ExnessError::InvalidRequest("timestamp overflow"))
}

pub fn sign_request(
    credentials: &ExnessCredentials,
    method: &str,
    exact_path_and_query: &str,
    body: &[u8],
    idempotency_key: &str,
    timestamp_ms: i64,
) -> Result<SignedHeaders, ExnessError> {
    if credentials.api_key.trim().is_empty() {
        return Err(ExnessError::InvalidCredentials("API key is empty"));
    }
    validate_path(exact_path_and_query)?;
    let method = method.to_ascii_uppercase();
    if !matches!(method.as_str(), "GET" | "POST" | "PUT" | "PATCH" | "DELETE") {
        return Err(ExnessError::InvalidRequest("unsupported HTTP method"));
    }
    validate_idempotency(&method, idempotency_key)?;
    if timestamp_ms <= 0 {
        return Err(ExnessError::InvalidRequest("timestamp must be positive Unix milliseconds"));
    }

    sodiumoxide::init().map_err(|_| ExnessError::Signing("libsodium initialization failed".into()))?;
    let secret_bytes = decode_hex(&credentials.signing_secret_key_hex)?;
    let secret = sodiumoxide::crypto::sign::SecretKey::from_slice(&secret_bytes)
        .ok_or(ExnessError::InvalidCredentials("Ed25519 secret key must decode to 64 bytes"))?;
    let body_hash = base64_url_no_pad(&Sha256::digest(body));
    let envelope = SigningEnvelope {
        api_key: &credentials.api_key,
        idempotency_key,
        timestamp: timestamp_ms,
        sign_version: SIGN_VERSION,
        method: &method,
        path: exact_path_and_query,
        body_hash,
    };
    let payload = serde_json::to_vec(&envelope)
        .map_err(|error| ExnessError::Signing(error.to_string()))?;
    let signature = sodiumoxide::crypto::sign::sign_detached(&payload, &secret);
    Ok(SignedHeaders {
        api_key: credentials.api_key.clone(),
        idempotency_key: idempotency_key.to_string(),
        timestamp_ms: timestamp_ms.to_string(),
        sign_version: SIGN_VERSION.to_string(),
        data: base64_url_no_pad(&payload),
        signature: base64_url_no_pad(signature.as_ref()),
    })
}

impl ExnessCredentials {
    pub fn validate(&self) -> Result<(), ExnessError> {
        sodiumoxide::init().map_err(|_| ExnessError::Signing("libsodium initialization failed".into()))?;
        if self.api_key.trim().is_empty() {
            return Err(ExnessError::InvalidCredentials("API key is empty"));
        }
        let key = decode_hex(&self.signing_secret_key_hex)?;
        if sodiumoxide::crypto::sign::SecretKey::from_slice(&key).is_none() {
            return Err(ExnessError::InvalidCredentials("Ed25519 secret key must be 64 bytes"));
        }
        let url = url::Url::parse(&self.gateway_origin)
            .map_err(|_| ExnessError::InvalidCredentials("Gateway origin must be a valid HTTPS URL"))?;
        if url.scheme() != "https" || url.host_str().is_none()
            || url.path() != "/" || url.query().is_some() || url.fragment().is_some()
        {
            return Err(ExnessError::InvalidCredentials("Gateway origin must be an HTTPS origin supplied by Exness"));
        }
        Ok(())
    }

    /// Send one signed REST request to an already-discovered account Access Point.
    /// No retries are performed: a timeout after a mutating request is ambiguous
    /// and must be reconciled using Exness operation/events/snapshot APIs.
    pub async fn signed_request(
        &self,
        access_point: &str,
        client: &reqwest::Client,
        method: &str,
        exact_path_and_query: &str,
        body: &[u8],
        idempotency_key: &str,
    ) -> Result<ExnessHttpResponse, ExnessError> {
        self.validate()?;
        let base = url::Url::parse(access_point)
            .map_err(|_| ExnessError::InvalidRequest("Access Point must be a valid HTTPS URL"))?;
        if base.scheme() != "https" || base.host_str().is_none()
            || base.path() != "/" || base.query().is_some() || base.fragment().is_some()
        {
            return Err(ExnessError::InvalidRequest("Access Point must be an HTTPS origin"));
        }
        let signed = sign_request(self, method, exact_path_and_query, body, idempotency_key, now_ms()?)?;
        let http_method = reqwest::Method::from_bytes(method.to_ascii_uppercase().as_bytes())
            .map_err(|_| ExnessError::InvalidRequest("invalid HTTP method"))?;
        let url = format!("{}{}", access_point.trim_end_matches('/'), exact_path_and_query);
        let mut request = client.request(http_method, url)
            .header("User-Agent", "Qoin/ExnessTraderAdapter")
            .header("Accept", "application/json")
            .header("EXN-API-KEY", signed.api_key)
            .header("EXN-IDEMPOTENCY-KEY", signed.idempotency_key)
            .header("EXN-TIMESTAMP", signed.timestamp_ms)
            .header("EXN-SIGN-VERSION", signed.sign_version)
            .header("EXN-DATA", signed.data)
            .header("EXN-SIGN", signed.signature);
        if !body.is_empty() {
            request = request.header("Content-Type", "application/json").body(body.to_vec());
        }
        let response = request.send().await
            .map_err(|error| ExnessError::Transport(error.to_string()))?;
        let status = response.status().as_u16();
        let bytes = response.bytes().await
            .map_err(|error| ExnessError::Transport(error.to_string()))?;
        Ok(ExnessHttpResponse { status, body: bytes.to_vec() })
    }

    /// Discover and return the account's official REST/WebSocket access point.
    /// The Gateway host is never guessed; it must be present in the encrypted
    /// credentials record as configured from Exness Key Management.
    pub async fn discover_access_point(
        &self,
        account_id: &str,
        client: &reqwest::Client,
    ) -> Result<String, ExnessError> {
        self.validate()?;
        if account_id.is_empty() || !account_id.bytes().all(|b| b.is_ascii_digit()) {
            return Err(ExnessError::InvalidRequest("account ID must be a decimal identifier"));
        }
        let path = format!("/v1/trading/access-point?account_id={account_id}");
        let timestamp = now_ms()?;
        let signed = sign_request(self, "GET", &path, &[], "", timestamp)?;
        let url = format!("{}{}", self.gateway_origin.trim_end_matches('/'), path);
        let response = client.get(url)
            .header("EXN-API-KEY", signed.api_key)
            .header("EXN-IDEMPOTENCY-KEY", "")
            .header("EXN-TIMESTAMP", signed.timestamp_ms)
            .header("EXN-SIGN-VERSION", signed.sign_version)
            .header("EXN-DATA", signed.data)
            .header("EXN-SIGN", signed.signature)
            .send().await.map_err(|error| ExnessError::Transport(error.to_string()))?;
        let status = response.status();
        if status == reqwest::StatusCode::FORBIDDEN {
            // Exness documents Cloudflare 1010 as a signature/IP restriction.
            // Do not retry it automatically.
            return Err(ExnessError::HttpStatus(status.as_u16()));
        }
        if !status.is_success() {
            return Err(ExnessError::HttpStatus(status.as_u16()));
        }
        let result: AccessPointResponse = response.json().await
            .map_err(|_| ExnessError::InvalidGatewayResponse)?;
        let access_point = url::Url::parse(&result.access_point)
            .map_err(|_| ExnessError::InvalidGatewayResponse)?;
        if access_point.scheme() != "https" || access_point.host_str().is_none()
            || access_point.query().is_some() || access_point.fragment().is_some()
        {
            return Err(ExnessError::InvalidGatewayResponse);
        }
        Ok(result.access_point.trim_end_matches('/').to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn credentials() -> ExnessCredentials {
        sodiumoxide::init().unwrap();
        let (_, secret) = sodiumoxide::crypto::sign::gen_keypair();
        ExnessCredentials {
            api_key: "test-api-key".into(),
            signing_secret_key_hex: hex::encode(secret.0),
            gateway_origin: "https://gateway.example.test".into(),
        }
    }

    #[test]
    fn get_signing_uses_empty_idempotency_and_exact_query_path() {
        let credentials = credentials();
        let signed = sign_request(
            &credentials, "GET", "/v1/trading/access-point?account_id=123456", &[], "", 1_700_000_000_000
        ).unwrap();
        assert!(!signed.data.contains('='));
        assert!(!signed.signature.contains('='));
        assert_eq!(signed.idempotency_key, "");
        assert_eq!(signed.sign_version, "1");
    }

    #[test]
    fn mutating_requests_require_safe_idempotency_key() {
        let credentials = credentials();
        assert!(sign_request(&credentials, "POST", "/v1/orders", b"{}", "order.123", 1).is_ok());
        assert!(sign_request(&credentials, "POST", "/v1/orders", b"{}", "", 1).is_err());
        assert!(sign_request(&credentials, "POST", "/v1/orders", b"{}", "bad key", 1).is_err());
        assert!(sign_request(&credentials, "GET", "/v1/orders", b"", "not-empty", 1).is_err());
    }

    #[test]
    fn exact_paths_reject_duplicate_query_keys_and_fragments() {
        let credentials = credentials();
        assert!(sign_request(&credentials, "GET", "/v1/orders?a=1&a=2", b"", "", 1).is_err());
        assert!(sign_request(&credentials, "GET", "/v1/orders#fragment", b"", "", 1).is_err());
        assert!(sign_request(&credentials, "GET", "https://gateway/orders", b"", "", 1).is_err());
    }

    #[test]
    fn credentials_require_an_explicit_https_gateway_origin() {
        let mut credentials = credentials();
        assert!(credentials.validate().is_ok());
        credentials.gateway_origin = "http://gateway.example.test".into();
        assert!(credentials.validate().is_err());
        credentials.gateway_origin = String::new();
        assert!(credentials.validate().is_err());
    }

    #[test]
    fn signatures_verify_against_the_raw_decoded_envelope() {
        sodiumoxide::init().unwrap();
        let (public, secret) = sodiumoxide::crypto::sign::gen_keypair();
        let credentials = ExnessCredentials {
            api_key: "api-key".into(),
            signing_secret_key_hex: hex::encode(secret.0),
            gateway_origin: "https://gateway.example.test".into(),
        };
        let signed = sign_request(&credentials, "POST", "/v1/orders", br#"{"symbol":"EURUSD"}"#, "order-123", 1234).unwrap();
        let decoded = decode_base64_url_no_pad(&signed.data);
        let signature = decode_base64_url_no_pad(&signed.signature);
        let signature = sodiumoxide::crypto::sign::Signature::from_bytes(&signature).unwrap();
        assert!(sodiumoxide::crypto::sign::verify_detached(&signature, &decoded, &public));
    }

    fn decode_base64_url_no_pad(input: &str) -> Vec<u8> {
        let mut standard = input.replace('-', "+").replace('_', "/");
        while standard.len() % 4 != 0 { standard.push('='); }
        let alphabet = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut output = Vec::new();
        let mut accumulator = 0u32;
        let mut bits = 0;
        for byte in standard.bytes().filter(|byte| *byte != b'=') {
            let value = alphabet.find(byte as char).unwrap() as u32;
            accumulator = (accumulator << 6) | value;
            bits += 6;
            if bits >= 8 {
                bits -= 8;
                output.push(((accumulator >> bits) & 0xff) as u8);
            }
        }
        output
    }
}
