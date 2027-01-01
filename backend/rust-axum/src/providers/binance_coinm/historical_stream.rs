//! On-demand Binance COIN-M aggregate-trade history for derivatives backtests.
//! Provider pages are bounded, event-time ordered, and never persisted to MongoDB.
use async_trait::async_trait;
use axum::{extract::State, http::{HeaderMap, StatusCode}, response::IntoResponse, Json};
use serde_json::Value;
use std::{collections::VecDeque, sync::OnceLock, time::{Duration, Instant}};
use tokio::sync::Mutex;

use super::config::*;
use crate::{models::{AppState, MarketEvent}, state_paced::{BacktestDataMode, DEFAULT_MODEL_VERSION},
    state_paced_backtest::{HistoricalStream, StreamingHistoricalWindowSource, WindowSourceMetadata}};


#[derive(Debug, Clone)]
pub(crate) struct BinanceCoinMContractSpec {
    pub(crate) contract_size_quote: rust_decimal::Decimal,
    pub(crate) base_asset: String,
    pub(crate) quote_asset: String,
    pub(crate) margin_asset: String,
    pub(crate) tick_size: rust_decimal::Decimal,
    pub(crate) quantity_step: rust_decimal::Decimal,
    pub(crate) minimum_quantity: rust_decimal::Decimal,
    pub(crate) minimum_notional: Option<rust_decimal::Decimal>,
    pub(crate) funding_interval_ms: i64,
}

static COINM_CONTRACT_METADATA_CACHE: OnceLock<Mutex<Option<(Instant, Value, Value)>>> = OnceLock::new();

async fn cached_coinm_contract_metadata(client:&reqwest::Client)->Result<(Value,Value),String>{
    let cache=COINM_CONTRACT_METADATA_CACHE.get_or_init(||Mutex::new(None));
    if let Some((exchange,funding))={let guard=cache.lock().await;guard.as_ref().filter(|(at,_,_)|at.elapsed()<Duration::from_secs(60)).map(|(_,exchange,funding)|(exchange.clone(),funding.clone()))}{return Ok((exchange,funding));}
    let exchange_response=client.get(BINANCE_COINM_EXCHANGE_INFO).header(reqwest::header::ACCEPT,"application/json").send().await.map_err(|error|format!("Binance COIN-M exchange metadata request failed: {error}"))?;
    let exchange_status=exchange_response.status();let exchange_bytes=exchange_response.bytes().await.map_err(|error|format!("Binance COIN-M exchange metadata response failed: {error}"))?;
    if exchange_bytes.len()>12_000_000{return Err("Binance COIN-M exchange metadata exceeded the 12 MiB response limit".into());}
    if !exchange_status.is_success(){return Err(format!("Binance COIN-M exchange metadata returned HTTP {}",exchange_status.as_u16()));}
    let exchange:Value=serde_json::from_slice(&exchange_bytes).map_err(|_|"Binance COIN-M exchange metadata was not valid JSON")?;
    let funding_response=client.get("https://dapi.binance.com/dapi/v1/fundingInfo").header(reqwest::header::ACCEPT,"application/json").send().await.map_err(|error|format!("Binance COIN-M funding metadata request failed: {error}"))?;
    let funding_status=funding_response.status();let funding_bytes=funding_response.bytes().await.map_err(|error|format!("Binance COIN-M funding metadata response failed: {error}"))?;
    if funding_bytes.len()>2_000_000{return Err("Binance COIN-M funding metadata exceeded the 2 MiB response limit".into());}
    if !funding_status.is_success(){return Err(format!("Binance COIN-M funding metadata returned HTTP {}",funding_status.as_u16()));}
    let funding:Value=serde_json::from_slice(&funding_bytes).map_err(|_|"Binance COIN-M funding metadata was not valid JSON")?;
    let mut guard=cache.lock().await;*guard=Some((Instant::now(),exchange.clone(),funding.clone()));Ok((exchange,funding))
}

