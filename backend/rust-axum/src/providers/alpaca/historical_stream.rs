//! Bounded, paginated Alpaca stock-bar history for provider-backed replay.
//! Bars are observations at candle close; the adapter never exposes an unfinished bar.
use async_trait::async_trait;
use axum::{extract::State, http::{HeaderMap, StatusCode}, response::IntoResponse, Json};
use serde::Deserialize;
use serde_json::Value;
use std::{collections::VecDeque, time::Duration};

use crate::{
    models::{AppState, MarketEvent},
    state_paced::BacktestDataMode,
    state_paced_backtest::{HistoricalStream, StreamingHistoricalWindowSource, WindowSourceMetadata},
};

const ALPACA_DATA_URL: &str = "https://data.alpaca.markets/v2/stocks";
const BAR_INTERVAL_MS: i64 = 5 * 60 * 1_000;
const WARMUP_MS: i64 = 60 * 60 * 1_000;
const CLOSED_BAR_GUARD_MS: i64 = BAR_INTERVAL_MS;
const MAX_RESPONSE_BYTES: usize = 8 * 1024 * 1024;

#[derive(Debug, Deserialize)]
pub(crate) struct AlpacaStatePacedBacktestRequest {
    pub symbol: String,
    pub from_ms: i64,
    pub to_ms: i64,
    pub max_events: Option<i64>,
}

pub(crate) struct AlpacaHistoricalStream {
    http: reqwest::Client,
    symbol: String,
    api_key: String,
    secret_key: String,
    feed: String,
    cursor: Option<String>,
    start_ms: i64,
    end_ms: i64,
    previous_ts_ms: Option<i64>,
    pending: VecDeque<MarketEvent>,
    finished: bool,
    events_seen: usize,
}

