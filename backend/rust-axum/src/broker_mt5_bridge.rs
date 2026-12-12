//! Shared authenticated transport adapter for broker accounts hosted on MT5.
use crate::broker_contract::{
    BrokerAccountSnapshot, BrokerAdapter, BrokerCapabilities, BrokerOrderReceipt,
    BrokerQuote, ContractError, InstrumentSpec, NormalizedOrder,
};
use crate::broker_env::BrokerEnvironment;
use async_trait::async_trait;
use rust_decimal::Decimal;
use serde::{de::DeserializeOwned, Deserialize};
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;

pub struct Mt5BridgeAdapter {
    id: &'static str,
    environment: Arc<BrokerEnvironment>,
    http: reqwest::Client,
}

impl Mt5BridgeAdapter {
    pub fn new(id: &'static str, environment: Arc<BrokerEnvironment>) -> Self {
        Self {
            id,
            environment,
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(12))
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .expect("MT5 bridge HTTP client configuration is valid"),
        }
    }

    fn account_path(&self, account_id: &str, suffix: &str) -> Result<String, ContractError> {
        if account_id.trim().is_empty() || account_id.len() > 64
            || !account_id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        {
            return Err(ContractError::InvalidAccount("invalid MT5 account identifier".into()));
        }
        Ok(format!("/v1/accounts/{account_id}/{suffix}"))
    }

    fn validate_identity(&self, owner_uid: &str, account_id: &str) -> Result<(String, String), ContractError> {
        if owner_uid.trim().is_empty() {
            return Err(ContractError::InvalidAccount("verified Qoin owner identity is required".into()));
        }
        if !self.environment.account_authorized(self.id, account_id) {
            return Err(ContractError::InvalidAccount("MT5 account is not in the server-side provider allowlist".into()));
        }
        let credentials = self.environment.credentials(self.id)
            .ok_or_else(|| ContractError::Unsupported("MT5 bridge credentials are not configured".into()))?;
        let token = credentials.api_token()
            .ok_or_else(|| ContractError::Unsupported("MT5 bridge bearer token is not configured".into()))?;
        let base_url = credentials.base_url()
            .ok_or_else(|| ContractError::Unsupported("MT5 bridge HTTPS URL is not configured".into()))?;
        let parsed = url::Url::parse(base_url)
            .map_err(|_| ContractError::Broker("MT5 bridge URL is invalid".into()))?;
        if parsed.scheme() != "https" || parsed.host_str().is_none()
            || !parsed.username().is_empty() || parsed.password().is_some()
            || !matches!(parsed.path(), "" | "/") || parsed.query().is_some() || parsed.fragment().is_some()
        {
            return Err(ContractError::Broker("MT5 bridge URL must be a clean HTTPS origin".into()));
        }
        Ok((token.to_owned(), parsed.origin().ascii_serialization()))
    }

    async fn request<T: DeserializeOwned>(
        &self,
        owner_uid: &str,
        account_id: &str,
        method: reqwest::Method,
        suffix: &str,
        body: Option<Value>,
        allow_not_found: bool,
    ) -> Result<Option<T>, ContractError> {
        let (token, base_url) = self.validate_identity(owner_uid, account_id)?;
        let path = self.account_path(account_id, suffix)?;
        let url = format!("{base_url}{path}");
        let mut request = self.http.request(method, url)
            .bearer_auth(token)
            .header("X-Qoin-Broker-ID", self.id);
        if let Some(body) = body { request = request.json(&body); }
        let response = request.send().await
            .map_err(|error| ContractError::Broker(format!("MT5 bridge transport failed: {error}")))?;
        if allow_not_found && response.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(None);
        }
        let status = response.status();
        let bytes = response.bytes().await
            .map_err(|error| ContractError::Broker(format!("MT5 bridge response failed: {error}")))?;
        if bytes.len() > 8_000_000 {
            return Err(ContractError::Broker("MT5 bridge response exceeded the safety limit".into()));
        }
        if !status.is_success() {
            let message = serde_json::from_slice::<Value>(&bytes).ok()
                .and_then(|value| value.get("error").and_then(Value::as_str).map(str::to_owned))
                .unwrap_or_else(|| "provider bridge returned an error".into());
            return Err(ContractError::Broker(format!("MT5 bridge HTTP {}: {}", status.as_u16(), message)));
        }
        let value = serde_json::from_slice::<T>(&bytes)
            .map_err(|_| ContractError::Broker("MT5 bridge returned an invalid response shape".into()))?;
        Ok(Some(value))
    }

    fn symbol_from_instrument_id(instrument_id: &str) -> Result<String, ContractError> {
        let symbol = instrument_id.rsplit(':').next().unwrap_or(instrument_id);
        if symbol.is_empty() || symbol.len() > 32
            || !symbol.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
        {
            return Err(ContractError::InvalidInstrument("instrument ID does not resolve to a valid MT5 symbol".into()));
        }
        Ok(symbol.to_owned())
    }

    pub async fn list_symbols(
        &self, owner_uid: &str, account_id: &str,
    ) -> Result<Vec<String>, ContractError> {
        self.request(owner_uid, account_id, reqwest::Method::GET, "symbols", None, false).await?
            .ok_or_else(|| ContractError::Broker("MT5 symbol directory missing".into()))
    }

    pub async fn historical_candles(
        &self, owner_uid: &str, account_id: &str, instrument_id: &str,
        timeframe: &str, from_ms: i64, to_ms: i64,
    ) -> Result<Value, ContractError> {
        let symbol = Self::symbol_from_instrument_id(instrument_id)?;
        if !matches!(timeframe, "M1"|"M5"|"M15"|"M30"|"H1"|"H4"|"D1"|"W1"|"MN1")
            || from_ms <= 0 || to_ms <= from_ms || to_ms - from_ms > 3_155_760_000_00_i64
        {
            return Err(ContractError::InvalidInstrument("MT5 historical candle request range or timeframe is invalid".into()));
        }
        let suffix = format!(
            "instruments/{symbol}/candles?timeframe={timeframe}&from_ms={from_ms}&to_ms={to_ms}"
        );
        self.request(owner_uid, account_id, reqwest::Method::GET, &suffix, None, false).await?
            .ok_or_else(|| ContractError::Broker("MT5 historical candles missing".into()))
    }

    pub async fn latest_market_tick(
        &self, owner_uid: &str, account_id: &str, instrument_id: &str,
    ) -> Result<Value, ContractError> {
        let symbol = Self::symbol_from_instrument_id(instrument_id)?;
        let suffix = Self::symbol_suffix(&symbol, "tick")?;
        self.request(owner_uid, account_id, reqwest::Method::GET, &suffix, None, false).await?
            .ok_or_else(|| ContractError::Broker("MT5 live tick response missing".into()))
    }

    pub async fn market_depth(
        &self, owner_uid: &str, account_id: &str, instrument_id: &str,
    ) -> Result<Value, ContractError> {
        let symbol = Self::symbol_from_instrument_id(instrument_id)?;
        let suffix = Self::symbol_suffix(&symbol, "depth")?;
        self.request(owner_uid, account_id, reqwest::Method::GET, &suffix, None, false).await?
            .ok_or_else(|| ContractError::Broker("MT5 market depth response missing".into()))
    }

    pub async fn historical_ticks(
        &self, owner_uid: &str, account_id: &str, instrument_id: &str,
        from_ms: i64, to_ms: i64, limit: usize,
    ) -> Result<Value, ContractError> {
        let symbol = Self::symbol_from_instrument_id(instrument_id)?;
        if from_ms <= 0 || to_ms <= from_ms || to_ms - from_ms > 7 * 24 * 60 * 60 * 1000
            || !(1..=5000).contains(&limit)
        {
            return Err(ContractError::InvalidInstrument("MT5 tick history requires a valid range up to seven days and limit 1..=5000".into()));
        }
        let suffix = format!(
            "instruments/{symbol}/ticks?from_ms={from_ms}&to_ms={to_ms}&limit={limit}"
        );
        self.request(owner_uid, account_id, reqwest::Method::GET, &suffix, None, false).await?
            .ok_or_else(|| ContractError::Broker("MT5 historical ticks missing".into()))
    }

    fn symbol_suffix(symbol: &str, endpoint: &str) -> Result<String, ContractError> {
        if symbol.is_empty() || symbol.len() > 32
            || !symbol.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
        {
            return Err(ContractError::InvalidInstrument("invalid MT5 broker symbol".into()));
        }
        if !matches!(endpoint, "spec" | "quote" | "tick" | "depth") {
            return Err(ContractError::InvalidInstrument("invalid MT5 bridge endpoint".into()));
        }
        Ok(format!("instruments/{symbol}/{endpoint}"))
    }
}

