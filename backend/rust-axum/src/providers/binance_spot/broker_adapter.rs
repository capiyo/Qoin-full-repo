//! Binance Spot account-scoped catalogue and native public ticker-stream adapter.
//!
//! Account discovery is gated by an encrypted per-user API key, a unique
//! owner/account mapping and a signed Spot account permission check. Trading,
//! valuation snapshots, protective orders and reconciliation remain fail-closed.
use crate::{
    broker_contract::{
        BrokerAccountSnapshot, BrokerAdapter, BrokerCapabilities, BrokerOrderReceipt, BrokerPendingOrderSnapshot,
        BrokerQuote, ContractError, InstrumentSpec, NormalizedOrder,
    },
    broker_env::BrokerEnvironment,
};
use async_trait::async_trait;
use futures_util::{SinkExt, StreamExt};
use rust_decimal::Decimal;
use std::{collections::HashMap, str::FromStr, sync::{Arc, atomic::{AtomicI64, Ordering}}, time::Duration};
use tokio_tungstenite::{connect_async, tungstenite::Message};

const DEFAULT_BASE_URL: &str = "https://api.binance.com";

fn binance_spot_subscription_changed(current: &[String], desired: &[String]) -> bool {
    current != desired
}

fn binance_spot_next_reconnect_delay(current: Duration) -> Duration {
    (current * 2).min(Duration::from_secs(30))
}

fn binance_spot_stream_is_idle(last_requested_ms: i64, now_ms: i64) -> bool {
    now_ms.saturating_sub(last_requested_ms) > 120_000
}

struct BinanceSpotStreamTask {
    symbols: tokio::sync::watch::Sender<Vec<String>>,
    last_requested_ms: Arc<AtomicI64>,
    task: tokio::task::JoinHandle<()>,
}

type BinanceSpotQuoteCache = Arc<tokio::sync::RwLock<HashMap<(String, String, String), BrokerQuote>>>;

pub struct BinanceSpotBrokerAdapter {
    http: reqwest::Client,
    database: mongodb::Database,
    base_url: String,
    quote_cache: BinanceSpotQuoteCache,
    streams: Arc<tokio::sync::Mutex<HashMap<(String, String), BinanceSpotStreamTask>>>,
}