impl AlpacaHistoricalStream {
    pub(crate) fn new(symbol: String, start_ms: i64, end_ms: i64) -> Result<Self, String> {
        let symbol = symbol.trim().to_ascii_uppercase();
        if symbol.is_empty() || symbol.len() > 16
            || !symbol.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
            || start_ms <= 0 || end_ms <= start_ms
            || end_ms > chrono::Utc::now().timestamp_millis().saturating_sub(CLOSED_BAR_GUARD_MS)
        {
            return Err("Alpaca history requires a valid stock symbol and a bounded range ending at least five minutes behind server time".into());
        }
        let api_key = std::env::var("ALPACA_API_KEY_ID")
            .or_else(|_| std::env::var("ALPACA_API_KEY"))
            .map_err(|_| "Alpaca historical data requires ALPACA_API_KEY_ID")?;
        let secret_key = std::env::var("ALPACA_API_SECRET_KEY")
            .or_else(|_| std::env::var("ALPACA_API_SECRET"))
            .map_err(|_| "Alpaca historical data requires ALPACA_API_SECRET_KEY")?;
        if api_key.trim().is_empty() || secret_key.trim().is_empty() {
            return Err("Alpaca historical API credentials cannot be empty".into());
        }
        let feed = std::env::var("ALPACA_DATA_FEED").unwrap_or_else(|_| "iex".into());
        if !matches!(feed.as_str(), "iex" | "sip" | "delayed_sip" | "boats" | "overnight") {
            return Err("ALPACA_DATA_FEED must be a supported Alpaca stock feed".into());
        }
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(20))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|_| "could not initialize Alpaca historical HTTP client")?;
        Ok(Self {
            http, symbol, api_key, secret_key, feed, cursor: None,
            start_ms, end_ms, previous_ts_ms: None, pending: VecDeque::new(),
            finished: false, events_seen: 0,
        })
    }

    async fn load_page(&mut self) -> Result<(), String> {
        if self.finished { return Ok(()); }
        let start = chrono::DateTime::<chrono::Utc>::from_timestamp_millis(self.start_ms)
            .ok_or("Alpaca history start timestamp is invalid")?.to_rfc3339();
        let end = chrono::DateTime::<chrono::Utc>::from_timestamp_millis(self.end_ms)
            .ok_or("Alpaca history end timestamp is invalid")?.to_rfc3339();
        let mut request = self.http.get(format!("{ALPACA_DATA_URL}/{}/bars", self.symbol))
            .query(&[
                ("timeframe", "5Min"), ("start", start.as_str()), ("end", end.as_str()),
                ("limit", "10000"), ("adjustment", "raw"), ("feed", self.feed.as_str()),
                ("sort", "asc"),
            ])
            .header("APCA-API-KEY-ID", &self.api_key)
            .header("APCA-API-SECRET-KEY", &self.secret_key)
            .header(reqwest::header::ACCEPT, "application/json");
        if let Some(token) = self.cursor.as_deref() {
            request = request.query(&[("page_token", token)]);
        }
        let response = request.send().await
            .map_err(|error| format!("Alpaca historical bars request failed: {error}"))?;
        let status = response.status();
        let bytes = response.bytes().await
            .map_err(|error| format!("Alpaca historical bars response read failed: {error}"))?;
        if bytes.len() > MAX_RESPONSE_BYTES {
            return Err("Alpaca historical bars page exceeded the 8 MiB response limit".into());
        }
        if !status.is_success() {
            return Err(format!("Alpaca historical bars API returned HTTP {}", status.as_u16()));
        }
        let body: Value = serde_json::from_slice(&bytes)
            .map_err(|_| "Alpaca historical bars response was not valid JSON")?;
        let rows = body.get("bars").and_then(Value::as_array)
            .ok_or("Alpaca historical response omitted its bars array")?;
        let mut next_cursor = body.get("next_page_token").and_then(Value::as_str)
            .filter(|token| !token.is_empty()).map(str::to_owned);
        if rows.is_empty() { next_cursor = None; }
        for (index, row) in rows.iter().enumerate() {
            let timestamp = row.get("t").and_then(Value::as_str)
                .and_then(|raw| chrono::DateTime::parse_from_rfc3339(raw).ok())
                .map(|time| time.timestamp_millis())
                .ok_or_else(|| format!("Alpaca bar {index} omitted a valid RFC3339 timestamp"))?;
            // Alpaca timestamps candle opens. A candle is only observable at its close.
            let close_ts = timestamp.saturating_add(BAR_INTERVAL_MS);
            if close_ts < self.start_ms || close_ts > self.end_ms { continue; }
            if self.previous_ts_ms.is_some_and(|previous| close_ts <= previous) {
                return Err("Alpaca historical bars are not strictly chronological".into());
            }
            let close = row.get("c").and_then(Value::as_f64)
                .filter(|value| value.is_finite() && *value > 0.0)
                .ok_or_else(|| format!("Alpaca bar {index} contained an invalid close price"))?;
            let volume = row.get("v").and_then(Value::as_f64)
                .filter(|value| value.is_finite() && *value >= 0.0)
                .ok_or_else(|| format!("Alpaca bar {index} contained invalid volume"))?;
            self.pending.push_back(MarketEvent {
                event_id: format!("alpaca_bar:{close_ts:020}"),
                venue: "alpaca".into(),
                symbol: self.symbol.clone(),
                event_type: "bar".into(),
                ts_ms: close_ts,
                price: Some(close),
                size: Some(volume),
                side: None,
                bid: None,
                ask: None,
                bid_size: None,
                ask_size: None,
                funding_rate: None,
                open_interest: None,
                liquidation_side: None,
            });
            self.previous_ts_ms = Some(close_ts);
            self.events_seen += 1;
        }
        self.cursor = next_cursor;
        if self.cursor.is_none() || rows.is_empty() { self.finished = true; }
        Ok(())
    }
}

#[async_trait]
impl HistoricalStream for AlpacaHistoricalStream {
    async fn next_event(&mut self) -> Result<Option<MarketEvent>, String> {
        loop {
            if let Some(event) = self.pending.pop_front() { return Ok(Some(event)); }
            if self.finished { return Ok(None); }
            self.load_page().await?;
            if self.events_seen > 1_000_000 {
                return Err("Alpaca historical stream exceeded its one-million-bar safety ceiling".into());
            }
        }
    }
}