#[async_trait]
impl BrokerAdapter for Mt5BridgeAdapter {
    fn broker_id(&self) -> &'static str { self.id }

    async fn capabilities(
        &self, owner_uid: &str, account_id: &str, instrument_id: &str,
    ) -> Result<BrokerCapabilities, ContractError> {
        let _: BrokerAccountSnapshot = self.request(
            owner_uid, account_id, reqwest::Method::GET, "snapshot", None, false
        ).await?.ok_or_else(|| ContractError::Broker("MT5 account snapshot missing".into()))?;
        let _ = self.instrument_spec(owner_uid, account_id, instrument_id).await?;
        Ok(BrokerCapabilities {
            market_orders: true,
            limit_orders: true,
            stop_orders: true,
            stop_limit_orders: false,
            native_protective_orders: true,
            amend_orders: false,
            cancel_orders: true,
            fractional_quantity: true,
            streaming_execution_reports: false,
        })
    }

    async fn account_snapshot(
        &self, owner_uid: &str, account_id: &str,
    ) -> Result<BrokerAccountSnapshot, ContractError> {
        self.request(owner_uid, account_id, reqwest::Method::GET, "snapshot", None, false)
            .await?.ok_or_else(|| ContractError::Broker("MT5 account snapshot missing".into()))
    }

