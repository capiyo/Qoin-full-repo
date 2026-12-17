//! Shared authenticated transport adapter for broker accounts hosted on MT5.
use crate::broker_contract::{
    AssetClass, BrokerAccountSnapshot, BrokerAdapter, BrokerCapabilities, BrokerOrderReceipt,
    BrokerCommissionSchedule, BrokerQuote, ContractError, InstrumentSpec, NormalizedOrder,
};
use crate::broker_env::BrokerEnvironment;
use async_trait::async_trait;
use rust_decimal::{prelude::ToPrimitive, Decimal};
use serde::{de::DeserializeOwned, Deserialize};
use serde_json::{json, Value};
use std::{collections::HashMap, str::FromStr, sync::Arc};
use std::time::Duration;

pub struct Mt5BridgeAdapter {
    id: &'static str,
    environment: Arc<BrokerEnvironment>,
    http: reqwest::Client,
    commission_cache: tokio::sync::Mutex<HashMap<String, (i64, Option<BrokerCommissionSchedule>)>>,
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
            commission_cache: tokio::sync::Mutex::new(HashMap::new()),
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

    async fn cache_commission_schedule(
        &self,
        key: String,
        observed_at_ms: i64,
        schedule: Option<BrokerCommissionSchedule>,
    ) {
        let mut cache = self.commission_cache.lock().await;
        cache.retain(|_, (cached_at_ms, _)| {
            *cached_at_ms > 0
                && *cached_at_ms <= observed_at_ms
                && observed_at_ms.saturating_sub(*cached_at_ms) <= 60_000
        });
        if cache.len() >= 4_096 {
            if let Some(oldest_key) = cache.iter()
                .min_by_key(|(_, (cached_at_ms, _))| *cached_at_ms)
                .map(|(cached_key, _)| cached_key.clone())
            {
                cache.remove(&oldest_key);
            }
        }
        cache.insert(key, (observed_at_ms, schedule));
    }