pub(crate) async fn fetch_coinm_contract_spec(symbol: &str) -> Result<BinanceCoinMContractSpec, String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| "could not initialize Binance COIN-M instrument metadata client")?;
    let (payload,funding_payload)=cached_coinm_contract_metadata(&client).await?;
    let row = payload.get("symbols").and_then(Value::as_array)
        .and_then(|rows| rows.iter().find(|row| row.get("symbol").and_then(Value::as_str) == Some(symbol)))
        .ok_or_else(|| format!("Binance COIN-M does not list the requested contract {symbol}"))?;
    if row.get("status").and_then(Value::as_str) != Some("TRADING")
        || row.get("contractType").and_then(Value::as_str) != Some("PERPETUAL") {
        return Err("only active Binance COIN-M perpetual contracts are supported by this backtest".into());
    }
    let text_field = |name: &str| row.get(name).and_then(Value::as_str)
        .map(str::to_owned).ok_or_else(|| format!("Binance COIN-M metadata omitted {name}"));
    let decimal_field = |raw: Option<&Value>, name: &str| -> Result<rust_decimal::Decimal, String> {
        let value = raw.and_then(|value| value.as_str().map(str::to_owned)
            .or_else(|| value.as_f64().map(|number| number.to_string())))
            .ok_or_else(|| format!("Binance COIN-M metadata omitted {name}"))?;
        value.parse::<rust_decimal::Decimal>()
            .map_err(|_| format!("Binance COIN-M metadata contained invalid {name}"))
    };
    let contract_size_quote = decimal_field(row.get("contractSize"), "contractSize")?;
    let base_asset = text_field("baseAsset")?;
    let quote_asset = text_field("quoteAsset")?;
    let margin_asset = text_field("marginAsset")?;
    if margin_asset != base_asset {
        return Err(format!(
            "Binance COIN-M margin asset {margin_asset} does not match contract base asset {base_asset}; inverse settlement mapping is not verified"
        ));
    }

    let adjusted = funding_payload.as_array()
        .and_then(|rows| rows.iter().find(|entry| entry.get("symbol").and_then(Value::as_str) == Some(symbol)));
    let funding_hours = match adjusted {
        Some(entry) => entry.get("fundingIntervalHours").and_then(Value::as_i64)
            .or_else(|| entry.get("fundingIntervalHours").and_then(Value::as_str).and_then(|value| value.parse::<i64>().ok()))
            .filter(|hours| *hours > 0)
            .ok_or_else(|| "Binance COIN-M adjusted funding interval is invalid".to_owned())?,
        None if funding_payload.is_array() => 8,
        None => return Err("Binance COIN-M funding metadata was not an array".into()),
    };
    let funding_interval_ms = funding_hours.checked_mul(3_600_000)
        .ok_or_else(|| "Binance COIN-M funding interval overflow".to_owned())?;
    let filters = row.get("filters").and_then(Value::as_array)
        .ok_or_else(|| "Binance COIN-M contract metadata omitted filters".to_owned())?;
    let filter_decimal = |filter_type: &str, field: &str| -> Result<rust_decimal::Decimal, String> {
        let filter = filters.iter().find(|filter| filter.get("filterType").and_then(Value::as_str) == Some(filter_type))
            .ok_or_else(|| format!("Binance COIN-M contract omitted {filter_type}"))?;
        decimal_field(filter.get(field), field)
    };
    let tick_size = filter_decimal("PRICE_FILTER", "tickSize")?;
    let quantity_step = filter_decimal("LOT_SIZE", "stepSize")?;
    let minimum_quantity = filter_decimal("LOT_SIZE", "minQty")?;
    let minimum_notional = filters.iter()
        .find(|filter| filter.get("filterType").and_then(Value::as_str) == Some("MIN_NOTIONAL"))
        .and_then(|filter| filter.get("notional").or_else(|| filter.get("minNotional")))
        .and_then(|value| value.as_str())
        .and_then(|value| value.parse::<rust_decimal::Decimal>().ok())
        .filter(|value| *value > rust_decimal::Decimal::ZERO);
    if contract_size_quote <= rust_decimal::Decimal::ZERO
        || tick_size <= rust_decimal::Decimal::ZERO
        || quantity_step <= rust_decimal::Decimal::ZERO
        || minimum_quantity <= rust_decimal::Decimal::ZERO {
        return Err("Binance COIN-M contract size, tick size, quantity step and minimum quantity must be positive".into());
    }
    Ok(BinanceCoinMContractSpec {
        contract_size_quote, base_asset, quote_asset, margin_asset, tick_size, quantity_step,
        minimum_quantity, minimum_notional, funding_interval_ms,
    })
}

fn funding_history_query(symbol: &str, start_ms: i64, end_ms: i64) -> String {
    let mut query = url::form_urlencoded::Serializer::new(String::new());
    query.append_pair("symbol", symbol);
    query.append_pair("startTime", &start_ms.to_string());
    query.append_pair("endTime", &end_ms.to_string());
    query.append_pair("limit", "1000");
    query.finish()
}

pub(crate) struct BinanceCoinMHistoricalStream {
    http: reqwest::Client,
    symbol: String,
    from_ms: i64,
    to_ms: i64,
    open_interest_from_ms: Option<i64>,
    next_from_id: Option<u64>,
    previous_ts_ms: Option<i64>,
    pending: VecDeque<MarketEvent>,
    auxiliary_events: VecDeque<MarketEvent>,
    auxiliary_loaded: bool,
    finished: bool,
}