    async fn instrument_spec(
        &self, owner_uid: &str, account_id: &str, instrument_id: &str,
    ) -> Result<InstrumentSpec, ContractError> {
        let symbol = Self::symbol_from_instrument_id(instrument_id)?;
        let suffix = Self::symbol_suffix(&symbol, "spec")?;
        let mut spec: InstrumentSpec = self.request(owner_uid, account_id, reqwest::Method::GET, &suffix, None, false)
            .await?.ok_or_else(|| ContractError::Broker("MT5 instrument specification missing".into()))?;
        spec.instrument_id = instrument_id.to_owned();
        Ok(spec)
    }

    async fn latest_quote(
        &self, owner_uid: &str, account_id: &str, instrument_id: &str,
    ) -> Result<BrokerQuote, ContractError> {
        let symbol = Self::symbol_from_instrument_id(instrument_id)?;
        let suffix = Self::symbol_suffix(&symbol, "quote")?;
        let mut quote: BrokerQuote = self.request(owner_uid, account_id, reqwest::Method::GET, &suffix, None, false)
            .await?.ok_or_else(|| ContractError::Broker("MT5 quote missing".into()))?;
        quote.instrument_id = instrument_id.to_owned();
        Ok(quote)
    }

    async fn required_margin_account_currency(
        &self, owner_uid: &str, order: &NormalizedOrder, reference_price: Decimal,
    ) -> Result<Decimal, ContractError> {
        let mut broker_order = order.clone();
        broker_order.instrument_id = Self::symbol_from_instrument_id(&order.instrument_id)?;
        let body = json!({"order":broker_order,"reference_price":reference_price.to_string()});
        let result: Value = self.request(
            owner_uid, &order.account_id, reqwest::Method::POST, "margin", Some(body), false
        ).await?.ok_or_else(|| ContractError::Broker("MT5 margin result missing".into()))?;
        let raw = result.get("margin").and_then(Value::as_str)
            .map(str::to_owned)
            .or_else(|| result.get("margin").and_then(Value::as_f64).map(|value| value.to_string()))
            .ok_or_else(|| ContractError::Broker("MT5 bridge returned no margin amount".into()))?;
        raw.parse::<Decimal>()
            .map_err(|_| ContractError::Broker("MT5 bridge returned invalid margin decimal".into()))
    }

