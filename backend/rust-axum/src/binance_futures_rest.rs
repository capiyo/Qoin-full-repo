//! Shared authenticated transport for Binance USD-M and COIN-M REST APIs.
//!
//! The venue-specific adapters own endpoint semantics and account normalization.
//! This module centralizes per-user credential resolution, timestamped HMAC signing,
//! and fail-closed response handling. It never falls back to deployment credentials.

#[cfg(test)]
use hmac::{Hmac, Mac};
#[cfg(test)]
use sha2::Sha256;
use serde_json::Value;
use mongodb::Database;
use reqwest::{Client, Method, Url};
use std::{str::FromStr, time::Duration};
use rust_decimal::Decimal;

#[cfg(test)]
type HmacSha256 = Hmac<Sha256>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg(test)]
pub(crate) enum BinanceFuturesMarket {
    UsdM,
    CoinM,
}

#[cfg(test)]
impl BinanceFuturesMarket {
    fn broker_id(self) -> &'static str {
        match self {
            Self::UsdM => "binance_usdm",
            Self::CoinM => "binance_coinm",
        }
    }

    fn base_url(self) -> &'static str {
        match self {
            Self::UsdM => "https://fapi.binance.com",
            Self::CoinM => "https://dapi.binance.com",
        }
    }
}


/// Normalized wallet fields returned by the venue. P&L is deliberately not
/// inferred as daily P&L: Binance account endpoints expose unrealized P&L,
/// not a complete daily realized-P&L ledger.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FuturesWalletState {
    pub settlement_asset: String,
    pub wallet_balance: Decimal,
    pub margin_balance: Decimal,
    pub available_balance: Decimal,
    pub unrealized_pnl: Decimal,
}

fn decimal_field(value: &Value, key: &str) -> Result<Decimal, String> {
    let raw = value.get(key).and_then(Value::as_str)
        .ok_or_else(|| format!("Binance futures account omitted {key}"))?;
    Decimal::from_str(raw).map_err(|_| format!("Binance futures account returned invalid {key}"))
}

fn validate_wallet(state: FuturesWalletState) -> Result<FuturesWalletState, String> {
    if state.settlement_asset.trim().is_empty()
        || state.wallet_balance < Decimal::ZERO
        || state.margin_balance < Decimal::ZERO
        || state.available_balance < Decimal::ZERO
        || state.available_balance > state.margin_balance
    {
        return Err("Binance futures wallet fields are inconsistent or negative".into());
    }
    Ok(state)
}

/// Parse USD-M /fapi/v2/account. This endpoint is USDT/USDC multi-asset aware;
/// callers must inspect multiAssetsMargin before treating the account as one
/// settlement currency.
pub(crate) fn parse_usdm_wallet(payload: &Value) -> Result<FuturesWalletState, String> {
    let multi_asset = payload.get("multiAssetsMargin").and_then(Value::as_bool)
        .ok_or_else(|| "Binance USD-M account omitted the multiAssetsMargin mode flag".to_string())?;
    if multi_asset {
        return Err("Binance USD-M multi-assets margin cannot be represented as one settlement currency".into());
    }
    let assets = payload.get("assets").and_then(Value::as_array)
        .ok_or_else(|| "Binance USD-M account omitted assets".to_string())?;
    let nonzero: Vec<_> = assets.iter().filter(|asset| {
        decimal_field(asset, "walletBalance").map(|v| !v.is_zero()).unwrap_or(true)
    }).collect();
    if nonzero.len() != 1 {
        return Err("Binance USD-M account must have exactly one non-zero settlement asset".into());
    }
    let asset = nonzero[0].get("asset").and_then(Value::as_str)
        .ok_or_else(|| "Binance USD-M settlement asset is missing".to_string())?;
    let state = FuturesWalletState {
        settlement_asset: asset.to_owned(),
        wallet_balance: decimal_field(nonzero[0], "walletBalance")?,
        margin_balance: decimal_field(nonzero[0], "marginBalance")?,
        available_balance: decimal_field(nonzero[0], "availableBalance")?,
        unrealized_pnl: decimal_field(nonzero[0], "unrealizedProfit")?,
    };
    validate_wallet(state)
}

/// Parse COIN-M /dapi/v1/account. Multi-coin collateral is rejected rather
/// than silently adding BTC, ETH and other settlement assets together.
#[cfg(test)]
pub(crate) fn parse_coinm_wallet(payload: &Value) -> Result<FuturesWalletState, String> {
    let assets = payload.get("assets").and_then(Value::as_array)
        .ok_or_else(|| "Binance COIN-M account omitted assets".to_string())?;
    let nonzero: Vec<_> = assets.iter().filter(|asset| {
        decimal_field(asset, "walletBalance").map(|v| !v.is_zero()).unwrap_or(true)
    }).collect();
    if nonzero.len() != 1 {
        return Err("Binance COIN-M multi-asset collateral cannot be represented as one settlement currency".into());
    }
    let asset = nonzero[0].get("asset").and_then(Value::as_str)
        .ok_or_else(|| "Binance COIN-M settlement asset is missing".to_string())?;
    let state = FuturesWalletState {
        settlement_asset: asset.to_owned(),
        wallet_balance: decimal_field(nonzero[0], "walletBalance")?,
        margin_balance: decimal_field(nonzero[0], "marginBalance")?,
        available_balance: decimal_field(nonzero[0], "availableBalance")?,
        unrealized_pnl: decimal_field(nonzero[0], "unrealizedProfit")?,
    };
    validate_wallet(state)
}