impl BinanceCoinMHistoricalStream {
    pub(crate) fn new(
        symbol: String,
        from_ms: i64,
        to_ms: i64,
        open_interest_from_ms: Option<i64>,
    ) -> Result<Self, String> {
        let symbol = symbol.trim().to_ascii_uppercase();
        if symbol.is_empty() || symbol.len() > 32
            || !symbol.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
            || from_ms <= 0 || to_ms <= from_ms
            || to_ms > chrono::Utc::now().timestamp_millis().saturating_sub(LIVE_OVERLAP_GUARD_MS)
        {
            return Err("Binance COIN-M history requires an alphanumeric symbol and a bounded range ending at least five minutes behind server time".into());
        }
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(15))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|_| "could not initialize Binance historical HTTP client")?;
        Ok(Self {
            http, symbol, from_ms, to_ms, open_interest_from_ms, next_from_id: None,
            previous_ts_ms: None, pending: VecDeque::new(),
            auxiliary_events: VecDeque::new(), auxiliary_loaded: false, finished: false,
        })
    }

    async fn load_auxiliary_history(&mut self) -> Result<(), String> {
        let mut cursor = self.from_ms;
        let mut funding = Vec::new();
        loop {
            let encoded_query = funding_history_query(&self.symbol, cursor, self.to_ms);
            let url = format!("{BINANCE_COINM_FUNDING}?{encoded_query}");
            let response = self.http.get(url).header(reqwest::header::ACCEPT, "application/json")
                .send().await.map_err(|error| format!("Binance funding history request failed: {error}"))?;
            let status = response.status();
            let bytes = response.bytes().await
                .map_err(|error| format!("Binance funding history response read failed: {error}"))?;
            if bytes.len() > 2_000_000 {
                return Err("Binance funding history page exceeded the 2 MiB response limit".into());
            }
            if !status.is_success() {
                return Err(format!("Binance funding history API returned HTTP {}", status.as_u16()));
            }
            let rows: Vec<Value> = serde_json::from_slice(&bytes)
                .map_err(|_| "Binance funding history response was not a JSON array")?;
            if rows.is_empty() { break; }
            let mut last_timestamp = None;
            for (index, row) in rows.iter().enumerate() {
                let timestamp = row.get("fundingTime").and_then(Value::as_i64)
                    .ok_or_else(|| format!("Binance funding row {index} omitted fundingTime"))?;
                last_timestamp = Some(last_timestamp.map_or(timestamp, |last: i64| last.max(timestamp)));
                if timestamp < self.from_ms || timestamp > self.to_ms { continue; }
                let funding_rate = row.get("fundingRate").and_then(|value| {
                    value.as_f64().or_else(|| value.as_str().and_then(|raw| raw.parse::<f64>().ok()))
                }).filter(|value| value.is_finite())
                    .ok_or_else(|| format!("Binance funding row {index} omitted a finite fundingRate"))?;
                let mark_price = row.get("markPrice").and_then(|value| {
                    value.as_f64().or_else(|| value.as_str().and_then(|raw| raw.parse::<f64>().ok()))
                }).filter(|value| value.is_finite() && *value > 0.0);
                if funding.len() >= 100_000 {
                    return Err("Binance funding history exceeded the 100,000-observation safety ceiling".into());
                }
                funding.push(MarketEvent {
                    event_id: format!("funding:{timestamp:020}"),
                    venue: "binance_coinm".into(),
                    symbol: self.symbol.clone(),
                    event_type: "funding".into(),
                    ts_ms: timestamp,
                    // Binance's funding response may include the exact settlement mark.
                    // The inverse execution engine uses it for this funding instant.
                    price: mark_price,
                    size: None,
                    side: None,
                    bid: None,
                    ask: None,
                    bid_size: None,
                    ask_size: None,
                    funding_rate: Some(funding_rate),
                    open_interest: None,
                    liquidation_side: None,
                });
                if let Some(mark_price) = mark_price {
                    funding.push(MarketEvent {
                        event_id: format!("funding_mark_price:{timestamp:020}"),
                        venue: "binance_coinm".into(),
                        symbol: self.symbol.clone(),
                        event_type: "mark_price".into(),
                        ts_ms: timestamp,
                        price: Some(mark_price),
                        size: None,
                        side: None,
                        bid: None,
                        ask: None,
                        bid_size: None,
                        ask_size: None,
                        funding_rate: None,
                        open_interest: None,
                        liquidation_side: None,
                    });
                }
            }
            let Some(last_timestamp) = last_timestamp else { break; };
            if rows.len() < 1_000 || last_timestamp >= self.to_ms { break; }
            let next_cursor = last_timestamp.saturating_add(1);
            if next_cursor <= cursor {
                return Err("Binance funding history pagination did not advance".into());
            }
            cursor = next_cursor;
        }
        funding.sort_by(|left, right| left.ts_ms.cmp(&right.ts_ms)
            .then_with(|| left.event_id.cmp(&right.event_id)));
        self.auxiliary_events.extend(funding);

        // Mark-price klines are timestamped at candle close, never candle open,
        // so the replay does not see a future close price at the start of its bar.
        let funding_mark_times: std::collections::HashSet<i64> = self.auxiliary_events.iter()
            .filter(|event| event.event_type == "mark_price")
            .map(|event| event.ts_ms)
            .collect();
        let mut cursor = self.from_ms;
        let mut mark_count = 0usize;
        loop {
            let encoded_query = {
                let mut query = url::form_urlencoded::Serializer::new(String::new());
                query.append_pair("symbol", &self.symbol);
                query.append_pair("interval", "1h");
                query.append_pair("startTime", &cursor.to_string());
                query.append_pair("endTime", &self.to_ms.to_string());
                query.append_pair("limit", "1000");
                query.finish()
            };
            let url = format!("{BINANCE_COINM_MARK_PRICE_KLINES}?{encoded_query}");
            let response = self.http.get(url).header(reqwest::header::ACCEPT, "application/json")
                .send().await.map_err(|error| format!("Binance mark-price history request failed: {error}"))?;
            let status = response.status();
            let bytes = response.bytes().await
                .map_err(|error| format!("Binance mark-price response read failed: {error}"))?;
            if bytes.len() > 4_000_000 {
                return Err("Binance mark-price page exceeded the 4 MiB response limit".into());
            }
            if !status.is_success() {
                return Err(format!("Binance mark-price history API returned HTTP {}", status.as_u16()));
            }
            let rows: Vec<Value> = serde_json::from_slice(&bytes)
                .map_err(|_| "Binance mark-price response was not a JSON array")?;
            if rows.is_empty() { break; }
            let mut last_timestamp = None;
            for (index, row) in rows.iter().enumerate() {
                let values = row.as_array()
                    .ok_or_else(|| format!("Binance mark-price row {index} was not an array"))?;
                if values.len() < 7 {
                    return Err(format!("Binance mark-price row {index} omitted closeTime or close"));
                }
                let timestamp = values[6].as_i64()
                    .ok_or_else(|| format!("Binance mark-price row {index} omitted closeTime"))?;
                last_timestamp = Some(last_timestamp.map_or(timestamp, |last: i64| last.max(timestamp)));
                if timestamp < self.from_ms || timestamp > self.to_ms
                    || funding_mark_times.contains(&timestamp) { continue; }
                let mark_price = values[4].as_f64().or_else(|| {
                    values[4].as_str().and_then(|raw| raw.parse::<f64>().ok())
                }).filter(|value| value.is_finite() && *value > 0.0)
                    .ok_or_else(|| format!("Binance mark-price row {index} contained an invalid close"))?;
                mark_count += 1;
                if mark_count > 100_000 {
                    return Err("Binance mark-price history exceeded the 100,000-observation safety ceiling".into());
                }
                self.auxiliary_events.push_back(MarketEvent {
                    event_id: format!("a_mark_price:{timestamp:020}"),
                    venue: "binance_coinm".into(),
                    symbol: self.symbol.clone(),
                    event_type: "mark_price".into(),
                    ts_ms: timestamp,
                    price: Some(mark_price),
                    size: None,
                    side: None,
                    bid: None,
                    ask: None,
                    bid_size: None,
                    ask_size: None,
                    funding_rate: None,
                    open_interest: None,
                    liquidation_side: None,
                });
            }
            let Some(last_timestamp) = last_timestamp else { break; };
            if rows.len() < 1_000 || last_timestamp >= self.to_ms { break; }
            let next_cursor = last_timestamp.saturating_add(1);
            if next_cursor <= cursor {
                return Err("Binance mark-price pagination did not advance".into());
            }
            cursor = next_cursor;
        }

        // Binance only retains open-interest history for a recent rolling window.
        // Older portions of a requested backtest remain explicitly missing.
        if let Some(oi_from_ms) = self.open_interest_from_ms.filter(|start| *start <= self.to_ms) {
            let mut cursor = oi_from_ms;
            let mut open_interest_count = 0usize;
            loop {
                let encoded_query = {
            let mut query = url::form_urlencoded::Serializer::new(String::new());
                query.append_pair("symbol", &self.symbol);
                query.append_pair("period", "1h");
                query.append_pair("startTime", &cursor.to_string());
                query.append_pair("endTime", &self.to_ms.to_string());
                query.append_pair("limit", "500");
                query.finish()
        };
                let url = format!("{BINANCE_COINM_OPEN_INTEREST}?{encoded_query}");
                let response = self.http.get(url).header(reqwest::header::ACCEPT, "application/json")
                    .send().await.map_err(|error| format!("Binance open-interest history request failed: {error}"))?;
                let status = response.status();
                let bytes = response.bytes().await
                    .map_err(|error| format!("Binance open-interest response read failed: {error}"))?;
                if bytes.len() > 2_000_000 {
                    return Err("Binance open-interest page exceeded the 2 MiB response limit".into());
                }
                if !status.is_success() {
                    return Err(format!("Binance open-interest history API returned HTTP {}", status.as_u16()));
                }
                let rows: Vec<Value> = serde_json::from_slice(&bytes)
                    .map_err(|_| "Binance open-interest response was not a JSON array")?;
                if rows.is_empty() { break; }
                let mut last_timestamp = None;
                for (index, row) in rows.iter().enumerate() {
                    let timestamp = row.get("timestamp").and_then(Value::as_i64)
                        .ok_or_else(|| format!("Binance open-interest row {index} omitted timestamp"))?;
                    last_timestamp = Some(last_timestamp.map_or(timestamp, |last: i64| last.max(timestamp)));
                    if timestamp < oi_from_ms || timestamp > self.to_ms { continue; }
                    let open_interest = row.get("sumOpenInterest").and_then(|value| {
                        value.as_f64().or_else(|| value.as_str().and_then(|raw| raw.parse::<f64>().ok()))
                    }).filter(|value| value.is_finite() && *value > 0.0);
                    let Some(open_interest) = open_interest else { continue; };
                    open_interest_count += 1;
                    if open_interest_count > 100_000 {
                        return Err("Binance open-interest history exceeded the 100,000-observation safety ceiling".into());
                    }
                    self.auxiliary_events.push_back(MarketEvent {
                        event_id: format!("open_interest:{timestamp:020}"),
                        venue: "binance_coinm".into(),
                        symbol: self.symbol.clone(),
                        event_type: "open_interest".into(),
                        ts_ms: timestamp,
                        price: None,
                        size: None,
                        side: None,
                        bid: None,
                        ask: None,
                        bid_size: None,
                        ask_size: None,
                        funding_rate: None,
                        open_interest: Some(open_interest),
                        liquidation_side: None,
                    });
                }
                let Some(last_timestamp) = last_timestamp else { break; };
                if rows.len() < 500 || last_timestamp >= self.to_ms { break; }
                let next_cursor = last_timestamp.saturating_add(1);
                if next_cursor <= cursor {
                    return Err("Binance open-interest pagination did not advance".into());
                }
                cursor = next_cursor;
            }
        }
        let mut auxiliary = self.auxiliary_events.drain(..).collect::<Vec<_>>();
        auxiliary.sort_by(|left, right| left.ts_ms.cmp(&right.ts_ms)
            .then_with(|| left.event_id.cmp(&right.event_id)));
        self.auxiliary_events.extend(auxiliary);
        self.auxiliary_loaded = true;
        Ok(())
    }

    async fn load_page(&mut self) -> Result<bool, String> {
        if self.finished { return Ok(false); }
        let encoded_query = {
            let mut query = url::form_urlencoded::Serializer::new(String::new());
        query.append_pair("symbol", &self.symbol);
        query.append_pair("limit", &PAGE_LIMIT.to_string());
        if let Some(from_id) = self.next_from_id {
            query.append_pair("fromId", &from_id.to_string());
        } else {
            query.append_pair("startTime", &self.from_ms.to_string());
            query.append_pair("endTime", &self.to_ms.to_string());
        }
        query.finish()
        };
        let url = format!("{BINANCE_COINM_AGG_TRADES}?{encoded_query}");
        let response = self.http.get(url).header(reqwest::header::ACCEPT, "application/json")
            .send().await.map_err(|error| format!("Binance historical request failed: {error}"))?;
        let status = response.status();
        let bytes = response.bytes().await
            .map_err(|error| format!("Binance historical response read failed: {error}"))?;
        if bytes.len() > 8_000_000 {
            return Err("Binance historical page exceeded the 8 MiB response limit".into());
        }
        if !status.is_success() {
            return Err(format!("Binance COIN-M aggregate-trade API returned HTTP {}", status.as_u16()));
        }
        let rows: Vec<Value> = serde_json::from_slice(&bytes)
            .map_err(|_| "Binance COIN-M aggregate-trade response was not a JSON array")?;
        if rows.is_empty() {
            self.finished = true;
            return Ok(false);
        }
        let page = crate::market_data_backfill::parse_aggregate_trade_page(
            &self.symbol, &rows, self.from_ms, self.to_ms, PAGE_LIMIT,
        )?;
        crate::market_data_backfill::validate_page_continuation(
            &page, self.next_from_id, self.previous_ts_ms,
        )?;
        self.previous_ts_ms = page.last_ts_ms.or(self.previous_ts_ms);
        self.next_from_id = page.next_from_id;
        self.finished = !page.has_more;
        for trade in page.trades {
            self.pending.push_back(MarketEvent {
                event_id: format!("agg_trade:{:020}", trade.aggregate_trade_id),
                venue: "binance_coinm".into(),
                symbol: trade.symbol,
                event_type: "trade".into(),
                ts_ms: trade.ts_ms,
                price: Some(trade.price),
                size: Some(trade.size),
                side: Some(trade.side.into()),
                bid: None,
                ask: None,
                bid_size: None,
                ask_size: None,
                funding_rate: None,
                open_interest: None,
                liquidation_side: None,
            });
        }
        Ok(!self.pending.is_empty())
    }
}