impl BinanceSpotBrokerAdapter {
    pub fn new(database: mongodb::Database, _credentials: Arc<BrokerEnvironment>) -> Result<Self, ContractError> {
        // User API keys are resolved from the encrypted credential vault per request.
        // The public market-data endpoint is fixed to Binance production over HTTPS.
        let base_url = DEFAULT_BASE_URL.trim_end_matches('/').to_owned();
        let parsed = url::Url::parse(&base_url)
            .map_err(|_| ContractError::Broker("Binance Spot base URL is invalid".into()))?;
        if parsed.scheme() != "https" || parsed.host_str().is_none() {
            return Err(ContractError::Broker("Binance Spot requires an HTTPS API endpoint".into()));
        }
        let http = reqwest::Client::builder()
            .https_only(true)
            .connect_timeout(std::time::Duration::from_secs(5))
            .timeout(std::time::Duration::from_secs(10))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|_| ContractError::Broker("Binance Spot HTTP client could not be initialized".into()))?;
        Ok(Self {
            http, database, base_url,
            quote_cache: Arc::new(tokio::sync::RwLock::new(HashMap::new())),
            streams: Arc::new(tokio::sync::Mutex::new(HashMap::new())),
        })
    }

    async fn authorize_account(&self, owner_uid: &str, account_id: &str) -> Result<String, ContractError> {
        let user_credentials = crate::broker_credentials::load_user_credentials(
            &self.database, owner_uid, "binance_spot", account_id,
        ).await.map_err(ContractError::InvalidAccount)?;
        if user_credentials.account_id != account_id
            || user_credentials.api_key.trim().is_empty()
            || user_credentials.api_secret.trim().is_empty()
        {
            return Err(ContractError::InvalidAccount(
                "Linked Binance Spot credentials do not match this account or are incomplete".into(),
            ));
        }
        let accounts = self.database.collection::<mongodb::bson::Document>("broker_accounts");
        // A verified credential connection is read-only until a separate,
        // audited operator/user authorization enables trading. Account discovery,
        // quotes and valuation must still work while trading_enabled is false.
        let linked = accounts.find_one(mongodb::bson::doc! {
            "owner_uid": owner_uid, "broker_id": "binance_spot", "account_id": account_id,
            "status": "active"
        }, None).await
            .map_err(|_| ContractError::Broker("Binance Spot owner/account mapping lookup failed".into()))?
            .ok_or_else(|| ContractError::InvalidAccount("Binance Spot account is not active and linked to this owner".into()))?;
        let owner_count = accounts.count_documents(mongodb::bson::doc! {
            "broker_id": "binance_spot", "account_id": account_id, "status": "active"
        }, None).await
            .map_err(|_| ContractError::Broker("Binance Spot account ownership check failed".into()))?;
        if owner_count != 1 {
            return Err(ContractError::InvalidAccount("Binance Spot account is linked to multiple Qoin users; refusing shared-key account access".into()));
        }
        let currency = linked.get_str("base_currency").or_else(|_| linked.get_str("account_currency")).or_else(|_| linked.get_str("currency"))
            .map(str::to_ascii_uppercase)
            .map_err(|_| ContractError::Unsupported("Set the linked Binance Spot account's valuation currency before enabling scanner discovery".into()))?;
        if currency.len() < 3 || currency.len() > 12
            || !currency.bytes().all(|byte| byte.is_ascii_alphanumeric())
        {
            return Err(ContractError::InvalidAccount("Binance Spot account valuation currency is invalid".into()));
        }
        Ok(currency)
    }

    async fn get_json(&self, path: &str, query: &[(&str, String)]) -> Result<serde_json::Value, ContractError> {
        let mut response = self.http.get(format!("{}{path}", self.base_url))
            .query(query).send().await
            .map_err(|_| ContractError::Broker("Binance Spot market-data request failed".into()))?;
        let status = response.status();
        if !status.is_success() {
            return Err(ContractError::Broker(format!("Binance Spot returned HTTP status {}", status.as_u16())));
        }
        const MAX_RESPONSE_BYTES: usize = 2 * 1024 * 1024;
        if response.content_length().is_some_and(|length| length > MAX_RESPONSE_BYTES as u64) {
            return Err(ContractError::Broker("Binance Spot response exceeded the size limit".into()));
        }
        let mut body = Vec::with_capacity(response.content_length().unwrap_or(0).min(MAX_RESPONSE_BYTES as u64) as usize);
        while let Some(chunk) = response.chunk().await
            .map_err(|_| ContractError::Broker("Binance Spot response could not be read".into()))?
        {
            if body.len().saturating_add(chunk.len()) > MAX_RESPONSE_BYTES {
                return Err(ContractError::Broker("Binance Spot response exceeded the size limit".into()));
            }
            body.extend_from_slice(&chunk);
        }
        serde_json::from_slice(&body)
            .map_err(|_| ContractError::Broker("Binance Spot returned malformed market data".into()))
    }

    async fn signed_get(&self, owner_uid: &str, account_id: &str, path: &str) -> Result<serde_json::Value, ContractError> {
        use hmac::{Hmac, Mac};
        use sha2::Sha256;
        let credentials = crate::broker_credentials::load_user_credentials(
            &self.database, owner_uid, "binance_spot", account_id,
        ).await.map_err(ContractError::InvalidAccount)?;
        if credentials.account_id != account_id || credentials.api_key.trim().is_empty() || credentials.api_secret.trim().is_empty() {
            return Err(ContractError::InvalidAccount("Linked Binance Spot credentials are incomplete or mismatched".into()));
        }
        let api_key = credentials.api_key.as_str();
        let api_secret = credentials.api_secret.as_str();
        let timestamp = chrono::Utc::now().timestamp_millis();
        let query = format!("timestamp={timestamp}&recvWindow=5000");
        let mut mac = Hmac::<Sha256>::new_from_slice(api_secret.as_bytes())
            .map_err(|_| ContractError::Broker("Binance Spot request signer could not be initialized".into()))?;
        mac.update(query.as_bytes());
        let signature = hex::encode(mac.finalize().into_bytes());
        let url = format!("{}{path}?{query}&signature={signature}", self.base_url);
        let response = self.http.get(url).header("X-MBX-APIKEY", api_key)
            .send().await.map_err(|_| ContractError::Broker("Binance Spot authenticated account request failed".into()))?;
        if !response.status().is_success() {
            return Err(ContractError::InvalidAccount(format!("Binance Spot authenticated account request returned HTTP {}", response.status().as_u16())));
        }
        response.json().await.map_err(|_| ContractError::Broker("Binance Spot account response was malformed".into()))
    }

    async fn verify_trading_account(&self, owner_uid: &str, account_id: &str) -> Result<(), ContractError> {
        let payload = self.signed_get(owner_uid, account_id, "/api/v3/account").await?;
        if payload.get("canTrade").and_then(serde_json::Value::as_bool) != Some(true) {
            return Err(ContractError::InvalidAccount("Binance Spot API key does not have trading permission".into()));
        }
        if payload.get("permissions").and_then(serde_json::Value::as_array).is_some_and(|items| {
            !items.iter().any(|item| item.as_str().is_some_and(|value| value.eq_ignore_ascii_case("SPOT")))
        }) {
            return Err(ContractError::InvalidAccount("Binance Spot API key is not permitted to trade Spot markets".into()));
        }
        Ok(())
    }

    fn eligible_symbols(payload: &serde_json::Value, account_currency: &str) -> Result<Vec<String>, ContractError> {
        let symbols = payload.get("symbols").and_then(serde_json::Value::as_array)
            .ok_or_else(|| ContractError::Broker("Binance Spot exchangeInfo omitted symbols".into()))?;
        let mut eligible = symbols.iter().filter(|symbol| {
            symbol.get("status").and_then(serde_json::Value::as_str) == Some("TRADING")
                && symbol.get("isSpotTradingAllowed").and_then(serde_json::Value::as_bool) == Some(true)
                && symbol.get("quoteAsset").and_then(serde_json::Value::as_str)
                    .is_some_and(|value| value.eq_ignore_ascii_case(account_currency))
        }).filter_map(|symbol| symbol.get("symbol").and_then(serde_json::Value::as_str).map(str::to_owned))
          .filter(|symbol| Self::symbol(symbol).is_ok()).collect::<Vec<_>>();
        eligible.sort(); eligible.dedup();
        if eligible.is_empty() {
            return Err(ContractError::Unsupported(format!(
                "Binance Spot returned no active Spot pairs quoted in the linked account valuation currency {account_currency}"
            )));
        }
        Ok(eligible)
    }

    fn normalize_instrument_spec(
        market: &serde_json::Value, symbol: &str, account_currency: &str,
    ) -> Result<InstrumentSpec, ContractError> {
        if market.get("status").and_then(serde_json::Value::as_str) != Some("TRADING")
            || market.get("isSpotTradingAllowed").and_then(serde_json::Value::as_bool) != Some(true)
        {
            return Err(ContractError::Unsupported("Binance Spot market is not enabled for Spot trading".into()));
        }
        let base = market.get("baseAsset").and_then(serde_json::Value::as_str)
            .ok_or_else(|| ContractError::Broker("Binance Spot base asset is missing".into()))?.to_owned();
        let quote = market.get("quoteAsset").and_then(serde_json::Value::as_str)
            .ok_or_else(|| ContractError::Broker("Binance Spot quote asset is missing".into()))?.to_owned();
        if !quote.eq_ignore_ascii_case(account_currency) {
            return Err(ContractError::Unsupported("Binance Spot pair quote asset does not match the linked account valuation currency".into()));
        }
        let tick_size = Self::filter_decimal(market, "PRICE_FILTER", "tickSize")?;
        let lot_filter = market.get("filters").and_then(serde_json::Value::as_array)
            .and_then(|filters| filters.iter().find(|filter| filter.get("filterType").and_then(serde_json::Value::as_str) == Some("LOT_SIZE")))
            .ok_or_else(|| ContractError::Unsupported("Binance Spot LOT_SIZE filter is unavailable".into()))?;
        let quantity_step = lot_filter.get("stepSize").and_then(serde_json::Value::as_str)
            .and_then(|value| Decimal::from_str(value).ok())
            .filter(|value| *value > Decimal::ZERO)
            .ok_or_else(|| ContractError::Unsupported("Binance Spot LOT_SIZE.stepSize is invalid".into()))?;
        let minimum_quantity = lot_filter.get("minQty").and_then(serde_json::Value::as_str)
            .and_then(|value| Decimal::from_str(value).ok())
            .filter(|value| *value > Decimal::ZERO)
            .ok_or_else(|| ContractError::Unsupported("Binance Spot LOT_SIZE.minQty is invalid".into()))?;
        let minimum_notional = market.get("filters").and_then(serde_json::Value::as_array)
            .and_then(|filters| filters.iter().find(|filter| matches!(filter.get("filterType").and_then(serde_json::Value::as_str),Some("MIN_NOTIONAL"|"NOTIONAL"))))
            .and_then(|filter| filter.get("minNotional").and_then(serde_json::Value::as_str))
            .and_then(|value| Decimal::from_str(value).ok())
            .filter(|value| *value >= Decimal::ZERO);
        let spec = InstrumentSpec {
            instrument_id: symbol.to_owned(), broker_id: "binance_spot".into(), venue_id: "binance_spot".into(),
            broker_symbol: symbol.to_owned(), asset_class: crate::broker_contract::AssetClass::Crypto,
            base_currency: Some(base), quote_currency: quote.clone(), settlement_currency: quote,
            quantity_unit: crate::broker_contract::QuantityUnit::BaseUnits,
            contract_multiplier: Decimal::ONE, tick_size, quantity_step, minimum_quantity,
            minimum_notional, price_currency_to_account_rate: Decimal::ONE,
            conversion_rate_observed_at_ms: chrono::Utc::now().timestamp_millis(),
            derivative_definition: None,
        };
        spec.validate()?;
        Ok(spec)
    }

    fn exchange_symbol(payload: &serde_json::Value, symbol: &str) -> Result<serde_json::Value, ContractError> {
        payload.get("symbols").and_then(serde_json::Value::as_array)
            .and_then(|items| items.iter().find(|item| item.get("symbol").and_then(serde_json::Value::as_str) == Some(symbol)))
            .cloned().ok_or_else(|| ContractError::InvalidInstrument("Binance Spot symbol is not in the exchange catalogue".into()))
    }

    fn filter_decimal(symbol: &serde_json::Value, filter_type: &str, field: &str) -> Result<Decimal, ContractError> {
        let filters = symbol.get("filters").and_then(serde_json::Value::as_array)
            .ok_or_else(|| ContractError::Broker("Binance Spot symbol omitted exchange filters".into()))?;
        let value = filters.iter().find(|filter| filter.get("filterType").and_then(serde_json::Value::as_str) == Some(filter_type))
            .and_then(|filter| filter.get(field)).and_then(serde_json::Value::as_str)
            .ok_or_else(|| ContractError::Unsupported(format!("Binance Spot {filter_type}.{field} is unavailable")))?;
        Decimal::from_str(value).map_err(|_| ContractError::InvalidInstrument(format!("Binance Spot {filter_type}.{field} is invalid")))
    }

    fn parse_ticker_event(
        payload: &serde_json::Value, account_id: &str, allowed_symbols: &[String],
    ) -> Option<BrokerQuote> {
        let data = payload.get("data").unwrap_or(payload);
        if data.get("e").and_then(serde_json::Value::as_str).is_some_and(|event| event != "24hrTicker") {
            return None;
        }
        let symbol = data.get("s")?.as_str()?.to_ascii_uppercase();
        if !allowed_symbols.iter().any(|value| value == &symbol) { return None; }
        let bid = Decimal::from_str(data.get("b")?.as_str()?).ok()?;
        let ask = Decimal::from_str(data.get("a")?.as_str()?).ok()?;
        let observed_at_ms = data.get("E")?.as_i64()?;
        let now_ms = chrono::Utc::now().timestamp_millis();
        if bid <= Decimal::ZERO || ask < bid || observed_at_ms <= 0
            || observed_at_ms > now_ms || now_ms.saturating_sub(observed_at_ms) > 30_000
        { return None; }
        Some(BrokerQuote {
            broker_id: "binance_spot".into(), account_id: account_id.to_owned(),
            instrument_id: symbol, bid, ask, observed_at_ms,
        })
    }

    async fn run_account_stream(
        owner_uid: String, account_id: String, mut symbols_rx: tokio::sync::watch::Receiver<Vec<String>>,
        cache: BinanceSpotQuoteCache, base_url: String,
        last_requested_ms: Arc<AtomicI64>,
    ) {
        let mut retry = Duration::from_secs(1);
        let mut liveness = tokio::time::interval(Duration::from_secs(30));
        loop {
            if binance_spot_stream_is_idle(last_requested_ms.load(Ordering::Relaxed), chrono::Utc::now().timestamp_millis()) {
                return;
            }
            let mut symbols = symbols_rx.borrow().clone();
            symbols.sort(); symbols.dedup();
            if symbols.is_empty() { return; }
            let api_host = url::Url::parse(&base_url).ok().and_then(|value| value.host_str().map(str::to_owned));
            let stream_host = if api_host.as_deref() == Some("testnet.binance.vision") {
                "wss://stream.testnet.binance.vision:9443"
            } else if api_host.as_deref() == Some("api.binance.com") {
                "wss://stream.binance.com:9443"
            } else {
                tracing::warn!(account_id=%account_id,"custom Binance Spot endpoint has no verified matching WebSocket host");
                return;
            };
            let streams = symbols.iter().map(|symbol| format!("{}@ticker", symbol.to_ascii_lowercase())).collect::<Vec<_>>().join("/");
            let endpoint = format!("{stream_host}/stream?streams={streams}");
            let (mut socket, _) = match connect_async(&endpoint).await {
                Ok(connection) => connection,
                Err(error) => {
                    tracing::warn!(account_id=%account_id,error=%error,"Binance Spot market stream connection failed");
                    tokio::select! { _ = tokio::time::sleep(retry) => {}, changed = symbols_rx.changed() => if changed.is_err(){return;} }
                    retry = binance_spot_next_reconnect_delay(retry);
                    continue;
                }
            };
            retry = Duration::from_secs(1);
            loop {
                tokio::select! {
                    changed = symbols_rx.changed() => { if changed.is_err(){return;} break; }
                    _ = liveness.tick() => {
                        if binance_spot_stream_is_idle(last_requested_ms.load(Ordering::Relaxed), chrono::Utc::now().timestamp_millis()) {
                            return;
                        }
                    }
                    message = socket.next() => {
                        let Some(message) = message else { break; };
                        match message {
                            Ok(Message::Text(text)) => {
                                if let Ok(payload) = serde_json::from_str::<serde_json::Value>(&text) {
                                    if let Some(quote) = Self::parse_ticker_event(&payload,&account_id,&symbols) {
                                        cache.write().await.insert((owner_uid.clone(),account_id.clone(),quote.instrument_id.clone()),quote);
                                    }
                                }
                            }
                            Ok(Message::Ping(payload)) => { if socket.send(Message::Pong(payload)).await.is_err(){break;} }
                            Ok(Message::Close(_)) | Err(_) => break,
                            _ => {}
                        }
                    }
                }
            }
            tokio::select! { _ = tokio::time::sleep(retry) => {}, changed = symbols_rx.changed() => if changed.is_err(){return;} }
            retry = (retry * 2).min(Duration::from_secs(30));
        }
    }

    fn symbol(instrument_id: &str) -> Result<String, ContractError> {
        let raw = instrument_id.trim();
        let candidate = raw.strip_prefix("BINANCE_SPOT:")
            .or_else(|| raw.strip_prefix("binance_spot:"))
            .unwrap_or(raw)
            .chars().filter(|character| !matches!(character, '/' | '-' | '_'))
            .collect::<String>()
            .to_ascii_uppercase();
        if candidate.is_empty() || candidate.len() > 30
            || !candidate.bytes().all(|byte| byte.is_ascii_alphanumeric())
        {
            return Err(ContractError::InvalidInstrument(
                "instrument ID is not a valid Binance Spot symbol".into(),
            ));
        }
        Ok(candidate)
    }

    async fn complete_open_orders(
        &self,
        owner_uid: &str,
        account_id: &str,
    ) -> Result<Vec<serde_json::Value>, ContractError> {
        let value = self.signed_get(owner_uid, account_id, "/api/v3/openOrders").await?;
        let orders = value.as_array().cloned()
            .ok_or_else(|| ContractError::Broker("Binance Spot openOrders response was not an array".into()))?;
        Ok(orders)
    }

    fn decimal_field(value: &serde_json::Value, field: &str) -> Result<Decimal, ContractError> {
        let raw = value.get(field).and_then(serde_json::Value::as_str)
            .ok_or_else(|| ContractError::Broker(format!("Binance Spot response omitted {field}")))?;
        Decimal::from_str(raw)
            .map_err(|_| ContractError::Broker(format!("Binance Spot returned invalid {field}")))
    }
}

