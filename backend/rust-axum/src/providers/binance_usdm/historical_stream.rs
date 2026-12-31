//! On-demand Binance USD-M aggregate-trade history for derivatives backtests.
//! Provider pages are bounded, event-time ordered, and never persisted to MongoDB.
use async_trait::async_trait;
use axum::{extract::{Path, Query, State}, http::{HeaderMap, StatusCode}, response::IntoResponse, Json};
use futures_util::TryStreamExt;
use mongodb::{bson::doc, options::FindOptions};
use serde::Deserialize;
use serde_json::Value;
use std::{collections::VecDeque, time::Duration};

use crate::{models::{AppState, MarketEvent}, state_paced::{BacktestDataMode, DEFAULT_MODEL_VERSION},
    state_paced_backtest::{HistoricalStream, StreamingHistoricalWindowSource, WindowSourceMetadata}};

const BINANCE_FUTURES_AGG_TRADES: &str = "https://fapi.binance.com/fapi/v1/aggTrades";
const BINANCE_FUTURES_FUNDING: &str = "https://fapi.binance.com/fapi/v1/fundingRate";
const BINANCE_FUTURES_OPEN_INTEREST: &str = "https://fapi.binance.com/futures/data/openInterestHist";
const BINANCE_FUTURES_MARK_PRICE_KLINES: &str = "https://fapi.binance.com/fapi/v1/markPriceKlines";
const OPEN_INTEREST_HISTORY_MS: i64 = 29 * 24 * 60 * 60 * 1_000;
const PAGE_LIMIT: u16 = 1_000;
const LIVE_OVERLAP_GUARD_MS: i64 = 5 * 60 * 1_000;

fn funding_history_query(symbol: &str, start_ms: i64, end_ms: i64) -> String {
    let mut query = url::form_urlencoded::Serializer::new(String::new());
    query.append_pair("symbol", symbol);
    query.append_pair("startTime", &start_ms.to_string());
    query.append_pair("endTime", &end_ms.to_string());
    query.append_pair("limit", "1000");
    query.finish()
}