#[async_trait]
impl HistoricalStream for BinanceCoinMHistoricalStream {
    async fn next_event(&mut self) -> Result<Option<MarketEvent>, String> {
        if !self.auxiliary_loaded {
            self.load_auxiliary_history().await?;
        }
        loop {
            if self.pending.is_empty() && !self.finished {
                let _ = self.load_page().await?;
                continue;
            }
            let trade_key = self.pending.front().map(|event| (event.ts_ms, event.event_id.clone()));
            let funding_key = self.auxiliary_events.front().map(|event| (event.ts_ms, event.event_id.clone()));
            match (trade_key, funding_key) {
                (Some(trade), Some(funding)) if funding <= trade => {
                    return Ok(self.auxiliary_events.pop_front());
                }
                (Some(_), Some(_)) | (Some(_), None) => return Ok(self.pending.pop_front()),
                (None, Some(_)) => return Ok(self.auxiliary_events.pop_front()),
                (None, None) => return Ok(None),
            }
        }
    }
}


pub(crate) async fn run_binance_coinm_state_paced_backtest(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(request): Json<BinanceCoinMStatePacedBacktestRequest>,
) -> impl IntoResponse {
    let owner_uid = match crate::handlers::authenticated_owner_uid_or_backtest_worker(&state, &headers).await {
        Ok(uid) => uid,
        Err(status) => return (status, Json(serde_json::json!({"error":"valid Qoin sign-in is required"}))),
    };
    let symbol = request.symbol.trim().to_ascii_uppercase();
    let max_events = request.max_events.unwrap_or(250_000);
    let window_minutes = request.window_minutes.unwrap_or(5);
    if symbol.is_empty() || symbol.len() > 32
        || !symbol.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        || request.from_ms <= 0 || request.to_ms <= request.from_ms
        || !(1..=1_000_000).contains(&max_events)
        || !(1..=1_440).contains(&window_minutes) {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({
            "error":"COIN-M requires an alphanumeric perpetual symbol, a positive bounded time range, max_events 1..=1000000 and window_minutes 1..=1440"
        })));
    }
    let spec = match fetch_coinm_contract_spec(&symbol).await {
        Ok(spec) => spec,
        Err(error) => return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({"error":error}))),
    };
    let proposed_definition = crate::market_instrument::InstrumentDefinition {
        instrument_id: format!("binance_coinm:{symbol}"),
        market_class: crate::market_instrument::MarketClass::PerpetualSwap,
        venue_id: "binance_coinm".into(),
        native_symbol: symbol.clone(),
        underlying_instrument_id: Some(format!("spot:{}{}", spec.base_asset, spec.quote_asset)),
        base_currency: Some(spec.base_asset.clone()),
        quote_currency: spec.quote_asset.clone(),
        settlement_currency: spec.margin_asset.clone(),
        // COIN-M's native contract face value is denominated in quote currency.
        contract_multiplier: spec.contract_size_quote,
        tick_size: spec.tick_size,
        quantity_step: spec.quantity_step,
        activity_threshold: None,
        expiry_ts_ms: None,
        strike_price: None,
        option_right: None,
        settlement_type: Some(crate::market_instrument::SettlementType::Cash),
        exercise_style: None,
        margin_currency: Some(spec.margin_asset.clone()),
        inverse: true,
        contract_value: Some(spec.contract_size_quote),
        funding_interval_ms: Some(spec.funding_interval_ms),
        last_trade_ts_ms: None,
        delivery_ts_ms: None,
    };
    let canonical = match crate::state_paced_backtest::register_or_resolve_canonical_market_instrument(
        &state.market_instrument_definitions, proposed_definition,
    ).await {
        Ok(definition) => definition,
        Err(error) => return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({"error":error}))),
    };
    if canonical.market_class != crate::market_instrument::MarketClass::PerpetualSwap
        || canonical.quote_currency != spec.quote_asset
        || canonical.settlement_currency != spec.margin_asset
        || canonical.contract_multiplier != spec.contract_size_quote
        || canonical.funding_interval_ms != Some(spec.funding_interval_ms)
        || !canonical.inverse
        || canonical.contract_value != Some(spec.contract_size_quote)
        || canonical.tick_size != spec.tick_size
        || canonical.quantity_step != spec.quantity_step {
        return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({
            "error":"stored canonical COIN-M instrument conflicts with Binance's current inverse contract specification",
            "canonical_instrument_id":canonical.instrument_id,
            "settlement_asset":spec.margin_asset,
            "contract_size_quote":spec.contract_size_quote
        })));
    }
    let market_profile = match crate::state_paced_backtest::market_profile_for_definition(&canonical) {
        Ok(profile) => profile,
        Err(error) => return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({"error":error}))),
    };
    let mut state_paced_config = state.state_paced_config.clone();
    state_paced_config.window_ms = i64::from(window_minutes) * 60_000;
    state_paced_config.max_feed_gap_ms = 60 * 60 * 1_000;
    let open_interest_from_ms = request.from_ms.max(
        chrono::Utc::now().timestamp_millis().saturating_sub(OPEN_INTEREST_HISTORY_MS),
    );
    let open_interest_available_from_ms = (open_interest_from_ms <= request.to_ms).then_some(open_interest_from_ms);
    let metadata = WindowSourceMetadata {
        provider: "binance_coinm_aggregate_trades".into(),
        dataset_id: None,
        symbol: symbol.clone(),
        venue: "binance_coinm".into(),
        instrument_id: Some(canonical.instrument_id.clone()),
        market_profile: Some(market_profile),
        data_mode: BacktestDataMode::TradeLevel,
        range_start_ms: Some(request.from_ms),
        range_end_ms: Some(request.to_ms),
    };
    let captured_events = crate::state_paced_backtest::new_captured_event_buffer();
    let first_stream = match BinanceCoinMHistoricalStream::new(
        symbol.clone(), request.from_ms, request.to_ms, open_interest_available_from_ms,
    ) {
        Ok(stream) => stream,
        Err(error) => return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":error}))),
    };
    let capturing_stream = crate::state_paced_backtest::CapturingHistoricalStream::new(
        first_stream, captured_events.clone(),
    );
    let mut source = match StreamingHistoricalWindowSource::new(metadata, capturing_stream, max_events) {
        Ok(source) => source,
        Err(error) => return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":error}))),
    };
    let mut result = match crate::state_paced_backtest::run_state_paced_backtest(
        &mut source, &state_paced_config, &state.signal_config, DEFAULT_MODEL_VERSION,
    ).await {
        Ok(result) => result,
        Err(error) => return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({"error":error}))),
    };
    if result.valid_windows < state_paced_config.min_valid_windows {
        return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({
            "error":"insufficient valid state-paced windows for a meaningful COIN-M backtest",
            "valid_windows":result.valid_windows,
            "required_valid_windows":state_paced_config.min_valid_windows,
            "window_minutes":window_minutes
        })));
    }
    drop(source);
    let captured_events = match crate::state_paced_backtest::take_captured_events(captured_events) {
        Ok(events) => events,
        Err(error) => return (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({"error":error}))),
    };
    if let Err(error) = crate::state_paced_backtest::annotate_realized_next_window_direction(&mut result.decisions, &captured_events, state_paced_config.window_ms) {
        return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({"error":error})));
    }
    let replay_events = captured_events.into_iter().map(|event| crate::backtest_execution::ReplayEvent {
        event_id:event.event_id, venue:event.venue, symbol:event.symbol,
        event_type:event.event_type, ts_ms:event.ts_ms, price:event.price, size:event.size,
        side:event.side, bid:event.bid, ask:event.ask, bid_size:event.bid_size,
        ask_size:event.ask_size, funding_rate:event.funding_rate,
        open_interest:event.open_interest, liquidation_side:event.liquidation_side,
    }).collect::<Vec<_>>();
    let initial_capital = request.initial_capital.unwrap_or(1.0);
    let durable_account_cost_overrides = match crate::cost_schedule_api::load_account_cost_overrides(
        &state, &owner_uid, "binance_coinm", request.account_id.as_deref(),
    ).await {
        Ok(value) => value,
        Err(status) => return (status, Json(serde_json::json!({"error":"durable account cost overrides unavailable or invalid"}))),
    };
    let mut cost_schedule = match crate::providers::cost_schedule::resolve_for_run_with_account(
        crate::providers::binance_coinm::cost_schedule::default_schedule(&canonical.instrument_id, request.account_id.as_deref()),
        durable_account_cost_overrides.as_ref(), request.cost_overrides.as_ref(), request.fee_bps, request.slippage_bps,
    ) {
        Ok(schedule) => schedule,
        Err(error) => return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":error}))),
    };
    let fee_bps = cost_schedule.commission.value.unwrap_or(10.0);
    let slippage_bps = cost_schedule.slippage.value.unwrap_or(5.0);
    let spread_bps = cost_schedule.spread.value.unwrap_or(5.0);
    let latency_ms = request.latency_ms.unwrap_or(0);
    let max_participation_rate = request.max_participation_rate.unwrap_or(0.10);
    let market_impact_bps = request.market_impact_bps.unwrap_or(5.0);
    let instrument_spec = crate::broker_contract::InstrumentSpec {
        instrument_id: canonical.instrument_id.clone(), broker_id: "binance_coinm".into(),
        venue_id: canonical.venue_id.clone(), broker_symbol: canonical.native_symbol.clone(),
        asset_class: crate::broker_contract::AssetClass::Derivative,
        base_currency: Some(spec.base_asset.clone()), quote_currency: spec.quote_asset.clone(),
        settlement_currency: spec.margin_asset.clone(),
        quantity_unit: crate::broker_contract::QuantityUnit::Contracts,
        contract_multiplier: spec.contract_size_quote, tick_size: spec.tick_size,
        quantity_step: spec.quantity_step, minimum_quantity: spec.minimum_quantity,
        minimum_notional: spec.minimum_notional, price_currency_to_account_rate: rust_decimal::Decimal::ONE,
        conversion_rate_observed_at_ms: request.to_ms,
        derivative_definition: Some(canonical.clone()),
    };
    let as_decimal = |value: f64| value.to_string().parse::<rust_decimal::Decimal>()
        .map_err(|_| "Binance COIN-M execution assumption cannot be represented as Decimal".to_owned());
    let fee = match as_decimal(fee_bps) {
        Ok(value) => value, Err(error) => return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":error}))),
    };
    let slippage = match as_decimal(slippage_bps + market_impact_bps) {
        Ok(value) => value, Err(error) => return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":error}))),
    };
    let participation = match as_decimal(max_participation_rate) {
        Ok(value) => value, Err(error) => return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":error}))),
    };
    let assumptions = crate::backtest_execution::ExecutionAssumptions {
        maker_fee_bps: fee, taker_fee_bps: fee, spread_bps: match as_decimal(spread_bps) { Ok(value) => value, Err(error) => return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":error}))) },
        slippage_bps: slippage, latency_ms, max_participation: participation,
        leverage: match as_decimal(cost_schedule.execution_leverage()) { Ok(value) => value, Err(error) => return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":error}))) },
        maintenance_margin_rate: match as_decimal(cost_schedule.maintenance_margin.value.unwrap_or(0.5)) { Ok(value) => value, Err(error) => return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":error}))) },
        stop_out_equity_to_margin: rust_decimal::Decimal::ONE,
        contract_model: crate::backtest_execution::ExecutionContractModel::Inverse,
        remainder_policy: crate::backtest_execution::RemainderPolicy::Cancel,
        allow_fractional_equity_shares: false, allow_short: true,
        account_currency: spec.margin_asset.clone(),
        calendar_id: "Binance COIN-M perpetual 24/7 UTC".into(),
    };
    let initial_equity = match as_decimal(initial_capital) {
        Ok(value) => value, Err(error) => return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":error}))),
    };
    let assumptions_for_run = assumptions.clone();
    let published_funding_rates = replay_events.iter()
        .filter_map(|event| event.funding_rate)
        .collect::<Vec<_>>();
    if !published_funding_rates.is_empty() {
        if let Err(error) = cost_schedule.apply_published_funding_observations(
            &published_funding_rates,
            "https://dapi.binance.com/dapi/v1/fundingRate",
        ) { return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":error}))); }
    }
    let execution = match crate::backtest_execution::replay_with_decimal_provider_execution_with_funding_assumption(
        replay_events, &result.decisions, DEFAULT_MODEL_VERSION, &instrument_spec,
        assumptions, initial_equity, true, |_| true, cost_schedule.funding.value,
    ) {
        Ok(value) => value, Err(error) => return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({"error":error}))),
    };
    if let Some(config) = result.run.config.as_object_mut() {
        config.insert("owner_uid".into(), serde_json::json!(owner_uid));
        config.insert("source_kind".into(), serde_json::json!("provider_historical_stream"));
        config.insert("asset_class".into(), serde_json::json!("derivatives"));
        config.insert("window_minutes".into(), serde_json::json!(window_minutes));
        config.insert("provider".into(), serde_json::json!("binance_coinm"));
        config.insert("canonical_instrument_id".into(), serde_json::json!(canonical.instrument_id));
        config.insert("instrument_spec".into(), serde_json::json!(instrument_spec));
        config.insert("shared_decimal_assumptions".into(), serde_json::json!(assumptions_for_run));
        config.insert("execution_assumptions".into(), serde_json::json!({
            "initial_capital":initial_capital,
            "initial_capital_currency":spec.margin_asset,
            "settlement_currency":spec.margin_asset,
            "quote_currency":spec.quote_asset,
            "base_currency":spec.base_asset,
            "contract_size_quote":spec.contract_size_quote,
            "fee_bps":fee_bps,
            "slippage_bps":slippage_bps,
            "latency_ms":latency_ms,
            "max_participation_rate":max_participation_rate,
            "market_impact_bps":market_impact_bps,
            "market_data":"Binance COIN-M aggregate trades, funding history, mark-price closes and retained one-hour open-interest observations",
            "open_interest_available_from_ms":open_interest_available_from_ms,
            "position_quantity_unit":"native_contracts",
            "pnl_formula_long":"contracts * contract_size_quote * (1 / entry_price - 1 / exit_price)",
            "pnl_formula_short":"contracts * contract_size_quote * (1 / exit_price - 1 / entry_price)",
            "funding_formula_settlement_coin":"-signed_contracts * contract_size_quote / mark_price * funding_rate",
            "margin_model":"conservative 1x leverage, 0.5% maintenance margin and 100% equity-to-margin stop-out, all denominated in settlement coin; account-specific leverage tiers are unavailable in public history",
            "price_tick_size":spec.tick_size,
            "quantity_step":spec.quantity_step,
            "quantity_step_enforced":true,
            "quantity_rounding":"fills and target sizes are rounded down to the exchange LOT_SIZE step",
            "live_orders_submitted":false
        }));
    }
    result.run.aggregate_metrics["execution"] = serde_json::json!({
        "mode":"simulated_only","orders_submitted":false,"settlement_currency":spec.margin_asset,
        "initial_capital_currency":spec.margin_asset,
        "contract_size_quote":spec.contract_size_quote,"position_quantity_unit":"native_contracts",
        "fills":execution.fills.len(),"trade_count":execution.trade_count,
        "initial_capital":execution.initial_capital,"final_equity":execution.final_equity,
        "net_pnl":execution.net_pnl,"net_return_pct":execution.net_return_pct,
        "max_drawdown_pct":execution.max_drawdown_pct,"sharpe_ratio":execution.sharpe_ratio,
        "win_rate_pct":execution.win_rate_pct,"profit_factor":execution.profit_factor,
        "fees_paid":execution.fees_paid,"slippage_paid":execution.slippage_paid,
        "market_impact_paid":execution.market_impact_paid,
        "net_funding_cashflow":execution.net_funding_cashflow,
        "funding_settlements":execution.funding_settlements,
        "funding_settlements_skipped_missing_mark":execution.funding_settlements_skipped_missing_mark
    });
    crate::state_paced_backtest::annotate_execution_decision_sizes(&mut result.decisions, &execution.fills);
    crate::backtest_diagnostics::augment_run_metrics(&mut result.run, &execution, &result.decisions, &symbol);
    if let Some(config) = result.run.config.as_object_mut() {
        config.insert("provider_cost_schedule".into(), serde_json::json!(cost_schedule.clone()));
        config.insert("account_id".into(), serde_json::json!(request.account_id.clone()));
        config.insert("cost_schedule_version".into(), serde_json::json!("v1"));
    }
    result.run.run_id = crate::state_paced_backtest::deterministic_backtest_run_id(
        &result.run.dataset_hash, &result.run.model_version, &result.run.config,
    );
    if crate::handlers::should_persist_backtest_run(&headers) {
        let persisted_fill_count = match crate::state_paced_backtest::persist_backtest_fills_once(
            &state.backtest_fills, &owner_uid, &result.run.run_id, &execution.fills,
        ).await {
            Ok(count) => count,
            Err(error) => {
                tracing::error!(error=%error,run_id=%result.run.run_id,"Binance COIN-M backtest fill persistence failed");
                return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"backtest fill persistence failed; result was not published"})));
            }
        };
        if persisted_fill_count != execution.fills.len() {
            tracing::error!(run_id=%result.run.run_id,expected=execution.fills.len(),persisted=persisted_fill_count,"Binance COIN-M backtest fill persistence count mismatch");
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"backtest fill persistence verification failed"})));
        }
        let persisted_decision_count = match crate::state_paced_backtest::persist_backtest_decisions_once(
            &state.backtest_fills, &owner_uid, &result.run.run_id, &result.decisions,
        ).await {
            Ok(count) => count,
            Err(error) => {
                tracing::error!(error=%error,run_id=%result.run.run_id,"backtest decision persistence failed");
                return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"backtest decision persistence failed; result was not published"})));
            }
        };
        if persisted_decision_count != result.decisions.len() {
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"backtest decision persistence verification failed"})));
        }
    if let Err(error) = crate::state_paced_backtest::persist_backtest_run_once(&state.backtest_runs, &result.run).await {
            tracing::error!(error=%error,run_id=%result.run.run_id,"Binance COIN-M backtest metadata persistence failed");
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
            "mode":"simulated_only","orders_submitted":false,
            "settlement_currency":spec.margin_asset,
            "initial_capital_currency":spec.margin_asset,
            "contract_size_quote":spec.contract_size_quote,
            "position_quantity_unit":"native_contracts",
            "fills":execution.fills.iter().rev().take(1_000).cloned().collect::<Vec<_>>(),
            "fills_total":execution.fills.len(),"fills_truncated":execution.fills.len() > 1_000,
            "equity_curve":execution.equity_curve,"final_equity":execution.final_equity,
            "net_pnl":execution.net_pnl,"net_return_pct":execution.net_return_pct,
            "max_drawdown_pct":execution.max_drawdown_pct,"trade_count":execution.trade_count,
            "win_rate_pct":execution.win_rate_pct,"profit_factor":execution.profit_factor,
            "fees_paid":execution.fees_paid,"slippage_paid":execution.slippage_paid,
            "market_impact_paid":execution.market_impact_paid,
            "net_funding_cashflow":execution.net_funding_cashflow,
            "funding_settlements":execution.funding_settlements,
            "funding_settlements_skipped_missing_mark":execution.funding_settlements_skipped_missing_mark,
            "assumptions":execution.assumptions
        }));
    }
    (StatusCode::OK, Json(payload))
}

