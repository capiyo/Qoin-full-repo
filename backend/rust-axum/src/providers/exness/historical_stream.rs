//! Exness provider-owned historical candle stream and backtest handler.
use chrono::Datelike;
use async_trait::async_trait;
use axum::{extract::State,http::{HeaderMap,StatusCode},response::IntoResponse,Json};
use serde::Deserialize;
use std::{sync::Arc,time::{Duration,Instant}};
use crate::{exness_api::{authorized_client,ExnessApiClient},handlers::authenticated_owner_uid_or_backtest_worker};
use super::config::{exness_candle_limits,extract_currency_code,extract_decimal_value,extract_text_value,extract_u32_value,parse_requested_asset_class};

pub(crate) struct ExnessHistoricalCandleStream {
    client: ExnessApiClient,
    instrument: String,
    timeframe: String,
    bar_interval_ms: i64,
    request_interval: Duration,
    request_pacer: Arc<tokio::sync::Mutex<Option<Instant>>>,
    intervals: std::collections::VecDeque<(i64, i64)>,
    pending: std::collections::VecDeque<crate::models::MarketEvent>,
}

impl ExnessHistoricalCandleStream {
#[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        client: ExnessApiClient,
        instrument: String,
        timeframe: String,
        from_ms: i64,
        to_ms: i64,
        max_candles_per_request: u32,
        request_interval_ms: u64,
        request_pacer: Arc<tokio::sync::Mutex<Option<Instant>>>,
    ) -> Result<Self, String> {
        if from_ms <= 0 || to_ms <= from_ms
            || !matches!(timeframe.as_str(), "M1" | "M5" | "M15" | "M30" | "H1" | "H4" | "D1")
        {
            return Err("Exness historical stream requires a supported timeframe and bounded range".into());
        }
        let interval_ms = match timeframe.as_str() {
            "M1" => 60_000_i64, "M5" => 300_000, "M15" => 900_000,
            "M30" => 1_800_000, "H1" => 3_600_000, "H4" => 14_400_000,
            "D1" => 86_400_000, _ => unreachable!(),
        };
        if !(2..=10_000).contains(&max_candles_per_request) {
            return Err("Exness configured candle limit must be between 2 and 10000".into());
        }
        let page_intervals = i64::from(max_candles_per_request - 1);
        let page_ms = interval_ms.saturating_mul(page_intervals);
        let mut intervals = std::collections::VecDeque::new();
        let mut cursor = from_ms;
        while cursor <= to_ms {
            let end = cursor.saturating_add(page_ms).min(to_ms);
            intervals.push_back((cursor, end));
            if end == to_ms { break; }
            cursor = end.saturating_add(1);
        }
        Ok(Self {
            client,
            instrument,
            timeframe,
            bar_interval_ms: interval_ms,
            request_interval: Duration::from_millis(request_interval_ms.max(1)),
            request_pacer,
            intervals,
            pending: std::collections::VecDeque::new(),
        })
    }

    fn candle_timestamp(row: &serde_json::Value) -> Option<i64> {
        let value = ["time_ms", "timestamp_ms", "time", "timestamp", "from", "t"]
            .iter().find_map(|key| row.get(*key))?;
        if let Some(raw) = value.as_str() {
            if let Ok(parsed) = chrono::DateTime::parse_from_rfc3339(raw) {
                return Some(parsed.timestamp_millis());
            }
            if let Ok(number) = raw.parse::<i64>() {
                return Some(if number > 10_000_000_000 { number } else { number.saturating_mul(1000) });
            }
        }
        value.as_i64().map(|number| {
            if number > 10_000_000_000 { number } else { number.saturating_mul(1000) }
        })
    }

    fn candle_number(value: Option<&serde_json::Value>) -> Option<f64> {
        value.and_then(|item| item.as_f64().or_else(|| {
            item.as_str().and_then(|raw| raw.parse::<f64>().ok())
        })).filter(|number| number.is_finite() && *number > 0.0)
    }

    fn close_value(row: &serde_json::Value, side: &str) -> Option<f64> {
        let value = row.get(side);
        Self::candle_number(value.and_then(|item| {
            item.get("close").or_else(|| item.get("c"))
                .or_else(|| item.as_array().and_then(|values| values.last())).or(Some(item))
        }))
    }

    async fn load_next_page(&mut self) -> Result<bool, String> {
        while let Some((from_ms, to_ms)) = self.intervals.pop_front() {
            // Provider candle timestamps identify bar opens. Shift the requested
            // open-time interval back one bar and timestamp each observation at
            // its close so the engine never consumes a candle before it completed.
            let request_from_ms = from_ms.saturating_sub(self.bar_interval_ms);
            let request_to_ms = to_ms.saturating_sub(self.bar_interval_ms).saturating_add(1);
            let from = chrono::DateTime::<chrono::Utc>::from_timestamp_millis(request_from_ms)
                .ok_or_else(|| "Exness page start timestamp is invalid".to_owned())?
                .to_rfc3339();
            let to = chrono::DateTime::<chrono::Utc>::from_timestamp_millis(request_to_ms)
                .ok_or_else(|| "Exness page end timestamp is invalid".to_owned())?
                .to_rfc3339();
            {
                let mut last_request = self.request_pacer.lock().await;
                if let Some(previous) = *last_request {
                    let elapsed = previous.elapsed();
                    if elapsed < self.request_interval {
                        tokio::time::sleep(self.request_interval - elapsed).await;
                    }
                }
                *last_request = Some(Instant::now());
            }
            let rows = self.client.get_candles(
                &self.instrument, &self.timeframe, &from, Some(&to), None, "both",
            ).await?;
            let mut events = Vec::with_capacity(rows.len());
            for (index, row) in rows.iter().enumerate() {
                let open_timestamp = Self::candle_timestamp(row)
                    .ok_or_else(|| format!("Exness candle {index} omitted a valid timestamp"))?;
                let timestamp = open_timestamp.saturating_add(self.bar_interval_ms);
                if timestamp < from_ms || timestamp > to_ms {
                    continue;
                }
                let bid = Self::close_value(row, "bid")
                    .or_else(|| Self::candle_number(row.get("bid_close")));
                let ask = Self::close_value(row, "ask")
                    .or_else(|| Self::candle_number(row.get("ask_close")));
                let close = Self::candle_number(row.get("close").or_else(|| row.get("c")));
                let valid_quote = matches!((bid, ask), (Some(bid), Some(ask)) if ask >= bid);
                let price = if valid_quote {
                    bid.zip(ask).map(|(bid, ask)| (bid + ask) / 2.0)
                } else {
                    close.or(bid).or(ask)
                };
                if price.is_none() {
                    return Err(format!("Exness candle {index} contains no usable close or bid/ask quote"));
                }
                events.push(crate::models::MarketEvent {
                    event_id: format!("exness-candle:{timestamp}"),
                    venue: "exness".into(),
                    symbol: self.instrument.clone(),
                    event_type: if valid_quote { "book" } else { "mark_price" }.into(),
                    ts_ms: timestamp,
                    price,
                    size: None,
                    side: None,
                    bid: if valid_quote { bid } else { None },
                    ask: if valid_quote { ask } else { None },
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
impl crate::state_paced_backtest::HistoricalStream for ExnessHistoricalCandleStream {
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
pub(crate) struct ExnessStatePacedBacktestRequest {
    pub(crate) account_id: String,
    pub(crate) instrument: String,
    pub(crate) asset_class: String,
    pub(crate) timeframe: Option<String>,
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
    pub(crate) cost_overrides: Option<crate::providers::cost_schedule::ProviderCostOverrides>,
}

pub(crate) async fn run_exness_state_paced_backtest(
    State(state): State<crate::models::AppState>,
    headers: HeaderMap,
    Json(request): Json<ExnessStatePacedBacktestRequest>,
) -> impl IntoResponse {
    let asset_class = request.asset_class.trim().to_ascii_lowercase();
    let (requested_asset_class, requested_market_class) = match parse_requested_asset_class(&asset_class) {
        Some(value) => value,
        None => return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"asset_class must identify a supported market class"}))),
    };
    let descriptor = crate::providers::descriptor("exness").expect("Exness provider descriptor is registered");
    if !descriptor.asset_classes.contains(&requested_asset_class) {
        return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({
            "error":"Exness historical endpoint does not support the requested asset class",
            "requested_asset_class":asset_class,
            "supported_asset_classes":descriptor.asset_classes
        })));
    }
    let instrument = request.instrument.trim().to_ascii_uppercase();
    let timeframe = request.timeframe.as_deref().unwrap_or("M1").trim().to_ascii_uppercase();
    let max_events = request.max_events.unwrap_or(250_000);
    let interval_ms = match timeframe.as_str() {
        "M1" => 60_000_i64, "M5" => 300_000, "M15" => 900_000,
        "M30" => 1_800_000, "H1" => 3_600_000, "H4" => 14_400_000,
        "D1" => 86_400_000, _ => 60_000,
    };
    let minimum_window_ms = interval_ms.saturating_mul(state.state_paced_config.min_observations as i64);
    let minimum_window_minutes = ((minimum_window_ms + 59_999) / 60_000) as u32;
    let window_minutes = request.window_minutes.unwrap_or(minimum_window_minutes);
    if i64::from(window_minutes) * 60_000 < minimum_window_ms || window_minutes > 43_200 {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({
            "error":format!("decision window must contain at least {} candles for this timeframe", state.state_paced_config.min_observations),
            "minimum_window_minutes":minimum_window_minutes
        })));
    }
    let mut state_paced_config = state.state_paced_config.clone();
    state_paced_config.window_ms = i64::from(window_minutes) * 60_000;
    state_paced_config.max_feed_gap_ms = interval_ms.saturating_mul(2);
    if instrument.is_empty() || instrument.len() > 11
        || !instrument.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
        || request.from_ms <= 0 || request.to_ms <= request.from_ms
        || !(1..=1_000_000).contains(&max_events)
    {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({
            "error":"Exness streaming requires a provider-supported instrument, positive bounded range and max_events 1..=1000000"
        })));
    }
    let owner_uid = match authenticated_owner_uid_or_backtest_worker(&state, &headers).await {
        Ok(uid) => uid,
        Err(status) => return (status, Json(serde_json::json!({"error":"valid Qoin sign-in is required"}))),
    };
    let client = match authorized_client(&state, &headers, &request.account_id).await {
        Ok(client) => client,
        Err((status, message)) => return (status, Json(serde_json::json!({"error":message}))),
    };
    let account_details = match client.get_account_details().await {
        Ok(value) => value,
        Err(error) => return (StatusCode::BAD_GATEWAY, Json(serde_json::json!({"error":format!("Exness account currency lookup failed: {error}")}))),
    };
    let account_currency = match extract_currency_code(
        &account_details, &["currency", "account_currency", "accountCurrency", "currency_code", "currencyCode"],
    ) {
        Some(value) => value,
        None => return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({"error":"Exness account currency could not be verified; backtest was stopped rather than assuming a currency"}))),
    };
    let candle_limits = match client.get_limits().await {
        Ok(value) => value,
        Err(error) => return (StatusCode::BAD_GATEWAY, Json(serde_json::json!({"error":format!("Exness candle limits lookup failed: {error}")}))),
    };
    let (max_candles_per_request, request_interval_ms) = match exness_candle_limits(&candle_limits) {
        Some(value) => value,
        None => return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({"error":"Exness API limits did not provide valid candle page and rate limits; refusing to guess provider limits"}))),
    };
    let request_pacer = Arc::new(tokio::sync::Mutex::new(None));
    let instrument_conditions = match client.get_instrument_conditions(&instrument).await {
        Ok(value) => value,
        Err(error) => return (StatusCode::BAD_GATEWAY, Json(serde_json::json!({"error":format!("Exness instrument currency lookup failed: {error}")}))),
    };
    let quote_currency = match extract_currency_code(
        &instrument_conditions, &["profit_currency", "profitCurrency", "currency_profit", "currencyProfit", "quote_currency", "quoteCurrency"],
    ) {
        Some(value) => value,
        None => return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({"error":"Exness instrument quote currency could not be verified; backtest was stopped rather than assuming a currency"}))),
    };
    if account_currency != quote_currency {
        return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({
            "error":"historical FX conversion is unavailable; the Exness account currency must match the instrument profit/quote currency",
            "account_currency":account_currency,
            "instrument_quote_currency":quote_currency
        })));
    }
    let category = extract_text_value(&instrument_conditions, &["category"])
        .unwrap_or_default();
    let base_currency = match extract_currency_code(&instrument_conditions, &["base_currency", "baseCurrency"]) {
        Some(value) => value,
        None => return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({
            "error":"Exness instrument base currency is unavailable; refusing to infer it from the symbol"
        }))),
    };
    let contract_multiplier = match extract_decimal_value(&instrument_conditions, &["contract_size", "contractSize"]) {
        Some(value) => value,
        None => return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({
            "error":"Exness instrument contract size is unavailable"
        }))),
    };
    let minimum_volume = match extract_decimal_value(&instrument_conditions, &["volume_min", "volumeMin"]) {
        Some(value) => value,
        None => return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({
            "error":"Exness instrument minimum volume is unavailable"
        }))),
    };
    let quantity_step = match extract_decimal_value(&instrument_conditions, &["volume_step", "volumeStep"]) {
        Some(value) => value,
        None => return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({
            "error":"Exness instrument volume step is unavailable"
        }))),
    };
    let point_digits = match extract_u32_value(&instrument_conditions, &["point_digits", "pointDigits"])
        .filter(|digits| *digits <= 12) {
        Some(value) => value,
        None => return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({
            "error":"Exness instrument price precision is unavailable or invalid"
        }))),
    };
    let provider_market_class = match category.trim().to_ascii_lowercase().as_str() {
        "forex" => crate::market_instrument::MarketClass::Forex,
        "equity"|"equities"|"stock"|"stocks" => crate::market_instrument::MarketClass::Equity,
        "etf"|"etfs" => crate::market_instrument::MarketClass::Etf,
        "commodity"|"commodities" => crate::market_instrument::MarketClass::Commodity,
        "index"|"indices" => crate::market_instrument::MarketClass::Index,
        "fixed_income" => crate::market_instrument::MarketClass::FixedIncome,
        "crypto"|"crypto_spot" => crate::market_instrument::MarketClass::CryptoSpot,
        _ => return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({
            "error":"Exness candle history returned an unsupported provider instrument category",
            "provider_category":category
        }))),
    };
    if provider_market_class != requested_market_class {
        return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({
            "error":"requested asset class does not match the Exness instrument category",
            "requested_asset_class":asset_class,
            "provider_category":category
        })));
    }
    let proposed_definition = crate::market_instrument::InstrumentDefinition {
        instrument_id: format!("exness:{instrument}"),
        market_class: requested_market_class,
        venue_id: "exness".to_owned(),
        native_symbol: instrument.clone(),
        underlying_instrument_id: None,
        base_currency: Some(base_currency),
        quote_currency: quote_currency.clone(),
        settlement_currency: quote_currency.clone(),
        contract_multiplier,
        tick_size: rust_decimal::Decimal::new(1, point_digits),
        quantity_step,
        activity_threshold: None,
        expiry_ts_ms: None,
        strike_price: None,
        option_right: None,
        settlement_type: None,
        exercise_style: None,
        margin_currency: None,
        inverse: false,
        contract_value: None,
        funding_interval_ms: None,
        last_trade_ts_ms: None,
        delivery_ts_ms: None,
    };
    let canonical = match crate::state_paced_backtest::register_or_resolve_canonical_market_instrument(
        &state.market_instrument_definitions, proposed_definition,
    ).await {
        Ok(definition) => definition,
        Err(error) => return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({"error":error}))),
    };
    if canonical.market_class != requested_market_class
        || canonical.quote_currency != quote_currency
        || canonical.settlement_currency != account_currency
    {
        return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({
            "error":"canonical Exness instrument must match the requested asset class and verified quote and settlement currencies",
            "canonical_market_class":canonical.market_class,
            "account_currency":account_currency,
            "provider_quote_currency":quote_currency
        })));
    }
    let market_profile = match crate::state_paced_backtest::market_profile_for_definition(&canonical) {
        Ok(profile) => profile,
        Err(error) => return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({"error":error}))),
    };
    let metadata = crate::state_paced_backtest::WindowSourceMetadata {
        provider: "exness_account_historical_candles".into(),
        dataset_id: None,
        symbol: instrument.clone(),
        venue: "exness".into(),
        instrument_id: Some(canonical.instrument_id.clone()),
        market_profile: Some(market_profile),
        data_mode: crate::state_paced::BacktestDataMode::Proxy,
        range_start_ms: Some(request.from_ms),
        range_end_ms: Some(request.to_ms),
    };
    let captured_events = crate::state_paced_backtest::new_captured_event_buffer();
    let first_stream = match ExnessHistoricalCandleStream::new(
        client.clone(), instrument.clone(), timeframe.clone(), request.from_ms, request.to_ms,
        max_candles_per_request, request_interval_ms, request_pacer.clone(),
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
    if let Err(error) = crate::state_paced_backtest::annotate_realized_next_window_direction(&mut result.decisions, &    market_events, state_paced_config.window_ms) {
        return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({"error":error})));
    }
    let mut replay_events = Vec::with_capacity(market_events.len());
    for event in market_events {
        replay_events.push(crate::backtest_execution::ReplayEvent {
            event_id:event.event_id, venue:event.venue, symbol:event.symbol,
            event_type:event.event_type, ts_ms:event.ts_ms,
            price:event.price, size:event.size,
            side:event.side,
            bid:event.bid,
            ask:event.ask,
            bid_size:event.bid_size, ask_size:event.ask_size, funding_rate:event.funding_rate,
            open_interest:event.open_interest, liquidation_side:event.liquidation_side,
        });
    }
    if canonical.quote_currency != account_currency || canonical.settlement_currency != account_currency {
        return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({
            "error":"Exness Decimal replay requires quote, settlement and account currencies to match; no unobserved FX conversion is inferred"
        })));
    }
    let instrument_spec = crate::broker_contract::InstrumentSpec {
        instrument_id: canonical.instrument_id.clone(),
        broker_id: "exness".into(),
        venue_id: canonical.venue_id.clone(),
        broker_symbol: canonical.native_symbol.clone(),
        asset_class: crate::broker_contract::AssetClass::Forex,
        base_currency: canonical.base_currency.clone(),
        quote_currency: canonical.quote_currency.clone(),
        settlement_currency: canonical.settlement_currency.clone(),
        quantity_unit: crate::broker_contract::QuantityUnit::Lots,
        contract_multiplier: canonical.contract_multiplier,
        tick_size: canonical.tick_size,
        quantity_step: canonical.quantity_step,
        minimum_quantity: minimum_volume,
        minimum_notional: None,
        price_currency_to_account_rate: rust_decimal::Decimal::ONE,
        conversion_rate_observed_at_ms: request.to_ms,
        derivative_definition: None,
    };
    let as_decimal = |value: f64| value.to_string().parse::<rust_decimal::Decimal>()
        .map_err(|_| "Exness execution assumption cannot be represented as Decimal".to_owned());
    let durable_account_cost_overrides = match crate::cost_schedule_api::load_account_cost_overrides(
        &state, &owner_uid, "exness", Some(&request.account_id),
    ).await {
        Ok(value) => value,
        Err(status) => return (status, Json(serde_json::json!({"error":"durable account cost overrides unavailable or invalid"}))),
    };
    let mut cost_schedule = match crate::providers::cost_schedule::resolve_for_run_with_account(
        crate::providers::exness::cost_schedule::default_schedule(&canonical.instrument_id, Some(&request.account_id)),
        durable_account_cost_overrides.as_ref(), request.cost_overrides.as_ref(), request.fee_bps, request.slippage_bps,
    ) {
        Ok(schedule) => schedule,
        Err(error) => return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":error}))),
    };
    let fee = match as_decimal(cost_schedule.commission.value.unwrap_or(10.0)) {
        Ok(value) => value,
        Err(error) => return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":error}))),
    };
    let slippage = match as_decimal(cost_schedule.slippage.value.unwrap_or(5.0) + request.market_impact_bps.unwrap_or(5.0)) {
        Ok(value) => value,
        Err(error) => return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":error}))),
    };
    let participation = match as_decimal(request.max_participation_rate.unwrap_or(0.10)) {
        Ok(value) => value,
        Err(error) => return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":error}))),
    };
    let mut observed_spreads_bps = replay_events.iter().filter_map(|event| {
        let (bid, ask) = event.bid.zip(event.ask)?;
        if !bid.is_finite() || !ask.is_finite() || bid <= 0.0 || ask < bid { return None; }
        let midpoint = (bid + ask) / 2.0;
        (midpoint > 0.0).then_some((ask - bid) / midpoint * 10_000.0)
    }).collect::<Vec<_>>();
    observed_spreads_bps.sort_by(f64::total_cmp);
    let observed_spread_bps = if observed_spreads_bps.is_empty() {
        cost_schedule.spread.value.unwrap_or(5.0)
    } else {
        observed_spreads_bps[observed_spreads_bps.len() / 2]
    };
    cost_schedule.spread.value = Some(observed_spread_bps);
    cost_schedule.spread.source_reference = Some("Observed median bid/ask spread from this run's provider historical quote events; not a published fee schedule.".into());
    cost_schedule.spread.override_level = Some(crate::providers::cost_schedule::CostOverrideLevel::Run);
    let spread = match as_decimal(observed_spread_bps) {
        Ok(value) => value,
        Err(error) => return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":error}))),
    };
    let assumptions = crate::backtest_execution::ExecutionAssumptions {
        maker_fee_bps: fee,
        taker_fee_bps: fee,
        spread_bps: spread,
        slippage_bps: slippage,
        latency_ms: request.latency_ms.unwrap_or(0),
        max_participation: participation,
        leverage: match as_decimal(cost_schedule.execution_leverage()) { Ok(value) => value, Err(error) => return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":error}))) },
        maintenance_margin_rate: match as_decimal(cost_schedule.maintenance_margin.value.unwrap_or(0.5)) { Ok(value) => value, Err(error) => return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":error}))) },
        stop_out_equity_to_margin: rust_decimal::Decimal::ONE,
        contract_model: crate::backtest_execution::ExecutionContractModel::Forex,
        remainder_policy: crate::backtest_execution::RemainderPolicy::Cancel,
        allow_fractional_equity_shares: false,
        allow_short: true,
        account_currency: account_currency.clone(),
        calendar_id: "Exness FX weekday sessions; no verified holiday/daily-break feed".into(),
    };
    let initial_equity = match as_decimal(request.initial_capital.unwrap_or(10_000.0)) {
        Ok(value) => value,
        Err(error) => return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":error}))),
    };
    let assumptions_for_run = assumptions.clone();
    let execution = match crate::backtest_execution::replay_with_decimal_provider_execution_with_funding_assumption(
        replay_events, &result.decisions, crate::state_paced::DEFAULT_MODEL_VERSION,
        &instrument_spec, assumptions, initial_equity, true,
        |ts_ms| {
            chrono::DateTime::<chrono::Utc>::from_timestamp_millis(ts_ms)
                .is_some_and(|time| !matches!(time.weekday(), chrono::Weekday::Sat | chrono::Weekday::Sun))
        },
        cost_schedule.funding.value,
    ) {
        Ok(value) => value,
        Err(error) => return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({"error":error}))),
    };
    if let Some(config) = result.run.config.as_object_mut() {
        config.insert("owner_uid".into(), serde_json::json!(owner_uid));
        config.insert("source_kind".into(), serde_json::json!("provider_historical_stream"));
        config.insert("asset_class".into(), serde_json::json!(asset_class));
        config.insert("window_minutes".into(), serde_json::json!(window_minutes));
        config.insert("broker_id".into(), serde_json::json!("exness"));
        config.insert("account_id".into(), serde_json::json!(request.account_id));
        config.insert("instrument_spec".into(), serde_json::json!(instrument_spec));
        config.insert("shared_decimal_assumptions".into(), serde_json::json!(assumptions_for_run));
        config.insert("account_currency".into(), serde_json::json!(account_currency));
        config.insert("instrument_quote_currency".into(), serde_json::json!(quote_currency));
        config.insert("timeframe".into(), serde_json::json!(request.timeframe.unwrap_or_else(|| "M1".into())));
        config.insert("max_candles_per_request".into(), serde_json::json!(max_candles_per_request));
        config.insert("provider_request_interval_ms".into(), serde_json::json!(request_interval_ms));
        config.insert("execution_assumptions".into(), serde_json::json!({
            "initial_capital":request.initial_capital.unwrap_or(10_000.0),
            "fee_bps":request.fee_bps.unwrap_or(10.0),
            "slippage_bps":request.slippage_bps.unwrap_or(5.0),
            "latency_ms":request.latency_ms.unwrap_or(0),
            "max_participation_rate":request.max_participation_rate.unwrap_or(0.10),
            "market_impact_bps":request.market_impact_bps.unwrap_or(5.0),
            "quote_only_fill_assumption":"without displayed depth, each quote observation fills at most max_participation_rate of the original target order; no depth is fabricated",
            "position_quantity_unit":"broker_lots",
            "contract_size":contract_multiplier,
            "minimum_volume":minimum_volume,
            "volume_step":quantity_step,
            "minimum_volume_and_step_enforcement":"shared Decimal simulator validates broker minimum and volume step",
            "price_tick_size":rust_decimal::Decimal::new(1, point_digits),
            "price_precision_digits":point_digits,
            "simulated_capital_currency":account_currency,
            "instrument_quote_currency":quote_currency,
            "broker_lot_step_and_margin":"lot minimum and step are enforced; conservative 1x margin and 5% maintenance assumptions are used because account-specific leverage tiers are not supplied by this historical candle endpoint",
            "commission_schedule":"configured fee_bps assumption; Exness account commission_settings are not returned by this historical candle endpoint",
            "price_tick_enforcement":"shared Decimal simulator validates the verified provider point_digits tick",
            "swap_and_sessions":"historical swap/rollover charges and broker session calendar are not modeled",
            "margin_model":"conservative 1x leverage with 5% maintenance margin and 100% equity-to-margin stop-out; not an account-specific Exness tier",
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
        "slippage_paid":execution.slippage_paid,"market_impact_paid":execution.market_impact_paid
    });
    crate::state_paced_backtest::annotate_execution_decision_sizes(&mut result.decisions, &execution.fills);
    crate::backtest_diagnostics::augment_run_metrics(&mut result.run, &execution, &result.decisions, &instrument);
    if let Some(config) = result.run.config.as_object_mut() {
        config.insert("provider_cost_schedule".into(), serde_json::json!(cost_schedule.clone()));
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
            tracing::error!(error=%error,run_id=%result.run.run_id,"Exness streaming backtest fill persistence failed");
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"backtest fill persistence failed; result was not published"})));
        }
    };
    if persisted_fill_count != execution.fills.len() {
        tracing::error!(run_id=%result.run.run_id,expected=execution.fills.len(),persisted=persisted_fill_count,"Exness backtest fill persistence count mismatch");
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
        tracing::error!(error=%error,run_id=%result.run.run_id,"Exness streaming backtest metadata persistence failed");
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
            "assumptions":execution.assumptions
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
    fn exness_lot_fill_fee_and_maintenance_stop_out_use_provider_spec() {
        let instrument = crate::broker_contract::InstrumentSpec {
            instrument_id: "exness:EURUSD".into(), broker_id: "exness".into(),
            venue_id: "exness".into(), broker_symbol: "EURUSD".into(),
            asset_class: AssetClass::Forex, base_currency: Some("EUR".into()),
            quote_currency: "USD".into(), settlement_currency: "USD".into(),
            quantity_unit: QuantityUnit::Lots, contract_multiplier: Decimal::from(100_000),
            tick_size: Decimal::new(1, 5), quantity_step: Decimal::new(1, 2),
            minimum_quantity: Decimal::new(1, 2), minimum_notional: None,
            price_currency_to_account_rate: Decimal::ONE, conversion_rate_observed_at_ms: 1,
            derivative_definition: None,
        };
        let assumptions = ExecutionAssumptions {
            maker_fee_bps: Decimal::from(10), taker_fee_bps: Decimal::from(10),
            spread_bps: Decimal::ZERO, slippage_bps: Decimal::ZERO, latency_ms: 0,
            max_participation: Decimal::ONE, leverage: Decimal::from(100),
            maintenance_margin_rate: Decimal::new(5, 1),
            stop_out_equity_to_margin: Decimal::ONE,
            contract_model: ExecutionContractModel::Forex,
            remainder_policy: RemainderPolicy::Cancel, allow_fractional_equity_shares: false,
            allow_short: true, account_currency: "USD".into(), calendar_id: "Exness FX weekday".into(),
        };
        let result = simulate_provider_execution(&instrument, assumptions, Decimal::from(200),
            &[ExecutionIntent { decision_id: "exness-known-fill".into(), decision_ts_ms: 1_000,
                side: OrderSide::Buy, quantity: Decimal::new(1, 2) }],
            &[
                ExecutionWindow { ts_ms: 2_000, open: Decimal::ONE, close: Decimal::ONE,
                    volume: Decimal::ONE, session_open: true },
                ExecutionWindow { ts_ms: 3_000, open: Decimal::new(2, 1), close: Decimal::new(2, 1),
                    volume: Decimal::ONE, session_open: true },
            ]).unwrap();
        assert_eq!(result.fills[0].price, Decimal::ONE);
        assert_eq!(result.fills[0].quantity, Decimal::new(1, 2));
        assert_eq!(result.fills[0].fee, Decimal::ONE);
        assert!(result.stopped_out);
        assert!(result.fills.iter().any(|fill| fill.forced_liquidation));
    }
}