pub(crate) struct BinanceUsdMHistoricalStream {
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

impl BinanceUsdMHistoricalStream {
    pub(crate) fn new(
        symbol: String,
        from_ms: i64,
        to_ms: i64,
        open_interest_from_ms: Option<i64>,
    ) -> Result<Self, String> {
        let symbol = symbol.trim().to_ascii_uppercase();
        if symbol.is_empty() || symbol.len() > 32
            || !symbol.bytes().all(|byte| byte.is_ascii_alphanumeric())
            || from_ms <= 0 || to_ms <= from_ms
            || to_ms > chrono::Utc::now().timestamp_millis().saturating_sub(LIVE_OVERLAP_GUARD_MS)
        {
            return Err("Binance USD-M history requires an alphanumeric symbol and a bounded range ending at least five minutes behind server time".into());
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
            let url = format!("{BINANCE_FUTURES_FUNDING}?{encoded_query}");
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
                    venue: "binance_usdm".into(),
                    symbol: self.symbol.clone(),
                    event_type: if mark_price.is_some() { "mark_price" } else { "funding" }.into(),
                    ts_ms: timestamp,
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
            let url = format!("{BINANCE_FUTURES_MARK_PRICE_KLINES}?{encoded_query}");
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
                    venue: "binance_usdm".into(),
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
                let url = format!("{BINANCE_FUTURES_OPEN_INTEREST}?{encoded_query}");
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
                        venue: "binance_usdm".into(),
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
        let url = format!("{BINANCE_FUTURES_AGG_TRADES}?{encoded_query}");
        let response = self.http.get(url).header(reqwest::header::ACCEPT, "application/json")
            .send().await.map_err(|error| format!("Binance historical request failed: {error}"))?;
        let status = response.status();
        let bytes = response.bytes().await
            .map_err(|error| format!("Binance historical response read failed: {error}"))?;
        if bytes.len() > 8_000_000 {
            return Err("Binance historical page exceeded the 8 MiB response limit".into());
        }
        if !status.is_success() {
            return Err(format!("Binance USD-M aggregate-trade API returned HTTP {}", status.as_u16()));
        }
        let rows: Vec<Value> = serde_json::from_slice(&bytes)
            .map_err(|_| "Binance USD-M aggregate-trade response was not a JSON array")?;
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
                venue: "binance_usdm".into(),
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
impl HistoricalStream for BinanceUsdMHistoricalStream {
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

#[derive(Debug, Deserialize)]
pub(crate) struct BinanceUsdMStatePacedBacktestRequest {
    pub symbol: String,
    pub from_ms: i64,
    pub to_ms: i64,
    pub max_events: Option<i64>,
    pub window_minutes: Option<u32>,
    pub initial_capital: Option<f64>,
    pub fee_bps: Option<f64>,
    pub slippage_bps: Option<f64>,
    pub latency_ms: Option<i64>,
    pub max_participation_rate: Option<f64>,
    pub market_impact_bps: Option<f64>,
    pub account_id: Option<String>,
    pub account_cost_overrides: Option<crate::providers::cost_schedule::ProviderCostOverrides>,
}

#[derive(Debug, Clone, Copy)]
struct BinanceUsdMExecutionLimits {
    tick_size: rust_decimal::Decimal,
    quantity_step: rust_decimal::Decimal,
    minimum_quantity: rust_decimal::Decimal,
    minimum_notional: Option<rust_decimal::Decimal>,
}

async fn fetch_usdm_execution_limits(symbol: &str) -> Result<BinanceUsdMExecutionLimits, String> {
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(15))
        .redirect(reqwest::redirect::Policy::none())
        .build().map_err(|_| "could not initialize Binance USD-M instrument metadata client")?;
    let response = client.get("https://fapi.binance.com/fapi/v1/exchangeInfo")
        .query(&[("symbol", symbol)])
        .header(reqwest::header::ACCEPT, "application/json")
        .send().await.map_err(|error| format!("Binance USD-M execution metadata request failed: {error}"))?;
    let status = response.status();
    let bytes = response.bytes().await
        .map_err(|error| format!("Binance USD-M execution metadata response failed: {error}"))?;
    if bytes.len() > 12_000_000 {
        return Err("Binance USD-M execution metadata exceeded the 12 MiB response limit".into());
    }
    if !status.is_success() {
        return Err(format!("Binance USD-M execution metadata returned HTTP {}", status.as_u16()));
    }
    let payload: serde_json::Value = serde_json::from_slice(&bytes)
        .map_err(|_| "Binance USD-M execution metadata was not valid JSON")?;
    let row = payload.get("symbols").and_then(serde_json::Value::as_array)
        .and_then(|rows| rows.iter().find(|row| row.get("symbol").and_then(serde_json::Value::as_str) == Some(symbol)))
        .ok_or_else(|| format!("Binance USD-M execution metadata omitted {symbol}"))?;
    if row.get("status").and_then(serde_json::Value::as_str) != Some("TRADING")
        || row.get("contractType").and_then(serde_json::Value::as_str) != Some("PERPETUAL") {
        return Err("Binance USD-M execution metadata does not describe an active perpetual contract".into());
    }
    let filters = row.get("filters").and_then(serde_json::Value::as_array)
        .ok_or_else(|| "Binance USD-M execution metadata omitted filters".to_owned())?;
    let parse_filter = |kind: &str, field: &str| -> Result<rust_decimal::Decimal, String> {
        let value = filters.iter()
            .find(|filter| filter.get("filterType").and_then(serde_json::Value::as_str) == Some(kind))
            .and_then(|filter| filter.get(field))
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| format!("Binance USD-M {kind} omitted {field}"))?;
        value.parse::<rust_decimal::Decimal>()
            .map_err(|_| format!("Binance USD-M {kind}.{field} is invalid"))
    };
    let tick_size = parse_filter("PRICE_FILTER", "tickSize")?;
    let quantity_step = parse_filter("LOT_SIZE", "stepSize")?;
    let minimum_quantity = parse_filter("LOT_SIZE", "minQty")?;
    let minimum_notional = filters.iter()
        .find(|filter| filter.get("filterType").and_then(serde_json::Value::as_str) == Some("MIN_NOTIONAL"))
        .and_then(|filter| filter.get("notional").or_else(|| filter.get("minNotional")))
        .and_then(serde_json::Value::as_str)
        .and_then(|value| value.parse::<rust_decimal::Decimal>().ok())
        .filter(|value| *value > rust_decimal::Decimal::ZERO);
    if tick_size <= rust_decimal::Decimal::ZERO || quantity_step <= rust_decimal::Decimal::ZERO
        || minimum_quantity <= rust_decimal::Decimal::ZERO {
        return Err("Binance USD-M execution increments and minimum quantity must be positive".into());
    }
    Ok(BinanceUsdMExecutionLimits { tick_size, quantity_step, minimum_quantity, minimum_notional })
}

pub(crate) async fn run_binance_usdm_state_paced_backtest(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(request): Json<BinanceUsdMStatePacedBacktestRequest>,
) -> impl IntoResponse {
    let owner_uid = match crate::handlers::authenticated_owner_uid_or_backtest_worker(&state, &headers).await {
        Ok(uid) => uid,
        Err(status) => return (status, Json(serde_json::json!({"error":"valid Qoin sign-in is required"}))),
    };
    let symbol = request.symbol.trim().to_ascii_uppercase();
    let open_interest_start = request.from_ms.max(
        chrono::Utc::now().timestamp_millis().saturating_sub(OPEN_INTEREST_HISTORY_MS),
    );
    let open_interest_available_from_ms = (open_interest_start <= request.to_ms).then_some(open_interest_start);
    let max_events = request.max_events.unwrap_or(250_000);
    let window_minutes = request.window_minutes.unwrap_or(5);
    if !(1..=1_440).contains(&window_minutes) {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"window_minutes must be between 1 and 1440"})));
    }
    let mut state_paced_config = state.state_paced_config.clone();
    state_paced_config.window_ms = i64::from(window_minutes) * 60_000;
    // Keep hourly mark/OI observations valid for quieter USD-M contracts.
    state_paced_config.max_feed_gap_ms = 60 * 60 * 1_000;
    if !(1..=1_000_000).contains(&max_events) {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"max_events must be between 1 and 1000000"})));
    }
    let canonical = match crate::state_paced_backtest::resolve_canonical_market_instrument(
        &state.market_instrument_definitions, "binance_usdm", &symbol,
    ).await {
        Ok(definition) => definition,
        Err(error) => return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({"error":error}))),
    };
    if canonical.market_class != crate::market_instrument::MarketClass::PerpetualSwap
        || canonical.contract_multiplier != rust_decimal::Decimal::ONE
        || canonical.quote_currency != canonical.settlement_currency
    {
        return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({
            "error":"Binance USD-M backtesting currently supports only unit-multiplier, quote-settled perpetual swaps; dated futures and non-unit contracts require expiry/settlement-aware execution",
            "canonical_market_class":canonical.market_class,
            "contract_multiplier":canonical.contract_multiplier,
            "quote_currency":canonical.quote_currency,
            "settlement_currency":canonical.settlement_currency
        })));
    }
    let market_profile = match crate::state_paced_backtest::market_profile_for_definition(&canonical) {
        Ok(profile) => profile,
        Err(error) => return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({"error":error}))),
    };
    let metadata = WindowSourceMetadata {
        provider: "binance_usdm_aggregate_trades".into(),
        dataset_id: None,
        symbol: symbol.clone(),
        venue: "binance_usdm".into(),
        instrument_id: Some(canonical.instrument_id.clone()),
        market_profile: Some(market_profile),
        data_mode: BacktestDataMode::TradeLevel,
        range_start_ms: Some(request.from_ms),
        range_end_ms: Some(request.to_ms),
    };
    let captured_events = crate::state_paced_backtest::new_captured_event_buffer();
    let first_stream = match BinanceUsdMHistoricalStream::new(symbol.clone(), request.from_ms, request.to_ms, open_interest_available_from_ms) {
        Ok(stream) => stream,
        Err(error) => return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":error}))),
    };
    let capturing_stream = crate::state_paced_backtest::CapturingHistoricalStream::new(
        first_stream, captured_events.clone(),
    );
    let mut source = match StreamingHistoricalWindowSource::new(metadata.clone(), capturing_stream, max_events) {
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
            "error":"insufficient valid state-paced windows for a meaningful backtest",
            "valid_windows":result.valid_windows,
            "required_valid_windows":state_paced_config.min_valid_windows,
            "window_minutes":window_minutes
        })));
    }

    // Reuse the bounded event tape captured during the same provider pass
    // that generated decisions. This avoids a second network read and any
    // chance that historical data changes between decision and fill simulation.
    drop(source);
    let captured_events = match crate::state_paced_backtest::take_captured_events(captured_events) {
        Ok(events) => events,
        Err(error) => return (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({"error":error}))),
    };
    if let Err(error) = crate::state_paced_backtest::annotate_realized_next_window_direction(&mut result.decisions, &    captured_events, state_paced_config.window_ms) {
        return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({"error":error})));
    }
    let replay_events = captured_events.into_iter().map(|event| crate::backtest_execution::ReplayEvent {
        event_id:event.event_id, venue:event.venue, symbol:event.symbol,
        event_type:event.event_type, ts_ms:event.ts_ms, price:event.price, size:event.size,
        side:event.side, bid:event.bid, ask:event.ask, bid_size:event.bid_size,
        ask_size:event.ask_size, funding_rate:event.funding_rate,
        open_interest:event.open_interest, liquidation_side:event.liquidation_side,
    }).collect::<Vec<_>>();
    if canonical.quote_currency != canonical.settlement_currency {
        return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({
            "error":"Binance USD-M Decimal execution requires quote-settled contracts; no unobserved FX conversion is inferred"
        })));
    }
    let execution_limits = match fetch_usdm_execution_limits(&symbol).await {
        Ok(limits) => limits,
        Err(error) => return (StatusCode::BAD_GATEWAY, Json(serde_json::json!({"error":error}))),
    };
    if execution_limits.tick_size != canonical.tick_size
        || execution_limits.quantity_step != canonical.quantity_step {
        return (StatusCode::CONFLICT, Json(serde_json::json!({
            "error":"Binance USD-M trading increments changed since the canonical instrument snapshot; refresh the instrument catalogue before backtesting"
        })));
    }
    let instrument_spec = crate::broker_contract::InstrumentSpec {
        instrument_id: canonical.instrument_id.clone(), broker_id: "binance_usdm".into(),
        venue_id: canonical.venue_id.clone(), broker_symbol: canonical.native_symbol.clone(),
        asset_class: crate::broker_contract::AssetClass::Derivative,
        base_currency: canonical.base_currency.clone(), quote_currency: canonical.quote_currency.clone(),
        settlement_currency: canonical.settlement_currency.clone(),
        quantity_unit: crate::broker_contract::QuantityUnit::BaseUnits,
        contract_multiplier: canonical.contract_multiplier, tick_size: canonical.tick_size,
        quantity_step: canonical.quantity_step, minimum_quantity: execution_limits.minimum_quantity,
        minimum_notional: execution_limits.minimum_notional, price_currency_to_account_rate: rust_decimal::Decimal::ONE,
        conversion_rate_observed_at_ms: request.to_ms,
        derivative_definition: Some(canonical.clone()),
    };
    let as_decimal = |value: f64| value.to_string().parse::<rust_decimal::Decimal>()
        .map_err(|_| "Binance USD-M execution assumption cannot be represented as Decimal".to_owned());
    let durable_account_cost_overrides = match crate::cost_schedule_api::load_account_cost_overrides(
        &state, &owner_uid, "binance_usdm", request.account_id.as_deref(),
    ).await {
        Ok(value) => value,
        Err(status) => return (status, Json(serde_json::json!({"error":"durable account cost overrides unavailable or invalid"}))),
    };
    let mut cost_schedule = match crate::providers::cost_schedule::resolve_for_run_with_account(
        crate::providers::binance_usdm::cost_schedule::default_schedule(&canonical.instrument_id, request.account_id.as_deref()),
        durable_account_cost_overrides.as_ref(), request.cost_overrides.as_ref(), request.fee_bps, request.slippage_bps,
    ) {
        Ok(schedule) => schedule,
        Err(error) => return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":error}))),
    };
    let fee = match as_decimal(cost_schedule.commission.value.unwrap_or(10.0)) {
        Ok(value) => value, Err(error) => return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":error}))),
    };
    let slippage = match as_decimal(cost_schedule.slippage.value.unwrap_or(5.0) + request.market_impact_bps.unwrap_or(5.0)) {
        Ok(value) => value, Err(error) => return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":error}))),
    };
    let participation = match as_decimal(request.max_participation_rate.unwrap_or(0.10)) {
        Ok(value) => value, Err(error) => return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":error}))),
    };
    let assumptions = crate::backtest_execution::ExecutionAssumptions {
        maker_fee_bps: fee, taker_fee_bps: fee, spread_bps: match as_decimal(cost_schedule.spread.value.unwrap_or(5.0)) { Ok(value) => value, Err(error) => return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":error}))) },
        slippage_bps: slippage, latency_ms: request.latency_ms.unwrap_or(0),
        max_participation: participation, leverage: match as_decimal(cost_schedule.execution_leverage()) { Ok(value) => value, Err(error) => return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":error}))) },
        maintenance_margin_rate: match as_decimal(cost_schedule.maintenance_margin.value.unwrap_or(0.5)) { Ok(value) => value, Err(error) => return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":error}))) },
        stop_out_equity_to_margin: rust_decimal::Decimal::ONE,
        contract_model: crate::backtest_execution::ExecutionContractModel::Linear,
        remainder_policy: crate::backtest_execution::RemainderPolicy::Cancel,
        allow_fractional_equity_shares: false, allow_short: true,
        account_currency: canonical.settlement_currency.clone(),
        calendar_id: "Binance USD-M perpetual 24/7 UTC".into(),
    };
    let initial_equity = match as_decimal(request.initial_capital.unwrap_or(10_000.0)) {
        Ok(value) => value, Err(error) => return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":error}))),
    };
    let assumptions_for_run = assumptions.clone();
    let published_funding_rates = replay_events.iter()
        .filter(|event| event.event_type == "funding")
        .filter_map(|event| event.funding_rate)
        .collect::<Vec<_>>();
    if !published_funding_rates.is_empty() {
        if let Err(error) = cost_schedule.apply_published_funding_observations(
            &published_funding_rates,
            "https://fapi.binance.com/fapi/v1/fundingRate",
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
        config.insert("provider".into(), serde_json::json!("binance_usdm"));
        config.insert("instrument_spec".into(), serde_json::json!(instrument_spec));
        config.insert("shared_decimal_assumptions".into(), serde_json::json!(assumptions_for_run));
        config.insert("execution_assumptions".into(), serde_json::json!({
            "initial_capital":request.initial_capital.unwrap_or(10_000.0),
            "fee_bps":request.fee_bps.unwrap_or(10.0),
            "slippage_bps":request.slippage_bps.unwrap_or(5.0),
            "latency_ms":request.latency_ms.unwrap_or(0),
            "max_participation_rate":request.max_participation_rate.unwrap_or(0.10),
            "market_impact_bps":request.market_impact_bps.unwrap_or(5.0),
            "market_data":"aggregate trades, 1h mark-price closes, historical funding rates and 1h open interest where retained; liquidation events are unavailable",
            "open_interest_available_from_ms":open_interest_available_from_ms,
            "liquidity_assumption":"aggregate trade volume is a participation-cap proxy; resting order-book depth and queue position are not modeled",
            "position_quantity_unit":"base_asset_units",
            "allow_short":true,
            "canonical_market_class":"perpetual_swap",
            "contract_multiplier":canonical.contract_multiplier,
            "tick_size":canonical.tick_size,
            "quantity_step":canonical.quantity_step,
            "simulated_capital_currency":"instrument_quote_asset",
            "margin_model":"conservative 1x leverage, 0.5% maintenance margin and 100% equity-to-margin stop-out; account-specific leverage tiers are unavailable in public historical data",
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
        "slippage_paid":execution.slippage_paid,"market_impact_paid":execution.market_impact_paid,
        "net_funding_cashflow":execution.net_funding_cashflow,"funding_settlements":execution.funding_settlements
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
            tracing::error!(error=%error,run_id=%result.run.run_id,"Binance stream backtest fill persistence failed");
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"backtest fill persistence failed; result was not published"})));
        }
    };
    if persisted_fill_count != execution.fills.len() {
        tracing::error!(run_id=%result.run.run_id,expected=execution.fills.len(),persisted=persisted_fill_count,"backtest fill persistence count mismatch");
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
        tracing::error!(error=%error,run_id=%result.run.run_id,"Binance stream backtest metadata persistence failed");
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
            "net_funding_cashflow":execution.net_funding_cashflow,
            "funding_settlements":execution.funding_settlements,
            "assumptions":execution.assumptions
        }));
    }
    (StatusCode::OK, Json(payload))
}

