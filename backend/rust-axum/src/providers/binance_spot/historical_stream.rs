//! On-demand Binance Spot aggregate-trade history for cash-spot backtests.
//! Provider pages are bounded, event-time ordered, and never persisted to MongoDB.
use async_trait::async_trait;
use axum::{extract::State, http::{HeaderMap, StatusCode}, response::IntoResponse, Json};
use serde_json::Value;
use std::{collections::VecDeque, time::Duration};

use super::config::*;
use crate::{models::{AppState, MarketEvent}, state_paced::{BacktestDataMode, DEFAULT_MODEL_VERSION},
    state_paced_backtest::{HistoricalStream, StreamingHistoricalWindowSource, WindowSourceMetadata}};


pub(crate) struct BinanceSpotHistoricalStream {
    http: reqwest::Client,
    symbol: String,
    from_ms: i64,
    to_ms: i64,
    #[allow(dead_code)]
    open_interest_from_ms: Option<i64>,
    next_from_id: Option<u64>,
    previous_ts_ms: Option<i64>,
    pending: VecDeque<MarketEvent>,
    auxiliary_events: VecDeque<MarketEvent>,
    auxiliary_loaded: bool,
    finished: bool,
}

impl BinanceSpotHistoricalStream {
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
            return Err("Binance Spot history requires an alphanumeric symbol and a bounded range ending at least five minutes behind server time".into());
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
        // Binance Spot has no perpetual funding or open-interest history.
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
        let url = format!("{BINANCE_SPOT_AGG_TRADES}?{encoded_query}");
        let response = self.http.get(url).header(reqwest::header::ACCEPT, "application/json")
            .send().await.map_err(|error| format!("Binance historical request failed: {error}"))?;
        let status = response.status();
        let bytes = response.bytes().await
            .map_err(|error| format!("Binance historical response read failed: {error}"))?;
        if bytes.len() > 8_000_000 {
            return Err("Binance historical page exceeded the 8 MiB response limit".into());
        }
        if !status.is_success() {
            return Err(format!("Binance Spot aggregate-trade API returned HTTP {}", status.as_u16()));
        }
        let rows: Vec<Value> = serde_json::from_slice(&bytes)
            .map_err(|_| "Binance Spot aggregate-trade response was not a JSON array")?;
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
                venue: "binance_spot".into(),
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
impl HistoricalStream for BinanceSpotHistoricalStream {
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



async fn fetch_binance_spot_instrument_spec(symbol: &str, observed_at_ms: i64) -> Result<crate::broker_contract::InstrumentSpec, String> {
    let url = format!("https://api.binance.com/api/v3/exchangeInfo?symbol={}", url::form_urlencoded::byte_serialize(symbol.as_bytes()).collect::<String>());
    let response = reqwest::Client::new().get(url).send().await.map_err(|error| format!("Binance Spot exchangeInfo request failed: {error}"))?;
    if !response.status().is_success() {
        return Err(format!("Binance Spot exchangeInfo returned HTTP {}", response.status()));
    }
    let payload: Value = response.json().await.map_err(|error| format!("Binance Spot exchangeInfo JSON failed: {error}"))?;
    let item = payload.get("symbols").and_then(Value::as_array).and_then(|items| items.first())
        .ok_or("Binance Spot exchangeInfo did not return the requested symbol")?;
    let text = |key: &str| item.get(key).and_then(Value::as_str).map(str::to_owned)
        .ok_or_else(|| format!("Binance Spot exchangeInfo is missing {key}"));
    let base = text("baseAsset")?;
    let quote = text("quoteAsset")?;
    let filters = item.get("filters").and_then(Value::as_array).ok_or("Binance Spot exchangeInfo filters are missing")?;
    let filter_decimal = |filter_type: &str, key: &str| -> Result<rust_decimal::Decimal, String> {
        let filter = filters.iter().find(|filter| filter.get("filterType").and_then(Value::as_str)==Some(filter_type))
            .ok_or_else(|| format!("Binance Spot {filter_type} filter is missing"))?;
        filter.get(key).and_then(Value::as_str).ok_or_else(|| format!("Binance Spot {filter_type}.{key} is missing"))?
            .parse::<rust_decimal::Decimal>().map_err(|_| format!("Binance Spot {filter_type}.{key} is invalid"))
    };
    let tick_size = filter_decimal("PRICE_FILTER", "tickSize")?;
    let quantity_step = filter_decimal("LOT_SIZE", "stepSize")?;
    let minimum_quantity = filter_decimal("LOT_SIZE", "minQty")?;
    let minimum_notional = filters.iter()
        .find(|filter| matches!(filter.get("filterType").and_then(Value::as_str),Some("NOTIONAL"|"MIN_NOTIONAL")))
        .and_then(|filter| filter.get("minNotional").and_then(Value::as_str))
        .and_then(|value| value.parse::<rust_decimal::Decimal>().ok());
    let spec = crate::broker_contract::InstrumentSpec {
        instrument_id: format!("binance_spot:{symbol}"), broker_id: "binance_spot".into(),
        venue_id: "binance_spot".into(), broker_symbol: symbol.into(),
        asset_class: crate::broker_contract::AssetClass::Crypto, base_currency: Some(base),
        quote_currency: quote.clone(), settlement_currency: quote,
        quantity_unit: crate::broker_contract::QuantityUnit::BaseUnits,
        contract_multiplier: rust_decimal::Decimal::ONE, tick_size, quantity_step,
        minimum_quantity, minimum_notional,
        price_currency_to_account_rate: rust_decimal::Decimal::ONE,
        conversion_rate_observed_at_ms: observed_at_ms,
        derivative_definition: None,
    };
    spec.validate().map_err(|error| format!("Binance Spot instrument specification is invalid: {error}"))?;
    Ok(spec)
}

pub(crate) async fn run_binance_spot_state_paced_backtest(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(request): Json<BinanceSpotStatePacedBacktestRequest>,
) -> impl IntoResponse {
    let owner_uid = match crate::handlers::authenticated_owner_uid_or_backtest_worker(&state, &headers).await {
        Ok(uid) => uid,
        Err(status) => return (status, Json(serde_json::json!({"error":"valid Qoin sign-in is required"}))),
    };
    let symbol = request.symbol.trim().to_ascii_uppercase();
    let open_interest_available_from_ms: Option<i64> = None;
    let max_events = request.max_events.unwrap_or(250_000);
    let window_minutes = request.window_minutes.unwrap_or(5);
    if !(1..=1_440).contains(&window_minutes) {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"window_minutes must be between 1 and 1440"})));
    }
    let mut state_paced_config = state.state_paced_config.clone();
    state_paced_config.window_ms = i64::from(window_minutes) * 60_000;
    // Keep hourly mark/OI observations valid for quieter Spot contracts.
    state_paced_config.max_feed_gap_ms = 60 * 60 * 1_000;
    if !(1..=1_000_000).contains(&max_events) {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"max_events must be between 1 and 1000000"})));
    }
    let metadata = WindowSourceMetadata {
        provider: "binance_spot_aggregate_trades".into(),
        dataset_id: None,
        symbol: symbol.clone(),
        venue: "binance_spot".into(),
        instrument_id: None,
        market_profile: None,
        data_mode: BacktestDataMode::TradeLevel,
        range_start_ms: Some(request.from_ms),
        range_end_ms: Some(request.to_ms),
    };
    // Spot is fully funded and long-only. Its aggregate-trade feed is denominated
    // in base-asset units; the shared replay's quote-cash accounting is valid only
    // for this cash-spot policy. Never permit borrowed inventory or short exposure.
    let captured_events = crate::state_paced_backtest::new_captured_event_buffer();
    let first_stream = match BinanceSpotHistoricalStream::new(symbol.clone(), request.from_ms, request.to_ms, open_interest_available_from_ms) {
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

    // The bounded event tape was captured during the same provider pass that
    // produced the state-paced decisions. Drop the source before unwrapping its
    // capture buffer; raw events remain memory-only and are never written to Mongo.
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
    let instrument_spec = match fetch_binance_spot_instrument_spec(&symbol, request.to_ms).await {
        Ok(spec) => spec,
        Err(error) => return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({"error":error}))),
    };
    let as_decimal = |value: f64| value.to_string().parse::<rust_decimal::Decimal>()
        .map_err(|_| "Binance Spot execution assumption cannot be represented as Decimal".to_owned());
    let durable_account_cost_overrides = match crate::cost_schedule_api::load_account_cost_overrides(
        &state, &owner_uid, "binance_spot", request.account_id.as_deref(),
    ).await {
        Ok(value) => value,
        Err(status) => return (status, Json(serde_json::json!({"error":"durable account cost overrides unavailable or invalid"}))),
    };
    let cost_schedule = match crate::providers::cost_schedule::resolve_for_run_with_account(
        crate::providers::binance_spot::cost_schedule::default_schedule(&instrument_spec.instrument_id, request.account_id.as_deref()),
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
        max_participation: participation, leverage: rust_decimal::Decimal::ONE,
        maintenance_margin_rate: rust_decimal::Decimal::ZERO,
        stop_out_equity_to_margin: rust_decimal::Decimal::ONE,
        contract_model: crate::backtest_execution::ExecutionContractModel::Spot,
        remainder_policy: crate::backtest_execution::RemainderPolicy::Cancel,
        allow_fractional_equity_shares: true, allow_short: false,
        account_currency: instrument_spec.settlement_currency.clone(),
        calendar_id: "Binance Spot 24/7 UTC".into(),
    };
    let initial_equity = match as_decimal(request.initial_capital.unwrap_or(10_000.0)) {
        Ok(value) => value, Err(error) => return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":error}))),
    };
    let assumptions_for_run = assumptions.clone();
    let execution = match crate::backtest_execution::replay_with_decimal_provider_execution_with_funding_assumption(
        replay_events, &result.decisions, DEFAULT_MODEL_VERSION, &instrument_spec,
        assumptions, initial_equity, false, |_| true, cost_schedule.funding.value,
    ) {
        Ok(value) => value, Err(error) => return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({"error":error}))),
    };
    if let Some(config) = result.run.config.as_object_mut() {
        config.insert("owner_uid".into(), serde_json::json!(owner_uid));
        config.insert("source_kind".into(), serde_json::json!("provider_historical_stream"));
        config.insert("asset_class".into(), serde_json::json!("crypto_spot"));
        config.insert("window_minutes".into(), serde_json::json!(window_minutes));
        config.insert("provider".into(), serde_json::json!("binance_spot"));
        config.insert("instrument_spec".into(), serde_json::json!(instrument_spec));
        config.insert("shared_decimal_assumptions".into(), serde_json::json!(assumptions_for_run));
        config.insert("execution_assumptions".into(), serde_json::json!({
            "initial_capital":request.initial_capital.unwrap_or(10_000.0),
            "fee_bps":request.fee_bps.unwrap_or(10.0),
            "slippage_bps":request.slippage_bps.unwrap_or(5.0),
            "latency_ms":request.latency_ms.unwrap_or(0),
            "max_participation_rate":request.max_participation_rate.unwrap_or(0.10),
            "market_impact_bps":request.market_impact_bps.unwrap_or(5.0),
            "market_data":"Binance Spot aggregate trades only; Spot has no perpetual funding, mark-price index, open-interest or liquidation feed",
            "open_interest_available_from_ms":open_interest_available_from_ms,
            "position_quantity_unit":"base_asset_units",
            "simulated_capital_currency":"instrument_quote_asset",
            "margin_model":"fully-funded long-only cash spot; no leverage or maintenance margin applies",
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
    // Persist Spot fills with the same owner-scoped, insert-once guarantees as
    // USD-M. Do not publish run metadata unless every bounded fill chunk has
    // been written and verified against the deterministic run identity.
    if crate::handlers::should_persist_backtest_run(&headers) {
    let persisted_fill_count = match crate::state_paced_backtest::persist_backtest_fills_once(
        &state.backtest_fills, &owner_uid, &result.run.run_id, &execution.fills,
    ).await {
        Ok(count) => count,
        Err(error) => {
            tracing::error!(error=%error,run_id=%result.run.run_id,"Binance Spot backtest fill persistence failed");
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"backtest fill persistence failed; result was not published"})));
        }
    };
    if persisted_fill_count != execution.fills.len() {
        tracing::error!(run_id=%result.run.run_id,expected=execution.fills.len(),persisted=persisted_fill_count,"Binance Spot backtest fill persistence count mismatch");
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spot_stream_accepts_a_bounded_recent_historical_window() {
        let now = chrono::Utc::now().timestamp_millis();
        let stream = BinanceSpotHistoricalStream::new(
            "btcusdt".into(), now - 60 * 60 * 1_000, now - 10 * 60 * 1_000, None,
        );
        assert!(stream.is_ok());
    }

    #[test]
    fn spot_stream_rejects_invalid_symbols_and_live_overlapping_ranges() {
        let now = chrono::Utc::now().timestamp_millis();
        assert!(BinanceSpotHistoricalStream::new(
            "BTC/USDT".into(), now - 60 * 60 * 1_000, now - 10 * 60 * 1_000, None,
        ).is_err());
        assert!(BinanceSpotHistoricalStream::new(
            "BTCUSDT".into(), now - 60 * 60 * 1_000, now - 60 * 1_000, None,
        ).is_err());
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
    fn binance_spot_cash_fill_fee_and_no_margin_stop_out_use_exchange_filters() {
        let instrument = crate::broker_contract::InstrumentSpec {
            instrument_id: "binance_spot:BTCUSDT".into(), broker_id: "binance_spot".into(),
            venue_id: "binance_spot".into(), broker_symbol: "BTCUSDT".into(),
            asset_class: AssetClass::Crypto, base_currency: Some("BTC".into()),
            quote_currency: "USDT".into(), settlement_currency: "USDT".into(),
            quantity_unit: QuantityUnit::BaseUnits, contract_multiplier: Decimal::ONE,
            tick_size: Decimal::new(1, 1), quantity_step: Decimal::new(1, 3),
            minimum_quantity: Decimal::new(1, 3), minimum_notional: Some(Decimal::from(5)),
            price_currency_to_account_rate: Decimal::ONE, conversion_rate_observed_at_ms: 1,
            derivative_definition: None,
        };
        let assumptions = ExecutionAssumptions {
            maker_fee_bps: Decimal::from(10), taker_fee_bps: Decimal::from(10),
            spread_bps: Decimal::ZERO, slippage_bps: Decimal::ZERO, latency_ms: 0,
            max_participation: Decimal::ONE, leverage: Decimal::ONE,
            maintenance_margin_rate: Decimal::ZERO, stop_out_equity_to_margin: Decimal::ONE,
            contract_model: ExecutionContractModel::Spot, remainder_policy: RemainderPolicy::Cancel,
            allow_fractional_equity_shares: true, allow_short: false,
            account_currency: "USDT".into(), calendar_id: "Binance Spot 24/7 UTC".into(),
        };
        let result = simulate_provider_execution(&instrument, assumptions, Decimal::from(1_000),
            &[ExecutionIntent { decision_id: "spot-known-fill".into(), decision_ts_ms: 1_000,
                side: OrderSide::Buy, quantity: Decimal::ONE }],
            &[ExecutionWindow { ts_ms: 2_000, open: Decimal::from(100), close: Decimal::from(100),
                volume: Decimal::from(10), session_open: true }]).unwrap();
        assert_eq!(result.fills[0].price, Decimal::from(100));
        assert_eq!(result.fills[0].quantity, Decimal::ONE);
        assert_eq!(result.fills[0].fee, Decimal::new(1, 1));
        assert!(!result.stopped_out);
        assert!(!result.fills.iter().any(|fill| fill.forced_liquidation));
    }
}