    async fn submit_order(
        &self, owner_uid: &str, order: NormalizedOrder, protective_stop_price: Option<Decimal>,
    ) -> Result<BrokerOrderReceipt, ContractError> {
        let account_id = order.account_id.clone();
        let mut broker_order = order;
        broker_order.instrument_id = Self::symbol_from_instrument_id(&broker_order.instrument_id)?;
        let (token, base_url) = self.validate_identity(owner_uid, &account_id)?;
        let path = self.account_path(&account_id, "orders")?;
        let url = format!("{base_url}{path}");
        let body = json!({"order":broker_order,"protective_stop_price":protective_stop_price.map(|value| value.to_string())});
        let response = self.http.post(url).bearer_auth(token)
            .header("X-Qoin-Broker-ID", self.id).json(&body).send().await
            .map_err(|error| ContractError::Broker(format!("MT5 bridge transport failed: {error}")))?;
        let status = response.status();
        let bytes = response.bytes().await
            .map_err(|error| ContractError::Broker(format!("MT5 bridge response failed: {error}")))?;
        if bytes.len() > 8_000_000 {
            return Err(ContractError::Broker("MT5 order response exceeded the safety limit".into()));
        }
        if !status.is_success() {
            let message = serde_json::from_slice::<Value>(&bytes).ok()
                .and_then(|value| value.get("error").and_then(Value::as_str).map(str::to_owned))
                .unwrap_or_else(|| "MT5 bridge rejected the order request".into());
            if status == reqwest::StatusCode::BAD_REQUEST
                || status == reqwest::StatusCode::UNPROCESSABLE_ENTITY {
                return Err(ContractError::Rejected(message));
            }
            return Err(ContractError::Broker(format!(
                "MT5 bridge HTTP {}: {}", status.as_u16(), message
            )));
        }
        serde_json::from_slice::<BrokerOrderReceipt>(&bytes)
            .map_err(|_| ContractError::Broker("MT5 bridge returned an invalid order acknowledgement".into()))
    }