#[derive(Debug, Deserialize)]
pub(crate) struct BacktestRunHistoryQuery {
    pub(crate) symbol: Option<String>,
    pub(crate) limit: Option<i64>,
    pub(crate) cursor: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct BacktestFillHistoryQuery {
    pub(crate) fill_limit: Option<usize>,
}

pub(crate) async fn list_backtest_runs(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<BacktestRunHistoryQuery>,
) -> impl IntoResponse {
    let owner_uid = match crate::handlers::authenticated_owner_uid(&state, &headers).await {
        Ok(uid) => uid,
        Err(status) => return (status, Json(serde_json::json!({"error":"valid Qoin sign-in is required"}))),
    };
    let limit = query.limit.unwrap_or(50);
    if !(1..=200).contains(&limit) {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"limit must be between 1 and 200"})));
    }
    let mut filter = doc! { "config.owner_uid": &owner_uid };
    if let Some(cursor) = query.cursor.as_deref() {
        let Some((created, run_id)) = cursor.split_once('|') else {
            return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"run cursor must be created_at_ms|run_id"})));
        };
        let Ok(created) = created.parse::<i64>() else {
            return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"run cursor timestamp is invalid"})));
        };
        if created <= 0 || run_id.trim().is_empty() || run_id.len() > 160 {
            return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"run cursor is invalid"})));
        }
        filter.insert("$or", mongodb::bson::to_bson(&vec![
            doc!{"created_at_ms":{"$lt":created}},
            doc!{"created_at_ms":created,"run_id":{"$gt":run_id}},
        ]).unwrap_or(mongodb::bson::Bson::Null));
    }
    if let Some(symbol) = query.symbol.as_deref().map(str::trim).filter(|value| !value.is_empty()) {
        if symbol.len() > 64 || !symbol.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"._-/".contains(&byte)) {
            return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"invalid symbol filter"})));
        }
        filter.insert("symbol", symbol.to_ascii_uppercase());
    }
    let options = FindOptions::builder()
        .sort(doc! { "created_at_ms": -1, "run_id": 1 })
        .limit(limit + 1)
        .build();
    let mut cursor: mongodb::Cursor<mongodb::bson::Document> = match state.backtest_runs.find(filter, Some(options)).await {
        Ok(cursor) => cursor,
        Err(error) => {
            tracing::error!(error=%error,"owner-scoped backtest history query failed");
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"backtest history unavailable"})));
        }
    };
    let mut runs = Vec::new();
    loop {
        match cursor.try_next().await {
            Ok(Some(mut document)) => {
                document.remove("_id");
                match mongodb::bson::from_document::<serde_json::Value>(document) {
                    Ok(value) => runs.push(value),
                    Err(error) => {
                        tracing::error!(error=%error,"backtest history document decode failed");
                        return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({"error":"stored backtest history is invalid"})));
                    }
                }
            }
            Ok(None) => break,
            Err(error) => {
                tracing::error!(error=%error,"backtest history cursor failed");
                return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"backtest history unavailable"})));
            }
        }
    }
    let has_more = runs.len() > limit as usize;
    if has_more { runs.truncate(limit as usize); }
    let next_cursor = runs.last().and_then(|run| {
        let created = run.get("created_at_ms")?.as_i64()?;
        let id = run.get("run_id")?.as_str()?;
        Some(format!("{}|{}", created, id))
    });
    let count = runs.len();
    (StatusCode::OK, Json(serde_json::json!({"runs":runs,"count":count,"next_cursor":if has_more{next_cursor}else{None},"has_more":has_more})))
}