#[async_trait]
impl BrokerAdapter for BinanceSpotBrokerAdapter {
    fn broker_id(&self) -> &'static str { "binance_spot" }

    async fn authorize_account(
        &self, owner_uid: &str, account_id: &str,
        _environment: &BrokerEnvironment, _database: &mongodb::Database,
    ) -> Result<(), ContractError> {
        self.authorize_account(owner_uid, account_id).await.map(|_| ())
    }

    async fn authorize_market_data_account(
        &self, owner_uid: &str, account_id: &str,
        _environment: &BrokerEnvironment, _database: &mongodb::Database,
    ) -> Result<(), ContractError> {
        // Credential ownership is verified, but historical discovery must not
        // require trading permission on a read-only linked account.
        self.authorize_account(owner_uid, account_id).await.map(|_| ())
    }

    async fn discover_instruments(&self, owner_uid: &str, account_id: &str) -> Result<Vec<String>, ContractError> {
        let account_currency = self.authorize_account(owner_uid, account_id).await?;
        let payload = self.get_json("/api/v3/exchangeInfo", &[]).await?;
        Self::eligible_symbols(&payload, &account_currency)
    }

    async fn ensure_quote_streams(
        &self, owner_uid: &str, account_id: &str, instrument_ids: &[String],
    ) -> Result<(), ContractError> {
        let account_currency = self.authorize_account(owner_uid, account_id).await?;
        let mut symbols = instrument_ids.iter().map(|value| Self::symbol(value)).collect::<Result<Vec<_>,_>>()?;
        symbols.sort(); symbols.dedup();
        if symbols.is_empty() || symbols.len() > 100 {
            return Err(ContractError::Unsupported("Binance Spot account stream accepts 1 to 100 instruments per subscription window".into()));
        }
        let key=(owner_uid.to_owned(),account_id.to_owned());
        let now_ms=chrono::Utc::now().timestamp_millis();
        let mut streams=self.streams.lock().await;
        if let Some(existing)=streams.get(&key) {
            if !existing.task.is_finished() {
                existing.last_requested_ms.store(now_ms,Ordering::Relaxed);
                if binance_spot_subscription_changed(existing.symbols.borrow().as_slice(), &symbols) {
                    existing.symbols.send_replace(symbols);
                }
                return Ok(());
            }
        }
        if let Some(previous)=streams.remove(&key){previous.task.abort();}
        let (symbols_tx,symbols_rx)=tokio::sync::watch::channel(symbols);
        let cache=self.quote_cache.clone();
        let owner=owner_uid.to_owned(); let account=account_id.to_owned();
        let base=self.base_url.clone();
        let last_requested_ms=Arc::new(AtomicI64::new(now_ms));
        let stream_liveness=last_requested_ms.clone();
        let task=tokio::spawn(async move{
            Self::run_account_stream(owner,account,symbols_rx,cache,base,stream_liveness).await;
        });
        streams.insert(key,BinanceSpotStreamTask{symbols:symbols_tx,last_requested_ms,task});
        let _ = account_currency;
        Ok(())
    }