pub(crate) async fn run_alpaca_state_paced_backtest(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(request): Json<AlpacaStatePacedBacktestRequest>,
) -> impl IntoResponse {
    let owner_uid = match crate::handlers::authenticated_owner_uid_or_backtest_worker(&state, &headers).await {
        Ok(uid) => uid,
        Err(status) => return (status, Json(serde_json::json!({"error":"valid Qoin sign-in is required"}))),
    };
    let symbol = request.symbol.trim().to_ascii_uppercase();
    let max_events = request.max_events.unwrap_or(250_000);
    if !(1..=1_000_000).contains(&max_events) {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"max_events must be between 1 and 1000000"})));
    }
    let warmup_start_ms = request.from_ms.saturating_sub(WARMUP_MS).max(1);
    let canonical = match crate::state_paced_backtest::resolve_canonical_market_instrument(
        &state.market_instrument_definitions, "alpaca", &symbol,
    ).await {
        Ok(definition) => definition,
        Err(error) => return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({"error":error}))),
    };
    if canonical.market_class != crate::market_instrument::MarketClass::Equity
        && canonical.market_class != crate::market_instrument::MarketClass::Etf {
        return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({"error":"Alpaca historical bars support canonical equity and ETF instruments only"})));
    }
    let market_profile = match crate::state_paced_backtest::market_profile_for_definition(&canonical) {
        Ok(profile) => profile,
        Err(error) => return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({"error":error}))),
    };
    let metadata = WindowSourceMetadata {
        provider: "alpaca_stock_bars".into(), dataset_id: None, symbol: symbol.clone(),
        venue: "alpaca".into(), instrument_id: Some(canonical.instrument_id.clone()),
        market_profile: Some(market_profile), data_mode: BacktestDataMode::Proxy,
        range_start_ms: Some(warmup_start_ms), range_end_ms: Some(request.to_ms),
    };
    let stream = match AlpacaHistoricalStream::new(symbol, warmup_start_ms, request.to_ms) {
        Ok(stream) => stream,
        Err(error) => return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":error}))),
    };
    let mut source = match StreamingHistoricalWindowSource::new(metadata, stream, max_events) {
        Ok(source) => source,
        Err(error) => return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":error}))),
    };
    let mut config = state.state_paced_config.clone();
    config.window_ms = BAR_INTERVAL_MS;
    config.max_feed_gap_ms = 60 * 60 * 1_000;
    let mut result = match crate::state_paced_backtest::run_state_paced_backtest(
        &mut source, &config, &state.signal_config, DEFAULT_MODEL_VERSION,
    ).await {
        Ok(result) => result,
        Err(error) => return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({"error":error}))),
    };
    if result.valid_windows < config.min_valid_windows {
        return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({
            "error":"insufficient valid state-paced windows for a meaningful backtest",
            "valid_windows":result.valid_windows,
            "required_valid_windows":config.min_valid_windows
        })));
    }
    if let Some(run_config) = result.run.config.as_object_mut() {
        run_config.insert("owner_uid".into(), serde_json::json!(owner_uid));
        run_config.insert("source_kind".into(), serde_json::json!("provider_historical_stream"));
        run_config.insert("provider".into(), serde_json::json!("alpaca"));
        run_config.insert("asset_class".into(), serde_json::json!("equities"));
        run_config.insert("bar_interval".into(), serde_json::json!("5Min"));
        run_config.insert("warmup_start_ms".into(), serde_json::json!(warmup_start_ms));
        run_config.insert("requested_start_ms".into(), serde_json::json!(request.from_ms));
        run_config.insert("requested_end_ms".into(), serde_json::json!(request.to_ms));
        run_config.insert("market_data_limitations".into(), serde_json::json!(
            "Five-minute OHLCV close observations; no trade aggressor side, bid/ask, order-book depth, or intrabar path is inferred."
        ));
        run_config.insert("live_orders_submitted".into(), serde_json::json!(false));
    }
    result.run.run_id = crate::state_paced_backtest::deterministic_backtest_run_id(
        &result.run.dataset_hash, &result.run.model_version, &result.run.config,
    );
    (StatusCode::OK, Json(serde_json::json!({
        "run":result.run, "events_processed":result.events_processed,
        "windows_processed":result.windows_processed, "valid_windows":result.valid_windows,
        "decisions":result.decisions, "adaptive_learning_snapshot":result.adaptive_learning_snapshot,
        "provider":"alpaca", "warmup_start_ms":warmup_start_ms,
        "requested_range":{"from_ms":request.from_ms,"to_ms":request.to_ms},
        "execution":{"mode":"research_only","orders_submitted":false}
    })))
}
