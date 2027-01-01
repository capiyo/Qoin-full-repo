//! Bounded, paginated Alpaca stock-bar history for provider-backed replay.
//! Bars are observations at candle close; the adapter never exposes an unfinished bar.
use async_trait::async_trait;
use axum::{extract::State, http::{HeaderMap, StatusCode}, response::IntoResponse, Json};
use serde::Deserialize;
use serde_json::Value;
use std::{collections::VecDeque, time::Duration};

use super::calendar;

use crate::{
    models::{AppState, MarketEvent},
    state_paced::{BacktestDataMode, DEFAULT_MODEL_VERSION},
    state_paced_backtest::{HistoricalStream, StreamingHistoricalWindowSource, WindowSourceMetadata},
};

const DEFAULT_ALPACA_DATA_URL: &str = "https://data.alpaca.markets";
const ALPACA_STOCKS_PATH: &str = "/v2/stocks";
const BAR_INTERVAL_MS: i64 = 5 * 60 * 1_000;
const ALPACA_CONTEXT_LOOKBACK_MS: i64 = 60 * 60 * 1_000;
const CLOSED_BAR_GUARD_MS: i64 = BAR_INTERVAL_MS;
const MAX_RESPONSE_BYTES: usize = 8 * 1024 * 1024;

#[derive(Debug, Deserialize)]
pub(crate) struct AlpacaStatePacedBacktestRequest {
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
    pub cost_overrides: Option<crate::providers::cost_schedule::ProviderCostOverrides>,
    pub account_id: Option<String>,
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
        // Render deployments may use Alpaca's documented APCA_* credential
        // names. Keep the older Qoin names as fallbacks for existing deployments.
        let api_key = std::env::var("APCA_API_KEY_ID")
            .or_else(|_| std::env::var("ALPACA_API_KEY_ID"))
            .or_else(|_| std::env::var("ALPACA_API_KEY"))
            .map_err(|_| "Alpaca historical data requires APCA_API_KEY_ID")?;
        let secret_key = std::env::var("APCA_API_SECRET_KEY")
            .or_else(|_| std::env::var("ALPACA_API_SECRET_KEY"))
            .or_else(|_| std::env::var("ALPACA_API_SECRET"))
            .map_err(|_| "Alpaca historical data requires APCA_API_SECRET_KEY")?;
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
        let data_url = std::env::var("ALPACA_DATA_URL")
            .unwrap_or_else(|_| DEFAULT_ALPACA_DATA_URL.to_owned());
        let data_url = data_url.trim_end_matches('/');
        // Restrict the configurable origin to Alpaca's official data host.
        // This prevents a deployment variable from turning this adapter into an SSRF client.
        if data_url != DEFAULT_ALPACA_DATA_URL {
            return Err("ALPACA_DATA_URL must be https://data.alpaca.markets".into());
        }
        let mut request = self.http.get(format!("{data_url}{ALPACA_STOCKS_PATH}/{}/bars", self.symbol))
            .query(&[
                ("timeframe", "5Min"), ("start", start.as_str()), ("end", end.as_str()),
                ("limit", "10000"), ("adjustment", "split"), ("feed", self.feed.as_str()),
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
            if !calendar::is_regular_session_bar_close(close_ts) { continue; }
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
    if request.from_ms <= 0 || request.to_ms <= request.from_ms {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"from_ms must be positive and to_ms must be greater than from_ms"})));
    }
    if !calendar::contains_trading_session(request.from_ms, request.to_ms) {
        return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({"error":"requested range contains no NYSE regular trading session within the supported 2015–2035 calendar"})));
    }
    let context_start_ms = request.from_ms.saturating_sub(ALPACA_CONTEXT_LOOKBACK_MS).max(1);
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
        provider: "alpaca_stock_bars".into(), dataset_id: Some("alpaca_adjustment_split_v1".into()), symbol: symbol.clone(),
        venue: "alpaca".into(), instrument_id: Some(canonical.instrument_id.clone()),
        market_profile: Some(market_profile), data_mode: BacktestDataMode::Proxy,
        range_start_ms: Some(context_start_ms), range_end_ms: Some(request.to_ms),
    };
    let captured_events = crate::state_paced_backtest::new_captured_event_buffer();
    let first_stream = match AlpacaHistoricalStream::new(symbol.clone(), context_start_ms, request.to_ms) {
        Ok(stream) => stream,
        Err(error) => return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":error}))),
    };
    let capturing_stream = crate::state_paced_backtest::CapturingHistoricalStream::new(first_stream, captured_events.clone());
    let mut source = match StreamingHistoricalWindowSource::new(metadata, capturing_stream, max_events) {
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
    drop(source);
    let captured_events = match crate::state_paced_backtest::take_captured_events(captured_events) {
        Ok(events) => events,
        Err(error) => return (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({"error":error}))),
    };
    if let Err(error) = crate::state_paced_backtest::annotate_realized_next_window_direction(&mut result.decisions, &    captured_events, config.window_ms) {
        return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({"error":error})));
    }
    let replay_events = captured_events.into_iter().map(|event| crate::backtest_execution::ReplayEvent {
        event_id:event.event_id, venue:event.venue, symbol:event.symbol,
        event_type:event.event_type, ts_ms:event.ts_ms, price:event.price, size:event.size,
        side:event.side, bid:event.bid, ask:event.ask, bid_size:event.bid_size,
        ask_size:event.ask_size, funding_rate:event.funding_rate,
        open_interest:event.open_interest, liquidation_side:event.liquidation_side,
    }).collect::<Vec<_>>();
    if let Some(run_config) = result.run.config.as_object_mut() {
        run_config.insert("adjustment_mode".into(), serde_json::json!("split"));
        run_config.insert("session_calendar".into(), serde_json::json!("NYSE America/New_York 2015-2035"));
        run_config.insert("regular_session_only".into(), serde_json::json!(true));
        run_config.insert("context_start_ms".into(), serde_json::json!(context_start_ms));
        run_config.insert("requested_start_ms".into(), serde_json::json!(request.from_ms));
        run_config.insert("requested_end_ms".into(), serde_json::json!(request.to_ms));
        run_config.insert("live_orders_submitted".into(), serde_json::json!(false));
    }
    let durable_account_cost_overrides = match crate::cost_schedule_api::load_account_cost_overrides(
        &state, &owner_uid, "alpaca", request.account_id.as_deref(),
    ).await {
        Ok(value) => value,
        Err(status) => return (status, Json(serde_json::json!({"error":"durable account cost overrides unavailable or invalid"}))),
    };
    let cost_schedule = match crate::providers::cost_schedule::resolve_for_run_with_account(
        crate::providers::alpaca::cost_schedule::default_schedule(&canonical.instrument_id, request.account_id.as_deref()),
        durable_account_cost_overrides.as_ref(), request.cost_overrides.as_ref(), request.fee_bps, request.slippage_bps,
    ) {
        Ok(schedule) => schedule,
        Err(error) => return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":error}))),
    };
    let initial_capital = request.initial_capital.unwrap_or(10_000.0);
    let fee_bps = cost_schedule.commission.value.unwrap_or(10.0);
    let slippage_bps = cost_schedule.slippage.value.unwrap_or(5.0);
    let spread_bps = cost_schedule.spread.value.unwrap_or(5.0);
    let latency_ms = request.latency_ms.unwrap_or(0);
    let max_participation_rate = request.max_participation_rate.unwrap_or(0.10);
    let market_impact_bps = request.market_impact_bps.unwrap_or(5.0);
    if canonical.quote_currency != "USD" || canonical.settlement_currency != "USD" {
        return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({
            "error":"Alpaca Decimal execution currently requires USD-quoted instruments; no unobserved FX conversion is inferred"
        })));
    }
    let instrument = crate::broker_contract::InstrumentSpec {
        instrument_id: canonical.instrument_id.clone(),
        broker_id: "alpaca".into(),
        venue_id: canonical.venue_id.clone(),
        broker_symbol: canonical.native_symbol.clone(),
        asset_class: crate::broker_contract::AssetClass::Equity,
        base_currency: canonical.base_currency.clone(),
        quote_currency: canonical.quote_currency.clone(),
        settlement_currency: canonical.settlement_currency.clone(),
        quantity_unit: crate::broker_contract::QuantityUnit::Shares,
        contract_multiplier: canonical.contract_multiplier,
        tick_size: canonical.tick_size,
        quantity_step: canonical.quantity_step,
        minimum_quantity: canonical.quantity_step,
        minimum_notional: None,
        price_currency_to_account_rate: rust_decimal::Decimal::ONE,
        conversion_rate_observed_at_ms: request.to_ms,
        derivative_definition: None,
    };
    let decimal = |value: f64| value.to_string().parse::<rust_decimal::Decimal>()
        .map_err(|_| "execution assumption cannot be represented as Decimal".to_owned());
    let taker_fee = match decimal(fee_bps) {
        Ok(value) => value,
        Err(error) => return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":error}))),
    };
    let combined_slippage = match decimal(slippage_bps + market_impact_bps) {
        Ok(value) => value,
        Err(error) => return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":error}))),
    };
    let participation = match decimal(max_participation_rate) {
        Ok(value) => value,
        Err(error) => return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":error}))),
    };
    let assumptions = crate::backtest_execution::ExecutionAssumptions {
        maker_fee_bps: taker_fee,
        taker_fee_bps: taker_fee,
        spread_bps: match decimal(spread_bps) { Ok(value) => value, Err(error) => return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":error}))) },
        slippage_bps: combined_slippage,
        latency_ms,
        max_participation: participation,
        leverage: match decimal(cost_schedule.execution_leverage()) { Ok(value) => value, Err(error) => return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":error}))) },
        maintenance_margin_rate: match decimal(cost_schedule.maintenance_margin.value.unwrap_or(0.0)) { Ok(value) => value, Err(error) => return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":error}))) },
        stop_out_equity_to_margin: rust_decimal::Decimal::ONE,
        contract_model: crate::backtest_execution::ExecutionContractModel::Equity,
        remainder_policy: crate::backtest_execution::RemainderPolicy::Cancel,
        allow_fractional_equity_shares: true,
        allow_short: false,
        account_currency: "USD".into(),
        calendar_id: "NYSE America/New_York 2015-2035 regular sessions".into(),
    };
    let initial_equity = match decimal(initial_capital) {
        Ok(value) => value,
        Err(error) => return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":error}))),
    };
    let execution = match crate::backtest_execution::replay_with_decimal_provider_execution_with_funding_assumption(
        replay_events, &result.decisions, DEFAULT_MODEL_VERSION, &instrument, assumptions,
        initial_equity, false, calendar::is_regular_session_bar_close, cost_schedule.funding.value,
    ) {
        Ok(value) => value,
        Err(error) => return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({"error":error}))),
    };
    if let Some(run_config) = result.run.config.as_object_mut() {
        run_config.insert("execution_assumptions".into(), serde_json::json!({
            "initial_capital":initial_capital, "fee_bps":fee_bps, "spread_bps":0.0,
            "slippage_bps":slippage_bps, "market_impact_bps":market_impact_bps,
            "simulator_slippage_bps":slippage_bps + market_impact_bps,
            "latency_ms":latency_ms, "max_participation_rate":max_participation_rate,
            "instrument_spec":instrument, "shared_decimal_assumptions":execution.assumptions,
            "market_data":"five-minute OHLCV close observations; no aggressor side, bid/ask, order-book depth, or intrabar path is available",
            "liquidity_assumption":"reported bar volume is used only as a participation-cap proxy",
            "live_orders_submitted":false
        }));
    }
    result.run.aggregate_metrics["execution"] = serde_json::json!({
        "mode":"simulated_only","orders_submitted":false,"fills":execution.fills.len(),
        "trade_count":execution.trade_count,"initial_capital":execution.initial_capital,
        "final_equity":execution.final_equity,"net_pnl":execution.net_pnl,
        "net_return_pct":execution.net_return_pct,"max_drawdown_pct":execution.max_drawdown_pct,
        "win_rate_pct":execution.win_rate_pct,"profit_factor":execution.profit_factor,
        "fees_paid":execution.fees_paid,"slippage_paid":execution.slippage_paid,
        "market_impact_paid":execution.market_impact_paid
    });
    crate::state_paced_backtest::annotate_execution_decision_sizes(&mut result.decisions, &execution.fills);
    crate::backtest_diagnostics::augment_run_metrics(&mut result.run, &execution, &result.decisions, &symbol);

    if let Some(run_config) = result.run.config.as_object_mut() {
        run_config.insert("owner_uid".into(), serde_json::json!(owner_uid));
        run_config.insert("source_kind".into(), serde_json::json!("provider_historical_stream"));
        run_config.insert("provider".into(), serde_json::json!("alpaca"));
        run_config.insert("asset_class".into(), serde_json::json!("equities"));
        run_config.insert("bar_interval".into(), serde_json::json!("5Min"));
        run_config.insert("market_data_limitations".into(), serde_json::json!(
            "Five-minute OHLCV close observations; no trade aggressor side, bid/ask, order-book depth, or intrabar path is inferred."
        ));
        run_config.insert("live_orders_submitted".into(), serde_json::json!(false));
    }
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
                tracing::error!(error=%error,run_id=%result.run.run_id,"Alpaca stream backtest fill persistence failed");
                return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"backtest fill persistence failed; result was not published"})));
            }
        };
        if persisted_fill_count != execution.fills.len() {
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
            tracing::error!(error=%error,run_id=%result.run.run_id,"Alpaca stream backtest metadata persistence failed");
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"backtest run metadata persistence failed"})));
        }
        if let Err(error) = crate::state_paced_backtest::prune_backtest_runs(
            &state.backtest_runs, state.state_paced_config.backtest_retention,
        ).await {
            tracing::error!(error=%error,"Alpaca state-paced backtest retention cleanup failed");
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"backtest run retention cleanup failed"})));
        }
    }
    const DECISION_RESPONSE_LIMIT: usize = 5_000;
    let decisions_total_count = result.decisions.len();
    if result.decisions.len() > DECISION_RESPONSE_LIMIT {
        result.decisions.drain(0..result.decisions.len() - DECISION_RESPONSE_LIMIT);
    }
    let mut payload = serde_json::to_value(result).unwrap_or_default();
    if let Some(object) = payload.as_object_mut() {
        object.insert("decisions_total_count".into(), serde_json::json!(decisions_total_count));
        object.insert("decisions_truncated".into(), serde_json::json!(decisions_total_count > DECISION_RESPONSE_LIMIT));
        object.insert("execution".into(), serde_json::json!({
            "mode":"simulated_only","orders_submitted":false,
            "fills":execution.fills.iter().rev().take(1_000).cloned().collect::<Vec<_>>(),
            "fills_total":execution.fills.len(),"fills_truncated":execution.fills.len() > 1_000,
            "equity_curve":execution.equity_curve,"final_equity":execution.final_equity,
            "net_pnl":execution.net_pnl,"net_return_pct":execution.net_return_pct,
            "max_drawdown_pct":execution.max_drawdown_pct,"trade_count":execution.trade_count,
            "win_rate_pct":execution.win_rate_pct,"profit_factor":execution.profit_factor,
            "fees_paid":execution.fees_paid,"slippage_paid":execution.slippage_paid,
            "market_impact_paid":execution.market_impact_paid,"assumptions":execution.assumptions
        }));
    }
    (StatusCode::OK, Json(payload))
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
    fn alpaca_equity_fill_fee_and_maintenance_stop_out_use_share_spec() {
        let instrument = crate::broker_contract::InstrumentSpec {
            instrument_id: "alpaca:AAPL".into(), broker_id: "alpaca".into(),
            venue_id: "alpaca".into(), broker_symbol: "AAPL".into(),
            asset_class: AssetClass::Equity, base_currency: None,
            quote_currency: "USD".into(), settlement_currency: "USD".into(),
            quantity_unit: QuantityUnit::Shares, contract_multiplier: Decimal::ONE,
            tick_size: Decimal::new(1, 2), quantity_step: Decimal::new(1, 3),
            minimum_quantity: Decimal::new(1, 3), minimum_notional: None,
            price_currency_to_account_rate: Decimal::ONE, conversion_rate_observed_at_ms: 1,
            derivative_definition: None,
        };
        let assumptions = ExecutionAssumptions {
            maker_fee_bps: Decimal::from(10), taker_fee_bps: Decimal::from(10),
            spread_bps: Decimal::ZERO, slippage_bps: Decimal::ZERO, latency_ms: 0,
            max_participation: Decimal::ONE, leverage: Decimal::ONE,
            maintenance_margin_rate: Decimal::new(25, 2),
            stop_out_equity_to_margin: Decimal::ONE,
            contract_model: ExecutionContractModel::Equity,
            remainder_policy: RemainderPolicy::Cancel, allow_fractional_equity_shares: true,
            allow_short: false, account_currency: "USD".into(), calendar_id: "NYSE regular session".into(),
        };
        let result = simulate_provider_execution(&instrument, assumptions, Decimal::from(100),
            &[ExecutionIntent { decision_id: "alpaca-known-fill".into(), decision_ts_ms: 1_000,
                side: OrderSide::Buy, quantity: Decimal::ONE }],
            &[
                ExecutionWindow { ts_ms: 2_000, open: Decimal::from(100), close: Decimal::from(100),
                    volume: Decimal::from(10), session_open: true },
                ExecutionWindow { ts_ms: 3_000, open: Decimal::new(1, 1), close: Decimal::new(1, 1),
                    volume: Decimal::from(10), session_open: true },
            ]).unwrap();
        assert_eq!(result.fills[0].price, Decimal::from(100));
        assert_eq!(result.fills[0].quantity, Decimal::ONE);
        assert_eq!(result.fills[0].fee, Decimal::new(1, 1));
        assert!(result.stopped_out);
        assert!(result.fills.iter().any(|fill| fill.forced_liquidation));
    }
}
