//! On-demand Binance USD-M aggregate-trade history for derivatives backtests.
//! Provider pages are bounded, event-time ordered, and never persisted to MongoDB.
use async_trait::async_trait;
use axum::{extract::State, http::{HeaderMap, StatusCode}, response::IntoResponse, Json};
use serde::Deserialize;
use serde_json::Value;
use std::{collections::VecDeque, time::Duration};

use crate::{models::{AppState, MarketEvent}, state_paced::{BacktestDataMode, DEFAULT_MODEL_VERSION},
    state_paced_backtest::{HistoricalStream, StreamingHistoricalWindowSource, WindowSourceMetadata}};

const BINANCE_FUTURES_AGG_TRADES: &str = "https://fapi.binance.com/fapi/v1/aggTrades";
const PAGE_LIMIT: u16 = 1_000;
const LIVE_OVERLAP_GUARD_MS: i64 = 5 * 60 * 1_000;

pub(crate) struct BinanceUsdMHistoricalStream {
    http: reqwest::Client,
    symbol: String,
    from_ms: i64,
    to_ms: i64,
    next_from_id: Option<u64>,
    previous_ts_ms: Option<i64>,
    pending: VecDeque<MarketEvent>,
    finished: bool,
}

impl BinanceUsdMHistoricalStream {
    pub(crate) fn new(symbol: String, from_ms: i64, to_ms: i64) -> Result<Self, String> {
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
            http, symbol, from_ms, to_ms, next_from_id: None,
            previous_ts_ms: None, pending: VecDeque::new(), finished: false,
        })
    }

    async fn load_page(&mut self) -> Result<bool, String> {
        if self.finished { return Ok(false); }
        let mut query = url::form_urlencoded::Serializer::new(String::new());
        query.append_pair("symbol", &self.symbol);
        query.append_pair("limit", &PAGE_LIMIT.to_string());
        if let Some(from_id) = self.next_from_id {
            query.append_pair("fromId", &from_id.to_string());
        } else {
            query.append_pair("startTime", &self.from_ms.to_string());
            query.append_pair("endTime", &self.to_ms.to_string());
        }
        let encoded_query = query.finish();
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
        loop {
            if let Some(event) = self.pending.pop_front() {
                return Ok(Some(event));
            }
            if !self.load_page().await? {
                return Ok(None);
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
    pub initial_capital: Option<f64>,
    pub fee_bps: Option<f64>,
    pub slippage_bps: Option<f64>,
    pub latency_ms: Option<i64>,
    pub max_participation_rate: Option<f64>,
    pub market_impact_bps: Option<f64>,
}

pub(crate) async fn run_binance_usdm_state_paced_backtest(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(request): Json<BinanceUsdMStatePacedBacktestRequest>,
) -> impl IntoResponse {
    let owner_uid = match crate::handlers::authenticated_owner_uid(&state, &headers).await {
        Ok(uid) => uid,
        Err(status) => return (status, Json(serde_json::json!({"error":"valid Qoin sign-in is required"}))),
    };
    let symbol = request.symbol.trim().to_ascii_uppercase();
    let max_events = request.max_events.unwrap_or(250_000);
    if !(1..=1_000_000).contains(&max_events) {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"max_events must be between 1 and 1000000"})));
    }
    let metadata = WindowSourceMetadata {
        provider: "binance_usdm_aggregate_trades".into(),
        dataset_id: None,
        symbol: symbol.clone(),
        venue: "binance_usdm".into(),
        data_mode: BacktestDataMode::TradeLevel,
        range_start_ms: Some(request.from_ms),
        range_end_ms: Some(request.to_ms),
    };
    let first_stream = match BinanceUsdMHistoricalStream::new(symbol.clone(), request.from_ms, request.to_ms) {
        Ok(stream) => stream,
        Err(error) => return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":error}))),
    };
    let mut source = match StreamingHistoricalWindowSource::new(metadata, first_stream, max_events) {
        Ok(source) => source,
        Err(error) => return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":error}))),
    };
    let mut result = match crate::state_paced_backtest::run_state_paced_backtest(
        &mut source, &state.state_paced_config, &state.signal_config, DEFAULT_MODEL_VERSION,
    ).await {
        Ok(result) => result,
        Err(error) => return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({"error":error}))),
    };

    // Re-fetch bounded pages for the fill pass instead of retaining a second
    // raw event archive. The simulator input is capped by max_events.
    let mut execution_stream = match BinanceUsdMHistoricalStream::new(symbol, request.from_ms, request.to_ms) {
        Ok(stream) => stream,
        Err(error) => return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":error}))),
    };
    let mut replay_events = Vec::new();
    while let Some(event) = match execution_stream.next_event().await {
        Ok(event) => event,
        Err(error) => return (StatusCode::BAD_GATEWAY, Json(serde_json::json!({"error":error}))),
    } {
        if replay_events.len() as i64 >= max_events {
            return (StatusCode::PAYLOAD_TOO_LARGE, Json(serde_json::json!({"error":"Binance history exceeded max_events during execution replay"})));
        }
        replay_events.push(crate::backtest::ReplayEvent {
            event_id:event.event_id, venue:event.venue, symbol:event.symbol,
            event_type:event.event_type, ts_ms:event.ts_ms, price:event.price, size:event.size,
            side:event.side, bid:event.bid, ask:event.ask, bid_size:event.bid_size,
            ask_size:event.ask_size, funding_rate:event.funding_rate,
            open_interest:event.open_interest, liquidation_side:event.liquidation_side,
        });
    }
    let execution = match crate::backtest::replay_with_state_paced_decisions(
        replay_events, &result.decisions, DEFAULT_MODEL_VERSION,
        request.initial_capital.unwrap_or(10_000.0), request.fee_bps.unwrap_or(10.0),
        request.slippage_bps.unwrap_or(5.0), request.latency_ms.unwrap_or(0),
        request.max_participation_rate.unwrap_or(0.10), request.market_impact_bps.unwrap_or(5.0),
    ) {
        Ok(value) => value,
        Err(error) => return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({"error":error}))),
    };
    if let Some(config) = result.run.config.as_object_mut() {
        config.insert("owner_uid".into(), serde_json::json!(owner_uid));
        config.insert("source_kind".into(), serde_json::json!("provider_historical_stream"));
        config.insert("asset_class".into(), serde_json::json!("derivatives"));
        config.insert("provider".into(), serde_json::json!("binance_usdm"));
        config.insert("execution_assumptions".into(), serde_json::json!({
            "initial_capital":request.initial_capital.unwrap_or(10_000.0),
            "fee_bps":request.fee_bps.unwrap_or(10.0),
            "slippage_bps":request.slippage_bps.unwrap_or(5.0),
            "latency_ms":request.latency_ms.unwrap_or(0),
            "max_participation_rate":request.max_participation_rate.unwrap_or(0.10),
            "market_impact_bps":request.market_impact_bps.unwrap_or(5.0),
            "market_data":"aggregate trades only; funding, open interest and mark price are not supplied by this feed"
        }));
    }
    result.run.aggregate_metrics["execution"] = serde_json::json!({
        "mode":"simulated_only","orders_submitted":false,"fills":execution.fills.len(),
        "trade_count":execution.trade_count,"initial_capital":execution.initial_capital,
        "final_equity":execution.final_equity,"net_pnl":execution.net_pnl,
        "net_return_pct":execution.net_return_pct,"max_drawdown_pct":execution.max_drawdown_pct,
        "sharpe_ratio":execution.sharpe_ratio,"win_rate_pct":execution.win_rate_pct,
        "profit_factor":execution.profit_factor,"fees_paid":execution.fees_paid,
        "slippage_paid":execution.slippage_paid,"market_impact_paid":execution.market_impact_paid
    });
    result.run.run_id = crate::state_paced_backtest::deterministic_backtest_run_id(
        &result.run.dataset_hash, &result.run.model_version, &result.run.config,
    );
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
    let mut payload = serde_json::to_value(result).unwrap_or_default();
    if let Some(object) = payload.as_object_mut() {
        object.insert("execution".into(), serde_json::json!({
            "mode":"simulated_only","orders_submitted":false,"fills":execution.fills,
            "equity_curve":execution.equity_curve,"final_equity":execution.final_equity,
            "net_pnl":execution.net_pnl,"net_return_pct":execution.net_return_pct,
            "max_drawdown_pct":execution.max_drawdown_pct,"trade_count":execution.trade_count,
            "win_rate_pct":execution.win_rate_pct,"profit_factor":execution.profit_factor,
            "fees_paid":execution.fees_paid,"slippage_paid":execution.slippage_paid,
            "assumptions":execution.assumptions
        }));
    }
    (StatusCode::OK, Json(payload))
}