pub(crate) async fn get_backtest_run(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(run_id): Path<String>,
    Query(query): Query<BacktestFillHistoryQuery>,
) -> impl IntoResponse {
    let owner_uid = match crate::handlers::authenticated_owner_uid(&state, &headers).await {
        Ok(uid) => uid,
        Err(status) => return (status, Json(serde_json::json!({"error":"valid Qoin sign-in is required"}))),
    };
    if run_id.trim().is_empty() || run_id.len() > 160
        || !run_id.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"-_".contains(&byte))
    {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"invalid run_id"})));
    }
    let fill_limit = query.fill_limit.unwrap_or(1_000);
    if !(1..=10_000).contains(&fill_limit) {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"fill_limit must be between 1 and 10000"})));
    }
    let mut run = match state.backtest_runs.find_one(
        doc! { "run_id": &run_id, "config.owner_uid": &owner_uid },
        None,
    ).await {
        Ok(Some(document)) => document,
        Ok(None) => return (StatusCode::NOT_FOUND, Json(serde_json::json!({"error":"backtest run not found"}))),
        Err(error) => {
            tracing::error!(error=%error,run_id=%run_id,"backtest run lookup failed");
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"backtest run unavailable"})));
        }
    };
    run.remove("_id");
    let chunk_limit = (fill_limit / 1_000 + 1) as i64;
    let options = FindOptions::builder()
        .sort(doc! { "chunk_index": 1 })
        .limit(chunk_limit)
        .build();
    let mut cursor: mongodb::Cursor<mongodb::bson::Document> = match state.backtest_fills.find(
        doc! { "owner_uid": &owner_uid, "run_id": &run_id, "record_type": { "$ne": "decision_chunk" } },
        Some(options),
    ).await {
        Ok(cursor) => cursor,
        Err(error) => {
            tracing::error!(error=%error,run_id=%run_id,"backtest fill history query failed");
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"backtest fills unavailable"})));
        }
    };
    let mut fills = Vec::new();
    let mut total_seen = 0usize;
    let mut chunks_seen = 0usize;
    loop {
        match cursor.try_next().await {
            Ok(Some(chunk)) => {
                chunks_seen += 1;
                if let Ok(values) = chunk.get_array("fills") {
                    for value in values {
                        total_seen = total_seen.saturating_add(1);
                        if fills.len() < fill_limit {
                            match mongodb::bson::from_bson::<serde_json::Value>(value.clone()) {
                                Ok(fill) => fills.push(fill),
                                Err(error) => {
                                    tracing::error!(error=%error,run_id=%run_id,"stored backtest fill decode failed");
                                    return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({"error":"stored backtest fill is invalid"})));
                                }
                            }
                        }
                    }
                } else {
                    return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({"error":"stored backtest fill chunk is invalid"})));
                }
            }
            Ok(None) => break,
            Err(error) => {
                tracing::error!(error=%error,run_id=%run_id,"backtest fill history cursor failed");
                return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"backtest fills unavailable"})));
            }
        }
    }
    let truncated = total_seen > fill_limit || chunks_seen as i64 == chunk_limit;
    let mut result = mongodb::bson::from_document::<serde_json::Value>(run).unwrap_or_default();
    if let Some(object) = result.as_object_mut() {
        let fills_returned = fills.len();
        object.insert("fills".into(), serde_json::json!(fills));
        object.insert("fills_returned".into(), serde_json::json!(fills_returned));
        object.insert("fills_truncated".into(), serde_json::json!(truncated));
    }
    (StatusCode::OK, Json(result))
}