    async fn find_order_by_client_order_id(
        &self, owner_uid: &str, account_id: &str, client_order_id: &str,
    ) -> Result<Option<BrokerOrderReceipt>, ContractError> {
        if client_order_id.is_empty() || client_order_id.len() > 128
            || !client_order_id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b,b'-'|b'_'|b'.'|b'~'))
        {
            return Err(ContractError::InvalidOrder("invalid MT5 client order ID".into()));
        }
        let suffix = format!("orders/by-client-id/{client_order_id}");
        self.request(owner_uid, account_id, reqwest::Method::GET, &suffix, None, true).await
            .map(|value| value)
    }

    async fn order_status(
        &self, owner_uid: &str, account_id: &str, broker_order_id: &str,
    ) -> Result<BrokerOrderReceipt, ContractError> {
        if broker_order_id.is_empty() || !broker_order_id.bytes().all(|b| b.is_ascii_digit()) {
            return Err(ContractError::InvalidOrder("invalid MT5 broker order ID".into()));
        }
        let suffix = format!("orders/{broker_order_id}");
        self.request(owner_uid, account_id, reqwest::Method::GET, &suffix, None, false).await?
            .ok_or_else(|| ContractError::Broker("MT5 order status missing".into()))
    }

    async fn execution_reports(
        &self,
        owner_uid: &str,
        account_id: &str,
        broker_order_id: &str,
        from_ms: i64,
        to_ms: i64,
    ) -> Result<Vec<crate::broker_contract::BrokerExecutionReport>, ContractError> {
        if broker_order_id.is_empty() || !broker_order_id.bytes().all(|b| b.is_ascii_digit())
            || from_ms <= 0 || to_ms <= from_ms || to_ms - from_ms > 90 * 24 * 60 * 60 * 1000
        {
            return Err(ContractError::InvalidOrder("invalid MT5 execution report range or order ID".into()));
        }
        let suffix = format!("orders/{broker_order_id}/executions?from_ms={from_ms}&to_ms={to_ms}");
        self.request(owner_uid, account_id, reqwest::Method::GET, &suffix, None, false).await?
            .ok_or_else(|| ContractError::Broker("MT5 execution report response missing".into()))
    }

    async fn cancel_order(
        &self, owner_uid: &str, account_id: &str, broker_order_id: &str,
    ) -> Result<BrokerOrderReceipt, ContractError> {
        if broker_order_id.is_empty() || !broker_order_id.bytes().all(|b| b.is_ascii_digit()) {
            return Err(ContractError::InvalidOrder("invalid MT5 broker order ID".into()));
        }
        let suffix = format!("orders/{broker_order_id}");
        self.request(owner_uid, account_id, reqwest::Method::DELETE, &suffix, None, false).await?
            .ok_or_else(|| ContractError::Broker("MT5 cancellation acknowledgement missing".into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mt5_symbols_and_account_paths_are_strictly_bounded() {
        assert!(Mt5BridgeAdapter::symbol_suffix("EURUSD.a", "quote").is_ok());
        assert_eq!(Mt5BridgeAdapter::symbol_from_instrument_id("forex:EURUSD").unwrap(), "EURUSD");
        assert!(Mt5BridgeAdapter::symbol_suffix("../secret", "quote").is_err());
        assert!(Mt5BridgeAdapter::symbol_suffix("EURUSD?x=1", "quote").is_err());
    }
}


use axum::{extract::{Query, State}, http::{HeaderMap, StatusCode}, response::IntoResponse, Json};
use mongodb::bson::doc;
use crate::handlers::{ensure_user_record, qoin_uid_from_headers};

#[derive(Debug, Deserialize)]
pub(crate) struct Mt5HistoryQuery {
    broker_id: String,
    account_id: String,
    instrument: Option<String>,
    timeframe: Option<String>,
    from_ms: Option<i64>,
    to_ms: Option<i64>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct Mt5InstrumentQuery {
    broker_id: String,
    account_id: String,
}

fn supported_mt5_id(value: &str) -> Option<&'static str> {
    match value.trim().to_ascii_lowercase().as_str() {
        "hfm" => Some("hfm"),
        "xm" => Some("xm"),
        "fxpesa" => Some("fxpesa"),
        "fxtm" => Some("fxtm"),
        _ => None,
    }
}

async fn authorize_mt5_account(
    state: &crate::models::AppState,
    headers: &HeaderMap,
    broker_id: &'static str,
    account_id: &str,
) -> Result<String, (StatusCode, &'static str)> {
    let owner_uid = qoin_uid_from_headers(state.identity_verifier.as_ref(), headers).await
        .map_err(|_| (StatusCode::UNAUTHORIZED, "valid Qoin sign-in is required"))?;
    ensure_user_record(&state.users, &owner_uid).await
        .map_err(|_| (StatusCode::SERVICE_UNAVAILABLE, "Qoin account is unavailable"))?;
    let mapped = state.broker_accounts.find_one(
        doc! {"owner_uid":&owner_uid,"broker_id":broker_id,"account_id":account_id,"status":"active"},
        None
    ).await.map_err(|error| {
        tracing::error!(error=%error, "MT5 account mapping lookup failed");
        (StatusCode::SERVICE_UNAVAILABLE, "broker account lookup is unavailable")
    })?;
    if mapped.is_none() || !state.broker_environment.account_authorized(broker_id, account_id) {
        return Err((StatusCode::FORBIDDEN, "MT5 account is not linked to this Qoin user"));
    }
    Ok(owner_uid)
}

pub(crate) async fn get_mt5_instruments(
    State(state): State<crate::models::AppState>,
    Query(query): Query<Mt5InstrumentQuery>,
    headers: HeaderMap,
) -> impl IntoResponse {
    let Some(broker_id) = supported_mt5_id(&query.broker_id) else {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"unsupported MT5 bridge provider"})));
    };
    let owner_uid = match authorize_mt5_account(&state, &headers, broker_id, &query.account_id).await {
        Ok(uid) => uid,
        Err((status, message)) => return (status, Json(serde_json::json!({"error":message}))),
    };
    let adapter = Mt5BridgeAdapter::new(broker_id, state.broker_environment.clone());
    match adapter.list_symbols(&owner_uid, &query.account_id).await {
        Ok(symbols) => (StatusCode::OK, Json(serde_json::json!({
            "broker_id":broker_id,"account_id":query.account_id,
            "instrument_count":symbols.len(),"instruments":symbols
        }))),
        Err(error) => {
            tracing::warn!(broker_id,error=%error,"MT5 instrument discovery failed");
            (StatusCode::BAD_GATEWAY, Json(serde_json::json!({"error":"MT5 instrument discovery failed"})))
        }
    }
}