    async fn capabilities(
        &self, owner_uid: &str, account_id: &str, _instrument_id: &str,
    ) -> Result<BrokerCapabilities, ContractError> {
        self.authorize_account(owner_uid, account_id).await?;
        Err(ContractError::Unsupported(
            "Binance Spot execution capabilities are not enabled until account, margin and atomic protection conformance is complete".into(),
        ))
    }

    async fn pending_order_inventory(
        &self,
        owner_uid: &str,
        account_id: &str,
    ) -> Result<Vec<BrokerPendingOrderSnapshot>, ContractError> {
        let orders = self.complete_open_orders(owner_uid, account_id).await?;
        let observed_at_ms = chrono::Utc::now().timestamp_millis();
        let mut inventory = Vec::with_capacity(orders.len());
        for order in orders {
            let broker_order_id = order.get("orderId")
                .and_then(|value| value.as_i64().map(|id| id.to_string())
                    .or_else(|| value.as_str().map(str::to_owned)))
                .ok_or_else(|| ContractError::Broker("Binance Spot open order omitted orderId".into()))?;
            let client_order_id = order.get("clientOrderId").and_then(serde_json::Value::as_str)
                .filter(|value| !value.trim().is_empty())
                .ok_or_else(|| ContractError::Broker("Binance Spot open order omitted clientOrderId".into()))?;
            let instrument_id = order.get("symbol").and_then(serde_json::Value::as_str)
                .filter(|value| !value.trim().is_empty())
                .ok_or_else(|| ContractError::Broker("Binance Spot open order omitted symbol".into()))?;
            let status = match order.get("status").and_then(serde_json::Value::as_str) {
                Some("NEW") => "accepted",
                Some("PARTIALLY_FILLED") => "partially_filled",
                other => return Err(ContractError::Broker(format!(
                    "Binance Spot openOrders returned unsupported active status {other:?}"
                ))),
            };
            let requested_quantity = Self::decimal_field(&order, "origQty")?;
            let filled_quantity = Self::decimal_field(&order, "executedQty")?;
            let order_type = order.get("type").and_then(serde_json::Value::as_str)
                .unwrap_or_default().to_ascii_uppercase();
            let snapshot = BrokerPendingOrderSnapshot {
                broker_id: "binance_spot".into(),
                account_id: account_id.into(),
                broker_order_id,
                client_order_id: client_order_id.into(),
                instrument_id: instrument_id.into(),
                status: status.into(),
                requested_quantity,
                filled_quantity,
                is_protective: matches!(
                    order_type.as_str(),
                    "STOP_LOSS" | "STOP_LOSS_LIMIT" | "TAKE_PROFIT" | "TAKE_PROFIT_LIMIT"
                ),
                observed_at_ms,
            };
            snapshot.validate("binance_spot", account_id)?;
            inventory.push(snapshot);
        }
        Ok(inventory)
    }