    fn parse_commission_schedule(
        payload: &Value, observed_at_ms: i64,
    ) -> Result<Option<BrokerCommissionSchedule>, ContractError> {
        let settings = match payload.get("commission_settings") {
            Some(value) if value.is_object() => value,
            _ => return Ok(None),
        };
        let commission_type = settings.get("commission_type")
            .and_then(Value::as_str).unwrap_or_default();
        if commission_type == "undefined" || commission_type.is_empty() {
            return Ok(None);
        }
        if commission_type.len() > 64
            || !commission_type.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
        {
            return Err(ContractError::Broker("MT5 bridge returned an invalid commission calculation type".into()));
        }
        let value = settings.get("commission_value")
            .ok_or_else(|| ContractError::Broker("MT5 bridge commission settings omitted commission_value".into()))?;
        let amount_raw = value.get("amount").and_then(Value::as_str)
            .ok_or_else(|| ContractError::Broker("MT5 bridge commission amount is missing".into()))?;
        let amount = Decimal::from_str(amount_raw)
            .map_err(|_| ContractError::Broker("MT5 bridge commission amount is invalid".into()))?;
        let currency = value.get("currency").and_then(Value::as_str).unwrap_or_default();
        if amount < Decimal::ZERO || currency.len() != 3
            || !currency.bytes().all(|byte| byte.is_ascii_uppercase())
            || observed_at_ms <= 0
        {
            return Err(ContractError::Broker("MT5 bridge commission schedule amount, currency or timestamp is invalid".into()));
        }
        Ok(Some(BrokerCommissionSchedule {
            commission_type: commission_type.to_owned(),
            amount,
            currency: currency.to_owned(),
            observed_at_ms,
        }))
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

    // The bridge reserves client_order_id in MongoDB with a majority-acknowledged
    // unique index before order_send. Retries replay the stored receipt or fail closed
    // while the first outcome is unresolved, providing durable order idempotency.
    fn supports_idempotency_key(&self) -> bool { true }

    async fn capabilities(
        &self, owner_uid: &str, account_id: &str, instrument_id: &str,
    ) -> Result<BrokerCapabilities, ContractError> {
        let _: BrokerAccountSnapshot = self.request(
            owner_uid, account_id, reqwest::Method::GET, "snapshot", None, false
        ).await?.ok_or_else(|| ContractError::Broker("MT5 account snapshot missing".into()))?;
        let _ = self.instrument_spec(owner_uid, account_id, instrument_id).await?;
        let commission_schedule_available =
            self.commission_schedule(owner_uid, account_id, instrument_id).await?.is_some();
        Ok(BrokerCapabilities {
            market_orders: true,
            limit_orders: true,
            stop_orders: true,
            stop_limit_orders: false,
            native_protective_orders: true,
            // The provider-neutral MT5 bridge implements and journals pending-order amendments.
            amend_orders: true,
            cancel_orders: true,
            fractional_quantity: true,
            streaming_execution_reports: false,
            position_inventory: true, close_positions: true, partial_close_positions: true,
            position_protection: true, execution_history: true, commission_schedule: commission_schedule_available,
            order_reconciliation: true, position_reconciliation: true, financing_costs: false,
            account_discovery: false, account_snapshots: true, instrument_discovery: true, instrument_specifications: true,
            internal_account_transfers: false, wallet_to_broker_funding: false, broker_to_wallet_withdrawals: false,
        })
    }

    async fn account_snapshot(
        &self, owner_uid: &str, account_id: &str,
    ) -> Result<BrokerAccountSnapshot, ContractError> {
        self.request(owner_uid, account_id, reqwest::Method::GET, "snapshot", None, false)
            .await?.ok_or_else(|| ContractError::Broker("MT5 account snapshot missing".into()))
    }

    async fn discover_instruments(
        &self, owner_uid: &str, account_id: &str,
    ) -> Result<Vec<String>, ContractError> {
        let mut symbols = self.list_symbols(owner_uid, account_id).await?;
        let mut seen = std::collections::HashSet::new();
        symbols.retain(|symbol| {
            let value = symbol.trim();
            !value.is_empty() && value.len() <= 32
                && value.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
                && seen.insert(value.to_ascii_uppercase())
        });
        symbols.truncate(2_000);
        Ok(symbols)
    }

    async fn instrument_spec(
        &self, owner_uid: &str, account_id: &str, instrument_id: &str,
    ) -> Result<InstrumentSpec, ContractError> {
        let symbol = Self::symbol_from_instrument_id(instrument_id)?;
        let suffix = Self::symbol_suffix(&symbol, "spec")?;
        let payload: Value = self.request(owner_uid, account_id, reqwest::Method::GET, &suffix, None, false)
            .await?.ok_or_else(|| ContractError::Broker("MT5 instrument specification missing".into()))?;
        let observed_at_ms = chrono::Utc::now().timestamp_millis();
        let commission_schedule = Self::parse_commission_schedule(&payload, observed_at_ms)?;
        self.cache_commission_schedule(
            format!("{owner_uid}:{account_id}:{instrument_id}"),
            observed_at_ms,
            commission_schedule,
        ).await;
        let mut spec: InstrumentSpec = serde_json::from_value(payload)
            .map_err(|_| ContractError::Broker("MT5 instrument specification has an invalid response shape".into()))?;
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

    async fn commission_schedule(
        &self, owner_uid: &str, account_id: &str, instrument_id: &str,
    ) -> Result<Option<BrokerCommissionSchedule>, ContractError> {
        let now_ms = chrono::Utc::now().timestamp_millis();
        let key = format!("{owner_uid}:{account_id}:{instrument_id}");
        if let Some((observed_at_ms, schedule)) = self.commission_cache.lock().await.get(&key).cloned() {
            if observed_at_ms > 0 && observed_at_ms <= now_ms
                && now_ms.saturating_sub(observed_at_ms) <= 15_000
            {
                return Ok(schedule);
            }
        }
        let _ = self.instrument_spec(owner_uid, account_id, instrument_id).await?;
        Ok(self.commission_cache.lock().await.get(&key).map(|(_, value)| value.clone()).unwrap_or(None))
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

    async fn modify_order(
        &self,
        owner_uid: &str,
        account_id: &str,
        broker_order_id: &str,
        price: Option<Decimal>,
        stop_loss: Option<Decimal>,
        take_profit: Option<Decimal>,
        idempotency_key: &str,
    ) -> Result<BrokerOrderReceipt, ContractError> {
        if broker_order_id.is_empty() || broker_order_id.len() > 20
            || !broker_order_id.bytes().all(|byte| byte.is_ascii_digit())
            || idempotency_key.len() < 12 || idempotency_key.len() > 128
            || !idempotency_key.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-' | b'~'))
            || (price.is_none() && stop_loss.is_none() && take_profit.is_none())
            || price.is_some_and(|value| value <= Decimal::ZERO)
            || stop_loss.is_some_and(|value| value <= Decimal::ZERO)
            || take_profit.is_some_and(|value| value <= Decimal::ZERO)
        {
            return Err(ContractError::InvalidOrder("invalid MT5 order price/protection levels or idempotency key".into()));
        }
        let body = serde_json::json!({
            "idempotency_key": idempotency_key,
            "price": price.map(|value| value.normalize().to_string()),
            "stop_loss": stop_loss.map(|value| value.normalize().to_string()),
            "take_profit": take_profit.map(|value| value.normalize().to_string()),
        });
        let suffix = format!("orders/{broker_order_id}/modify");
        self.request(owner_uid, account_id, reqwest::Method::POST, &suffix, Some(body), false).await?
            .ok_or_else(|| ContractError::Broker("MT5 order modification acknowledgement missing".into()))
    }

    async fn open_positions(
        &self,
        owner_uid: &str,
        account_id: &str,
    ) -> Result<Vec<crate::broker_contract::BrokerPositionSnapshot>, ContractError> {
        let value = self.request(
            owner_uid, account_id, reqwest::Method::GET, "positions", None, false,
        ).await?;
        let positions: Vec<crate::broker_contract::BrokerPositionSnapshot> = value
            .ok_or_else(|| ContractError::Broker("MT5 open-position inventory response missing".into()))?;
        for position in &positions {
            position.validate(self.broker_id(), account_id)?;
        }
        Ok(positions)
    }

    async fn modify_position_protection(
        &self,
        owner_uid: &str,
        account_id: &str,
        position_id: &str,
        stop_loss: Option<Decimal>,
        take_profit: Option<Decimal>,
        idempotency_key: &str,
    ) -> Result<BrokerOrderReceipt, ContractError> {
        if position_id.is_empty() || position_id.len() > 20
            || !position_id.bytes().all(|byte| byte.is_ascii_digit())
            || idempotency_key.len() < 12 || idempotency_key.len() > 128
            || !idempotency_key.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-' | b'~'))
            || (stop_loss.is_none() && take_profit.is_none())
            || stop_loss.is_some_and(|price| price <= Decimal::ZERO)
            || take_profit.is_some_and(|price| price <= Decimal::ZERO)
        {
            return Err(ContractError::InvalidOrder("invalid MT5 position protection levels or idempotency key".into()));
        }
        let body = serde_json::json!({
            "idempotency_key": idempotency_key,
            "stop_loss": stop_loss.map(|price| price.normalize().to_string()),
            "take_profit": take_profit.map(|price| price.normalize().to_string()),
        });
        let suffix = format!("positions/{position_id}/protection");
        self.request(owner_uid, account_id, reqwest::Method::POST, &suffix, Some(body), false).await?
            .ok_or_else(|| ContractError::Broker("MT5 position-protection acknowledgement missing".into()))
    }

    async fn close_position(
        &self,
        owner_uid: &str,
        account_id: &str,
        position_id: &str,
        volume: Option<Decimal>,
        idempotency_key: &str,
    ) -> Result<BrokerOrderReceipt, ContractError> {
        if position_id.is_empty() || position_id.len() > 20
            || !position_id.bytes().all(|byte| byte.is_ascii_digit())
            || idempotency_key.len() < 5 || idempotency_key.len() > 128
            || !idempotency_key.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-' | b'~'))
            || volume.is_some_and(|quantity| quantity <= Decimal::ZERO)
        {
            return Err(ContractError::InvalidOrder("invalid MT5 position close ticket, volume or idempotency key".into()));
        }
        let suffix = format!("positions/{position_id}/close");
        let body = serde_json::json!({
            "idempotency_key": idempotency_key,
            "volume": volume.map(|quantity| quantity.normalize().to_string()),
        });
        self.request(owner_uid, account_id, reqwest::Method::POST, &suffix, Some(body), false).await?
            .ok_or_else(|| ContractError::Broker("MT5 position-close acknowledgement missing".into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn supported_mt5_brokers_share_one_execution_bridge() {
        for broker_id in [
            "exness", "hfm", "xm", "fxpesa", "fxtm", "pepperstone",
            "ic_markets", "windsor", "ingot_ke", "admirals", "fp_markets",
            "ava_trade_kenya",
        ] {
            assert_eq!(supported_mt5_id(broker_id), Some(broker_id));
        }
        assert_eq!(supported_mt5_id(" ExNeSs "), Some("exness"));
        assert_eq!(supported_mt5_id("unknown_broker"), None);
    }

    #[test]
    fn mt5_symbols_and_account_paths_are_strictly_bounded() {
        assert!(Mt5BridgeAdapter::symbol_suffix("EURUSD.a", "quote").is_ok());
        assert_eq!(Mt5BridgeAdapter::symbol_from_instrument_id("forex:EURUSD").unwrap(), "EURUSD");
        assert!(Mt5BridgeAdapter::symbol_suffix("../secret", "quote").is_err());
        assert!(Mt5BridgeAdapter::symbol_suffix("EURUSD?x=1", "quote").is_err());
    }

    #[test]
    fn accepts_only_complete_optional_mt5_commission_terms() {
        let payload = json!({"commission_settings":{
            "commission_type":"per_lot_per_trade",
            "commission_value":{"amount":"2.75","currency":"EUR"}
        }});
        let schedule = Mt5BridgeAdapter::parse_commission_schedule(&payload, 12_000).unwrap().unwrap();
        assert_eq!(schedule.amount, Decimal::new(275, 2));
        assert_eq!(schedule.currency, "EUR");
        assert_eq!(schedule.commission_type, "per_lot_per_trade");
        assert!(Mt5BridgeAdapter::parse_commission_schedule(&json!({}), 12_000).unwrap().is_none());
        let invalid = json!({"commission_settings":{
            "commission_type":"per_million_usd",
            "commission_value":{"amount":"2.75","currency":"EURO"}
        }});
        assert!(Mt5BridgeAdapter::parse_commission_schedule(&invalid, 12_000).is_err());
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

pub(crate) fn supported_mt5_id(value: &str) -> Option<&'static str> {
    match value.trim().to_ascii_lowercase().as_str() {
        "exness" => Some("exness"),
        "hfm" => Some("hfm"),
        "xm" => Some("xm"),
        "fxpesa" => Some("fxpesa"),
        "fxtm" => Some("fxtm"),
        "pepperstone" => Some("pepperstone"),
        "ic_markets" => Some("ic_markets"),
        "windsor" => Some("windsor"),
        "ingot_ke" => Some("ingot_ke"),
        "admirals" => Some("admirals"),
        "fp_markets" => Some("fp_markets"),
        "ava_trade_kenya" => Some("ava_trade_kenya"),
        _ => None,
    }
}

async fn authorize_mt5_account(
    state: &crate::models::AppState,
    headers: &HeaderMap,
    broker_id: &'static str,
    account_id: &str,
) -> Result<String, (StatusCode, &'static str)> {
    let owner_uid = crate::handlers::authenticated_owner_uid_or_backtest_worker(state, headers).await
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



/// Bounded, provider-backed historical tick stream. It requests one time slice
/// at a time and adaptively bisects only when the MT5 bridge reports that the
/// slice exceeds its 5,000-row limit. Raw ticks are never written to MongoDB.
pub(crate) struct Mt5HistoricalTickStream {
    adapter: Mt5BridgeAdapter,
    owner_uid: String,
    account_id: String,
    instrument: String,
    intervals: std::collections::VecDeque<(i64, i64)>,
    pending: std::collections::VecDeque<crate::models::MarketEvent>,
    page_event_index: u64,
}

impl Mt5HistoricalTickStream {
    pub(crate) fn new(
        adapter: Mt5BridgeAdapter,
        owner_uid: String,
        account_id: String,
        instrument: String,
        from_ms: i64,
        to_ms: i64,
    ) -> Result<Self, String> {
        if from_ms <= 0 || to_ms <= from_ms {
            return Err("MT5 stream requires a positive bounded historical range".into());
        }
        let mut intervals = std::collections::VecDeque::new();
        let mut cursor = from_ms;
        const PAGE_RANGE_MS: i64 = 24 * 60 * 60 * 1_000;
        while cursor <= to_ms {
            let end = cursor.saturating_add(PAGE_RANGE_MS).min(to_ms);
            intervals.push_back((cursor, end));
            if end == to_ms { break; }
            cursor = end.saturating_add(1);
        }
        Ok(Self {
            adapter,
            owner_uid,
            account_id,
            instrument,
            intervals,
            pending: std::collections::VecDeque::new(),
            page_event_index: 0,
        })
    }

    async fn load_next_page(&mut self) -> Result<bool, String> {
        while let Some((from_ms, to_ms)) = self.intervals.pop_front() {
            let response = match self.adapter.historical_ticks(
                &self.owner_uid,
                &self.account_id,
                &self.instrument,
                from_ms,
                to_ms,
                5_000,
            ).await {
                Ok(value) => value,
                Err(error) => {
                    let message = error.to_string();
                    if message.contains("exceeds the requested row limit") && to_ms - from_ms > 1 {
                        let midpoint = from_ms + (to_ms - from_ms) / 2;
                        self.intervals.push_front((midpoint.saturating_add(1), to_ms));
                        self.intervals.push_front((from_ms, midpoint));
                        continue;
                    }
                    return Err(format!("MT5 historical tick page failed: {message}"));
                }
            };
            let rows = response.get("ticks").and_then(serde_json::Value::as_array)
                .ok_or_else(|| "MT5 historical tick response omitted its ticks array".to_owned())?;
            let mut events = Vec::with_capacity(rows.len());
            for (index, row) in rows.iter().enumerate() {
                let number = |key: &str| row.get(key).and_then(|value| {
                    value.as_f64().or_else(|| value.as_str().and_then(|raw| raw.parse::<f64>().ok()))
                }).filter(|value| value.is_finite());
                let timestamp = row.get("time_msc").and_then(serde_json::Value::as_i64)
                    .ok_or_else(|| format!("MT5 tick {index} omitted time_msc"))?;
                if timestamp < from_ms || timestamp > to_ms {
                    return Err("MT5 provider returned a tick outside the requested page interval".into());
                }
                let bid = number("bid").filter(|value| *value > 0.0);
                let ask = number("ask").filter(|value| *value > 0.0);
                let last = number("last").filter(|value| *value > 0.0);
                let valid_quote = matches!((bid, ask), (Some(bid), Some(ask)) if ask >= bid);
                if !valid_quote && last.is_none() {
                    return Err(format!("MT5 tick {index} contains neither a valid quote nor a last price"));
                }
                let volume_real = number("volume_real").filter(|value| *value > 0.0);
                let side = row.get("side").and_then(serde_json::Value::as_str)
                    .filter(|value| matches!(*value, "buy" | "sell")).map(str::to_owned);
                let is_observed_trade = volume_real.is_some() && side.is_some() && last.is_some();
                let price = last.or_else(|| bid.zip(ask).map(|(bid, ask)| (bid + ask) / 2.0));
                self.page_event_index = self.page_event_index.saturating_add(1);
                events.push(crate::models::MarketEvent {
                    event_id: format!("mt5:{}:{:012}", timestamp, self.page_event_index),
                    venue: self.adapter.id.to_owned(),
                    symbol: self.instrument.clone(),
                    event_type: if is_observed_trade { "trade" } else { "book" }.into(),
                    ts_ms: timestamp,
                    price,
                    size: if is_observed_trade { volume_real } else { None },
                    side: if is_observed_trade { side } else { None },
                    bid,
                    ask,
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
impl crate::state_paced_backtest::HistoricalStream for Mt5HistoricalTickStream {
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
pub(crate) struct Mt5StatePacedBacktestRequest {
    pub(crate) broker_id: String,
    pub(crate) account_id: String,
    pub(crate) instrument: String,
    pub(crate) asset_class: String,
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

pub(crate) async fn run_mt5_state_paced_backtest(
    State(state): State<crate::models::AppState>,
    headers: HeaderMap,
    Json(request): Json<Mt5StatePacedBacktestRequest>,
) -> impl IntoResponse {
    let Some(broker_id) = supported_mt5_id(&request.broker_id) else {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"unsupported MT5 bridge provider"})));
    };
    let owner_uid = match authorize_mt5_account(&state, &headers, broker_id, &request.account_id).await {
        Ok(uid) => uid,
        Err((status, message)) => return (status, Json(serde_json::json!({"error":message}))),
    };
    let instrument = request.instrument.trim().to_ascii_uppercase();
    let asset_class = request.asset_class.trim().to_ascii_lowercase();
    let max_events = request.max_events.unwrap_or(250_000);
    let window_minutes = request.window_minutes.unwrap_or(5);
    if !(1..=1_440).contains(&window_minutes) {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"window_minutes must be between 1 and 1440"})));
    }
    let mut state_paced_config = state.state_paced_config.clone();
    state_paced_config.window_ms = i64::from(window_minutes) * 60_000;
    // Reset stale broker-session state after a 30-minute gap, including
    // overnight/weekend closures, instead of carrying old ticks into a new session.
    state_paced_config.max_feed_gap_ms = 30 * 60 * 1_000;
    if instrument.is_empty() || instrument.len() > 64
        || !instrument.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-' | b':'))
        || !matches!(asset_class.as_str(), "forex" | "derivatives" | "stocks")
        || request.from_ms <= 0 || request.to_ms <= request.from_ms
        || !(1..=1_000_000).contains(&max_events)
    {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({
            "error":"instrument, asset_class, bounded time range or max_events is invalid"
        })));
    }
    let venue = broker_id.to_owned();
    let adapter = Mt5BridgeAdapter::new(broker_id, state.broker_environment.clone());
    let instrument_spec = match adapter.instrument_spec(&owner_uid, &request.account_id, &instrument).await {
        Ok(spec) => spec,
        Err(error) => return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({
            "error":format!("MT5 instrument specification is unavailable: {error}")
        }))),
    };
    let actual_asset_class = match instrument_spec.asset_class {
        AssetClass::Forex => "forex",
        AssetClass::Equity | AssetClass::Etf => "stocks",
        // MT5's generic Derivative/Index/Commodity/Crypto classifications do
        // not provide the contract identity required to call them listed
        // futures or options. Keep them unavailable until that metadata exists.
        AssetClass::Derivative | AssetClass::Commodity | AssetClass::Crypto | AssetClass::Index
        | AssetClass::FixedIncome | AssetClass::Other => "unsupported",
    };
    if actual_asset_class != asset_class {
        return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({
            "error":"requested asset class does not match the broker's instrument specification",
            "requested_asset_class":asset_class,
            "provider_asset_class":actual_asset_class
        })));
    }
    if instrument_spec.broker_id != broker_id || instrument_spec.broker_symbol != instrument {
        return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({
            "error":"MT5 bridge instrument identity does not match the selected broker and symbol"
        })));
    }
    if let Err(error) = instrument_spec.validate() {
        return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({
            "error":format!("MT5 bridge instrument specification failed validation: {error}")
        })));
    }
    let canonical_market_class = match instrument_spec.asset_class {
        AssetClass::Forex => crate::market_instrument::MarketClass::Forex,
        AssetClass::Equity => crate::market_instrument::MarketClass::Equity,
        AssetClass::Etf => crate::market_instrument::MarketClass::Etf,
        _ => return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({
            "error":"MT5 instrument class has no supported live market-mechanics profile"
        }))),
    };
    let proposed_definition = crate::market_instrument::InstrumentDefinition {
        instrument_id: format!("{venue}:{instrument}"),
        market_class: canonical_market_class,
        venue_id: venue.clone(),
        native_symbol: instrument.clone(),
        underlying_instrument_id: None,
        base_currency: instrument_spec.base_currency.clone(),
        quote_currency: instrument_spec.quote_currency.clone(),
        settlement_currency: instrument_spec.settlement_currency.clone(),
        contract_multiplier: instrument_spec.contract_multiplier,
        tick_size: instrument_spec.tick_size,
        quantity_step: instrument_spec.quantity_step,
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
    let canonical_asset_class = match canonical.market_class {
        crate::market_instrument::MarketClass::Forex => "forex",
        crate::market_instrument::MarketClass::Equity | crate::market_instrument::MarketClass::Etf => "stocks",
        _ => "unsupported",
    };
    if canonical_asset_class != actual_asset_class
        || canonical.quote_currency != instrument_spec.quote_currency
        || canonical.contract_multiplier != instrument_spec.contract_multiplier
    {
        return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({
            "error":"canonical instrument master and linked MT5 contract specification do not match",
            "canonical_asset_class":canonical_asset_class,
            "provider_asset_class":actual_asset_class
        })));
    }
    let market_profile = match crate::state_paced_backtest::market_profile_for_definition(&canonical) {
        Ok(profile) => profile,
        Err(error) => return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({"error":error}))),
    };
    let metadata = crate::state_paced_backtest::WindowSourceMetadata {
        provider: format!("mt5_{broker_id}_historical_ticks"),
        dataset_id: None,
        symbol: instrument.clone(),
        venue: venue.clone(),
        instrument_id: Some(canonical.instrument_id.clone()),
        market_profile: Some(market_profile),
        data_mode: crate::state_paced::BacktestDataMode::Proxy,
        range_start_ms: Some(request.from_ms),
        range_end_ms: Some(request.to_ms),
    };
    let account_snapshot = match adapter.account_snapshot(&owner_uid, &request.account_id).await {
        Ok(snapshot) => snapshot,
        Err(error) => return (StatusCode::BAD_GATEWAY, Json(serde_json::json!({
            "error":format!("MT5 account currency could not be verified: {error}")
        }))),
    };
    if instrument_spec.quote_currency != account_snapshot.account_currency
        || (instrument_spec.price_currency_to_account_rate.to_f64().unwrap_or(0.0) - 1.0).abs() > 1e-9
    {
        return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({
            "error":"historical FX conversion is unavailable for this backtest; instrument quote currency must match the broker account currency at a 1:1 conversion rate",
            "instrument_quote_currency":instrument_spec.quote_currency,
            "account_currency":account_snapshot.account_currency
        })));
    }
    let contract_multiplier = match instrument_spec.contract_multiplier.to_f64()
        .filter(|value| value.is_finite() && *value > 0.0) {
        Some(value) => value,
        None => return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({
            "error":"broker instrument contract multiplier is invalid"
        }))),
    };
    let captured_events = crate::state_paced_backtest::new_captured_event_buffer();
    let first_stream = match Mt5HistoricalTickStream::new(
        adapter,
        owner_uid.clone(), request.account_id.clone(), instrument.clone(),
        request.from_ms, request.to_ms,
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
            event_id: event.event_id,
            venue: event.venue,
            symbol: event.symbol,
            event_type: event.event_type,
            ts_ms: event.ts_ms,
            price: event.price.map(|value| value * contract_multiplier),
            size: event.size,
            side: event.side,
            bid: event.bid.map(|value| value * contract_multiplier),
            ask: event.ask.map(|value| value * contract_multiplier),
            bid_size: event.bid_size,
            ask_size: event.ask_size,
            funding_rate: event.funding_rate,
            open_interest: event.open_interest,
            liquidation_side: event.liquidation_side,
        });
    }
    let allow_short = actual_asset_class == "forex";
    let mut execution = match crate::backtest::replay_with_state_paced_decisions_with_policy(
        replay_events,
        &result.decisions,
        crate::state_paced::DEFAULT_MODEL_VERSION,
        request.initial_capital.unwrap_or(10_000.0),
        request.fee_bps.unwrap_or(10.0),
        request.slippage_bps.unwrap_or(5.0),
        request.latency_ms.unwrap_or(0),
        request.max_participation_rate.unwrap_or(0.10),
        request.market_impact_bps.unwrap_or(5.0),
        allow_short,
    ) {
        Ok(value) => value,
        Err(error) => return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({"error":error}))),
    };
    for fill in &mut execution.fills {
        fill.price /= contract_multiplier;
    }
    for point in &mut execution.equity_curve {
        point.mark_price /= contract_multiplier;
    }
    execution.assumptions.push(format!(
        "MT5 broker contract multiplier {} applied to notional and PnL; returned prices are normalized back to provider quote units.",
        instrument_spec.contract_multiplier
    ));
    execution.assumptions.push(format!(
        "Broker quantity unit {:?}, minimum quantity {}, and quantity step {} are recorded but minimum/step rounding is not yet enforced.",
        instrument_spec.quantity_unit, instrument_spec.minimum_quantity, instrument_spec.quantity_step
    ));
    if !allow_short {
        execution.assumptions.push(
            "Equity/ETF positions are long-only because broker short availability and borrow terms are not verified."
                .to_owned(),
        );
    }

    if let Some(config) = result.run.config.as_object_mut() {
        config.insert("owner_uid".into(), serde_json::json!(owner_uid));
        config.insert("source_kind".into(), serde_json::json!("provider_historical_stream"));
        config.insert("asset_class".into(), serde_json::json!(asset_class));
        config.insert("window_minutes".into(), serde_json::json!(window_minutes));
        config.insert("broker_id".into(), serde_json::json!(broker_id));
        config.insert("account_id".into(), serde_json::json!(request.account_id));
        config.insert("account_currency".into(), serde_json::json!(account_snapshot.account_currency));
        config.insert("instrument_spec".into(), serde_json::to_value(&instrument_spec).unwrap_or_default());
        config.insert("contract_multiplier".into(), serde_json::json!(contract_multiplier));
        config.insert("execution_assumptions".into(), serde_json::json!({
            "initial_capital":request.initial_capital.unwrap_or(10_000.0),
            "fee_bps":request.fee_bps.unwrap_or(10.0),
            "slippage_bps":request.slippage_bps.unwrap_or(5.0),
            "latency_ms":request.latency_ms.unwrap_or(0),
            "max_participation_rate":request.max_participation_rate.unwrap_or(0.10),
            "market_impact_bps":request.market_impact_bps.unwrap_or(5.0),
            "quote_only_fill_assumption":"without displayed depth, each quote observation fills at most max_participation_rate of the original target order; no depth is fabricated",
            "contract_multiplier":contract_multiplier,
            "quantity_unit":format!("{:?}",instrument_spec.quantity_unit),
            "allow_short":allow_short,
            "minimum_quantity_enforced":false,
            "quantity_step_enforced":false,
            "price_tick_enforcement":false,
            "commission_schedule":"broker commission schedule is not applied; configured fee_bps is used",
            "margin_model":"1x cash-equivalent long/short exposure; leverage, margin calls, swap, borrow and corporate actions are not modeled",
            "live_orders_submitted":false
        }));
    }
    result.run.aggregate_metrics["execution"] = serde_json::json!({
        "mode":"simulated_only",
        "orders_submitted":false,
        "fills":execution.fills.len(),
        "trade_count":execution.trade_count,
        "initial_capital":execution.initial_capital,
        "final_equity":execution.final_equity,
        "net_pnl":execution.net_pnl,
        "net_return_pct":execution.net_return_pct,
        "max_drawdown_pct":execution.max_drawdown_pct,
        "sharpe_ratio":execution.sharpe_ratio,
        "win_rate_pct":execution.win_rate_pct,
        "profit_factor":execution.profit_factor,
        "fees_paid":execution.fees_paid,
        "slippage_paid":execution.slippage_paid,
        "market_impact_paid":execution.market_impact_paid,
        "unfilled_pending_order":execution.unfilled_pending_order.is_some()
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
            tracing::error!(error=%error,run_id=%result.run.run_id,"MT5 provider-stream backtest fill persistence failed");
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"backtest fill persistence failed; result was not published"})));
        }
    };
    if persisted_fill_count != execution.fills.len() {
        tracing::error!(run_id=%result.run.run_id,expected=execution.fills.len(),persisted=persisted_fill_count,"MT5 backtest fill persistence count mismatch");
        return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"backtest fill persistence verification failed"})));
    }
    if let Err(error) = crate::state_paced_backtest::persist_backtest_run_once(&state.backtest_runs, &result.run).await {
        tracing::error!(error=%error,run_id=%result.run.run_id,"provider-stream backtest metadata persistence failed");
        return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"backtest run metadata persistence failed"})));
    }
    if let Err(error) = crate::state_paced_backtest::prune_backtest_runs(
        &state.backtest_runs, state.state_paced_config.backtest_retention,
    ).await {
        tracing::error!(error=%error,"provider-stream backtest retention cleanup failed");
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
            "mode":"simulated_only",
            "orders_submitted":false,
            "fills":execution.fills.iter().rev().take(1_000).cloned().collect::<Vec<_>>(),
            "fills_total":execution.fills.len(),
            "fills_truncated":execution.fills.len() > 1_000,
            "equity_curve":execution.equity_curve,
            "final_equity":execution.final_equity,
            "net_pnl":execution.net_pnl,
            "net_return_pct":execution.net_return_pct,
            "max_drawdown_pct":execution.max_drawdown_pct,
            "trade_count":execution.trade_count,
            "win_rate_pct":execution.win_rate_pct,
            "profit_factor":execution.profit_factor,
            "fees_paid":execution.fees_paid,
            "slippage_paid":execution.slippage_paid,
            "assumptions":execution.assumptions
        }));
    }
    (StatusCode::OK, Json(payload))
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
    fn supported_mt5_provider_ids_include_all_registered_bridge_brokers() {
        for id in ["exness", "hfm", "xm", "fxpesa", "fxtm", "pepperstone", "ic_markets", "windsor", "ingot_ke", "admirals", "fp_markets", "ava_trade_kenya"] {
            assert_eq!(supported_mt5_id(id), Some(id));
            assert_eq!(supported_mt5_id(&id.to_ascii_uppercase()), Some(id));
        }
        assert_eq!(supported_mt5_id("binance_usdm"), None);
        assert_eq!(supported_mt5_id("oanda"), None);
    }

    #[test]
    fn runtime_mt5_registration_allowlist_matches_catalogue_api_family() {
        let catalogue = crate::broker_catalogue::catalogue();
        let items = catalogue["items"]
            .as_array().expect("provider catalogue items");
        for item in items {
            let id = item["id"].as_str().expect("provider ID");
            let status = item["execution_status"].as_str().unwrap_or_default();
            if status == "mt5_bridge_available" {
                assert_eq!(supported_mt5_id(id), Some(id), "MT5 provider {id} must be registered through the bridge");
            } else {
                assert_eq!(supported_mt5_id(id), None, "non-MT5 provider {id} must never be routed through MT5");
            }
        }
    }

    #[test]
    fn mt5_routes_only_accept_valid_symbol_and_operation_segments() {
        assert!(Mt5BridgeAdapter::symbol_suffix("EURUSD.a", "quote").is_ok());
        assert!(Mt5BridgeAdapter::symbol_suffix("../account", "quote").is_err());
        assert!(Mt5BridgeAdapter::symbol_suffix("EURUSD", "../orders").is_err());
    }
}