#[cfg(test)]
mod funding_query_tests {
    use super::{funding_history_query, BinanceCoinMHistoricalStream};

    #[test]
    fn coinm_perpetual_symbols_with_underscore_are_accepted() {
        assert!(BinanceCoinMHistoricalStream::new(
            "BTCUSD_PERP".to_string(), 1_700_000_000_000, 1_700_000_100_000, None,
        ).is_ok());
    }

    #[test]
    fn funding_query_contains_bounded_symbol_and_time_range() {
        let query = funding_history_query("BTCUSD_PERP", 123, 456);
        let values = url::form_urlencoded::parse(query.as_bytes())
            .map(|(key, value)| (key.into_owned(), value.into_owned()))
            .collect::<std::collections::HashMap<_, _>>();
        assert_eq!(values.get("symbol").map(String::as_str), Some("BTCUSD_PERP"));
        assert_eq!(values.get("startTime").map(String::as_str), Some("123"));
        assert_eq!(values.get("endTime").map(String::as_str), Some("456"));
        assert_eq!(values.get("limit").map(String::as_str), Some("1000"));
    }
}


#[cfg(test)]
mod decimal_adapter_regression_tests {
    use crate::backtest_execution::{
        simulate_provider_execution, ExecutionAssumptions, ExecutionContractModel,
        ExecutionIntent, ExecutionWindow, RemainderPolicy,
    };
    use crate::broker_contract::{AssetClass, QuantityUnit, OrderSide};
    use rust_decimal::Decimal;