#[cfg(test)]
mod funding_query_tests {
    use super::funding_history_query;

    #[test]
    fn funding_query_contains_bounded_symbol_and_time_range() {
        let query = funding_history_query("BTCUSDT", 123, 456);
        let values = url::form_urlencoded::parse(query.as_bytes())
            .map(|(key, value)| (key.into_owned(), value.into_owned()))
            .collect::<std::collections::HashMap<_, _>>();
        assert_eq!(values.get("symbol").map(String::as_str), Some("BTCUSDT"));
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
    fn binance_usdm_linear_fill_fee_and_stop_out_use_exchange_filters() {
        let instrument = crate::broker_contract::InstrumentSpec {
            instrument_id: "binance_usdm:BTCUSDT".into(), broker_id: "binance_usdm".into(),
            venue_id: "binance_usdm".into(), broker_symbol: "BTCUSDT".into(),
            asset_class: AssetClass::Derivative, base_currency: Some("BTC".into()),
            quote_currency: "USDT".into(), settlement_currency: "USDT".into(),
            quantity_unit: QuantityUnit::BaseUnits, contract_multiplier: Decimal::ONE,
            tick_size: Decimal::new(1, 1), quantity_step: Decimal::new(1, 3),
            minimum_quantity: Decimal::new(1, 3), minimum_notional: None,
            price_currency_to_account_rate: Decimal::ONE, conversion_rate_observed_at_ms: 1,
            derivative_definition: Some(crate::market_instrument::InstrumentDefinition {
                instrument_id: "binance_usdm:BTCUSDT".into(),
                market_class: crate::market_instrument::MarketClass::PerpetualSwap,
                venue_id: "binance_usdm".into(), native_symbol: "BTCUSDT".into(),
                underlying_instrument_id: Some("crypto:BTC".into()),
                base_currency: Some("BTC".into()), quote_currency: "USDT".into(),
                settlement_currency: "USDT".into(), contract_multiplier: Decimal::ONE,
                tick_size: Decimal::new(1, 1), quantity_step: Decimal::new(1, 3),
                expiry_ts_ms: None, strike_price: None, option_right: None,
                settlement_type: Some(crate::market_instrument::SettlementType::Cash),
                exercise_style: None, margin_currency: Some("USDT".into()), inverse: false,
                contract_value: None, funding_interval_ms: Some(28_800_000),
                last_trade_ts_ms: None, delivery_ts_ms: None,
            }),
        };
        let assumptions = ExecutionAssumptions {
            maker_fee_bps: Decimal::from(10), taker_fee_bps: Decimal::from(10),
            spread_bps: Decimal::ZERO, slippage_bps: Decimal::ZERO, latency_ms: 0,
            max_participation: Decimal::ONE, leverage: Decimal::from(100),
            maintenance_margin_rate: Decimal::new(5, 2),
            stop_out_equity_to_margin: Decimal::ONE,
            contract_model: ExecutionContractModel::Linear,
            remainder_policy: RemainderPolicy::Cancel, allow_fractional_equity_shares: false,
            allow_short: true, account_currency: "USDT".into(), calendar_id: "Binance USD-M 24/7 UTC".into(),
        };
        let result = simulate_provider_execution(&instrument, assumptions, Decimal::from(20),
            &[ExecutionIntent { decision_id: "usdm-known-fill".into(), decision_ts_ms: 1_000,
                side: OrderSide::Buy, quantity: Decimal::ONE }],
            &[
                ExecutionWindow { ts_ms: 2_000, open: Decimal::from(100), close: Decimal::from(100),
                    volume: Decimal::from(10), session_open: true },
                ExecutionWindow { ts_ms: 3_000, open: Decimal::ONE, close: Decimal::ONE,
                    volume: Decimal::from(10), session_open: true },
            ]).unwrap();
        assert_eq!(result.fills[0].price, Decimal::from(100));
        assert_eq!(result.fills[0].quantity, Decimal::ONE);
        assert_eq!(result.fills[0].fee, Decimal::new(1, 1));
        assert!(result.stopped_out);
        assert!(result.fills.iter().any(|fill| fill.forced_liquidation));
    }
}