pub(crate) async fn get_mt5_candles(
    State(state): State<crate::models::AppState>,
    Query(query): Query<Mt5HistoryQuery>,
    headers: HeaderMap,
) -> impl IntoResponse {
    let Some(broker_id) = supported_mt5_id(&query.broker_id) else {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"unsupported MT5 bridge provider"})));
    };
    let (Some(instrument),Some(timeframe),Some(from_ms),Some(to_ms)) =
        (query.instrument.as_deref(),query.timeframe.as_deref(),query.from_ms,query.to_ms) else {
            return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"instrument, timeframe, from_ms and to_ms are required"})));
        };
    let owner_uid = match authorize_mt5_account(&state, &headers, broker_id, &query.account_id).await {
        Ok(uid) => uid,
        Err((status, message)) => return (status, Json(serde_json::json!({"error":message}))),
    };
    let adapter = Mt5BridgeAdapter::new(broker_id, state.broker_environment.clone());
    match adapter.historical_candles(&owner_uid, &query.account_id, instrument, timeframe, from_ms, to_ms).await {
        Ok(candles) => (StatusCode::OK, Json(serde_json::json!({
            "broker_id":broker_id,"account_id":query.account_id,
            "instrument":instrument,"timeframe":timeframe,
            "from_ms":from_ms,"to_ms":to_ms,"historical_only":true,
            "candles":candles
        }))),
        Err(error) => {
            tracing::warn!(broker_id,error=%error,"MT5 historical candle request failed");
            (StatusCode::BAD_GATEWAY, Json(serde_json::json!({"error":"MT5 historical candle request failed"})))
        }
    }
}


pub(crate) async fn get_mt5_connection(
    State(state): State<crate::models::AppState>,
    Query(query): Query<Mt5InstrumentQuery>,
    headers: HeaderMap,
) -> impl IntoResponse {
    let Some(broker_id) = supported_mt5_id(&query.broker_id) else {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"unsupported MT5 bridge provider"})));
    };
    let owner_uid = match authorize_mt5_account(&state, &headers, broker_id, &query.account_id).await {
        Ok(uid) => uid,
        Err((status, message)) => return (status, Json(serde_json::json!({"error":message}))),
    };
    let adapter = Mt5BridgeAdapter::new(broker_id, state.broker_environment.clone());
    match adapter.account_snapshot(&owner_uid, &query.account_id).await {
        Ok(snapshot) => (StatusCode::OK, Json(serde_json::json!({
            "broker_id":broker_id,"connected":snapshot.account_healthy,
            "account_id":query.account_id,"account":snapshot,
            "execution_enabled":false
        }))),
        Err(error) => {
            tracing::warn!(broker_id,error=%error,"MT5 account connection check failed");
            (StatusCode::BAD_GATEWAY, Json(serde_json::json!({"error":"MT5 bridge account connection failed"})))
        }
    }
}


#[cfg(test)]
mod route_tests {
    use super::*;

    #[test]
    fn stable_qoin_instrument_ids_resolve_to_mt5_symbols() {
        assert_eq!(Mt5BridgeAdapter::symbol_from_instrument_id("forex:EURUSD").unwrap(), "EURUSD");
        assert_eq!(Mt5BridgeAdapter::symbol_from_instrument_id("EURUSD.a").unwrap(), "EURUSD.a");
        assert!(Mt5BridgeAdapter::symbol_from_instrument_id("forex:EUR/USD").is_err());
        assert!(Mt5BridgeAdapter::symbol_from_instrument_id("").is_err());
    }

    #[test]
    fn mt5_routes_only_accept_valid_symbol_and_operation_segments() {
        assert!(Mt5BridgeAdapter::symbol_suffix("EURUSD.a", "quote").is_ok());
        assert!(Mt5BridgeAdapter::symbol_suffix("../account", "quote").is_err());
        assert!(Mt5BridgeAdapter::symbol_suffix("EURUSD", "../orders").is_err());
    }
}