    #[test]
    fn binance_coinm_inverse_fill_fee_and_stop_out_are_settlement_coin_denominated() {
        let instrument = crate::broker_contract::InstrumentSpec {
            instrument_id: "binance_coinm:BTCUSD_PERP".into(), broker_id: "binance_coinm".into(),
            venue_id: "binance_coinm".into(), broker_symbol: "BTCUSD_PERP".into(),
            asset_class: AssetClass::Derivative, base_currency: Some("BTC".into()),
            quote_currency: "USD".into(), settlement_currency: "BTC".into(),
            quantity_unit: QuantityUnit::Contracts, contract_multiplier: Decimal::from(100),
            tick_size: Decimal::ONE, quantity_step: Decimal::ONE,
            minimum_quantity: Decimal::ONE, minimum_notional: None,
            price_currency_to_account_rate: Decimal::ONE, conversion_rate_observed_at_ms: 1,
            derivative_definition: Some(crate::market_instrument::InstrumentDefinition {
                instrument_id: "binance_coinm:BTCUSD_PERP".into(),
                market_class: crate::market_instrument::MarketClass::PerpetualSwap,
                venue_id: "binance_coinm".into(), native_symbol: "BTCUSD_PERP".into(),
                underlying_instrument_id: Some("crypto:BTC".into()),
                base_currency: Some("BTC".into()), quote_currency: "USD".into(),
                settlement_currency: "BTC".into(), contract_multiplier: Decimal::from(100),
                tick_size: Decimal::ONE, quantity_step: Decimal::ONE,
                activity_threshold: None,
                expiry_ts_ms: None, strike_price: None, option_right: None,
                settlement_type: Some(crate::market_instrument::SettlementType::Cash),
                exercise_style: None, margin_currency: Some("BTC".into()), inverse: true,
                contract_value: Some(Decimal::from(100)), funding_interval_ms: Some(28_800_000),
                last_trade_ts_ms: None, delivery_ts_ms: None,
            }),
        };
        let assumptions = ExecutionAssumptions {
            maker_fee_bps: Decimal::from(10), taker_fee_bps: Decimal::from(10),
            spread_bps: Decimal::ZERO, slippage_bps: Decimal::ZERO, latency_ms: 0,
            max_participation: Decimal::ONE, leverage: Decimal::from(100),
            maintenance_margin_rate: Decimal::new(5, 3),
            stop_out_equity_to_margin: Decimal::ONE,
            contract_model: ExecutionContractModel::Inverse,
            remainder_policy: RemainderPolicy::Cancel, allow_fractional_equity_shares: false,
            allow_short: true, account_currency: "BTC".into(), calendar_id: "Binance COIN-M 24/7 UTC".into(),
        };
        let result = simulate_provider_execution(&instrument, assumptions, Decimal::new(1, 2),
            &[ExecutionIntent { decision_id: "coinm-known-fill".into(), decision_ts_ms: 1_000,
                side: OrderSide::Buy, quantity: Decimal::ONE }],
            &[
                ExecutionWindow { ts_ms: 2_000, open: Decimal::from(10_000), close: Decimal::from(10_000),
                    volume: Decimal::from(10), session_open: true },
                ExecutionWindow { ts_ms: 3_000, open: Decimal::from(1_000), close: Decimal::from(1_000),
                    volume: Decimal::from(10), session_open: true },
            ]).unwrap();
        assert_eq!(result.fills[0].price, Decimal::from(10_000));
        assert_eq!(result.fills[0].quantity, Decimal::ONE);
        assert_eq!(result.fills[0].fee, Decimal::new(1, 5));
        assert!(result.stopped_out);
        assert!(result.fills.iter().any(|fill| fill.forced_liquidation));
        assert_eq!(result.assumptions.account_currency, "BTC");
    }
}