    async fn account_snapshot(
        &self, owner_uid: &str, account_id: &str,
    ) -> Result<BrokerAccountSnapshot, ContractError> {
        let account_currency = self.authorize_account(owner_uid, account_id).await?;
        let account = self.signed_get(owner_uid, account_id, "/api/v3/account").await?;
        let balances = account.get("balances").and_then(serde_json::Value::as_array)
            .ok_or_else(|| ContractError::Broker("Binance Spot account response omitted balances".into()))?;

        let mut equity = Decimal::ZERO;
        let mut quote_total = Decimal::ZERO;
        let mut free_quote = Decimal::ZERO;
        for row in balances {
            let asset = row.get("asset").and_then(serde_json::Value::as_str)
                .ok_or_else(|| ContractError::Broker("Binance Spot balance omitted asset".into()))?
                .to_ascii_uppercase();
            let free = Self::decimal_field(row, "free")?;
            let locked = Self::decimal_field(row, "locked")?;
            if free < Decimal::ZERO || locked < Decimal::ZERO {
                return Err(ContractError::Broker("Binance Spot returned a negative wallet balance".into()));
            }
            let total = free.checked_add(locked)
                .ok_or_else(|| ContractError::Broker("Binance Spot balance overflow".into()))?;
            if total.is_zero() { continue; }
            let value = if asset == account_currency {
                if asset == account_currency {
                    quote_total = quote_total.checked_add(total)
                        .ok_or_else(|| ContractError::Broker("Binance Spot quote balance overflow".into()))?;
                    free_quote = free_quote.checked_add(free)
                        .ok_or_else(|| ContractError::Broker("Binance Spot free quote balance overflow".into()))?;
                }
                total
            } else {
                let symbol = format!("{asset}{account_currency}");
                let book = self.get_json("/api/v3/ticker/bookTicker", &[("symbol", symbol.clone())]).await
                    .map_err(|_| ContractError::Unsupported(format!(
                        "Cannot safely value non-zero {asset} balance: no verified {symbol} order book is available"
                    )))?;
                let bid = Self::decimal_field(&book, "bidPrice")?;
                if bid <= Decimal::ZERO {
                    return Err(ContractError::Unsupported(format!("Binance Spot returned no positive {symbol} bid for account valuation")));
                }
                total.checked_mul(bid)
                    .ok_or_else(|| ContractError::Broker("Binance Spot asset valuation overflow".into()))?
            };
            equity = equity.checked_add(value)
                .ok_or_else(|| ContractError::Broker("Binance Spot equity calculation overflow".into()))?;
        }

        // Spot has no borrowed margin in this adapter. Only free quote currency
        // is immediately spendable for quote-denominated buys; locked funds and
        // other assets are not misreported as available margin.
        let pending_orders = self.complete_open_orders(owner_uid, account_id).await?.len();
        let linked = self.database.collection::<mongodb::bson::Document>("broker_accounts")
            .find_one(mongodb::bson::doc! {
                "owner_uid": owner_uid, "broker_id": "binance_spot", "account_id": account_id, "status": "active"
            }, None).await
            .map_err(|_| ContractError::Broker("Binance Spot account trading-state lookup failed".into()))?
            .ok_or_else(|| ContractError::InvalidAccount("Binance Spot account mapping disappeared during valuation".into()))?;
        let trading_enabled = linked.get_bool("trading_enabled").unwrap_or(false);
        let observed_at_ms = chrono::Utc::now().timestamp_millis();
        let snapshot = BrokerAccountSnapshot {
            broker_id: "binance_spot".into(),
            account_id: account_id.into(),
            account_currency,
            balance: Some(equity),
            account_healthy: account.get("canTrade").and_then(serde_json::Value::as_bool).unwrap_or(false),
            trading_enabled,
            equity,
            available_margin: free_quote,
            gross_exposure: (equity - quote_total).max(Decimal::ZERO),
            // The common contract has mandatory daily-PnL fields, but Binance
            // Spot balances do not provide cost basis. Do not infer realized or
            // unrealized PnL from wallet value; the separate PnL ledger remains
            // a required integration before Spot can be execution-enabled.
            daily_realized_pnl: Decimal::ZERO,
            daily_unrealized_pnl: Decimal::ZERO,
            open_positions: 0,
            pending_orders,
            observed_at_ms,
        };
        if equity <= Decimal::ZERO {
            return Err(ContractError::InvalidAccount("Binance Spot account has no positive valued equity".into()));
        }
        Ok(snapshot)
    }