/// Sign the exact URL-encoded query bytes sent to Binance. Kept pure for
/// deterministic conformance tests and shared by both futures markets.
#[cfg(test)]
pub(crate) fn sign_query(secret: &str, query: &str) -> Result<String, &'static str> {
    if secret.is_empty() || query.is_empty() {
        return Err("Binance signing secret and query are required");
    }
    let mut mac = HmacSha256::new_from_slice(secret.as_bytes())
        .map_err(|_| "Binance request signer could not be initialized")?;
    mac.update(query.as_bytes());
    Ok(hex::encode(mac.finalize().into_bytes()))
}

/// Authenticated futures request. The path must be a provider-relative API
/// path; caller-supplied hosts, query strings and fragments are rejected.
#[cfg(test)]
pub(crate) async fn authenticated_request(
    database: &Database,
    owner_uid: &str,
    account_id: &str,
    market: BinanceFuturesMarket,
    method: Method,
    path: &str,
    parameters: &[(&str, String)],
) -> Result<Value, String> {
    if owner_uid.trim().is_empty() || account_id.trim().is_empty()
        || !path.starts_with('/')
        || path.starts_with("//")
        || path.contains('?')
        || path.contains('#')
        || path.contains("..")
    {
        return Err("Binance futures request identity or endpoint path is invalid".into());
    }
    let credentials = crate::broker_credentials::load_user_credentials(
        database, owner_uid, market.broker_id(), account_id,
    ).await?;
    if credentials.account_id != account_id
        || credentials.api_key.trim().is_empty()
        || credentials.api_secret.trim().is_empty()
    {
        return Err("Linked Binance futures credentials are incomplete or mismatched".into());
    }

    let timestamp = chrono::Utc::now().timestamp_millis();
    let mut url = Url::parse(&format!("{}{}", market.base_url(), path))
        .map_err(|_| "Binance futures endpoint URL is invalid".to_string())?;
    {
        let mut pairs = url.query_pairs_mut();
        for (key, value) in parameters {
            if key.trim().is_empty() || *key == "signature" || *key == "timestamp" {
                return Err("Binance futures request contains a reserved or empty parameter".into());
            }
            pairs.append_pair(key, value);
        }
        pairs.append_pair("recvWindow", "5000");
        pairs.append_pair("timestamp", &timestamp.to_string());
    }
    let query = url.query().ok_or_else(|| "Binance futures query could not be encoded".to_string())?.to_owned();
    let signature = sign_query(&credentials.api_secret, &query)
        .map_err(str::to_owned)?;
    url.query_pairs_mut().append_pair("signature", &signature);

    let client = Client::builder()
        .https_only(true)
        .connect_timeout(Duration::from_secs(5))
        // Never forward signed query strings or API-key headers across redirects.
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(10))
        .build()
        .map_err(|_| "Binance futures HTTP client could not be initialized".to_string())?;
    let response = client.request(method, url)
        .header("X-MBX-APIKEY", credentials.api_key.as_str())
        .send().await
        .map_err(|_| "Binance futures authenticated request failed; outcome may require reconciliation".to_string())?;
    let status = response.status();
    let body = response.bytes().await
        .map_err(|_| "Binance futures response body could not be read".to_string())?;
    let payload: Value = serde_json::from_slice(&body)
        .map_err(|_| format!("Binance futures returned a malformed response (HTTP {})", status.as_u16()))?;
    if !status.is_success() {
        let code = payload.get("code").and_then(Value::as_i64);
        let message = payload.get("msg").and_then(Value::as_str).unwrap_or("provider rejected request");
        return Err(format!("Binance futures request rejected (HTTP {}, code {:?}): {}", status.as_u16(), code, message));
    }
    Ok(payload)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signs_exact_encoded_query_with_hmac_sha256() {
        // Binance-compatible HMAC-SHA256 known vector.
        let signature = sign_query(
            "1234567890",
            "symbol=BTCUSDT&side=BUY&type=LIMIT&timeInForce=GTC&quantity=1&price=9000&recvWindow=5000&timestamp=1499827319559",
        ).unwrap();
        assert_eq!(signature, "c5b7c2acbdacfe4185559eb59d49ade4f1744a05a35ffe35d3c5a64136f29377");
        assert_eq!(signature.len(), 64);
        assert!(signature.bytes().all(|byte| byte.is_ascii_hexdigit()));
    }

    #[test]
    fn refuses_empty_signing_inputs() {
        assert!(sign_query("", "timestamp=1").is_err());
        assert!(sign_query("secret", "").is_err());
    }

    #[test]
    fn market_endpoints_and_credential_scopes_are_distinct() {
        assert_eq!(BinanceFuturesMarket::UsdM.base_url(), "https://fapi.binance.com");
        assert_eq!(BinanceFuturesMarket::CoinM.base_url(), "https://dapi.binance.com");
        assert_ne!(BinanceFuturesMarket::UsdM.broker_id(), BinanceFuturesMarket::CoinM.broker_id());
    }
}
