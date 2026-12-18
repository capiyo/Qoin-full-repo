//! On-demand Binance COIN-M aggregate-trade history for derivatives backtests.
//! Provider pages are bounded, event-time ordered, and never persisted to MongoDB.
use async_trait::async_trait;
use axum::{extract::State, http::{HeaderMap, StatusCode}, response::IntoResponse, Json};
use serde::Deserialize;
use serde_json::Value;
use std::{collections::VecDeque, time::Duration};

use crate::{models::{AppState, MarketEvent}, state_paced::{BacktestDataMode, DEFAULT_MODEL_VERSION},
    state_paced_backtest::{HistoricalStream, StreamingHistoricalWindowSource, WindowSourceMetadata}};

const BINANCE_COINM_AGG_TRADES: &str = "https://dapi.binance.com/dapi/v1/aggTrades";
const BINANCE_COINM_FUNDING: &str = "https://dapi.binance.com/dapi/v1/fundingRate";
const BINANCE_COINM_OPEN_INTEREST: &str = "https://dapi.binance.com/futures/data/openInterestHist";
const BINANCE_COINM_MARK_PRICE_KLINES: &str = "https://dapi.binance.com/dapi/v1/markPriceKlines";
const BINANCE_COINM_EXCHANGE_INFO: &str = "https://dapi.binance.com/dapi/v1/exchangeInfo";

#[derive(Debug, Clone)]
struct BinanceCoinMContractSpec {
    contract_size_quote: rust_decimal::Decimal,
    base_asset: String,
    quote_asset: String,
    margin_asset: String,
    tick_size: rust_decimal::Decimal,
    quantity_step: rust_decimal::Decimal,
}

async fn fetch_coinm_contract_spec(symbol: &str) -> Result<BinanceCoinMContractSpec, String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| "could not initialize Binance COIN-M instrument metadata client")?;
    let response = client.get(BINANCE_COINM_EXCHANGE_INFO)
        .header(reqwest::header::ACCEPT, "application/json")
        .send().await.map_err(|error| format!("Binance COIN-M exchange metadata request failed: {error}"))?;
    let status = response.status();
    let bytes = response.bytes().await
        .map_err(|error| format!("Binance COIN-M exchange metadata response failed: {error}"))?;
    if bytes.len() > 12_000_000 {
        return Err("Binance COIN-M exchange metadata exceeded the 12 MiB response limit".into());
    }
    if !status.is_success() {
        return Err(format!("Binance COIN-M exchange metadata returned HTTP {}", status.as_u16()));
    }
    let payload: Value = serde_json::from_slice(&bytes)
        .map_err(|_| "Binance COIN-M exchange metadata was not valid JSON")?;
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
    let filters = row.get("filters").and_then(Value::as_array)
        .ok_or_else(|| "Binance COIN-M contract metadata omitted filters".to_owned())?;
    let filter_decimal = |filter_type: &str, field: &str| -> Result<rust_decimal::Decimal, String> {
        let filter = filters.iter().find(|filter| filter.get("filterType").and_then(Value::as_str) == Some(filter_type))
            .ok_or_else(|| format!("Binance COIN-M contract omitted {filter_type}"))?;
        decimal_field(filter.get(field), field)
    };
    let tick_size = filter_decimal("PRICE_FILTER", "tickSize")?;
    let quantity_step = filter_decimal("LOT_SIZE", "stepSize")?;
    if contract_size_quote <= rust_decimal::Decimal::ZERO
        || tick_size <= rust_decimal::Decimal::ZERO
        || quantity_step <= rust_decimal::Decimal::ZERO {
        return Err("Binance COIN-M contract size, tick size and quantity step must be positive".into());
    }
    Ok(BinanceCoinMContractSpec {
        contract_size_quote, base_asset, quote_asset, margin_asset, tick_size, quantity_step,
    })
}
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
            || !symbol.bytes().all(|byte| byte.is_ascii_alphanumeric())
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

#[derive(Debug, Deserialize)]
pub(crate) struct BinanceCoinMStatePacedBacktestRequest {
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
}

pub(crate) async fn run_binance_coinm_state_paced_backtest(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(request): Json<BinanceCoinMStatePacedBacktestRequest>,
) -> impl IntoResponse {
    // COIN-M is an inverse contract: quantities are contracts and P&L/fees/funding
    // settle in the base asset. The shared cash-spot simulator currently assumes
    // base-asset units and quote-currency settlement. Refuse the run rather than
    // publish numerically plausible but financially incorrect results.
    let _ = (state, headers, request);
    (
        StatusCode::NOT_IMPLEMENTED,
        Json(serde_json::json!({
            "error": "Binance COIN-M history ingestion exists, but inverse-contract execution accounting is not implemented. Backtesting is disabled to prevent incorrect P&L.",
            "provider": "binance_coinm",
            "required_execution_model": "inverse_contracts_base_asset_settlement",
            "live_orders_submitted": false
        })),
    )
}

#[cfg(test)]
mod funding_query_tests {
    use super::funding_history_query;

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