    async fn instrument_spec(
        &self, owner_uid: &str, account_id: &str, instrument_id: &str,
    ) -> Result<InstrumentSpec, ContractError> {
        let account_currency = self.authorize_account(owner_uid, account_id).await?;
        let symbol = Self::symbol(instrument_id)?;
        let payload = self.get_json("/api/v3/exchangeInfo", &[("symbol", symbol.clone())]).await?;
        let market = Self::exchange_symbol(&payload, &symbol)?;
        Self::normalize_instrument_spec(&market, &symbol, &account_currency)
    }

    async fn latest_quote(
        &self, owner_uid: &str, account_id: &str, instrument_id: &str,
    ) -> Result<BrokerQuote, ContractError> {
        self.authorize_account(owner_uid, account_id).await?;
        let symbol = Self::symbol(instrument_id)?;
        let quote = self.quote_cache.read().await.get(&(owner_uid.to_owned(),account_id.to_owned(),symbol.clone())).cloned()
            .ok_or_else(|| ContractError::Unsupported("Binance Spot is waiting for its first timestamped native WebSocket quote".into()))?;
        let now_ms=chrono::Utc::now().timestamp_millis();
        if quote.observed_at_ms<=0||quote.observed_at_ms>now_ms+5_000||now_ms.saturating_sub(quote.observed_at_ms)>5_000 {
            return Err(ContractError::Unsupported("Binance Spot native WebSocket quote is stale".into()));
        }
        quote.spread_bps()?;
        Ok(quote)
    }

    async fn required_margin_account_currency(
        &self, _owner_uid: &str, _order: &NormalizedOrder, _reference_price: Decimal,
    ) -> Result<Decimal, ContractError> {
        Err(ContractError::Unsupported("Binance Spot margin calculation is not implemented".into()))
    }

    async fn submit_order(
        &self, _owner_uid: &str, _order: NormalizedOrder, _protective_stop_price: Option<Decimal>,
    ) -> Result<BrokerOrderReceipt, ContractError> {
        Err(ContractError::Unsupported(
            "Binance Spot order submission is disabled until native protective-order and reconciliation guarantees are implemented".into(),
        ))
    }

    async fn order_status(
        &self, owner_uid: &str, account_id: &str, _broker_order_id: &str,
    ) -> Result<BrokerOrderReceipt, ContractError> {
        self.authorize_account(owner_uid, account_id).await?;
        Err(ContractError::Unsupported(
            "Binance Spot order reconciliation is disabled until authenticated account and order-history conformance is complete".into(),
        ))
    }

    async fn cancel_order(
        &self, owner_uid: &str, account_id: &str, _broker_order_id: &str,
    ) -> Result<BrokerOrderReceipt, ContractError> {
        self.authorize_account(owner_uid, account_id).await?;
        Err(ContractError::Unsupported(
            "Binance Spot order cancellation is disabled until authenticated order-state and cancellation conformance is complete".into(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn symbol_normalization_accepts_common_spot_notations() {
        assert_eq!(BinanceSpotBrokerAdapter::symbol("BTC/USDT").unwrap(), "BTCUSDT");
        assert_eq!(BinanceSpotBrokerAdapter::symbol("binance_spot:ETH-USDT").unwrap(), "ETHUSDT");
        assert_eq!(BinanceSpotBrokerAdapter::symbol("SOL_USDT").unwrap(), "SOLUSDT");
    }

    #[test]
    fn symbol_normalization_rejects_query_and_path_injection() {
        assert!(BinanceSpotBrokerAdapter::symbol("BTCUSDT?foo=bar").is_err());
        assert!(BinanceSpotBrokerAdapter::symbol("../account").is_err());
        assert!(BinanceSpotBrokerAdapter::symbol("").is_err());
    }

    #[test]
    fn spot_stream_expires_after_two_minutes_without_scanner_refresh() {
        assert!(!binance_spot_stream_is_idle(1_000, 121_000));
        assert!(binance_spot_stream_is_idle(1_000, 121_001));
    }

    #[test]
    fn spot_subscription_updates_are_idempotent_and_reconnect_backoff_is_capped() {
        assert!(!binance_spot_subscription_changed(&["BTCUSDT".into()], &["BTCUSDT".into()]));
        assert!(binance_spot_subscription_changed(&["BTCUSDT".into()], &["BTCUSDT".into(), "ETHUSDT".into()]));
        assert_eq!(binance_spot_next_reconnect_delay(Duration::from_secs(1)), Duration::from_secs(2));
        assert_eq!(binance_spot_next_reconnect_delay(Duration::from_secs(20)), Duration::from_secs(30));
    }

    #[test]
    fn ticker_stream_rejects_future_provider_timestamps() {
        let now=chrono::Utc::now().timestamp_millis();
        let allowed=vec!["BTCUSDT".to_owned()];
        let future=serde_json::json!({"data":{"e":"24hrTicker","s":"BTCUSDT","E":now+1_000,"b":"65000","a":"65001"}});
        assert!(BinanceSpotBrokerAdapter::parse_ticker_event(&future,"account",&allowed).is_none());
    }

    #[test]
    fn ticker_stream_rejects_stale_provider_timestamps() {
        let now=chrono::Utc::now().timestamp_millis();
        let allowed=vec!["BTCUSDT".to_owned()];
        let stale=serde_json::json!({"data":{"s":"BTCUSDT","E":now-31_000,"b":"65000","a":"65001"}});
        assert!(BinanceSpotBrokerAdapter::parse_ticker_event(&stale,"account",&allowed).is_none());
    }

    #[test]
    fn exchange_catalogue_is_scoped_to_spot_status_and_account_quote_currency() {
        let payload=serde_json::json!({"symbols":[
            {"symbol":"BTCUSDT","status":"TRADING","isSpotTradingAllowed":true,"quoteAsset":"USDT"},
            {"symbol":"ETHUSDT","status":"BREAK","isSpotTradingAllowed":true,"quoteAsset":"USDT"},
            {"symbol":"BNBUSDT","status":"TRADING","isSpotTradingAllowed":false,"quoteAsset":"USDT"},
            {"symbol":"BTCFDUSD","status":"TRADING","isSpotTradingAllowed":true,"quoteAsset":"FDUSD"}
        ]});
        assert_eq!(BinanceSpotBrokerAdapter::eligible_symbols(&payload,"USDT").unwrap(),vec!["BTCUSDT"]);
        assert!(BinanceSpotBrokerAdapter::eligible_symbols(&payload,"EUR").is_err());
    }

    #[test]
    fn normalized_spot_spec_uses_exchange_filters_and_account_valuation_currency() {
        let market=serde_json::json!({
            "symbol":"BTCUSDT","status":"TRADING","isSpotTradingAllowed":true,
            "baseAsset":"BTC","quoteAsset":"USDT","filters":[
                {"filterType":"PRICE_FILTER","tickSize":"0.10"},
                {"filterType":"LOT_SIZE","stepSize":"0.00001","minQty":"0.0001"},
                {"filterType":"NOTIONAL","minNotional":"5.00"}
            ]
        });
        let spec=BinanceSpotBrokerAdapter::normalize_instrument_spec(&market,"BTCUSDT","USDT").unwrap();
        assert_eq!(spec.base_currency.as_deref(),Some("BTC"));
        assert_eq!(spec.quote_currency,"USDT");
        assert_eq!(spec.settlement_currency,"USDT");
        assert_eq!(spec.tick_size,Decimal::new(10,2));
        assert_eq!(spec.quantity_step,Decimal::new(1,5));
        assert_eq!(spec.minimum_quantity,Decimal::new(1,4));
        assert_eq!(spec.minimum_notional,Some(Decimal::new(500,2)));
        assert_eq!(spec.price_currency_to_account_rate,Decimal::ONE);
        assert!(BinanceSpotBrokerAdapter::normalize_instrument_spec(&market,"BTCUSDT","USD").is_err());
    }

    #[test]
    fn exchange_filter_parser_requires_real_provider_filters() {
        let symbol = serde_json::json!({"filters":[
            {"filterType":"PRICE_FILTER","tickSize":"0.01"},
            {"filterType":"LOT_SIZE","stepSize":"0.001","minQty":"0.01"},
            {"filterType":"MIN_NOTIONAL","minNotional":"10.00"}
        ]});
        assert_eq!(BinanceSpotBrokerAdapter::filter_decimal(&symbol,"PRICE_FILTER","tickSize").unwrap(),Decimal::new(1,2));
        assert_eq!(BinanceSpotBrokerAdapter::filter_decimal(&symbol,"LOT_SIZE","stepSize").unwrap(),Decimal::new(1,3));
        assert!(BinanceSpotBrokerAdapter::filter_decimal(&symbol,"LOT_SIZE","maxQty").is_err());
    }

    #[test]
    fn timestamped_ticker_event_is_account_scoped_and_rejects_bad_quotes() {
        let now=chrono::Utc::now().timestamp_millis();
        let allowed=vec!["BTCUSDT".to_owned()];
        let event=serde_json::json!({"stream":"btcusdt@ticker","data":{"s":"BTCUSDT","E":now,"b":"65000.10","a":"65000.20"}});
        let quote=BinanceSpotBrokerAdapter::parse_ticker_event(&event,"account",&allowed).unwrap();
        assert_eq!(quote.account_id,"account");
        assert_eq!(quote.instrument_id,"BTCUSDT");
        assert!(BinanceSpotBrokerAdapter::parse_ticker_event(&event,"other",&["ETHUSDT".to_owned()]).is_none());
        let crossed=serde_json::json!({"data":{"s":"BTCUSDT","E":now,"b":"65001","a":"65000"}});
        assert!(BinanceSpotBrokerAdapter::parse_ticker_event(&crossed,"account",&allowed).is_none());
    }

    #[test]
    fn decimal_parser_rejects_missing_and_malformed_prices() {
        assert!(BinanceSpotBrokerAdapter::decimal_field(&serde_json::json!({}), "bidPrice").is_err());
        assert!(BinanceSpotBrokerAdapter::decimal_field(&serde_json::json!({"bidPrice":"NaN"}), "bidPrice").is_err());
        assert_eq!(
            BinanceSpotBrokerAdapter::decimal_field(&serde_json::json!({"bidPrice":"65000.10"}), "bidPrice").unwrap(),
            Decimal::from_str("65000.10").unwrap(),
        );
    }
}
