use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::rc::Rc;
#[cfg(test)]
use crate::edge_strategy::EdgeStrategy;
use qoin_vector_engine::{decide as decide_vector, EngineConfig, ForceObservation};
use qoin_market_space::{MarketFeature, MarketVector};
use qoin_set_theoretic_attention::{AdaptiveConfig, AdaptiveModelState};
use qoin_vector_motion::{simulate_3d, Motion3DConfig, Particle3DInput, Particle3DOutput};
use sha2::{Digest, Sha256};

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
pub struct ReplayEvent {
    pub event_id: String, pub venue: String, pub symbol: String, pub event_type: String, pub ts_ms: i64,
    #[serde(default)]
    pub price: Option<f64>,
    #[serde(default)]
    pub size: Option<f64>,
    #[serde(default)]
    pub side: Option<String>,
    #[serde(default)]
    pub bid: Option<f64>,
    #[serde(default)]
    pub ask: Option<f64>,
    #[serde(default)]
    pub bid_size: Option<f64>,
    #[serde(default)]
    pub ask_size: Option<f64>,
    #[serde(default)]
    pub funding_rate: Option<f64>,
    #[serde(default)]
    pub open_interest: Option<f64>,
    #[serde(default)]
    pub liquidation_side: Option<String>,
}
#[derive(Debug, Clone, Default)]
#[cfg(test)]
struct ReplayState {
    last_price: Option<f64>, last_mark_price: Option<f64>, basis_bps: Option<f64>, spread_bps: Option<f64>, last_book_ts_ms: Option<i64>,
    last_event_ts_ms: Option<i64>, last_trade_ts_ms: Option<i64>, last_mark_ts_ms: Option<i64>, liquidity_imbalance: f64, signed_flow: f64, total_trade_size: f64,
    ofi: f64, event_intensity: f64, ewma_abs_return: f64, funding_rate: Option<f64>,
    open_interest: Option<f64>, open_interest_change: f64, liquidation_pressure: f64,
    liquidation_events: usize, last_liquidation_side: Option<String>,
    history: Vec<ReplayEvent>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ReplayOrderStatus {
    Pending,
    PartiallyFilled,
    Filled,
}
#[derive(Debug, Clone, Serialize)]
pub struct ReplayPendingOrder {
    pub order_id: String,
    pub status: ReplayOrderStatus,
    pub action: String,
    pub decision_ts_ms: i64,
    pub decision_event_id: String,
    pub submitted_ts_ms: i64,
    pub submitted_event_id: String,
    pub target_quantity: Option<f64>,
    pub filled_quantity: f64,
    pub remaining_quantity: Option<f64>,
    pub reason: String,
}
#[derive(Debug, Clone, Serialize)]
pub struct ReplayFill {
    pub order_id: String,
    pub status: ReplayOrderStatus,
    pub ts_ms: i64, pub event_id: String, pub action: String, pub price: f64,
    pub quantity: f64, pub fee: f64, pub slippage_cost: f64, pub realized_pnl: f64,
    pub equity_after: f64, pub reason: String,
    pub decision_ts_ms: i64, pub decision_event_id: String,
    pub submitted_ts_ms: i64, pub submitted_event_id: String,
    pub target_quantity: f64, pub filled_quantity: f64, pub remaining_quantity: f64,
    pub market_impact_bps: f64, pub market_impact_cost: f64,
}
#[derive(Debug, Clone, Serialize)]
pub struct ReplayEquityPoint {
    pub ts_ms: i64,
    pub equity: f64,
    pub mark_price: f64,
    pub exposure_pct: f64,
}

#[derive(Debug, Clone, Default)]
#[cfg(test)]
struct ReplayStatistics {
    annualized_return_pct: Option<f64>,
    annualized_volatility_pct: Option<f64>,
    sharpe_ratio: Option<f64>,
    sortino_ratio: Option<f64>,
    calmar_ratio: Option<f64>,
    max_drawdown_recovery_hours: Option<f64>,
    trade_count: usize,
    win_rate_pct: Option<f64>,
    profit_factor: Option<f64>,
    expectancy_per_exit_order: Option<f64>,
    turnover_quote: f64,
    average_exposure_pct: Option<f64>,
}

#[cfg(test)]
fn replay_statistics(curve: &[ReplayEquityPoint], fills: &[ReplayFill], initial_capital: f64) -> ReplayStatistics {
    use std::collections::BTreeMap;
    const YEAR_MS: f64 = 365.25 * 24.0 * 60.0 * 60.0 * 1000.0;
    let mut exits = BTreeMap::<String, f64>::new();
    let mut wins = 0.0;
    let mut losses = 0.0;
    let mut turnover_quote = 0.0;
    for fill in fills {
        turnover_quote += fill.price * fill.quantity;
        if fill.action == "SELL" || fill.action == "BUY_TO_COVER" {
            // realized_pnl is already net of entry/exit fees and execution-price
            // slippage/impact; the separate cost fields are diagnostics only.
            let net = fill.realized_pnl;
            *exits.entry(fill.order_id.clone()).or_insert(0.0) += net;
        }
    }
    for net in exits.values() {
        if *net > 0.0 { wins += *net; }
        else if *net < 0.0 { losses += net.abs(); }
    }
    let trade_count = exits.len();
    let win_rate_pct = (trade_count > 0).then_some(
        exits.values().filter(|value| **value > 0.0).count() as f64 / trade_count as f64 * 100.0
    );
    let profit_factor = (losses > 0.0).then_some(wins / losses);
    let expectancy_per_exit_order = (trade_count > 0).then_some(
        exits.values().sum::<f64>() / trade_count as f64
    );
    let exposure_time = curve.windows(2).map(|pair| {
        let elapsed = (pair[1].ts_ms - pair[0].ts_ms).max(0) as f64;
        (pair[0].exposure_pct * elapsed, elapsed)
    }).fold((0.0, 0.0), |(weighted, duration), (value, elapsed)| {
        (weighted + value, duration + elapsed)
    });
    let average_exposure_pct = (exposure_time.1 > 0.0).then_some(exposure_time.0 / exposure_time.1);

    let mut max_drawdown: f64 = 0.0;
    let mut peak = initial_capital;
    for point in curve {
        peak = peak.max(point.equity);
        if peak > 0.0 { max_drawdown = max_drawdown.max((peak - point.equity) / peak); }
    }

    // Estimate annualized drift and variance in event time. This uses each
    // interval's actual duration rather than treating irregular ticks as
    // equally spaced observations.
    let mut total_years = 0.0;
    let mut total_return = 0.0;
    let mut intervals = Vec::<(f64, f64)>::new();
    for pair in curve.windows(2) {
        let elapsed_years = (pair[1].ts_ms - pair[0].ts_ms) as f64 / YEAR_MS;
        if elapsed_years <= 0.0 || pair[0].equity <= 0.0 || pair[1].equity <= 0.0 { continue; }
        let value = pair[1].equity / pair[0].equity - 1.0;
        if !value.is_finite() { continue; }
        total_years += elapsed_years;
        total_return += value;
        intervals.push((value, elapsed_years));
    }
    let annualized_drift = (total_years > 0.0).then_some(total_return / total_years);
    let annualized_variance = annualized_drift.map(|drift| {
        intervals.iter().map(|(value, years)| {
            let residual = value - drift * years;
            residual * residual
        }).sum::<f64>() / total_years.max(f64::EPSILON)
    }).unwrap_or(0.0);
    // Sortino downside is measured against a zero excess-return target
    // (the current replay contract has no configurable risk-free rate).
    let downside_variance = intervals.iter().map(|(value, _years)| {
        let downside = value.min(0.0);
        downside * downside
    }).sum::<f64>() / total_years.max(f64::EPSILON);
    let sharpe_ratio = (intervals.len() >= 2 && annualized_variance > 0.0)
        .then(|| annualized_drift.unwrap_or(0.0) / annualized_variance.sqrt());
    let sortino_ratio = (intervals.len() >= 2 && downside_variance > 0.0)
        .then(|| annualized_drift.unwrap_or(0.0) / downside_variance.sqrt());
    let annualized_return_pct = (total_years > 0.0 && !curve.is_empty() && curve[0].equity > 0.0)
        .then(|| ((curve.last().unwrap().equity / curve[0].equity).max(0.0).powf(1.0 / total_years) - 1.0) * 100.0);
    let annualized_volatility_pct = (annualized_variance > 0.0)
        .then(|| annualized_variance.sqrt() * 100.0);
    let calmar_ratio = (max_drawdown > 0.0)
        .then(|| annualized_return_pct.unwrap_or(0.0) / 100.0 / max_drawdown);
    let mut recovery_start_ms: Option<i64> = None;
    let mut recovery_peak = initial_capital;
    let mut recovery_peak_ts_ms = curve.first().map(|point| point.ts_ms).unwrap_or(0);
    let mut max_recovery_ms = 0i64;
    for point in curve {
        if point.equity >= recovery_peak {
            if let Some(start) = recovery_start_ms.take() {
                max_recovery_ms = max_recovery_ms.max(point.ts_ms.saturating_sub(start));
            }
            recovery_peak = point.equity;
            recovery_peak_ts_ms = point.ts_ms;
        } else if recovery_start_ms.is_none() {
            recovery_start_ms = Some(recovery_peak_ts_ms);
        }
    }
    if let (Some(start), Some(last)) = (recovery_start_ms, curve.last()) {
        max_recovery_ms = max_recovery_ms.max(last.ts_ms.saturating_sub(start));
    }
    let max_drawdown_recovery_hours = (max_recovery_ms > 0)
        .then_some(max_recovery_ms as f64 / 3_600_000.0);
    ReplayStatistics {
        annualized_return_pct, annualized_volatility_pct,
        sharpe_ratio, sortino_ratio, calmar_ratio, max_drawdown_recovery_hours,
        trade_count, win_rate_pct, profit_factor, expectancy_per_exit_order,
        turnover_quote, average_exposure_pct,
    }
}

#[cfg(test)]
fn downsample_equity_curve(curve: &[ReplayEquityPoint], max_points: usize) -> Vec<ReplayEquityPoint> {
    if curve.len() <= max_points || max_points < 2 { return curve.to_vec(); }
    let stride = (curve.len() - 1) as f64 / (max_points - 1) as f64;
    (0..max_points).map(|index| curve[(index as f64 * stride).round() as usize].clone()).collect()
}

#[derive(Debug, Clone, Serialize)]
pub struct ExecutionStressScenario {
    pub name: String,
    pub cost_multiplier: f64,
    pub fees_paid: f64,
    pub slippage_paid: f64,
    pub market_impact_paid: f64,
    pub funding_cost_paid: f64,
    pub stressed_net_funding_cashflow: f64,
    pub estimated_net_pnl: f64,
    pub estimated_return_pct: f64,
    pub fills_recomputed: bool,
}
#[derive(Debug, Clone, Serialize)]
pub struct ReplayDecision {
    pub action: String,
    pub reason: String,
    pub score: Option<f64>,
    pub alignment: Option<f64>,
    pub angle_radians: Option<f64>,
    pub feature_trace: Option<Vec<qoin_vector_engine::FeatureTrace>>,
    pub measure_trace: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engine_mechanics: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub market_mechanics: Option<serde_json::Value>,
}
#[derive(Debug, Clone, Serialize)]
pub struct ReplayFrameState {
    pub last_price: Option<f64>,
    pub last_mark_price: Option<f64>,
    pub spread_bps: Option<f64>,
    pub ofi: f64,
    pub liquidity_imbalance: f64,
    pub ewma_abs_return: f64,
    pub funding_rate: Option<f64>,
    pub open_interest_change: f64,
    pub liquidation_pressure: f64,
    pub basis_bps: Option<f64>,
    pub event_count: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct ReplayFrame {
    pub event_ts_ms: i64,
    pub event_id: String,
    pub event_type: String,
    pub price: Option<f64>,
    pub equity: f64,
    pub state: ReplayFrameState,
    pub decision: ReplayDecision,
    pub mechanics_3d: Vec<Particle3DOutput>,
}

#[cfg(test)]
fn replay_mechanics_3d(decision: &ReplayDecision) -> Vec<Particle3DOutput> {
    let profile = decision.market_mechanics.as_ref();
    let Some(mechanics) = profile.or(decision.engine_mechanics.as_ref()) else { return Vec::new(); };
    let Some(attended) = mechanics.get("attended_features").and_then(serde_json::Value::as_array) else { return Vec::new(); };
    if attended.len() < 7 { return Vec::new(); }
    let number = |value: &serde_json::Value| value.as_f64().filter(|n| n.is_finite()).unwrap_or(0.0) as f32;
    let vector = mechanics.get("decision_vector").and_then(serde_json::Value::as_array)
        .filter(|values| values.len() >= 2)
        .map(|values| [number(&values[0]), number(&values[1])])
        .or_else(|| profile.and_then(|value| value.get("score").and_then(serde_json::Value::as_f64))
            .map(|score| [score.max(0.0) as f32, (-score).max(0.0) as f32]));
    let Some(vector) = vector else { return Vec::new(); };
    let golden = std::f32::consts::PI * (3.0 - 5.0_f32.sqrt());
    let mut particles = Vec::with_capacity(7);
    for (index, attended_value) in attended.iter().take(7).enumerate() {
        let y = 1.0 - (index as f32 / 6.0) * 2.0;
        let ring = (1.0 - y * y).max(0.0).sqrt();
        let angle = golden * index as f32 + 0.42;
        let base = [angle.cos() * ring * 2.45, y * 2.45, angle.sin() * ring * 2.45];
        let influence = number(attended_value).clamp(-1.0, 1.0);
        particles.push(Particle3DInput {
            id: index as u32 + 1,
            x: base[0] * (1.0 + influence.abs() * 0.16),
            y: base[1] + influence * 0.48,
            z: base[2] + influence * 0.34,
            vx: 0.0, vy: 0.0, vz: 0.0, weight: 1.2,
        });
    }
    simulate_3d(&particles, Motion3DConfig {
        bullish: vector[0], bearish: vector[1],
        structural: mechanics.get("interaction_contribution").map(number).unwrap_or(0.0),
        iterations: 24, repulsion: 0.012, damping: 0.88,
    }).unwrap_or_default()
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct ReplayEventCoverage {
    pub trade_events: usize,
    pub book_events: usize,
    pub funding_events: usize,
    pub mark_price_events: usize,
    pub open_interest_events: usize,
    pub liquidation_events: usize,
    pub executable_observations: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct ReplayResult {
    pub symbol: String, pub venue: String, pub strategy_key: String, pub strategy_version: String,
    pub algorithm_version: String,
    pub from_ts_ms: i64, pub to_ts_ms: i64, pub events_replayed: usize,
    pub max_event_gap_ms: i64, pub event_gaps_over_5m: usize,
    pub event_coverage: ReplayEventCoverage,
    pub data_quality_warnings: Vec<String>,
    pub decisions: usize, pub buy_decisions: usize, pub sell_decisions: usize,
    pub wait_decisions: usize, pub initial_capital: f64, pub final_equity: f64,
    pub net_pnl: f64, pub net_return_pct: f64, pub max_drawdown_pct: f64,
    pub annualized_return_pct: Option<f64>, pub annualized_volatility_pct: Option<f64>,
    pub sharpe_ratio: Option<f64>, pub sortino_ratio: Option<f64>, pub calmar_ratio: Option<f64>,
    pub max_drawdown_recovery_hours: Option<f64>,
    pub trade_count: usize, pub win_rate_pct: Option<f64>, pub profit_factor: Option<f64>,
    pub expectancy_per_exit_order: Option<f64>, pub turnover_quote: f64,
    pub average_exposure_pct: Option<f64>, pub equity_curve: Vec<ReplayEquityPoint>,
    pub frames: Vec<ReplayFrame>,
    pub fees_paid: f64, pub slippage_paid: f64, pub net_funding_cashflow: f64, pub funding_settlements: usize,
    pub funding_settlements_skipped_missing_mark: usize,
    pub fee_bps: f64, pub slippage_bps: f64, pub latency_ms: i64,
    pub max_participation_rate: f64, pub market_impact_bps: f64, pub market_impact_paid: f64,
    pub fills: Vec<ReplayFill>, pub last_decision: Option<ReplayDecision>,
    pub unfilled_pending_order: Option<ReplayPendingOrder>,
    pub execution_stress_scenarios: Vec<ExecutionStressScenario>,
    #[serde(skip)]
    /// Retained in serialized replay results for compatibility with historical clients.
    #[allow(dead_code)]
    pub adaptive_v2_state: Option<AdaptiveModelState>,
    pub assumptions: Vec<String>,
}
#[cfg(test)]
fn stress_funding_cashflow(net_funding_cashflow: f64, cost_multiplier: f64) -> (f64, f64) {
    let base_funding_cost = (-net_funding_cashflow).max(0.0);
    let stressed_funding_cost = base_funding_cost * cost_multiplier;
    let stressed_cashflow = net_funding_cashflow - (stressed_funding_cost - base_funding_cost);
    (stressed_funding_cost, stressed_cashflow)
}

#[cfg(test)]
fn funding_cashflow(position: f64, mark_price: f64, funding_rate: f64) -> f64 {
    if position.abs() <= 1e-12 || mark_price <= 0.0 { return 0.0; }
    -position * mark_price * funding_rate
}

#[cfg(test)]
fn event_mark_price(event: &ReplayEvent) -> Option<f64> {
    match event.event_type.as_str() {
        "trade" | "mark_price" => event.price.filter(|price| price.is_finite() && *price > 0.0),
        "book" => match (event.bid, event.ask) {
            (Some(bid), Some(ask)) if bid.is_finite() && ask.is_finite() && bid > 0.0 && ask >= bid => {
                let mid = (bid + ask) / 2.0;
                (mid.is_finite() && mid > 0.0).then_some(mid)
            }
            _ => None,
        },
        _ => None,
    }
}
#[cfg(test)]
fn replay_event_coverage(events: &[ReplayEvent]) -> (ReplayEventCoverage, Vec<String>) {
    let mut coverage = ReplayEventCoverage::default();
    for event in events {
        match event.event_type.as_str() {
            "trade" => coverage.trade_events += 1,
            "book" => coverage.book_events += 1,
            "funding" => coverage.funding_events += 1,
            "mark_price" => coverage.mark_price_events += 1,
            "open_interest" => coverage.open_interest_events += 1,
            "liquidation" => coverage.liquidation_events += 1,
            _ => {}
        }
        let buy_executable = event_execution_price(event, "buy").is_some()
            && event_available_liquidity(event, "buy").is_some();
        let sell_executable = event_execution_price(event, "sell").is_some()
            && event_available_liquidity(event, "sell").is_some();
        if buy_executable || sell_executable {
            coverage.executable_observations += 1;
        }
    }
    let mut warnings = Vec::new();
    if coverage.trade_events == 0 {
        warnings.push("Dataset contains no trade events; trade-flow features and trade-based fills are unavailable.".to_owned());
    }
    if coverage.book_events == 0 {
        warnings.push("Dataset contains no order-book events; spread, depth and book-based fills are unavailable.".to_owned());
    }
    if coverage.funding_events == 0 {
        warnings.push("Dataset contains no funding events; perpetual funding cashflows are not represented.".to_owned());
    }
    if coverage.mark_price_events == 0 {
        warnings.push("Dataset contains no explicit mark-price events; mark-based valuation uses available trade/book observations.".to_owned());
    }
    if coverage.open_interest_events == 0 {
        warnings.push("Dataset contains no open-interest snapshots; open-interest features are unavailable.".to_owned());
    }
    if coverage.liquidation_events == 0 {
        warnings.push("Dataset contains no liquidation events; liquidation-pressure features are unavailable.".to_owned());
    }
    if coverage.executable_observations == 0 {
        warnings.push("Dataset contains no executable trade or top-of-book observations; no order can fill.".to_owned());
    }
    (coverage, warnings)
}

#[cfg(test)]
fn event_execution_price(event: &ReplayEvent, action: &str) -> Option<f64> {
    let price = match (event.event_type.as_str(), action) {
        ("trade", "buy" | "sell") => event.price,
        ("book", "buy") => event.ask,
        ("book", "sell") => event.bid,
        _ => None,
    };
    price.filter(|value| value.is_finite() && *value > 0.0)
}

#[cfg(test)]
fn event_available_liquidity(event: &ReplayEvent, action: &str) -> Option<f64> {
    let quantity = match (event.event_type.as_str(), action) {
        ("trade", "buy" | "sell") => event.size,
        ("book", "buy") => event.ask_size,
        ("book", "sell") => event.bid_size,
        _ => None,
    };
    quantity.filter(|value| value.is_finite() && *value > 0.0)
}

#[cfg(test)]
pub fn replay(events: Vec<ReplayEvent>, strategy: &EdgeStrategy, initial_capital: f64,
              fee_bps: f64, slippage_bps: f64) -> Result<ReplayResult, String> {
    replay_with_execution(events, strategy, initial_capital, fee_bps, slippage_bps, 0, 0.10, 5.0)
}

#[cfg(test)]
pub fn replay_with_latency(events: Vec<ReplayEvent>, strategy: &EdgeStrategy, initial_capital: f64,
              fee_bps: f64, slippage_bps: f64, latency_ms: i64) -> Result<ReplayResult, String> {
    replay_with_execution(events, strategy, initial_capital, fee_bps, slippage_bps, latency_ms, 0.10, 5.0)
}

#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub fn replay_with_execution(events: Vec<ReplayEvent>, strategy: &EdgeStrategy, initial_capital: f64,
              fee_bps: f64, slippage_bps: f64, latency_ms: i64,
              max_participation_rate: f64, market_impact_bps: f64) -> Result<ReplayResult, String> {
    strategy.validate()?;
    replay_with_decider(events, strategy.strategy_key.clone(), strategy.version.clone(),
        |symbol, state, _event| {
            let decision = strategy.decide(symbol, state.ofi, state.funding_rate, state.spread_bps,
                state.ewma_abs_return, state.event_intensity, state.liquidation_events,
                state.last_liquidation_side.as_deref())?;
            Ok(ReplayDecision { action: decision.action.to_owned(), reason: decision.reason,
                score: None, alignment: None, angle_radians: None, feature_trace: None, measure_trace: None, engine_mechanics: None, market_mechanics: None })
        }, initial_capital, fee_bps, slippage_bps, latency_ms, max_participation_rate, market_impact_bps, &mut |_, _| Ok(()))
}

/// Run the identical execution simulator with the authoritative seven-force
/// engine used by live event ingestion. This keeps research replay and live
/// signal calculations on one versioned decision implementation.
#[allow(clippy::too_many_arguments)]
#[cfg(test)]
pub fn replay_with_vector_engine(events: Vec<ReplayEvent>, config: &EngineConfig, strategy_version: &str,
              initial_capital: f64, fee_bps: f64, slippage_bps: f64, latency_ms: i64,
              max_participation_rate: f64, market_impact_bps: f64) -> Result<ReplayResult, String> {
    replay_vector_engine_controlled(events, config, strategy_version, initial_capital, fee_bps, slippage_bps,
        latency_ms, max_participation_rate, market_impact_bps, &mut |_, _| Ok(()))
}

#[allow(clippy::too_many_arguments)]
#[cfg(test)]
fn replay_vector_engine_controlled(events: Vec<ReplayEvent>, config: &EngineConfig, strategy_version: &str,
              initial_capital: f64, fee_bps: f64, slippage_bps: f64, latency_ms: i64,
              max_participation_rate: f64, market_impact_bps: f64,
              checkpoint: &mut dyn FnMut(usize, usize) -> Result<(), String>) -> Result<ReplayResult, String> {
    replay_with_decider(events, "qoin-vector-baseline".to_owned(), strategy_version.to_owned(),
        |_symbol, state, event| {
            let observation = ForceObservation::from_rolling_market_state(
                state.ofi,
                state.liquidity_imbalance,
                state.ewma_abs_return,
                state.funding_rate,
                state.open_interest_change,
                state.liquidation_pressure,
                state.basis_bps,
                state.spread_bps,
                state.last_book_ts_ms.map(|book_ts| event.ts_ms.saturating_sub(book_ts)),
            );
            let mut signal = decide_vector(observation, config, false)
                .map_err(|error| error.to_string())?;
            signal.strategy_version = strategy_version.to_owned();
            let engine_mechanics = serde_json::json!({
                "feature_names": signal.feature_names,
                "raw_inputs": signal.raw_inputs,
                "features": signal.features,
                "attention": signal.attention,
                "attend": signal.attend,
                "attended_features": signal.attended_features,
                "decision_vector": signal.decision_vector,
                "magnitude": signal.magnitude,
                "interaction_contribution": signal.interaction_contribution,
                "active_force_count": signal.active_force_count,
                "diagnostics": signal.diagnostics,
                "strategy_version": signal.strategy_version,
                "config_fingerprint": signal.config_fingerprint,
                "input_event": {
                    "event_id": event.event_id,
                    "venue": event.venue,
                    "event_type": event.event_type,
                    "event_ts_ms": event.ts_ms,
                    "state_event_count": state.history.len(),
                    "state_last_event_ts_ms": state.last_event_ts_ms
                }
            });
            Ok(ReplayDecision { action: signal.action, reason: signal.rationale,
                score: Some(signal.score), alignment: Some(signal.alignment),
                angle_radians: Some(signal.angle_radians), feature_trace: Some(signal.feature_trace),
                measure_trace: None, engine_mechanics: Some(engine_mechanics), market_mechanics: None })
        }, initial_capital, fee_bps, slippage_bps, latency_ms, max_participation_rate, market_impact_bps, checkpoint)
}


/// Run a non-optimizing benchmark through the exact same event ordering,
/// fill model, capital accounting, fees, slippage, latency and impact simulator.
#[allow(clippy::too_many_arguments)]
#[cfg(test)]
pub fn replay_baseline(
    events: Vec<ReplayEvent>, baseline: &str, initial_capital: f64, fee_bps: f64,
    slippage_bps: f64, latency_ms: i64, max_participation_rate: f64, market_impact_bps: f64,
) -> Result<ReplayResult, String> {
    let mut entered = false;
    let baseline_name = baseline.to_owned();
    replay_with_decider(
        events,
        format!("baseline-{baseline}"),
        "research-baseline-v1".into(),
        move |_symbol, state, event| {
            let action = match baseline_name.as_str() {
                "no_trade" => "wait",
                "buy_and_hold" => {
                    if !entered && event_mark_price(event).is_some() {
                        entered = true;
                        "buy"
                    } else { "wait" }
                }
                "linear_momentum" => {
                    let mut trades = state.history.iter().rev()
                        .filter(|item| item.event_type == "trade")
                        .filter_map(|item| item.price.filter(|price| price.is_finite() && *price > 0.0));
                    match (trades.next(), trades.next()) {
                        (Some(current), Some(previous)) if current > previous => "buy",
                        (Some(current), Some(previous)) if current < previous => "sell",
                        _ => "wait",
                    }
                }
                _ => return Err("unsupported research baseline".into()),
            };
            Ok(ReplayDecision {
                action: action.into(),
                reason: format!("non-optimized {baseline_name} research baseline"),
                score: None, alignment: None, angle_radians: None,
                feature_trace: None, measure_trace: None, engine_mechanics: None, market_mechanics: None,
            })
        },
        initial_capital, fee_bps, slippage_bps, latency_ms,
        max_participation_rate, market_impact_bps, &mut |_, _| Ok(()))
}

/// Construct the same qualified adaptive coordinates from replay-visible state.
/// Single-instrument replay cannot synthesize cross-asset coordinates.
#[cfg(test)]
fn adaptive_replay_vector(state: &ReplayState, event: &ReplayEvent) -> Option<MarketVector> {
    let identity = format!("{}|{}|{}|{}", event.venue, event.symbol, event.ts_ms, event.event_id);
    let digest = Sha256::digest(identity.as_bytes());
    let vector_id = format!("replay-{}", hex::encode(&digest[..12]));
    let mut vector = MarketVector::new(
        vector_id, &event.venue, &event.symbol, "event-replay", event.ts_ms, event.ts_ms,
    ).ok()?;

    let trade_fresh = state.last_trade_ts_ms
        .is_some_and(|timestamp| timestamp <= event.ts_ms && event.ts_ms - timestamp <= 60_000);
    if event.venue == "binance_usdm"
        && state.last_book_ts_ms.is_some_and(|timestamp| timestamp <= event.ts_ms && event.ts_ms - timestamp <= 60_000) {
        vector.set_value(MarketFeature::LiquidityConcentration, Some(state.liquidity_imbalance.clamp(-1.0, 1.0)), 1.0).ok()?;
    }
    if trade_fresh {
        vector.set_value(MarketFeature::OrderFlowImbalance, Some(state.ofi.clamp(-1.0, 1.0)), 1.0).ok()?;
        vector.set_value(
            MarketFeature::RealizedVolatility,
            Some((state.ewma_abs_return / 0.01).clamp(-1.0, 1.0)),
            1.0,
        ).ok()?;
    }

    if event.venue == "binance_usdm" {
        let funding_fresh = state.history.iter().rev().find(|item|
            matches!(item.event_type.as_str(), "funding" | "mark_price") && item.funding_rate.is_some()
        ).is_some_and(|item| item.ts_ms <= event.ts_ms && event.ts_ms - item.ts_ms <= 8 * 60 * 60 * 1_000);
        if funding_fresh {
            if let Some(value) = state.funding_rate {
                vector.set_value(MarketFeature::FundingPressure, Some((value * 100.0).clamp(-1.0, 1.0)), 1.0).ok()?;
            }
        }
        let oi_fresh = state.history.iter().rev().find(|item|
            item.event_type == "open_interest" && item.open_interest.is_some()
        ).is_some_and(|item| item.ts_ms <= event.ts_ms && event.ts_ms - item.ts_ms <= 5 * 60_000);
        if oi_fresh && state.open_interest.is_some() {
            vector.set_value(MarketFeature::OpenInterestChange, Some((state.open_interest_change * 100.0).clamp(-1.0, 1.0)), 1.0).ok()?;
        }
        let liquidation_fresh = state.history.iter().rev().find(|item| item.event_type == "liquidation")
            .is_some_and(|item| item.ts_ms <= event.ts_ms && event.ts_ms - item.ts_ms <= 60_000);
        if liquidation_fresh && state.liquidation_events > 0 {
            vector.set_value(MarketFeature::LiquidationPressure, Some((state.liquidation_pressure / 10.0).clamp(-1.0, 1.0)), 1.0).ok()?;
        }
        let basis_fresh = state.history.iter().rev().find(|item| item.event_type == "mark_price")
            .is_some_and(|item| item.ts_ms <= event.ts_ms && event.ts_ms - item.ts_ms <= 60_000);
        if basis_fresh {
            if let Some(value) = state.basis_bps {
                vector.set_value(MarketFeature::Basis, Some((value / 25.0).clamp(-1.0, 1.0)), 1.0).ok()?;
            }
        }
    } else if matches!(event.venue.as_str(), "coinbase" | "kraken") {
        for feature in [MarketFeature::LiquidityConcentration, MarketFeature::FundingPressure,
            MarketFeature::OpenInterestChange, MarketFeature::LiquidationPressure, MarketFeature::Basis] {
            vector.set_not_applicable(feature);
        }
    }
    vector.validate().ok().map(|_| vector)
}

/// Research-only adaptive V2 replay. The shared execution simulator still
/// applies fees, latency, liquidity caps, partial fills, funding and impact.
#[allow(clippy::too_many_arguments)]
#[cfg(test)]
pub fn replay_with_adaptive_v2(
    events: Vec<ReplayEvent>,
    engine_config: &EngineConfig,
    strategy_version: &str,
    adaptive_config: AdaptiveConfig,
    initial_capital: f64,
    fee_bps: f64,
    slippage_bps: f64,
    latency_ms: i64,
    max_participation_rate: f64,
    market_impact_bps: f64,
) -> Result<ReplayResult, String> {
    replay_with_adaptive_v2_from_state(
        events, engine_config, strategy_version, adaptive_config, None, false,
        initial_capital, fee_bps, slippage_bps, latency_ms,
        max_participation_rate, market_impact_bps,
    )
}

/// Continue from a chronologically earlier adaptive state, or reset only the
/// relationship warm-up while retaining its learned coefficients (informed prior).
#[allow(clippy::too_many_arguments)]
#[cfg(test)]
pub fn replay_with_adaptive_v2_from_state(
    events: Vec<ReplayEvent>,
    engine_config: &EngineConfig,
    strategy_version: &str,
    mut adaptive_config: AdaptiveConfig,
    initial_state: Option<AdaptiveModelState>,
    informed_prior: bool,
    initial_capital: f64,
    fee_bps: f64,
    slippage_bps: f64,
    latency_ms: i64,
    max_participation_rate: f64,
    market_impact_bps: f64,
) -> Result<ReplayResult, String> {
    adaptive_config.validation_passed = true;
    adaptive_config.risk_checks_passed = true;
    adaptive_config.validate().map_err(|error| error.to_string())?;
    let outcome_events = events.clone();
    let state_holder = Rc::new(RefCell::new(initial_state));
    let state_capture = state_holder.clone();
    let mut reset_prior_pending = informed_prior;
    let mut result = replay_with_decider_policy(
        events,
        "qoin-adaptive-relationships-v2".into(),
        strategy_version.into(),
        move |_symbol, state, event| {
            let observation = ForceObservation {
                ofi: state.ofi,
                liquidity: state.liquidity_imbalance,
                volatility: state.ewma_abs_return / 0.01,
                funding: state.funding_rate.unwrap_or(0.0) * 100.0,
                open_interest_change: state.open_interest_change * 100.0,
                liquidation_pressure: state.liquidation_pressure / 10.0,
                basis: state.basis_bps.map(|basis| basis / 25.0).unwrap_or(0.0),
                spread_bps: state.spread_bps,
                spread_age_ms: state.last_book_ts_ms.map(|book_ts| event.ts_ms.saturating_sub(book_ts)),
            };
            let mut live = decide_vector(observation, engine_config, false)
                .map_err(|error| error.to_string())?;
            live.strategy_version = strategy_version.to_owned();

            if let Some(vector) = adaptive_replay_vector(state, event) {
                let existing = state_capture.borrow_mut().take();
                let mut model = match existing {
                    Some(prior) if reset_prior_pending => {
                        reset_prior_pending = false;
                        AdaptiveModelState::informed_prior(&prior, &vector, &adaptive_config)
                            .map_err(|error| format!("informed prior initialization failed: {error}"))?
                    }
                    Some(prior) => prior,
                    None => AdaptiveModelState::new(&vector, &adaptive_config)
                        .map_err(|error| error.to_string())?,
                };
                model.config = adaptive_config.clone();
                if model.last_vector_id != vector.vector_id {
                    model.observe(&vector, &adaptive_config)
                        .map_err(|error| format!("adaptive replay observation failed: {error}"))?;
                }

                // Only label a decision once a future trade at or beyond its
                // horizon is already inside the replay's current event-time.
                for pending in model.pending_outcomes.clone() {
                    let earliest = pending.decision_ts_ms.saturating_add(pending.horizon_ms);
                    if earliest > event.ts_ms { continue; }
                    let future = outcome_events.iter()
                        .filter(|candidate| candidate.event_type == "trade"
                            && candidate.ts_ms >= earliest && candidate.ts_ms <= event.ts_ms
                            && candidate.price.is_some_and(|price| price.is_finite() && price > 0.0))
                        .min_by(|left, right| left.ts_ms.cmp(&right.ts_ms).then_with(|| left.event_id.cmp(&right.event_id)));
                    if let Some(future) = future {
                        let future_price = future.price.unwrap_or(pending.reference_price);
                        let realized = (future_price / pending.reference_price - 1.0) * 10_000.0;
                        match model.label_outcome(&pending.decision_id, future.ts_ms, &future.event_id, realized, &adaptive_config) {
                            Ok(_) => {}
                            Err(qoin_set_theoretic_attention::AdaptiveError::InvalidState) => {
                                model.rollback_last_good().map_err(|error| error.to_string())?;
                            }
                            Err(error) => return Err(error.to_string()),
                        }
                    }
                }
                if event.event_type == "trade" {
                    if let Some(price) = event.price.filter(|price| price.is_finite() && *price > 0.0) {
                        model.record_decision(&event.event_id, event.ts_ms, price, &adaptive_config)
                            .map_err(|error| error.to_string())?;
                    }
                }
                let adaptive = model.decision(live.score, &adaptive_config)
                    .map_err(|error| error.to_string())?;
                let mut action = live.action.clone();
                if adaptive.composition.learned_influence_enabled {
                    let gates = live.diagnostics.spread_within_limit && live.diagnostics.spread_fresh
                        && live.diagnostics.alignment_passed && live.diagnostics.angle_passed;
                    action = if !gates { "wait".into() }
                        else if adaptive.composition.effective_score >= engine_config.signal_threshold { "buy".into() }
                        else if adaptive.composition.effective_score <= -engine_config.signal_threshold { "sell".into() }
                        else { "wait".into() };
                }
                let reason = format!(
                    "V2 research replay mode={} warmup={:?} state_version={} candidate_score={:.6}",
                    adaptive.composition.mode, adaptive.warmup.phase,
                    adaptive.learned_state_version, adaptive.composition.candidate_composed_score,
                );
                *state_capture.borrow_mut() = Some(model);
                Ok(ReplayDecision {
                    action,
                    reason,
                    score: Some(adaptive.composition.effective_score),
                    alignment: Some(live.alignment),
                    angle_radians: Some(live.angle_radians),
                    feature_trace: Some(live.feature_trace),
                    measure_trace: None, engine_mechanics: None, market_mechanics: None,
                })
            } else {
                Ok(ReplayDecision {
                    action: live.action.clone(),
                    reason: live.rationale.clone(),
                    score: Some(live.score),
                    alignment: Some(live.alignment),
                    angle_radians: Some(live.angle_radians),
                    feature_trace: Some(live.feature_trace),
                    measure_trace: None, engine_mechanics: None, market_mechanics: None,
                })
            }
        },
        initial_capital, fee_bps, slippage_bps, latency_ms,
        max_participation_rate, market_impact_bps, true, None, &mut |_, _| Ok(()))?;
    result.adaptive_v2_state = state_holder.borrow_mut().take();
    Ok(result)
}

/// Simple one-variable order-flow baseline for adaptive walk-forward comparisons.
#[allow(clippy::too_many_arguments)]
#[cfg(test)]
pub fn replay_with_order_flow_baseline(
    events: Vec<ReplayEvent>,
    initial_capital: f64,
    fee_bps: f64,
    slippage_bps: f64,
    latency_ms: i64,
    max_participation_rate: f64,
    market_impact_bps: f64,
    threshold: f64,
) -> Result<ReplayResult, String> {
    if !threshold.is_finite() || threshold <= 0.0 || threshold > 1.0 {
        return Err("order-flow baseline threshold must be in (0, 1]".into());
    }
    replay_with_decider(
        events, "order-flow-one-variable".into(), "ofi-threshold-v1".into(),
        move |_symbol, state, _event| {
            let action = if state.ofi >= threshold { "buy" }
                else if state.ofi <= -threshold { "sell" } else { "wait" };
            Ok(ReplayDecision {
                action: action.into(), reason: "single-variable order-flow threshold baseline".into(),
                score: Some(state.ofi), alignment: None, angle_radians: None,
                feature_trace: None, measure_trace: None, engine_mechanics: None, market_mechanics: None,
            })
        },
        initial_capital, fee_bps, slippage_bps, latency_ms,
        max_participation_rate, market_impact_bps, &mut |_, _| Ok(()))
}

/// Missing-aware two-feature linear baseline: equal signed contributions
/// from trade-flow imbalance and fresh Binance top-of-book imbalance.
#[allow(clippy::too_many_arguments)]
#[cfg(test)]
pub fn replay_with_linear_baseline(
    events: Vec<ReplayEvent>,
    initial_capital: f64,
    fee_bps: f64,
    slippage_bps: f64,
    latency_ms: i64,
    max_participation_rate: f64,
    market_impact_bps: f64,
    threshold: f64,
) -> Result<ReplayResult, String> {
    if !threshold.is_finite() || threshold <= 0.0 || threshold > 1.0 {
        return Err("linear baseline threshold must be in (0, 1]".into());
    }
    replay_with_decider(
        events, "linear-baseline".into(), "linear-ofi-liquidity-v1".into(),
        move |_symbol, state, event| {
            let trade_flow = state.last_trade_ts_ms
                .filter(|timestamp| *timestamp <= event.ts_ms && event.ts_ms - *timestamp <= 60_000)
                .map(|_| state.ofi.clamp(-1.0, 1.0));
            let book_flow = if event.venue == "binance_usdm" {
                state.last_book_ts_ms
                    .filter(|timestamp| *timestamp <= event.ts_ms && event.ts_ms - *timestamp <= 60_000)
                    .map(|_| state.liquidity_imbalance.clamp(-1.0, 1.0))
            } else { None };
            let score = match (trade_flow, book_flow) {
                (Some(flow), Some(book)) => Some((flow + book) / 2.0),
                (Some(flow), None) => Some(flow),
                (None, Some(book)) => Some(book),
                (None, None) => None,
            };
            let action = match score {
                Some(value) if value >= threshold => "buy",
                Some(value) if value <= -threshold => "sell",
                _ => "wait",
            };
            Ok(ReplayDecision {
                action: action.into(),
                reason: "fixed missing-aware linear baseline".into(),
                score,
                alignment: None,
                angle_radians: None,
                feature_trace: None,
                measure_trace: None, engine_mechanics: None, market_mechanics: None,
            })
        },
        initial_capital, fee_bps, slippage_bps, latency_ms,
        max_participation_rate, market_impact_bps, &mut |_, _| Ok(()))
}

/// No-trade baseline for the experiment-log control comparison.
#[cfg(test)]
pub fn replay_no_trade(
    events: Vec<ReplayEvent>,
    initial_capital: f64,
    fee_bps: f64,
    slippage_bps: f64,
    latency_ms: i64,
    max_participation_rate: f64,
    market_impact_bps: f64,
) -> Result<ReplayResult, String> {
    replay_with_decider(
        events, "no-trade".into(), "no-trade-v1".into(),
        |_symbol, _state, _event| Ok(ReplayDecision {
            action: "wait".into(), reason: "no-trade baseline".into(),
            score: Some(0.0), alignment: None, angle_radians: None,
            feature_trace: None, measure_trace: None, engine_mechanics: None, market_mechanics: None,
        }),
        initial_capital, fee_bps, slippage_bps, latency_ms,
        max_participation_rate, market_impact_bps, &mut |_, _| Ok(()))
}

/// Buy-and-hold baseline: submit one long entry at the first eligible signal.
#[cfg(test)]
pub fn replay_buy_and_hold(
    events: Vec<ReplayEvent>,
    initial_capital: f64,
    fee_bps: f64,
    slippage_bps: f64,
    latency_ms: i64,
    max_participation_rate: f64,
    market_impact_bps: f64,
) -> Result<ReplayResult, String> {
    replay_with_decider(
        events, "buy-and-hold".into(), "buy-and-hold-v1".into(),
        |_symbol, _state, _event| Ok(ReplayDecision {
            action: "buy".into(), reason: "buy-and-hold baseline".into(),
            score: None, alignment: None, angle_radians: None,
            feature_trace: None, measure_trace: None, engine_mechanics: None, market_mechanics: None,
        }),
        initial_capital, fee_bps, slippage_bps, latency_ms,
        max_participation_rate, market_impact_bps, &mut |_, _| Ok(()))
}

#[cfg(test)]
fn measure_ledger_v2_decision(state:&ReplayState,event:&ReplayEvent)->Result<ReplayDecision,String>{
    let history=&state.history;
    let trades:Vec<&ReplayEvent>=history.iter().filter(|e|e.event_type=="trade").collect();
    let buys:Vec<&ReplayEvent>=trades.iter().copied().filter(|e|e.side.as_deref()==Some("buy")).collect();
    let sells:Vec<&ReplayEvent>=trades.iter().copied().filter(|e|e.side.as_deref()==Some("sell")).collect();
    let long_liq=history.iter().filter(|e|e.event_type=="liquidation"&&e.liquidation_side.as_deref()==Some("long")).count() as f64;
    let short_liq=history.iter().filter(|e|e.event_type=="liquidation"&&e.liquidation_side.as_deref()==Some("short")).count() as f64;
    let liquidation_count=history.iter().filter(|e|e.event_type=="liquidation").count() as f64;
    let positive_funding=history.iter().filter(|e|e.funding_rate.is_some_and(|v|v>0.0)).count() as f64;
    let negative_funding=history.iter().filter(|e|e.funding_rate.is_some_and(|v|v<0.0)).count() as f64;
    let funding_count=history.iter().filter(|e|matches!(e.event_type.as_str(),"funding"|"mark_price")&&e.funding_rate.is_some()).count() as f64;
    let buy_volume:f64=buys.iter().filter_map(|e|e.size.filter(|v|v.is_finite()&&*v>=0.0)).sum();
    let sell_volume:f64=sells.iter().filter_map(|e|e.size.filter(|v|v.is_finite()&&*v>=0.0)).sum();
    let total_trade_volume:f64=trades.iter().filter_map(|e|e.size.filter(|v|v.is_finite()&&*v>=0.0)).sum();
    let observed_sizes=trades.iter().filter(|e|e.size.is_some_and(|v|v.is_finite()&&v>=0.0)).count();
    let buy_rel=buys.iter().map(|source|history.iter().filter(|target|target.event_type=="liquidation"&&(1..=60_000).contains(&target.ts_ms.saturating_sub(source.ts_ms))).count() as f64).sum::<f64>();
    let sell_rel=sells.iter().map(|source|history.iter().filter(|target|target.event_type=="liquidation"&&(1..=60_000).contains(&target.ts_ms.saturating_sub(source.ts_ms))).count() as f64).sum::<f64>();
    let trade_count=trades.len() as f64;
    let count_imbalance=if trade_count>0.0{(buys.len() as f64-sells.len() as f64)/trade_count}else{0.0};
    let volume_imbalance=if total_trade_volume>0.0{(buy_volume-sell_volume)/total_trade_volume}else{0.0};
    let liq_total=liquidation_count;
    let liquidation_imbalance=if liq_total>0.0{(short_liq-long_liq)/liq_total}else{0.0};
    let funding_total=funding_count;
    let funding_imbalance=if funding_total>0.0{(positive_funding-negative_funding)/funding_total}else{0.0};
    let relation_imbalance=if buy_rel+sell_rel>0.0{(buy_rel-sell_rel)/(buy_rel+sell_rel)}else{0.0};
    let mut weighted=0.0;let mut total_weight=0.0;
    if trade_count>0.0{weighted+=0.25*count_imbalance;total_weight+=0.25;}
    if observed_sizes>0{weighted+=0.35*volume_imbalance;total_weight+=0.35;}
    if liq_total>0.0{weighted+=0.20*liquidation_imbalance;total_weight+=0.20;}
    if funding_total>0.0{weighted+=0.10*funding_imbalance;total_weight+=0.10;}
    if buy_rel+sell_rel>0.0{weighted+=0.10*relation_imbalance;total_weight+=0.10;}
    let score=if total_weight>0.0{weighted/total_weight}else{0.0};
    let spread_ok=state.spread_bps.map(|v|v.is_finite()&&v<=30.0).unwrap_or(true);
    let quote_fresh=state.last_book_ts_ms.map(|ts|event.ts_ms.saturating_sub(ts)<=30_000).unwrap_or(true);
    let ready=trade_count>=10.0&&history.len()>=20&&total_weight>0.0;
    let action=if !ready||!spread_ok||!quote_fresh{"wait"}else if score>=0.15{"buy"}else if score<=-0.15{"sell"}else{"wait"};
    let reason=if !ready{"Insufficient finite event measure for V2; the algorithm abstains."}
        else if !spread_ok{"Observed spread exceeds the V2 risk gate; the algorithm abstains."}
        else if !quote_fresh{"The latest order-book observation is stale; the algorithm abstains."}
        else if action=="wait"{"The normalized empirical-measure score remains inside the neutral region."}
        else{"The normalized empirical-measure score crossed the V2 directional threshold."};
    let measure_trace=serde_json::json!({
        "universe_count":history.len(),
        "counting_measure":{"all_trades":trade_count,"buy_trades":buys.len(),"sell_trades":sells.len(),
            "long_liquidations":long_liq,"short_liquidations":short_liq},
        "trade_size_measure":{"buy_volume":buy_volume,"sell_volume":sell_volume,"total_observed_volume":total_trade_volume,"observed_trade_sizes":observed_sizes,
            "missing_trade_sizes":trades.len().saturating_sub(observed_sizes)},
        "empirical_imbalances":{"trade_count":count_imbalance,"trade_size":volume_imbalance,
            "liquidation":liquidation_imbalance,"funding_sign":funding_imbalance,"temporal_relation":relation_imbalance},
        "temporal_relations":{"buy_trades_preceding_liquidations":buy_rel,
            "sell_trades_preceding_liquidations":sell_rel,"window_ms":60_000},
        "component_weights":{"trade_count":0.25,"trade_size":0.35,"liquidation":0.20,"funding_sign":0.10,"temporal_relation":0.10},
        "observed_weight_total":total_weight,"normalized_score":score,"sample_ready":ready,
        "interpretation":"Finite empirical measures over replay observations; temporal precedence is not causal evidence."
    });
    Ok(ReplayDecision{action:action.into(),reason:reason.into(),score:Some(score),alignment:Some(score.abs()),angle_radians:None,feature_trace:None,measure_trace:Some(measure_trace),engine_mechanics:None,market_mechanics:None})
}

/// Dispatch a versioned registered algorithm into the event-by-event execution simulator.
#[allow(clippy::too_many_arguments)]
#[cfg(test)]
pub fn replay_with_algorithm(
    events: Vec<ReplayEvent>, algorithm_id: &str, config: &EngineConfig, strategy_version: &str,
    initial_capital: f64, fee_bps: f64, slippage_bps: f64, latency_ms: i64,
    max_participation_rate: f64, market_impact_bps: f64,
) -> Result<ReplayResult, String> {
    replay_with_algorithm_controlled(events, algorithm_id, config, strategy_version, initial_capital,
        fee_bps, slippage_bps, latency_ms, max_participation_rate, market_impact_bps, &mut |_, _| Ok(()))
}

#[allow(clippy::too_many_arguments)]
#[cfg(test)]
pub fn replay_with_algorithm_controlled(
    events: Vec<ReplayEvent>, algorithm_id: &str, config: &EngineConfig, strategy_version: &str,
    initial_capital: f64, fee_bps: f64, slippage_bps: f64, latency_ms: i64,
    max_participation_rate: f64, market_impact_bps: f64,
    checkpoint: &mut dyn FnMut(usize, usize) -> Result<(), String>,
) -> Result<ReplayResult, String> {
    match algorithm_id {
        "qoin-vector-baseline" => replay_vector_engine_controlled(events, config, strategy_version,
            initial_capital, fee_bps, slippage_bps, latency_ms, max_participation_rate, market_impact_bps, checkpoint)
            .map(|mut result| { result.algorithm_version="edge-map-v1".into(); result }),
        "qoin-measure-ledger-v2" => replay_with_decider(events, "qoin-measure-ledger-v2".into(), "measure-ledger-v2".into(),
            |_symbol,state,event|measure_ledger_v2_decision(state,event),
            initial_capital,fee_bps,slippage_bps,latency_ms,max_participation_rate,market_impact_bps, checkpoint)
            .map(|mut result|{result.algorithm_version="measure-ledger-v2".into();result}),
        _ => Err("algorithm ID is not registered for backtesting".into()),
    }
}

/// Execute state-paced decisions through the existing causal fill and portfolio simulator.
///
/// The supplied decisions are the only source of directional intent. This function
/// deliberately does not call either legacy strategy or the event-by-event vector
/// decider. Non-boundary observations only advance the execution clock and may fill
/// an already-pending order; they cannot create a new order.
#[allow(clippy::too_many_arguments)]
#[cfg(test)]
pub(crate) fn replay_with_state_paced_decisions(
    events: Vec<ReplayEvent>,
    decisions: &[crate::state_paced_backtest::StatePacedBacktestDecision],
    model_version: &str,
    initial_capital: f64,
    fee_bps: f64,
    slippage_bps: f64,
    latency_ms: i64,
    max_participation_rate: f64,
    market_impact_bps: f64,
) -> Result<ReplayResult, String> {
    replay_with_state_paced_decisions_with_policy(
        events, decisions, model_version, initial_capital, fee_bps, slippage_bps,
        latency_ms, max_participation_rate, market_impact_bps, true,
    )
}

#[allow(clippy::too_many_arguments)]
#[cfg(test)]
pub(crate) fn replay_with_state_paced_decisions_with_policy(
    events: Vec<ReplayEvent>,
    decisions: &[crate::state_paced_backtest::StatePacedBacktestDecision],
    model_version: &str,
    initial_capital: f64,
    fee_bps: f64,
    slippage_bps: f64,
    latency_ms: i64,
    max_participation_rate: f64,
    market_impact_bps: f64,
    allow_short: bool,
) -> Result<ReplayResult, String> {
    replay_with_state_paced_decisions_with_policy_and_step(
        events, decisions, model_version, initial_capital, fee_bps, slippage_bps,
        latency_ms, max_participation_rate, market_impact_bps, allow_short, None,
    )
}

#[allow(clippy::too_many_arguments)]
#[cfg(test)]
pub(crate) fn replay_with_state_paced_decisions_with_policy_and_step(
    events: Vec<ReplayEvent>,
    decisions: &[crate::state_paced_backtest::StatePacedBacktestDecision],
    model_version: &str,
    initial_capital: f64,
    fee_bps: f64,
    slippage_bps: f64,
    latency_ms: i64,
    max_participation_rate: f64,
    market_impact_bps: f64,
    allow_short: bool,
    quantity_step: Option<f64>,
) -> Result<ReplayResult, String> {
    if decisions.windows(2).any(|pair| pair[1].decision_at_ms <= pair[0].decision_at_ms) {
        return Err("state-paced decisions must be strictly ordered by decision timestamp".into());
    }
    let event_keys: std::collections::HashSet<(i64, String)> =
        events.iter().map(|event| (event.ts_ms, event.event_id.clone())).collect();
    if decisions.iter().any(|decision| {
        !event_keys.contains(&(decision.decision_at_ms, decision.decision_event_id.clone()))
    }) {
        return Err("every state-paced decision must map to its exact observed source event".into());
    }
    let decision_map: std::collections::HashMap<(i64, String), &crate::state_paced_backtest::StatePacedBacktestDecision> =
        decisions.iter().map(|decision| {
            ((decision.decision_at_ms, decision.decision_event_id.clone()), decision)
        }).collect();
    let mut emitted = std::collections::HashSet::<(i64, String)>::new();
    let version = model_version.to_owned();
    let mut result = replay_with_decider_policy(
        events,
        "qoin-state-paced".into(),
        version.clone(),
        move |_symbol, _state, event| {
            let event_key = (event.ts_ms, event.event_id.clone());
            let Some(decision) = decision_map.get(&event_key).copied()
                .filter(|_| emitted.insert(event_key)) else {
                return Ok(ReplayDecision {
                    action: "wait".into(),
                    reason: "no state-paced window boundary at this observation".into(),
                    score: None,
                    alignment: None,
                    angle_radians: None,
                    feature_trace: None,
                    measure_trace: None,
                    engine_mechanics: None, market_mechanics: None,
                });
            };
            let action = match decision.action.to_ascii_lowercase().as_str() {
                "buy" => "buy",
                "sell" => "sell",
                "close" => "close",
                "wait" => "wait",
                _ => return Err("state-paced engine emitted an unsupported backtest action".into()),
            };
            Ok(ReplayDecision {
                action: action.into(),
                reason: decision.reason.clone().unwrap_or_else(|| "state-paced window decision".into()),
                score: decision.score,
                alignment: None,
                angle_radians: None,
                feature_trace: None,
                measure_trace: None,
                engine_mechanics: decision.vector_trace.clone(),
                market_mechanics: decision.market_mechanics.clone(),
            })
        },
        initial_capital,
        fee_bps,
        slippage_bps,
        latency_ms,
        max_participation_rate,
        market_impact_bps,
        allow_short,
        quantity_step,
        &mut |_, _| Ok(()),
    )?;
    result.algorithm_version = version;
    Ok(result)
}

#[allow(clippy::too_many_arguments)]
#[cfg(test)]
fn replay_with_decider<F>(events: Vec<ReplayEvent>, strategy_key: String, strategy_version: String,
              decide: F, initial_capital: f64, fee_bps: f64, slippage_bps: f64, latency_ms: i64,
              max_participation_rate: f64, market_impact_bps: f64,
              checkpoint: &mut dyn FnMut(usize, usize) -> Result<(), String>) -> Result<ReplayResult, String>
where F: FnMut(&str, &ReplayState, &ReplayEvent) -> Result<ReplayDecision, String> {
    replay_with_decider_policy(
        events, strategy_key, strategy_version, decide, initial_capital, fee_bps,
        slippage_bps, latency_ms, max_participation_rate, market_impact_bps, true, None, checkpoint,
    )
}

#[cfg(test)]
fn round_replay_quantity(quantity: f64, step: Option<f64>) -> f64 {
    match step {
        Some(step) if step.is_finite() && step > 0.0 && quantity.is_finite() && quantity > 0.0 =>
            ((quantity / step) + 1e-10).floor() * step,
        _ => quantity,
    }
}

#[allow(clippy::too_many_arguments)]
#[cfg(test)]
fn replay_with_decider_policy<F>(mut events: Vec<ReplayEvent>, strategy_key: String, strategy_version: String,
              mut decide: F, initial_capital: f64, fee_bps: f64, slippage_bps: f64, latency_ms: i64,
              max_participation_rate: f64, market_impact_bps: f64, allow_short: bool,
              quantity_step: Option<f64>,
              checkpoint: &mut dyn FnMut(usize, usize) -> Result<(), String>) -> Result<ReplayResult, String>
where F: FnMut(&str, &ReplayState, &ReplayEvent) -> Result<ReplayDecision, String> {
    if !initial_capital.is_finite() || initial_capital <= 0.0 || !fee_bps.is_finite()
        || fee_bps < 0.0 || !slippage_bps.is_finite() || !(0.0..10_000.0).contains(&slippage_bps)
        || !(0..=60_000).contains(&latency_ms) || !max_participation_rate.is_finite()
        || max_participation_rate <= 0.0 || max_participation_rate > 1.0
        || !market_impact_bps.is_finite() || market_impact_bps < 0.0 || market_impact_bps > 1_000.0
        || slippage_bps + market_impact_bps >= 10_000.0
        || quantity_step.is_some_and(|step| !step.is_finite() || step <= 0.0) {
        return Err("capital must be positive; fee/slippage must be finite and non-negative; latency must be between 0 and 60000 ms; max participation must be in (0, 1]; market impact must be in [0, 1000] bps and combined slippage/impact must stay below 10000 bps".into());
    }
    if events.is_empty() { return Err("no persisted market events in the requested replay window".into()); }
    // Historical ingestion can retry writes. Deduplicate exact event replays,
    // but reject reused IDs with changed payloads before computing indicators.
    let mut unique_events = std::collections::HashMap::<String, ReplayEvent>::with_capacity(events.len());
    for event in events.drain(..) {
        if event.event_id.trim().is_empty() {
            return Err("replay contains an empty event ID".into());
        }
        if !matches!(event.event_type.as_str(), "trade" | "book" | "funding" | "mark_price" | "open_interest" | "liquidation") {
            return Err(format!("replay contains unsupported event type: {}", event.event_type));
        }
        if event.side.as_deref().is_some_and(|side| !matches!(side, "buy" | "sell"))
            || event.liquidation_side.as_deref().is_some_and(|side| !matches!(side, "long" | "short")) {
            return Err("replay contains an invalid trade or liquidation side".into());
        }
        if let Some(previous) = unique_events.get(&event.event_id) {
            if previous != &event {
                return Err(format!("conflicting historical records reuse event ID: {}", event.event_id));
            }
            continue;
        }
        unique_events.insert(event.event_id.clone(), event);
    }
    let mut events: Vec<ReplayEvent> = unique_events.into_values().collect();
    if events.is_empty() { return Err("no unique market events in the requested replay window".into()); }
    events.sort_by(|a,b| a.ts_ms.cmp(&b.ts_ms).then_with(||a.event_id.cmp(&b.event_id)));
    let symbol=events[0].symbol.clone();
    if events.iter().any(|e| e.symbol != symbol) { return Err("replay events must contain exactly one canonical symbol".into()); }
    let venue = events[0].venue.clone();
    if venue.trim().is_empty() || events.iter().any(|e| e.venue != venue) {
        return Err("replay events must contain exactly one non-empty venue; select a venue before replaying mixed-provider symbols".into());
    }
    if events.iter().any(|e| {
        e.ts_ms <= 0
            || [e.price, e.size, e.bid, e.ask, e.bid_size, e.ask_size, e.funding_rate, e.open_interest]
                .into_iter().flatten().any(|v| !v.is_finite())
            || e.price.map(|v| v <= 0.0).unwrap_or(false)
            || [e.size, e.bid_size, e.ask_size, e.open_interest].into_iter().flatten().any(|v| v < 0.0)
            || matches!((e.bid, e.ask), (Some(bid), Some(ask)) if bid <= 0.0 || ask < bid)
    }) {
        return Err("replay contains invalid timestamps, prices, sizes, book values or provider metrics".into());
    }
    let (event_coverage, data_quality_warnings) = replay_event_coverage(&events);
    let mut state=ReplayState::default();
    let mut cash=initial_capital; let mut position=0.0; let mut position_entry_cost=0.0; let mut fees=0.0; let mut slippage=0.0;
    let mut peak=initial_capital; let mut max_dd: f64=0.0; let mut fills=Vec::new();
    let mut net_funding_cashflow=0.0; let mut funding_settlements=0usize; let mut funding_settlements_skipped_missing_mark=0usize; let mut market_impact_paid=0.0;
    let mut buys=0; let mut sells=0; let mut waits=0; let mut last_decision=None;
    let mut equity_curve=Vec::<ReplayEquityPoint>::new();
    let mut replay_frames=Vec::<ReplayFrame>::new();
    let mut pending_order: Option<ReplayPendingOrder> = None;
    let total_events = events.len();
    let frame_stride = total_events.div_ceil(1200).max(1);
    for (event_index, event) in events.iter().enumerate() {
        checkpoint(event_index + 1, total_events)?;
        if let Some(previous_ts) = state.last_event_ts_ms {
            let elapsed_ms = event.ts_ms.saturating_sub(previous_ts) as f64;
            let decay = (-std::f64::consts::LN_2 * elapsed_ms / 60_000.0).exp();
            state.signed_flow *= decay;
            state.total_trade_size *= decay;
            state.liquidation_pressure *= decay;
            let oi_decay = (-std::f64::consts::LN_2 * elapsed_ms / 300_000.0).exp();
            state.open_interest_change *= oi_decay;
        }
        let current_mark_price = event_mark_price(event);
        if let Some(price) = current_mark_price { state.last_mark_price = Some(price); state.last_mark_ts_ms = Some(event.ts_ms); }

        // A decision made on an earlier event may only fill on this later,
        // executable trade/book observation. Funding and mark events are not fills.
        if let Some(mut pending) = pending_order.take() {
            let eligible = event.ts_ms > pending.decision_ts_ms
                && event.ts_ms >= pending.submitted_ts_ms.saturating_add(latency_ms);
            let mut keep_pending = true;
            if eligible {
                if let Some(price) = event_execution_price(event, &pending.action) {
                    let mark = current_mark_price.unwrap_or(price);
                    let target_quantity = round_replay_quantity(pending.target_quantity.unwrap_or_else(|| {
                        let equity = (cash + position * mark).max(0.0);
                        if pending.action == "buy" && position < 0.0 {
                            position.abs()
                        } else if pending.action == "buy" {
                            (cash / (price * (1.0 + (slippage_bps + market_impact_bps) / 10_000.0) * (1.0 + fee_bps / 10_000.0))).max(0.0)
                        } else if pending.action == "sell" && position > 0.0 {
                            position
                        } else {
                            (equity / (price * (1.0 + (slippage_bps + market_impact_bps) / 10_000.0))).max(0.0)
                        }
                    }), quantity_step);
                    pending.target_quantity = Some(target_quantity);
                    let remaining_before = (target_quantity - pending.filled_quantity).max(0.0);
                    if target_quantity <= 1e-12 { keep_pending = false; }
                    let observed_liquidity = event_available_liquidity(event, &pending.action);
                    let quote_size_missing = event.event_type == "book" && match pending.action.as_str() {
                        "buy" => event.ask_size.is_none(),
                        "sell" => event.bid_size.is_none(),
                        _ => false,
                    };
                    let quote_only = observed_liquidity.is_none() && quote_size_missing;
                    // When the provider supplies only a top-of-book quote, use a
                    // bounded per-observation participation cadence rather than
                    // inventing unlimited displayed depth.
                    let available_liquidity = observed_liquidity.unwrap_or(
                        if quote_only { target_quantity } else { 0.0 }
                    );
                    let liquidity_cap = if quote_only {
                        target_quantity * max_participation_rate
                    } else {
                        available_liquidity * max_participation_rate
                    };
                    let quantity = round_replay_quantity(remaining_before.min(liquidity_cap), quantity_step);
                    if quantity > 0.0 {
                        if pending.action == "buy" && position < -1e-12 {
                            // Buy-to-cover an existing short position.
                            let base_execution = price * (1.0 + slippage_bps / 10_000.0);
                            let max_execution = price * (1.0 + (slippage_bps + market_impact_bps) / 10_000.0);
                            let affordable_quantity = (cash / (max_execution * (1.0 + fee_bps / 10_000.0))).max(0.0);
                            let quantity = round_replay_quantity(quantity.min(position.abs()).min(affordable_quantity), quantity_step);
                            if quantity > 0.0 {
                                let participation_ratio = (quantity / available_liquidity).clamp(0.0, 1.0);
                                let applied_impact_bps = market_impact_bps * participation_ratio.powi(2);
                                let execution = price * (1.0 + (slippage_bps + applied_impact_bps) / 10_000.0);
                                let fee = quantity * execution * fee_bps / 10_000.0;
                                let cover_cost = quantity * execution + fee;
                                let entry_proceeds_portion = (-position_entry_cost) * (quantity / position.abs());
                                let realized_pnl = entry_proceeds_portion - cover_cost;
                                let slip = quantity * (base_execution - price);
                                let impact_cost = quantity * (execution - base_execution);
                                cash -= cover_cost;
                                position += quantity;
                                position_entry_cost += entry_proceeds_portion;
                                if position.abs() <= 1e-12 {
                                    position = 0.0;
                                    position_entry_cost = 0.0;
                                }
                                fees += fee;
                                slippage += slip;
                                market_impact_paid += impact_cost;
                                let filled_after = pending.filled_quantity + quantity;
                                let remaining_after = (target_quantity - filled_after).max(0.0);
                                let status = if remaining_after <= 1e-12 { ReplayOrderStatus::Filled } else { ReplayOrderStatus::PartiallyFilled };
                                fills.push(ReplayFill {
                                    order_id: pending.order_id.clone(), status,
                                    ts_ms: event.ts_ms, event_id: event.event_id.clone(), action: "BUY_TO_COVER".into(),
                                    price: execution, quantity, fee, slippage_cost: slip, realized_pnl,
                                    equity_after: cash + position * mark, reason: if quote_only { format!("{}; quote-only cadence proxy", pending.reason) } else { pending.reason.clone() },
                                    decision_ts_ms: pending.decision_ts_ms,
                                    decision_event_id: pending.decision_event_id.clone(),
                                    submitted_ts_ms: pending.submitted_ts_ms,
                                    submitted_event_id: pending.submitted_event_id.clone(),
                                    target_quantity, filled_quantity: filled_after, remaining_quantity: remaining_after,
                                    market_impact_bps: applied_impact_bps, market_impact_cost: impact_cost,
                                });
                                pending.filled_quantity = filled_after;
                                pending.remaining_quantity = Some(remaining_after);
                                pending.status = status;
                                keep_pending = status != ReplayOrderStatus::Filled;
                            }
                        } else if pending.action == "buy" && cash > 0.0 {
                            // Open or add to a long position.
                            let base_execution = price * (1.0 + slippage_bps / 10_000.0);
                            let max_execution = price * (1.0 + (slippage_bps + market_impact_bps) / 10_000.0);
                            let affordable_quantity = (cash / (max_execution * (1.0 + fee_bps / 10_000.0))).max(0.0);
                            let quantity = round_replay_quantity(quantity.min(affordable_quantity), quantity_step);
                            if quantity > 0.0 {
                                let participation_ratio = (quantity / available_liquidity).clamp(0.0, 1.0);
                                let applied_impact_bps = market_impact_bps * participation_ratio.powi(2);
                                let execution = price * (1.0 + (slippage_bps + applied_impact_bps) / 10_000.0);
                                let fee = quantity * execution * fee_bps / 10_000.0;
                                let slip = quantity * (base_execution - price);
                                let impact_cost = quantity * (execution - base_execution);
                                cash -= quantity * execution + fee;
                                position += quantity;
                                position_entry_cost += quantity * execution + fee;
                                fees += fee;
                                slippage += slip;
                                market_impact_paid += impact_cost;
                                let filled_after = pending.filled_quantity + quantity;
                                let remaining_after = (target_quantity - filled_after).max(0.0);
                                let status = if remaining_after <= 1e-12 { ReplayOrderStatus::Filled } else { ReplayOrderStatus::PartiallyFilled };
                                fills.push(ReplayFill {
                                    order_id: pending.order_id.clone(), status,
                                    ts_ms: event.ts_ms, event_id: event.event_id.clone(), action: "BUY".into(),
                                    price: execution, quantity, fee, slippage_cost: slip, realized_pnl: 0.0,
                                    equity_after: cash + position * mark, reason: if quote_only { format!("{}; quote-only cadence proxy", pending.reason) } else { pending.reason.clone() },
                                    decision_ts_ms: pending.decision_ts_ms,
                                    decision_event_id: pending.decision_event_id.clone(),
                                    submitted_ts_ms: pending.submitted_ts_ms,
                                    submitted_event_id: pending.submitted_event_id.clone(),
                                    target_quantity, filled_quantity: filled_after, remaining_quantity: remaining_after,
                                    market_impact_bps: applied_impact_bps, market_impact_cost: impact_cost,
                                });
                                pending.filled_quantity = filled_after;
                                pending.remaining_quantity = Some(remaining_after);
                                pending.status = status;
                                keep_pending = status != ReplayOrderStatus::Filled;
                            }
                        } else if pending.action == "sell" && position > 1e-12 {
                            // Sell to close an existing long position.
                            let quantity = round_replay_quantity(quantity.min(position), quantity_step);
                            let base_execution = price * (1.0 - slippage_bps / 10_000.0);
                            let participation_ratio = (quantity / available_liquidity).clamp(0.0, 1.0);
                            let applied_impact_bps = market_impact_bps * participation_ratio.powi(2);
                            let execution = price * (1.0 - (slippage_bps + applied_impact_bps) / 10_000.0);
                            let fee = quantity * execution * fee_bps / 10_000.0;
                            let slip = quantity * (price - base_execution);
                            let impact_cost = quantity * (base_execution - execution);
                            let proceeds = quantity * execution - fee;
                            let entry_cost_portion = position_entry_cost * (quantity / position);
                            let realized_pnl = proceeds - entry_cost_portion;
                            cash += proceeds;
                            position -= quantity;
                            position_entry_cost = (position_entry_cost - entry_cost_portion).max(0.0);
                            if position <= 1e-12 {
                                position = 0.0;
                                position_entry_cost = 0.0;
                            }
                            fees += fee;
                            slippage += slip;
                            market_impact_paid += impact_cost;
                            let filled_after = pending.filled_quantity + quantity;
                            let remaining_after = (target_quantity - filled_after).max(0.0);
                            let status = if remaining_after <= 1e-12 { ReplayOrderStatus::Filled } else { ReplayOrderStatus::PartiallyFilled };
                            fills.push(ReplayFill {
                                order_id: pending.order_id.clone(), status,
                                ts_ms: event.ts_ms, event_id: event.event_id.clone(), action: "SELL".into(),
                                price: execution, quantity, fee, slippage_cost: slip, realized_pnl,
                                equity_after: cash + position * mark, reason: if quote_only { format!("{}; quote-only cadence proxy", pending.reason) } else { pending.reason.clone() },
                                decision_ts_ms: pending.decision_ts_ms,
                                decision_event_id: pending.decision_event_id.clone(),
                                submitted_ts_ms: pending.submitted_ts_ms,
                                submitted_event_id: pending.submitted_event_id.clone(),
                                target_quantity, filled_quantity: filled_after, remaining_quantity: remaining_after,
                                market_impact_bps: applied_impact_bps, market_impact_cost: impact_cost,
                            });
                            pending.filled_quantity = filled_after;
                            pending.remaining_quantity = Some(remaining_after);
                            pending.status = status;
                            keep_pending = status != ReplayOrderStatus::Filled;
                        } else if pending.action == "sell" && position <= 1e-12 && allow_short {
                            // Open or add to a short position. Gross short notional
                            // is capped at current portfolio equity (1x cash-equivalent).
                            let equity = (cash + position * mark).max(0.0);
                            let max_additional_quantity = if mark > 0.0 {
                                (equity - position.abs() * mark).max(0.0) / mark
                            } else { 0.0 };
                            let quantity = round_replay_quantity(quantity.min(max_additional_quantity), quantity_step);
                            if quantity <= 0.0 {
                                keep_pending = true;
                            } else {
                            let participation_ratio = (quantity / available_liquidity).clamp(0.0, 1.0);
                            let applied_impact_bps = market_impact_bps * participation_ratio.powi(2);
                            let base_execution = price * (1.0 - slippage_bps / 10_000.0);
                            let execution = price * (1.0 - (slippage_bps + applied_impact_bps) / 10_000.0);
                            let fee = quantity * execution * fee_bps / 10_000.0;
                            let slip = quantity * (price - base_execution);
                            let impact_cost = quantity * (base_execution - execution);
                            let proceeds = quantity * execution - fee;
                            cash += proceeds;
                            position -= quantity;
                            position_entry_cost -= proceeds;
                            fees += fee;
                            slippage += slip;
                            market_impact_paid += impact_cost;
                            let filled_after = pending.filled_quantity + quantity;
                            let remaining_after = (target_quantity - filled_after).max(0.0);
                            let status = if remaining_after <= 1e-12 { ReplayOrderStatus::Filled } else { ReplayOrderStatus::PartiallyFilled };
                            fills.push(ReplayFill {
                                order_id: pending.order_id.clone(), status,
                                ts_ms: event.ts_ms, event_id: event.event_id.clone(), action: "SELL_SHORT".into(),
                                price: execution, quantity, fee, slippage_cost: slip, realized_pnl: 0.0,
                                equity_after: cash + position * mark, reason: if quote_only { format!("{}; quote-only cadence proxy", pending.reason) } else { pending.reason.clone() },
                                decision_ts_ms: pending.decision_ts_ms,
                                decision_event_id: pending.decision_event_id.clone(),
                                submitted_ts_ms: pending.submitted_ts_ms,
                                submitted_event_id: pending.submitted_event_id.clone(),
                                target_quantity, filled_quantity: filled_after, remaining_quantity: remaining_after,
                                market_impact_bps: applied_impact_bps, market_impact_cost: impact_cost,
                            });
                            pending.filled_quantity = filled_after;
                            pending.remaining_quantity = Some(remaining_after);
                            pending.status = status;
                            keep_pending = status != ReplayOrderStatus::Filled;
                            }
                        }
                    } else {
                        pending.remaining_quantity = Some(remaining_before);
                    }
                }
            }
            if keep_pending {
                pending_order = Some(pending);
            }
        }
        if event.event_type == "trade" {
            state.last_trade_ts_ms=Some(event.ts_ms);
        if let Some(price)=event.price.filter(|v|*v>0.0) {
            if let Some(previous)=state.last_price.filter(|v|*v>0.0) {
                state.ewma_abs_return=0.94*state.ewma_abs_return+0.06*(price/previous).ln().abs();
            }
            state.last_price=Some(price);
            state.basis_bps=state.last_mark_price.filter(|mark| *mark > 0.0)
                .map(|mark| (mark-price)/price*10_000.0);
        }
        }
        if event.event_type == "mark_price" {
            if let Some(mark)=event.price.filter(|value| *value > 0.0) {
                state.basis_bps=state.last_price.filter(|last| *last > 0.0)
                    .map(|last| (mark-last)/last*10_000.0);
            }
        }
        if let (Some(bid),Some(ask))=(event.bid,event.ask) {
            let mid=(bid+ask)/2.0;
            state.spread_bps=if mid>0.0 {Some((ask-bid)/mid*10_000.0)} else {None};
            state.last_book_ts_ms=Some(event.ts_ms);
            state.liquidity_imbalance=match (event.bid_size,event.ask_size) {
                (Some(bs),Some(as_)) if bs+as_>0.0 => (bs-as_)/(bs+as_), _ => 0.0,
            };
        }
        if event.event_type == "funding" && position.abs() > 0.0 {
            if let Some(rate) = event.funding_rate.filter(|rate| rate.is_finite()) {
                // Funding records may omit mark price because it is streamed
                // separately. Reuse only a mark observed within the last 30s.
                let event_mark = event.price.filter(|price| price.is_finite() && *price > 0.0);
                let recent_mark = match (state.last_mark_price, state.last_mark_ts_ms) {
                    (Some(price), Some(ts)) if event.ts_ms.saturating_sub(ts) <= 30_000 => Some(price),
                    _ => None,
                };
                if let Some(mark_price) = event_mark.or(recent_mark) {
                    let cashflow = funding_cashflow(position, mark_price, rate);
                    cash += cashflow;
                    net_funding_cashflow += cashflow;
                    funding_settlements += 1;
                } else {
                    funding_settlements_skipped_missing_mark += 1;
                }
            }
        }
        match event.event_type.as_str() {
            "trade" => { let size=event.size.unwrap_or(0.0); match event.side.as_deref() {
                Some("buy")=>state.signed_flow+=size, Some("sell")=>state.signed_flow-=size, _=>{} }
                state.total_trade_size+=size; state.event_intensity+=1.0; }
            "liquidation" => {state.liquidation_events+=1;state.event_intensity+=2.0;
                state.last_liquidation_side=event.liquidation_side.clone();
                match event.liquidation_side.as_deref() {Some("long")=>state.liquidation_pressure-=1.0,
                    Some("short")=>state.liquidation_pressure+=1.0,_=>{}}}
            "funding" | "mark_price"=>if event.funding_rate.is_some(){state.funding_rate=event.funding_rate;},
            "open_interest"=>if let Some(current)=event.open_interest {
                if let Some(previous)=state.open_interest.filter(|value| *value>0.0) {
                    state.open_interest_change=((current-previous)/previous).clamp(-3.0,3.0);
                }
                state.open_interest=Some(current);
            },
            _=>{}
        }
        if state.total_trade_size>0.0 && state.last_trade_ts_ms.is_some_and(|last_trade| event.ts_ms.saturating_sub(last_trade)<=60_000) {
            state.ofi=(state.signed_flow/state.total_trade_size).clamp(-1.0,1.0);
        } else { state.ofi=0.0; }
        state.last_event_ts_ms=Some(state.last_event_ts_ms.unwrap_or(0).max(event.ts_ms));
        state.history.push((*event).clone());
        if state.history.len()>500 { state.history.remove(0); }
        let decision=decide(&symbol,&state,event)?;
        match decision.action.as_str() {
            "buy" => buys += 1,
            "sell" => sells += 1,
            "close" if position > 0.0 => sells += 1,
            "close" if position < 0.0 => buys += 1,
            _ => waits += 1,
        }
        let mark = state.last_mark_price.or(state.last_price);
        if let Some(price)=mark {
            let equity=cash+position*price; peak=peak.max(equity);
            if peak>0.0 {max_dd=max_dd.max((peak-equity)/peak);}
            let point=ReplayEquityPoint {
                ts_ms:event.ts_ms,
                equity,
                mark_price:price,
                exposure_pct:if equity>0.0 {(position.abs()*price/equity*100.0).max(0.0)} else {0.0},
            };
            if equity_curve.last().is_some_and(|last|last.ts_ms==event.ts_ms) {
                *equity_curve.last_mut().unwrap()=point;
            } else {
                equity_curve.push(point);
            }
        }
        // A new opposite-side decision supersedes any unfilled remainder.
        // Otherwise a tiny fee-induced residual on an entry can hold the order
        // queue forever and prevent the engine from executing the required exit.
        let supersedes_pending = pending_order.as_ref().is_some_and(|pending| {
            match decision.action.as_str() {
                "buy" => pending.action == "sell",
                "sell" => pending.action == "buy",
                "close" => {
                    if position > 1e-12 {
                        pending.action != "sell"
                    } else if position < -1e-12 {
                        pending.action != "buy"
                    } else {
                        true
                    }
                }
                _ => false,
            }
        });
        if supersedes_pending {
            pending_order = None;
        }
        if pending_order.is_none() {
            let should_queue = (decision.action == "buy" && position <= 0.0)
                || (decision.action == "sell" && (position > 0.0 || (allow_short && position >= 0.0)))
                || (decision.action == "close" && position.abs() > 1e-12);
            if should_queue {
                let order_action = if decision.action == "close" {
                    if position > 0.0 { "sell" } else { "buy" }
                } else {
                    decision.action.as_str()
                };
                let target_quantity = if order_action == "buy" && position < 0.0 {
                    Some(position.abs())
                } else if order_action == "buy" {
                    mark.filter(|price| *price > 0.0).map(|price| (cash / (price * (1.0 + (slippage_bps + market_impact_bps) / 10_000.0) * (1.0 + fee_bps / 10_000.0))).max(0.0))
                } else if order_action == "sell" && position > 0.0 {
                    Some(position)
                } else {
                    mark.filter(|price| *price > 0.0).map(|price| {
                        let equity = (cash + position * price).max(0.0);
                        (equity / (price * (1.0 + (slippage_bps + market_impact_bps) / 10_000.0))).max(0.0)
                    })
                };
                let target_quantity = target_quantity.map(|quantity| round_replay_quantity(quantity, quantity_step))
                    .filter(|quantity| *quantity > 1e-12);
                pending_order = if target_quantity.is_some() || mark.is_none() {
                    Some(ReplayPendingOrder {
                    order_id: format!("{}:{}:{}", event.ts_ms, event.event_id, decision.action),
                    status: ReplayOrderStatus::Pending,
                    action: order_action.to_string(),
                    decision_ts_ms: event.ts_ms,
                    decision_event_id: event.event_id.clone(),
                    submitted_ts_ms: event.ts_ms,
                    submitted_event_id: event.event_id.clone(),
                    target_quantity,
                    filled_quantity: 0.0,
                    remaining_quantity: target_quantity,
                    reason: decision.reason.clone(),
                })
                } else {
                    None
                };
            }
        }
        if event_index % frame_stride == 0 || event_index + 1 == total_events {
            let frame_mark = state.last_mark_price.or(state.last_price);
            let frame_equity = cash + position * frame_mark.unwrap_or(0.0);
            replay_frames.push(ReplayFrame {
                event_ts_ms: event.ts_ms,
                event_id: event.event_id.clone(),
                event_type: event.event_type.clone(),
                price: event.price.or(frame_mark),
                equity: frame_equity,
                state: ReplayFrameState {
                    last_price: state.last_price,
                    last_mark_price: state.last_mark_price,
                    spread_bps: state.spread_bps,
                    ofi: state.ofi,
                    liquidity_imbalance: state.liquidity_imbalance,
                    ewma_abs_return: state.ewma_abs_return,
                    funding_rate: state.funding_rate,
                    open_interest_change: state.open_interest_change,
                    liquidation_pressure: state.liquidation_pressure,
                    basis_bps: state.basis_bps,
                    event_count: event_index + 1,
                },
                mechanics_3d: replay_mechanics_3d(&decision),
                decision: decision.clone(),
            });
        }
        last_decision=Some(decision);
    }
    let final_mark=state.last_mark_price.or(state.last_price).unwrap_or(0.0); let final_equity=cash+position*final_mark;
    if equity_curve.last().is_none_or(|last|last.ts_ms<events.last().unwrap().ts_ms) {
        equity_curve.push(ReplayEquityPoint {
            ts_ms:events.last().unwrap().ts_ms, equity:final_equity, mark_price:final_mark,
            exposure_pct:if final_equity>0.0 {(position.abs()*final_mark/final_equity*100.0).max(0.0)} else {0.0},
        });
    }
    let replay_stats=replay_statistics(&equity_curve,&fills,initial_capital);
    let output_equity_curve=downsample_equity_curve(&equity_curve,2000);
    let net_pnl = final_equity - initial_capital;
    let net_return_pct = (final_equity / initial_capital - 1.0) * 100.0;
    let realized_execution_costs = fees + slippage + market_impact_paid;
    let execution_stress_scenarios = [
        ("baseline", 1.0),
        ("moderate_cost_stress", 1.5),
        ("severe_cost_stress", 2.0),
    ].into_iter().map(|(name, cost_multiplier)| {
        let (funding_cost_paid, stressed_net_funding_cashflow) =
            stress_funding_cashflow(net_funding_cashflow, cost_multiplier);
        let base_funding_cost = (-net_funding_cashflow).max(0.0);
        let incremental_funding_cost = funding_cost_paid - base_funding_cost;
        let estimated_net_pnl = net_pnl
            - realized_execution_costs * (cost_multiplier - 1.0)
            - incremental_funding_cost;
        ExecutionStressScenario {
            name: name.into(),
            cost_multiplier,
            fees_paid: fees * cost_multiplier,
            slippage_paid: slippage * cost_multiplier,
            market_impact_paid: market_impact_paid * cost_multiplier,
            funding_cost_paid,
            stressed_net_funding_cashflow,
            estimated_net_pnl,
            estimated_return_pct: estimated_net_pnl / initial_capital * 100.0,
            fills_recomputed: false,
        }
    }).collect();
    Ok(ReplayResult{symbol,venue,strategy_key,algorithm_version:strategy_version.clone(),strategy_version,
        from_ts_ms:events.first().unwrap().ts_ms,to_ts_ms:events.last().unwrap().ts_ms,events_replayed:events.len(),
        max_event_gap_ms:events.windows(2).map(|pair|pair[1].ts_ms-pair[0].ts_ms).max().unwrap_or(0),
        event_gaps_over_5m:events.windows(2).filter(|pair|pair[1].ts_ms-pair[0].ts_ms>300_000).count(),
        event_coverage,
        data_quality_warnings,
        decisions:events.len(),buy_decisions:buys,sell_decisions:sells,wait_decisions:waits,initial_capital,
        final_equity,net_pnl,net_return_pct,
        max_drawdown_pct:max_dd*100.0,
        annualized_return_pct:replay_stats.annualized_return_pct,
        annualized_volatility_pct:replay_stats.annualized_volatility_pct,
        sharpe_ratio:replay_stats.sharpe_ratio,sortino_ratio:replay_stats.sortino_ratio,calmar_ratio:replay_stats.calmar_ratio,
        max_drawdown_recovery_hours:replay_stats.max_drawdown_recovery_hours,
        trade_count:replay_stats.trade_count,win_rate_pct:replay_stats.win_rate_pct,profit_factor:replay_stats.profit_factor,
        expectancy_per_exit_order:replay_stats.expectancy_per_exit_order,turnover_quote:replay_stats.turnover_quote,
        average_exposure_pct:replay_stats.average_exposure_pct,equity_curve:output_equity_curve,frames:replay_frames,
        fees_paid:fees,slippage_paid:slippage,net_funding_cashflow,funding_settlements,funding_settlements_skipped_missing_mark,fee_bps,slippage_bps,latency_ms,max_participation_rate,market_impact_bps,market_impact_paid,fills,last_decision,
        unfilled_pending_order: pending_order,
        execution_stress_scenarios,
        adaptive_v2_state: None,
        assumptions:vec!["The execution simulator consumes the ordered historical observations supplied by its caller; provider-backed routes fetch those observations on demand and do not archive raw history.".into(),
        "Events are sorted by event timestamp then event ID; each decision sees only the current and prior events.".into(),
        "A decision is submitted immediately at its signal event in this model, then can only fill on a strictly later executable trade or book event; the observation that generated the decision is never reused as its fill.".into(),
        "Submission-to-fill latency is a minimum event-timestamp delay in milliseconds; routing jitter, acknowledgements and queue priority are not modeled. A final pending order without a later eligible executable observation remains unfilled and is returned as unfilled_pending_order.".into(),
        "Fills are capped at the configured fraction of observed trade size or side-specific top-of-book size. When quote-only providers omit displayed size, the simulator assumes sufficient top-of-book size for the requested quantity; that assumption is not a depth measurement. Partial orders persist across later events. Hidden liquidity and queue position are not modeled.".into(),
        "Market impact is modeled as the configured coefficient multiplied by the squared per-fill participation ratio; impact is bounded by the configured coefficient and reported separately from base slippage. Cross-level depth, hidden liquidity and queue priority are not modeled.".into(),
        "Buy order sizing reserves the configured maximum slippage and impact before fees so a fill cannot spend more than available cash under the configured cost bound.".into(),
        "Execution stress scenarios reprice realized fees, base slippage and market-impact costs at 1.0x, 1.5x and 2.0x; they are cost-only estimates and do not recompute fills, quantities or liquidity.".into(),
        "Signed long/short positions are supported; gross exposure is capped at 1x current equity, with no leverage or forced-liquidation model.".into(),
        "Fees and slippage are constant user-supplied basis-point assumptions; slippage must be below 10,000 bps. Positive perpetual funding rates are paid by long positions and negative rates are received only when that funding event carries its own valid mark price.".into(),
        "Trade fills use the observed trade price; book fills use ask for buys and bid for sells. Equity is marked to the latest trade or book midpoint. No forced liquidation or borrow cost model.".into(),
        "Results are a research simulation, not live or expected performance.".into()]})
}

/// Run the shared, fully tested execution engine in inverse-contract coordinates.
///
/// For a COIN-M contract with USD face value C, mapping price P to 1/P and
/// quantity Q contracts to Q*C makes linear cash P&L equal inverse P&L in the
/// margin coin. Long/short and funding directions are reversed in the mapped
/// coordinate system. The resulting cash, fees, slippage and funding are all
/// denominated in the settlement coin; returned prices/quantities are mapped
/// back to native price and contract units.
#[allow(clippy::too_many_arguments)]
#[cfg(test)]
pub(crate) fn replay_with_coinm_inverse_state_paced_decisions(
    events: Vec<ReplayEvent>,
    decisions: &[crate::state_paced_backtest::StatePacedBacktestDecision],
    model_version: &str,
    initial_capital_settlement_coin: f64,
    contract_size_quote: f64,
    fee_bps: f64,
    slippage_bps: f64,
    latency_ms: i64,
    max_participation_rate: f64,
    market_impact_bps: f64,
    quantity_step_contracts: f64,
) -> Result<ReplayResult, String> {
    if !contract_size_quote.is_finite() || contract_size_quote <= 0.0
        || !quantity_step_contracts.is_finite() || quantity_step_contracts <= 0.0 {
        return Err("COIN-M contract face value and native quantity step must be finite and positive".into());
    }
    let mut inverse_events = Vec::with_capacity(events.len());
    for mut event in events {
        if event.venue != "binance_coinm" {
            return Err("inverse-contract replay accepts Binance COIN-M events only".into());
        }
        let invert = |value: f64| -> Result<f64, String> {
            if !value.is_finite() || value <= 0.0 {
                return Err("COIN-M prices must be finite and positive".into());
            }
            Ok(1.0 / value)
        };
        event.price = event.price.map(invert).transpose()?;
        let original_bid = event.bid;
        let original_ask = event.ask;
        event.bid = original_ask.map(invert).transpose()?;
        event.ask = original_bid.map(invert).transpose()?;
        event.size = event.size.map(|value| value * contract_size_quote);
        let original_bid_size = event.bid_size;
        event.bid_size = event.ask_size.map(|value| value * contract_size_quote);
        event.ask_size = original_bid_size.map(|value| value * contract_size_quote);
        event.side = event.side.map(|side| match side.as_str() {
            "buy" => "sell".to_owned(),
            "sell" => "buy".to_owned(),
            _ => side,
        });
        event.liquidation_side = event.liquidation_side.map(|side| match side.as_str() {
            "long" => "short".to_owned(),
            "short" => "long".to_owned(),
            _ => side,
        });
        event.funding_rate = event.funding_rate.map(|rate| -rate);
        inverse_events.push(event);
    }
    let inverse_decisions = decisions.iter().cloned().map(|mut decision| {
        decision.action = match decision.action.to_ascii_lowercase().as_str() {
            "buy" => "sell".to_owned(),
            "sell" => "buy".to_owned(),
            other => other.to_owned(),
        };
        decision
    }).collect::<Vec<_>>();
    let mut result = replay_with_state_paced_decisions_with_policy_and_step(
        inverse_events,
        &inverse_decisions,
        model_version,
        initial_capital_settlement_coin,
        fee_bps,
        slippage_bps,
        latency_ms,
        max_participation_rate,
        market_impact_bps,
        true,
        Some(contract_size_quote * quantity_step_contracts),
    )?;

    let native_price = |value: f64| if value > 0.0 { 1.0 / value } else { 0.0 };
    for fill in &mut result.fills {
        fill.price = native_price(fill.price);
        fill.quantity /= contract_size_quote;
        fill.target_quantity /= contract_size_quote;
        fill.filled_quantity /= contract_size_quote;
        fill.remaining_quantity /= contract_size_quote;
        fill.action = match fill.action.as_str() {
            "SELL_SHORT" => "BUY_OPEN".to_owned(),
            "BUY_TO_COVER" => "SELL_CLOSE".to_owned(),
            "BUY" => "SELL_OPEN".to_owned(),
            "SELL" => "BUY_CLOSE".to_owned(),
            other => other.to_owned(),
        };
    }
    for point in &mut result.equity_curve {
        point.mark_price = native_price(point.mark_price);
    }
    for frame in &mut result.frames {
        frame.price = frame.price.map(native_price);
        frame.state.last_price = frame.state.last_price.map(native_price);
        frame.state.last_mark_price = frame.state.last_mark_price.map(native_price);
        frame.state.basis_bps = frame.state.basis_bps.map(|value| -value);
        frame.state.funding_rate = frame.state.funding_rate.map(|value| -value);
        frame.decision.action = match frame.decision.action.as_str() {
            "buy" => "sell".to_owned(),
            "sell" => "buy".to_owned(),
            other => other.to_owned(),
        };
    }
    if let Some(pending) = result.unfilled_pending_order.as_mut() {
        pending.action = match pending.action.as_str() {
            "buy" => "sell".to_owned(),
            "sell" => "buy".to_owned(),
            other => other.to_owned(),
        };
        pending.target_quantity = pending.target_quantity.map(|value| value / contract_size_quote);
        pending.filled_quantity /= contract_size_quote;
        pending.remaining_quantity = pending.remaining_quantity.map(|value| value / contract_size_quote);
    }
    if let Some(decision) = result.last_decision.as_mut() {
        decision.action = match decision.action.as_str() {
            "buy" => "sell".to_owned(),
            "sell" => "buy".to_owned(),
            other => other.to_owned(),
        };
    }
    std::mem::swap(&mut result.buy_decisions, &mut result.sell_decisions);
    result.turnover_quote = result.fills.iter().map(|fill| fill.quantity * contract_size_quote).sum();
    result.strategy_key = "qoin-state-paced-binance-coinm-inverse".to_owned();
    result.assumptions.push(format!(
        "Inverse COIN-M accounting: each contract has {contract_size_quote} quote-currency face value; native price P is simulated as 1/P and contract quantity Q as Q*face_value. This yields signed base-coin P&L Q*C*(1/entry_price - 1/exit_price) for longs and the inverse for shorts."
    ));
    result.assumptions.push(
        "Initial capital, equity, realized/unrealized P&L, fees, slippage, market impact and funding cashflows are denominated in the verified COIN-M margin/settlement asset. Fill quantities are native contracts rounded down to Binance LOT_SIZE step; fill prices are native quote-per-base prices.".into()
    );
    result.assumptions.push(
        "COIN-M funding cashflow is -signed_contracts * contract_face_value / mark_price * funding_rate in the settlement coin. Funding is applied only when a funding event has a valid contemporaneous mark price.".into()
    );
    result.assumptions.push(
        "The simulation caps gross notional exposure at 1x current settlement-coin equity. Leverage tiers, initial/maintenance margin, liquidation fees, auto-deleveraging, delivery/expiry settlement and broker-specific margin rules are not modeled; this is a research simulation, not exchange-margin replication.".into()
    );
    Ok(result)
}

#[cfg(test)]
mod coinm_inverse_tests {
    use super::*;
    use crate::state_paced_backtest::StatePacedBacktestDecision;

    fn trade(id: &str, ts_ms: i64, price: f64, side: &str) -> ReplayEvent {
        ReplayEvent {
            event_id: id.into(), venue: "binance_coinm".into(), symbol: "BTCUSD_PERP".into(),
            event_type: "trade".into(), ts_ms, price: Some(price), size: Some(1_000.0),
            side: Some(side.into()), bid: None, ask: None, bid_size: None, ask_size: None,
            funding_rate: None, open_interest: None, liquidation_side: None,
        }
    }

    fn decision(ts_ms: i64, event_id: &str, action: &str) -> StatePacedBacktestDecision {
        StatePacedBacktestDecision {
            decision_at_ms: ts_ms, decision_event_id: event_id.into(),
            window_start_ms: ts_ms - 1_000, window_end_ms: ts_ms, valid_windows: 8,
            action: action.into(), score: Some(0.8), reason: Some("inverse accounting fixture".into()),
            entry_trace: None, vector_trace: None, market_mechanics: None, adaptive_mechanics: None,
            ..Default::default()
        }
    }

    fn run(events: Vec<ReplayEvent>, decisions: &[StatePacedBacktestDecision]) -> ReplayResult {
        replay_with_coinm_inverse_state_paced_decisions(
            events, decisions, "coinm-test-v1", 1.0, 100.0,
            0.0, 0.0, 0, 1.0, 0.0, 1.0,
        ).expect("inverse COIN-M replay should succeed")
    }

    #[test]
    fn inverse_long_profit_is_settled_in_base_coin_when_price_rises() {
        let events = vec![
            trade("signal-buy", 1_000, 10_000.0, "buy"),
            trade("fill-buy", 2_000, 10_000.0, "buy"),
            trade("signal-sell", 3_000, 11_000.0, "sell"),
            trade("fill-sell", 4_000, 11_000.0, "sell"),
        ];
        let result = run(events, &[
            decision(1_000, "signal-buy", "buy"),
            decision(3_000, "signal-sell", "sell"),
        ]);
        let expected = 100.0 * (1.0 / 10_000.0 - 1.0 / 11_000.0) * 100.0;
        assert!((result.net_pnl - expected).abs() < 1e-9);
        assert!((result.final_equity - (1.0 + expected)).abs() < 1e-9);
        assert_eq!(result.fills[0].action, "BUY_OPEN");
        assert_eq!(result.fills[1].action, "SELL_CLOSE");
        assert!((result.fills[0].quantity - 100.0).abs() < 1e-9);
        assert!((result.fills[0].price - 10_000.0).abs() < 1e-9);
        assert!((result.turnover_quote - 20_000.0).abs() < 1e-9);
    }

    #[test]
    fn inverse_contract_fills_respect_native_quantity_step() {
        let events = vec![
            trade("signal-buy-step", 1_000, 10_000.0, "buy"),
            trade("fill-buy-step", 2_000, 10_000.0, "buy"),
            trade("signal-sell-step", 3_000, 11_000.0, "sell"),
            trade("fill-sell-step", 4_000, 11_000.0, "sell"),
        ];
        let result = replay_with_coinm_inverse_state_paced_decisions(
            events,
            &[
                decision(1_000, "signal-buy-step", "buy"),
                decision(3_000, "signal-sell-step", "sell"),
            ],
            "coinm-step-test-v1", 1.0, 100.0,
            0.0, 0.0, 0, 1.0, 0.0, 3.0,
        ).expect("lot-step COIN-M replay should succeed");
        assert!((result.fills[0].quantity - 99.0).abs() < 1e-9);
        assert!((result.fills[1].quantity - 99.0).abs() < 1e-9);
        assert!((result.turnover_quote - 19_800.0).abs() < 1e-9);
    }

    #[test]
    fn inverse_short_profit_is_settled_in_base_coin_when_price_falls() {
        let events = vec![
            trade("signal-sell", 1_000, 10_000.0, "sell"),
            trade("fill-sell", 2_000, 10_000.0, "sell"),
            trade("signal-buy", 3_000, 9_000.0, "buy"),
            trade("fill-buy", 4_000, 9_000.0, "buy"),
        ];
        let result = run(events, &[
            decision(1_000, "signal-sell", "sell"),
            decision(3_000, "signal-buy", "buy"),
        ]);
        let expected = 100.0 * (1.0 / 9_000.0 - 1.0 / 10_000.0) * 100.0;
        assert!((result.net_pnl - expected).abs() < 1e-9);
        assert_eq!(result.fills[0].action, "SELL_OPEN");
        assert_eq!(result.fills[1].action, "BUY_CLOSE");
    }

    #[test]
    fn inverse_contract_fees_are_charged_in_base_coin() {
        let events = vec![
            trade("signal-buy-fee", 1_000, 10_000.0, "buy"),
            trade("fill-buy-fee", 2_000, 10_000.0, "buy"),
            trade("signal-sell-fee", 3_000, 11_000.0, "sell"),
            trade("fill-sell-fee", 4_000, 11_000.0, "sell"),
        ];
        let result = replay_with_coinm_inverse_state_paced_decisions(
            events,
            &[
                decision(1_000, "signal-buy-fee", "buy"),
                decision(3_000, "signal-sell-fee", "sell"),
            ],
            "coinm-fee-test-v1", 1.0, 100.0,
            10.0, 0.0, 0, 1.0, 0.0, 1.0,
        ).expect("fee-bearing inverse replay should succeed");
        let gross = 100.0 * 100.0 * (1.0 / 10_000.0 - 1.0 / 11_000.0);
        let fees = 10_000.0 / 10_000.0 * 0.001 + 10_000.0 / 11_000.0 * 0.001;
        assert!((result.fees_paid - fees).abs() < 1e-9);
        assert!((result.net_pnl - (gross - fees)).abs() < 1e-9);
    }

    #[test]
    fn positive_funding_rate_debits_inverse_long_in_base_coin() {
        let events = vec![
            trade("signal-buy", 1_000, 10_000.0, "buy"),
            trade("fill-buy", 2_000, 10_000.0, "buy"),
            ReplayEvent {
                event_id: "funding".into(), venue: "binance_coinm".into(), symbol: "BTCUSD_PERP".into(),
                event_type: "funding".into(), ts_ms: 2_500, price: Some(10_000.0), size: None,
                side: None, bid: None, ask: None, bid_size: None, ask_size: None,
                funding_rate: Some(0.001), open_interest: None, liquidation_side: None,
            },
            trade("signal-close", 3_000, 10_000.0, "sell"),
            trade("fill-close", 4_000, 10_000.0, "sell"),
        ];
        let result = run(events, &[
            decision(1_000, "signal-buy", "buy"),
            decision(3_000, "signal-close", "sell"),
        ]);
        assert_eq!(result.funding_settlements, 1);
        assert!((result.net_funding_cashflow + 0.001).abs() < 1e-12);
        assert!((result.final_equity - 0.999).abs() < 1e-12);
    }

    #[test]
    fn inverse_execution_rejects_invalid_contract_face_value_and_wrong_venue() {
        let events = vec![trade("one", 1_000, 10_000.0, "buy")];
        assert!(replay_with_coinm_inverse_state_paced_decisions(
            events.clone(), &[], "test", 1.0, 0.0, 0.0, 0.0, 0, 1.0, 0.0, 1.0,
        ).is_err());
        let mut wrong = events;
        wrong[0].venue = "binance_usdm".into();
        assert!(replay_with_coinm_inverse_state_paced_decisions(
            wrong, &[], "test", 1.0, 100.0, 0.0, 0.0, 0, 1.0, 0.0, 1.0,
        ).is_err());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edge_strategy::EdgeStrategy;
    #[test]
    fn replay_is_time_ordered_and_charges_execution_costs() {
        let events=vec![
            ReplayEvent{event_id:"b".into(),venue:"test".into(),symbol:"BTCUSDT".into(),event_type:"trade".into(),ts_ms:2,
                price:Some(101.0),size:Some(1.0),side:Some("buy".into()),bid:None,ask:None,bid_size:None,ask_size:None,
                funding_rate:None,open_interest:None,liquidation_side:None},
            ReplayEvent{event_id:"a".into(),venue:"test".into(),symbol:"BTCUSDT".into(),event_type:"book".into(),ts_ms:1,
                price:None,size:None,side:None,bid:Some(99.0),ask:Some(100.0),bid_size:Some(1.0),ask_size:Some(1.0),
                funding_rate:None,open_interest:None,liquidation_side:None},
        ];
        let result=replay(events,&EdgeStrategy::baseline(),1000.0,10.0,5.0).unwrap();
        assert_eq!(result.from_ts_ms,1); assert_eq!(result.to_ts_ms,2);
        assert_eq!(result.events_replayed,2); assert_eq!(result.max_event_gap_ms,1); assert_eq!(result.event_gaps_over_5m,0); assert!(result.fees_paid>=0.0);
        assert_eq!(result.event_coverage.trade_events, 1);
        assert_eq!(result.event_coverage.book_events, 1);
        assert_eq!(result.event_coverage.executable_observations, 2);
        assert!(result.data_quality_warnings.iter().any(|warning| warning.contains("no funding events")));
        assert_eq!(result.strategy_version,EdgeStrategy::baseline().version);
    }
    #[test]
    fn execution_requires_a_current_price_or_book_midpoint() {
        let mut event = ReplayEvent {
            event_id:"book".into(), venue:"binance_usdm".into(), symbol:"BTCUSDT".into(),
            event_type:"book".into(), ts_ms:1, price:None, size:None, side:None,
            bid:Some(100.0), ask:Some(102.0), bid_size:None, ask_size:None,
            funding_rate:None, open_interest:None, liquidation_side:None,
        };
        assert_eq!(event_execution_price(&event, "buy"), Some(102.0));
        assert_eq!(event_execution_price(&event, "sell"), Some(100.0));
        event.bid_size = Some(3.0);
        event.ask_size = Some(4.0);
        assert_eq!(event_available_liquidity(&event, "buy"), Some(4.0));
        assert_eq!(event_available_liquidity(&event, "sell"), Some(3.0));
        event.bid_size = None;
        event.ask_size = None;
        event.bid = None;
        event.ask = None;
        assert_eq!(event_execution_price(&event, "buy"), None);
        event.event_type = "funding".into();
        event.price = Some(101.0);
        assert_eq!(event_execution_price(&event, "buy"), None);
    }
    #[test]
    fn replay_rejects_mixed_venues_and_unsafe_slippage() {
        let event = |id: &str, venue: &str| ReplayEvent {
            event_id:id.into(), venue:venue.into(), symbol:"BTCUSDT".into(), event_type:"trade".into(),
            ts_ms:1, price:Some(100.0), size:Some(1.0), side:Some("buy".into()),
            bid:None, ask:None, bid_size:None, ask_size:None, funding_rate:None,
            open_interest:None, liquidation_side:None,
        };
        assert!(replay(vec![event("a","binance_usdm"),event("b","finnhub")],
            &EdgeStrategy::baseline(),1000.0,10.0,5.0).is_err());
        assert!(replay(vec![event("a","binance_usdm")],
            &EdgeStrategy::baseline(),1000.0,10.0,10_000.0).is_err());
    }
    #[test]
    fn replay_settles_funding_only_after_a_long_position_is_open() {
        let mut strategy = EdgeStrategy::baseline();
        strategy.bullish_weights.values_mut().for_each(|weight| *weight = 5.0);
        strategy.bearish_weights.values_mut().for_each(|weight| *weight = 0.0);
        strategy.angular_threshold_degrees = 90.0;
        strategy.magnitude_threshold = 0.001;
        let events = vec![
            ReplayEvent {
                event_id: "book".into(), venue: "binance_usdm".into(), symbol: "BTCUSDT".into(),
                event_type: "book".into(), ts_ms: 1, price: None, size: None, side: None,
                bid: Some(99.99), ask: Some(100.01), bid_size: Some(5.0), ask_size: Some(4.0),
                funding_rate: None, open_interest: None, liquidation_side: None,
            },
            ReplayEvent {
                event_id: "trade".into(), venue: "binance_usdm".into(), symbol: "BTCUSDT".into(),
                event_type: "trade".into(), ts_ms: 2, price: Some(100.0), size: Some(1.0), side: Some("buy".into()),
                bid: None, ask: None, bid_size: None, ask_size: None,
                funding_rate: None, open_interest: None, liquidation_side: None,
            },
            ReplayEvent {
                event_id: "next-trade".into(), venue: "binance_usdm".into(), symbol: "BTCUSDT".into(),
                event_type: "trade".into(), ts_ms: 3, price: Some(100.0), size: Some(1.0), side: Some("buy".into()),
                bid: None, ask: None, bid_size: None, ask_size: None,
                funding_rate: None, open_interest: None, liquidation_side: None,
            },
            ReplayEvent {
                event_id: "funding".into(), venue: "binance_usdm".into(), symbol: "BTCUSDT".into(),
                event_type: "funding".into(), ts_ms: 4, price: Some(100.0), size: None, side: None,
                bid: None, ask: None, bid_size: None, ask_size: None,
                funding_rate: Some(0.001), open_interest: None, liquidation_side: None,
            },
        ];
        let result = replay(events, &strategy, 1_000.0, 10.0, 5.0).unwrap();
        assert_eq!(result.funding_settlements, 1);
        assert!(result.net_funding_cashflow < 0.0);
        let entry = result.fills.iter().find(|fill| fill.action == "BUY").unwrap();
        assert_eq!(entry.ts_ms, 3);
        assert_eq!(entry.decision_ts_ms, 2);
        assert_eq!(entry.decision_event_id, "trade");
        assert_eq!(entry.submitted_ts_ms, 2);
        assert_eq!(entry.submitted_event_id, "trade");
        assert!(matches!(entry.status, ReplayOrderStatus::PartiallyFilled));
        let pending = result.unfilled_pending_order.unwrap();
        assert!(matches!(pending.status, ReplayOrderStatus::PartiallyFilled));
        assert!(pending.remaining_quantity.unwrap() > 0.0);
    }

    #[test]
    fn replay_respects_submission_latency_before_filling() {
        let mut strategy = EdgeStrategy::baseline();
        strategy.bullish_weights.values_mut().for_each(|weight| *weight = 5.0);
        strategy.bearish_weights.values_mut().for_each(|weight| *weight = 0.0);
        strategy.angular_threshold_degrees = 90.0;
        strategy.magnitude_threshold = 0.001;
        let event = |event_id: &str, event_type: &str, ts_ms: i64| ReplayEvent {
            event_id: event_id.into(), venue: "binance_usdm".into(), symbol: "BTCUSDT".into(),
            event_type: event_type.into(), ts_ms,
            price: if event_type == "trade" { Some(100.0) } else { None },
            size: if event_type == "trade" { Some(1.0) } else { None },
            side: if event_type == "trade" { Some("buy".into()) } else { None },
            bid: if event_type == "book" { Some(99.99) } else { None },
            ask: if event_type == "book" { Some(100.01) } else { None },
            bid_size: if event_type == "book" { Some(5.0) } else { None },
            ask_size: if event_type == "book" { Some(4.0) } else { None },
            funding_rate: None, open_interest: None, liquidation_side: None,
        };
        let events = vec![
            event("book", "book", 1),
            event("signal", "trade", 2),
            event("too-early", "trade", 20),
            event("eligible", "trade", 52),
        ];
        let result = replay_with_latency(events, &strategy, 1_000.0, 10.0, 5.0, 50).unwrap();
        assert_eq!(result.latency_ms, 50);
        let fill = result.fills.first().unwrap();
        assert_eq!(fill.event_id, "eligible");
        assert_eq!(fill.ts_ms, 52);
        assert_eq!(fill.submitted_ts_ms, 2);
    }

    #[test]
    fn replay_applies_quadratic_market_impact_from_fill_participation() {
        let mut strategy = EdgeStrategy::baseline();
        strategy.bullish_weights.values_mut().for_each(|weight| *weight = 5.0);
        strategy.bearish_weights.values_mut().for_each(|weight| *weight = 0.0);
        strategy.angular_threshold_degrees = 90.0;
        strategy.magnitude_threshold = 0.001;
        let event = |event_id: &str, event_type: &str, ts_ms: i64, size: f64| ReplayEvent {
            event_id: event_id.into(), venue: "binance_usdm".into(), symbol: "BTCUSDT".into(),
            event_type: event_type.into(), ts_ms,
            price: if event_type == "trade" { Some(100.0) } else { None },
            size: if event_type == "trade" { Some(size) } else { None },
            side: if event_type == "trade" { Some("buy".into()) } else { None },
            bid: if event_type == "book" { Some(99.99) } else { None },
            ask: if event_type == "book" { Some(100.01) } else { None },
            bid_size: if event_type == "book" { Some(10.0) } else { None },
            ask_size: if event_type == "book" { Some(10.0) } else { None },
            funding_rate: None, open_interest: None, liquidation_side: None,
        };
        let events = vec![
            event("book", "book", 1, 0.0),
            event("signal", "trade", 2, 1.0),
            event("fill", "trade", 3, 2.0),
        ];
        let result = replay_with_execution(events, &strategy, 1_000.0, 0.0, 0.0, 0, 0.5, 10.0).unwrap();
        let fill = result.fills.first().unwrap();
        assert!((fill.market_impact_bps - 2.5).abs() < 1e-12);
        assert!((fill.market_impact_cost - 0.025).abs() < 1e-9);
        assert_eq!(result.slippage_paid, 0.0);
        assert!((result.market_impact_paid - fill.market_impact_cost).abs() < 1e-12);
        assert_eq!(result.market_impact_bps, 10.0);
        assert_eq!(result.execution_stress_scenarios.len(), 3);
        assert_eq!(result.execution_stress_scenarios[0].cost_multiplier, 1.0);
        assert_eq!(result.execution_stress_scenarios[1].cost_multiplier, 1.5);
        assert_eq!(result.execution_stress_scenarios[2].cost_multiplier, 2.0);
        assert!((result.execution_stress_scenarios[0].estimated_net_pnl - result.net_pnl).abs() < 1e-12);
        assert!(result.execution_stress_scenarios[1].estimated_net_pnl < result.net_pnl);
        assert!(result.execution_stress_scenarios[2].estimated_net_pnl < result.execution_stress_scenarios[1].estimated_net_pnl);
        assert!(result.execution_stress_scenarios.iter().all(|scenario| !scenario.fills_recomputed));
    }

    #[test]
    fn replay_partially_fills_orders_within_observed_liquidity() {
        let mut strategy = EdgeStrategy::baseline();
        strategy.bullish_weights.values_mut().for_each(|weight| *weight = 5.0);
        strategy.bearish_weights.values_mut().for_each(|weight| *weight = 0.0);
        strategy.angular_threshold_degrees = 90.0;
        strategy.magnitude_threshold = 0.001;
        let event = |event_id: &str, event_type: &str, ts_ms: i64, size: f64| ReplayEvent {
            event_id: event_id.into(), venue: "binance_usdm".into(), symbol: "BTCUSDT".into(),
            event_type: event_type.into(), ts_ms,
            price: if event_type == "trade" { Some(100.0 + ts_ms as f64 / 100.0) } else { None },
            size: if event_type == "trade" { Some(size) } else { None },
            side: if event_type == "trade" { Some("buy".into()) } else { None },
            bid: if event_type == "book" { Some(99.99) } else { None },
            ask: if event_type == "book" { Some(100.01) } else { None },
            bid_size: if event_type == "book" { Some(10.0) } else { None },
            ask_size: if event_type == "book" { Some(10.0) } else { None },
            funding_rate: None, open_interest: None, liquidation_side: None,
        };
        let events = vec![
            event("book", "book", 1, 0.0),
            event("signal", "trade", 2, 1.0),
            event("partial-1", "trade", 3, 2.0),
            event("partial-2", "trade", 4, 4.0),
        ];
        let result = replay_with_execution(events, &strategy, 1_000.0, 10.0, 0.0, 0, 0.5, 5.0).unwrap();
        assert_eq!(result.max_participation_rate, 0.5);
        assert_eq!(result.fills.len(), 2, "fills={:?}; pending={:?}", result.fills, result.unfilled_pending_order);
        assert!((result.fills[0].quantity - 1.0).abs() < 1e-12);
        assert!((result.fills[1].quantity - 2.0).abs() < 1e-12);
        assert!(matches!(result.fills[0].status, ReplayOrderStatus::PartiallyFilled));
        assert!(matches!(result.fills[1].status, ReplayOrderStatus::PartiallyFilled));
        assert_eq!(result.fills[0].order_id, result.fills[1].order_id);
        assert!((result.fills[1].filled_quantity - 3.0).abs() < 1e-12);
        assert!(result.fills[1].remaining_quantity > 6.0);
        let pending = result.unfilled_pending_order.unwrap();
        assert!(matches!(pending.status, ReplayOrderStatus::PartiallyFilled));
        assert!((pending.filled_quantity - 3.0).abs() < 1e-12);
        assert!(pending.remaining_quantity.unwrap() > 6.0);
    }

    #[test]
    fn replay_partially_fills_sell_orders_and_realizes_cost_basis_proportionally() {
        let mut strategy = EdgeStrategy::baseline();
        strategy.bullish_weights.values_mut().for_each(|weight| *weight = 0.0);
        strategy.bearish_weights.values_mut().for_each(|weight| *weight = 0.0);
        strategy.bullish_weights.insert("order_flow_imbalance".into(), 5.0);
        strategy.bearish_weights.insert("funding_pressure".into(), 5.0);
        strategy.angular_threshold_degrees = 90.0;
        strategy.magnitude_threshold = 0.001;
        let trade = |event_id: &str, ts_ms: i64, price: f64, size: f64, side: &str| ReplayEvent {
            event_id: event_id.into(), venue: "binance_usdm".into(), symbol: "BTCUSDT".into(),
            event_type: "trade".into(), ts_ms, price: Some(price), size: Some(size), side: Some(side.into()),
            bid: None, ask: None, bid_size: None, ask_size: None,
            funding_rate: None, open_interest: None, liquidation_side: None,
        };
        let events = vec![
            ReplayEvent {
                event_id: "book".into(), venue: "binance_usdm".into(), symbol: "BTCUSDT".into(),
                event_type: "book".into(), ts_ms: 1, price: None, size: None, side: None,
                bid: Some(99.99), ask: Some(100.01), bid_size: Some(10.0), ask_size: Some(10.0),
                funding_rate: None, open_interest: None, liquidation_side: None,
            },
            trade("buy-signal", 2, 100.0, 1.0, "buy"),
            trade("buy-fill", 3, 100.0, 20.0, "buy"),
            ReplayEvent {
                event_id: "funding".into(), venue: "binance_usdm".into(), symbol: "BTCUSDT".into(),
                event_type: "funding".into(), ts_ms: 4, price: Some(100.0), size: None, side: None,
                bid: None, ask: None, bid_size: None, ask_size: None,
                funding_rate: Some(0.01), open_interest: None, liquidation_side: None,
            },
            trade("sell-signal", 5, 102.0, 4.0, "sell"),
            trade("sell-partial-1", 6, 105.0, 4.0, "sell"),
            trade("sell-partial-2", 7, 110.0, 4.0, "sell"),
        ];
        let result = replay_with_execution(events, &strategy, 1_000.0, 10.0, 0.0, 0, 0.5, 5.0).unwrap();
        let sell_fills: Vec<_> = result.fills.iter().filter(|fill| fill.action == "SELL").collect();
        assert_eq!(sell_fills.len(), 2);
        assert!(matches!(result.fills[0].status, ReplayOrderStatus::Filled));
        assert!(matches!(sell_fills[0].status, ReplayOrderStatus::PartiallyFilled));
        assert!(matches!(sell_fills[1].status, ReplayOrderStatus::PartiallyFilled));
        assert_eq!(sell_fills[0].order_id, sell_fills[1].order_id);
        assert!((sell_fills[0].quantity - 2.0).abs() < 1e-12);
        assert!((sell_fills[1].quantity - 2.0).abs() < 1e-12);
        assert!(sell_fills.iter().all(|fill| fill.realized_pnl > 0.0));
        assert!((sell_fills[1].filled_quantity - 4.0).abs() < 1e-12);
        let pending = result.unfilled_pending_order.unwrap();
        assert!(matches!(pending.status, ReplayOrderStatus::PartiallyFilled));
        assert_eq!(pending.action, "sell");
        assert!((pending.filled_quantity - 4.0).abs() < 1e-12);
        assert!(pending.remaining_quantity.unwrap() > 5.0);
    }

    #[test]
    fn replay_opens_short_positions_covers_them_and_applies_signed_funding() {
        let trade = |event_id: &str, ts_ms: i64, price: f64, size: f64, side: &str| ReplayEvent {
            event_id: event_id.into(), venue: "binance_usdm".into(), symbol: "BTCUSDT".into(),
            event_type: "trade".into(), ts_ms, price: Some(price), size: Some(size), side: Some(side.into()),
            bid: None, ask: None, bid_size: None, ask_size: None,
            funding_rate: None, open_interest: None, liquidation_side: None,
        };
        let events = vec![
            trade("short-signal", 1, 100.0, 1.0, "sell"),
            trade("short-fill", 2, 90.0, 100.0, "sell"),
            trade("cover-signal", 3, 80.0, 1.0, "buy"),
            trade("cover-fill", 4, 70.0, 100.0, "buy"),
        ];
        let result = replay_with_decider(
            events, "short-test".into(), "test-v1".into(),
            |_symbol, _state, event| Ok(ReplayDecision {
                action: (if event.event_id == "short-signal" { "sell" }
                    else if event.event_id == "cover-signal" { "buy" } else { "wait" }).into(),
                reason: "deterministic short/cover test".into(),
                score: None, alignment: None, angle_radians: None,
                feature_trace: None, measure_trace: None, engine_mechanics: None, market_mechanics: None,
            }),
            1_000.0, 0.0, 0.0, 0, 1.0, 0.0, &mut |_, _| Ok(()),
        ).unwrap();
        assert_eq!(result.fills.iter().map(|fill| fill.action.as_str()).collect::<Vec<_>>(),
            vec!["SELL_SHORT", "BUY_TO_COVER"]);
        assert_eq!(result.trade_count, 1);
        assert!((result.net_pnl - 200.0).abs() < 1e-9);
        assert!((result.final_equity - 1_200.0).abs() < 1e-9);
        assert!(result.fills[1].realized_pnl > 0.0);
        assert!((funding_cashflow(-10.0, 90.0, 0.01) - 9.0).abs() < 1e-12);
        assert!((funding_cashflow(-10.0, 90.0, -0.01) + 9.0).abs() < 1e-12);
    }

    #[test]
    fn final_signal_ignores_stale_and_same_timestamp_book_events() {
        let mut strategy = EdgeStrategy::baseline();
        strategy.bullish_weights.values_mut().for_each(|weight| *weight = 5.0);
        strategy.bearish_weights.values_mut().for_each(|weight| *weight = 0.0);
        strategy.angular_threshold_degrees = 90.0;
        strategy.magnitude_threshold = 0.001;
        let events = vec![
            ReplayEvent {
                event_id: "book".into(), venue: "binance_usdm".into(), symbol: "BTCUSDT".into(),
                event_type: "book".into(), ts_ms: 1, price: None, size: None, side: None,
                bid: Some(99.99), ask: Some(100.01), bid_size: Some(5.0), ask_size: Some(4.0),
                funding_rate: None, open_interest: None, liquidation_side: None,
            },
            ReplayEvent {
                event_id: "signal-trade".into(), venue: "binance_usdm".into(), symbol: "BTCUSDT".into(),
                event_type: "trade".into(), ts_ms: 2, price: Some(100.0), size: Some(1.0), side: Some("buy".into()),
                bid: None, ask: None, bid_size: None, ask_size: None,
                funding_rate: None, open_interest: None, liquidation_side: None,
            },
            ReplayEvent {
                event_id: "z-stale-book".into(), venue: "binance_usdm".into(), symbol: "BTCUSDT".into(),
                event_type: "book".into(), ts_ms: 1, price: None, size: None, side: None,
                bid: Some(99.99), ask: Some(100.01), bid_size: Some(5.0), ask_size: Some(4.0),
                funding_rate: None, open_interest: None, liquidation_side: None,
            },
            ReplayEvent {
                event_id: "z-same-time-book".into(), venue: "binance_usdm".into(), symbol: "BTCUSDT".into(),
                event_type: "book".into(), ts_ms: 2, price: None, size: None, side: None,
                bid: Some(99.99), ask: Some(100.01), bid_size: Some(5.0), ask_size: Some(4.0),
                funding_rate: None, open_interest: None, liquidation_side: None,
            },
        ];
        let result = replay(events, &strategy, 1_000.0, 10.0, 5.0).unwrap();
        assert!(result.fills.is_empty(), "same-timestamp events cannot fill a decision");
        let pending = result.unfilled_pending_order.unwrap();
        assert_eq!(pending.action, "buy");
        assert_eq!(pending.decision_ts_ms, 2);
        assert_eq!(pending.decision_event_id, "signal-trade");
        assert_eq!(pending.submitted_ts_ms, 2);
        assert_eq!(pending.submitted_event_id, "signal-trade");
        assert!(matches!(pending.status, ReplayOrderStatus::Pending));
    }

    #[test]
    fn funding_cashflow_charges_longs_on_positive_rates_and_credits_negative_rates() {
        assert!((funding_cashflow(2.0, 100.0, 0.001) + 0.2).abs() < 1e-12);
        assert!((funding_cashflow(2.0, 100.0, -0.001) - 0.2).abs() < 1e-12);
        assert_eq!(funding_cashflow(0.0, 100.0, 0.001), 0.0);
    }
    #[test]
    fn replay_rejects_empty_or_invalid_cost_assumptions() {
        assert!(replay(vec![],&EdgeStrategy::baseline(),1000.0,0.0,0.0).is_err());
    }

    #[test]
    fn replay_rejects_latency_outside_the_bounded_range() {
        let event = ReplayEvent {
            event_id: "trade".into(), venue: "binance_usdm".into(), symbol: "BTCUSDT".into(),
            event_type: "trade".into(), ts_ms: 1, price: Some(100.0), size: Some(1.0),
            side: Some("buy".into()), bid: None, ask: None, bid_size: None, ask_size: None,
            funding_rate: None, open_interest: None, liquidation_side: None,
        };
        assert!(replay_with_latency(vec![event.clone()], &EdgeStrategy::baseline(), 1_000.0, 10.0, 5.0, -1).is_err());
        assert!(replay_with_latency(vec![event.clone()], &EdgeStrategy::baseline(), 1_000.0, 10.0, 5.0, 60_001).is_err());
        assert!(replay_with_execution(vec![event.clone()], &EdgeStrategy::baseline(), 1_000.0, 10.0, 5.0, 0, 0.0, 5.0).is_err());
        assert!(replay_with_execution(vec![event.clone()], &EdgeStrategy::baseline(), 1_000.0, 10.0, 5.0, 0, 1.01, 5.0).is_err());
        assert!(replay_with_execution(vec![event.clone()], &EdgeStrategy::baseline(), 1_000.0, 10.0, 5.0, 0, 0.5, 1_001.0).is_err());
        assert!(replay_with_execution(vec![event], &EdgeStrategy::baseline(), 1_000.0, 10.0, 9_999.0, 0, 0.5, 5.0).is_err());
    }
}


#[cfg(test)]
mod vector_engine_replay_tests {
    use super::*;
    use qoin_vector_engine::EngineConfig;

    #[test]
    fn measure_ledger_v2_replay_uses_empirical_trade_measures() {
        let mut events=Vec::new();
        for index in 0..12 { events.push(ReplayEvent{event_id:format!("buy-{index}"),venue:"test".into(),symbol:"BTCUSDT".into(),event_type:"trade".into(),ts_ms:1_000+index,price:Some(100.0),size:Some(2.0),side:Some("buy".into()),bid:None,ask:None,bid_size:None,ask_size:None,funding_rate:None,open_interest:None,liquidation_side:None}); }
        for index in 0..12 { events.push(ReplayEvent{event_id:format!("sell-{index}"),venue:"test".into(),symbol:"BTCUSDT".into(),event_type:"trade".into(),ts_ms:2_000+index,price:Some(100.0),size:Some(1.0),side:Some("sell".into()),bid:None,ask:None,bid_size:None,ask_size:None,funding_rate:None,open_interest:None,liquidation_side:None}); }
        let result=replay_with_algorithm(events,"qoin-measure-ledger-v2",&EngineConfig::default(),"engine-config-v1",10_000.0,0.0,0.0,0,1.0,0.0).unwrap();
        assert_eq!(result.strategy_key,"qoin-measure-ledger-v2");
        assert_eq!(result.algorithm_version,"measure-ledger-v2");
        assert_eq!(result.last_decision.unwrap().action,"buy");
    }

    #[test]
    fn adaptive_shadow_replay_does_not_change_v1_decisions_when_disabled() {
        let events = vec![
            ReplayEvent {
                event_id: "book-1".into(), venue: "binance_usdm".into(), symbol: "BTCUSDT".into(),
                event_type: "book".into(), ts_ms: 1_700_000_000_000, price: None, size: None, side: None,
                bid: Some(99.99), ask: Some(100.01), bid_size: Some(5.0), ask_size: Some(5.0),
                funding_rate: None, open_interest: None, liquidation_side: None,
            },
            ReplayEvent {
                event_id: "trade-1".into(), venue: "binance_usdm".into(), symbol: "BTCUSDT".into(),
                event_type: "trade".into(), ts_ms: 1_700_000_000_001, price: Some(100.0), size: Some(1.0),
                side: Some("buy".into()), bid: None, ask: None, bid_size: None, ask_size: None,
                funding_rate: None, open_interest: None, liquidation_side: None,
            },
            ReplayEvent {
                event_id: "trade-2".into(), venue: "binance_usdm".into(), symbol: "BTCUSDT".into(),
                event_type: "trade".into(), ts_ms: 1_700_000_000_002, price: Some(100.1), size: Some(1.0),
                side: Some("buy".into()), bid: None, ask: None, bid_size: None, ask_size: None,
                funding_rate: None, open_interest: None, liquidation_side: None,
            },
        ];
        let engine = EngineConfig::default();
        let v1 = replay_with_vector_engine(events.clone(), &engine, "v1", 1_000.0, 0.0, 0.0, 0, 1.0, 0.0).unwrap();
        let v2 = replay_with_adaptive_v2(events, &engine, "v2-shadow", AdaptiveConfig::default(),
            1_000.0, 0.0, 0.0, 0, 1.0, 0.0).unwrap();
        let v1_last = v1.last_decision.unwrap();
        let v2_last = v2.last_decision.unwrap();
        assert_eq!(v1_last.action, v2_last.action);
        assert_eq!(v1_last.score, v2_last.score);
        assert_eq!(v1_last.alignment, v2_last.alignment);
        assert_eq!(v1_last.angle_radians, v2_last.angle_radians);
    }

    #[test]
    fn adaptive_replay_returns_state_for_carryover_and_informed_prior() {
        let engine = EngineConfig::default();
        let training = vec![
            ReplayEvent {
                event_id: "train-book".into(), venue: "binance_usdm".into(), symbol: "BTCUSDT".into(),
                event_type: "book".into(), ts_ms: 1_000, price: None, size: None, side: None,
                bid: Some(99.99), ask: Some(100.01), bid_size: Some(5.0), ask_size: Some(4.0),
                funding_rate: None, open_interest: None, liquidation_side: None,
            },
            ReplayEvent {
                event_id: "train-trade-1".into(), venue: "binance_usdm".into(), symbol: "BTCUSDT".into(),
                event_type: "trade".into(), ts_ms: 2_000, price: Some(100.0), size: Some(1.0), side: Some("buy".into()),
                bid: None, ask: None, bid_size: None, ask_size: None,
                funding_rate: None, open_interest: None, liquidation_side: None,
            },
            ReplayEvent {
                event_id: "train-trade-2".into(), venue: "binance_usdm".into(), symbol: "BTCUSDT".into(),
                event_type: "trade".into(), ts_ms: 3_000, price: Some(100.1), size: Some(1.0), side: Some("sell".into()),
                bid: None, ask: None, bid_size: None, ask_size: None,
                funding_rate: None, open_interest: None, liquidation_side: None,
            },
        ];
        let trained = replay_with_adaptive_v2(
            training, &engine, "seeded-test-v2", AdaptiveConfig::default(),
            1_000.0, 0.0, 0.0, 0, 1.0, 0.0,
        ).unwrap();
        let prior = trained.adaptive_v2_state.expect("training must return adaptive state");
        let test_events = vec![
            ReplayEvent {
                event_id: "test-trade-1".into(), venue: "binance_usdm".into(), symbol: "BTCUSDT".into(),
                event_type: "trade".into(), ts_ms: 4_000, price: Some(100.2), size: Some(1.0), side: Some("buy".into()),
                bid: None, ask: None, bid_size: None, ask_size: None,
                funding_rate: None, open_interest: None, liquidation_side: None,
            },
            ReplayEvent {
                event_id: "test-trade-2".into(), venue: "binance_usdm".into(), symbol: "BTCUSDT".into(),
                event_type: "trade".into(), ts_ms: 5_000, price: Some(100.3), size: Some(1.0), side: Some("buy".into()),
                bid: None, ask: None, bid_size: None, ask_size: None,
                funding_rate: None, open_interest: None, liquidation_side: None,
            },
        ];
        let carry = replay_with_adaptive_v2_from_state(
            test_events.clone(), &engine, "seeded-test-v2", AdaptiveConfig::default(),
            Some(prior.clone()), false, 1_000.0, 0.0, 0.0, 0, 1.0, 0.0,
        ).unwrap();
        let carry_state = carry.adaptive_v2_state.unwrap();
        assert_eq!(carry_state.warmup.started_at_ms, prior.warmup.started_at_ms);
        assert_eq!(carry_state.version, prior.version);

        prior.validate().expect("carry-over state must be valid before informed-prior reset");
        let informed = replay_with_adaptive_v2_from_state(
            test_events, &engine, "seeded-test-v2", AdaptiveConfig::default(),
            Some(prior.clone()), true, 1_000.0, 0.0, 0.0, 0, 1.0, 0.0,
        ).unwrap();
        let informed_state = informed.adaptive_v2_state.unwrap();
        assert_eq!(informed_state.warmup.started_at_ms, 4_000);
        assert_eq!(informed_state.version, prior.version);
    }

    #[test]
    fn historical_replay_uses_the_same_vector_engine_and_rejects_stale_quotes() {
        let events = vec![
            ReplayEvent {
                event_id: "book".into(), venue: "binance_usdm".into(), symbol: "BTCUSDT".into(),
                event_type: "book".into(), ts_ms: 1, price: None, size: None, side: None,
                bid: Some(99.99), ask: Some(100.01), bid_size: Some(5.0), ask_size: Some(5.0),
                funding_rate: None, open_interest: None, liquidation_side: None,
            },
            ReplayEvent {
                event_id: "trade-fresh".into(), venue: "binance_usdm".into(), symbol: "BTCUSDT".into(),
                event_type: "trade".into(), ts_ms: 2, price: Some(100.0), size: Some(1.0), side: Some("buy".into()),
                bid: None, ask: None, bid_size: None, ask_size: None,
                funding_rate: None, open_interest: None, liquidation_side: None,
            },
            ReplayEvent {
                event_id: "trade-stale".into(), venue: "binance_usdm".into(), symbol: "BTCUSDT".into(),
                event_type: "trade".into(), ts_ms: 30_002, price: Some(100.1), size: Some(1.0), side: Some("buy".into()),
                bid: None, ask: None, bid_size: None, ask_size: None,
                funding_rate: None, open_interest: None, liquidation_side: None,
            },
        ];
        let result = replay_with_vector_engine(
            events, &EngineConfig::default(), "seven-force-test-v1",
            1_000.0, 0.0, 0.0, 0, 0.5, 0.0,
        ).unwrap();

        assert_eq!(result.strategy_key, "qoin-vector-baseline");
        assert_eq!(result.strategy_version, "seven-force-test-v1");
        assert_eq!(result.frames.len(), 3);
        assert_eq!(result.frames[0].event_ts_ms, 1);
        assert_eq!(result.frames[1].event_ts_ms, 2);
        assert_eq!(result.frames[2].event_ts_ms, 30_002);
        assert_eq!(result.frames[2].event_id, "trade-stale");
        assert_eq!(result.frames[2].state.event_count, 3);
        assert_eq!(result.frames[2].mechanics_3d.len(), 7);
        assert!(result.frames[2].mechanics_3d.iter().all(|point|
            [point.x, point.y, point.z, point.vx, point.vy, point.vz].iter().all(|value| value.is_finite())
        ));
        let last = result.last_decision.unwrap();
        assert_eq!(last.action, "wait");
        assert!(last.reason.contains("stale"));
        let mechanics = last.engine_mechanics.expect("vector replay must retain its exact mechanics");
        assert_eq!(mechanics["attention"].as_array().unwrap().len(), 7);
        assert_eq!(mechanics["attended_features"].as_array().unwrap().len(), 7);
        assert_eq!(mechanics["decision_vector"].as_array().unwrap().len(), 2);
        assert_eq!(mechanics["input_event"]["event_id"], "trade-stale");
    }
}


#[cfg(test)]
mod adaptive_walk_forward_harness {
    use super::*;
    use qoin_set_theoretic_attention::AdaptiveConfig;
    use qoin_vector_engine::EngineConfig;
    use std::collections::{BTreeMap, HashSet};

    fn multiple_testing_adjusted_score(
        mean_exit_return_pct: f64,
        standard_error_pct: f64,
        configuration_trials: usize,
    ) -> Option<f64> {
        if configuration_trials == 0
            || !mean_exit_return_pct.is_finite()
            || !standard_error_pct.is_finite()
            || standard_error_pct < 0.0 {
            return None;
        }
        let union_bound_penalty = (2.0 * (configuration_trials as f64).ln()).max(0.0).sqrt();
        Some(mean_exit_return_pct - standard_error_pct * union_bound_penalty)
    }

    /// Validation selection statistic: mean net exit contribution in percent
    /// of initial capital, less a one-sided multiple-testing penalty. This is
    /// deliberately not presented as an annualized Sharpe or Deflated Sharpe.
    fn validation_selection_score(result: &ReplayResult, configuration_trials: usize) -> Option<f64> {
        if !result.initial_capital.is_finite() || result.initial_capital <= 0.0
            || !result.net_funding_cashflow.is_finite() {
            return None;
        }
        let mut exits = BTreeMap::<String, f64>::new();
        for fill in &result.fills {
            if fill.action == "SELL" || fill.action == "BUY_TO_COVER" {
                let net = fill.realized_pnl - fill.fee - fill.slippage_cost - fill.market_impact_cost;
                if !net.is_finite() { return None; }
                *exits.entry(fill.order_id.clone()).or_insert(0.0) += net;
            }
        }
        if exits.len() < 2 { return None; }
        let funding_per_exit = result.net_funding_cashflow / exits.len() as f64;
        let returns = exits.values().map(|net| {
            (net + funding_per_exit) / result.initial_capital * 100.0
        }).collect::<Vec<_>>();
        let mean = returns.iter().sum::<f64>() / returns.len() as f64;
        let variance = returns.iter().map(|value| (value - mean).powi(2)).sum::<f64>()
            / (returns.len() - 1) as f64;
        let standard_error = (variance / returns.len() as f64).sqrt();
        multiple_testing_adjusted_score(mean, standard_error, configuration_trials)
    }

    fn summary(result: &ReplayResult) -> serde_json::Value {
        let mut exits = BTreeMap::<String, f64>::new();
        let mut orders = HashSet::new();
        for fill in &result.fills {
            orders.insert(fill.order_id.clone());
            if fill.action == "SELL" || fill.action == "BUY_TO_COVER" {
                let net = fill.realized_pnl - fill.fee - fill.slippage_cost - fill.market_impact_cost;
                *exits.entry(fill.order_id.clone()).or_insert(0.0) += net;
            }
        }
        let wins = exits.values().filter(|value| **value > 0.0).sum::<f64>();
        let losses = exits.values().filter(|value| **value < 0.0).map(|value| value.abs()).sum::<f64>();
        let expectancy = if exits.is_empty() { None } else {
            Some(exits.values().sum::<f64>() / exits.len() as f64)
        };
        let profit_factor = if losses > 0.0 { Some(wins / losses) } else { None };
        serde_json::json!({
            "algorithm": result.algorithm_version,
            "events": result.events_replayed,
            "decision_count": result.decisions,
            "trade_count": exits.len(),
            "order_count": orders.len(),
            "fill_count": result.fills.len(),
            "net_pnl": result.net_pnl,
            "net_return_pct": result.net_return_pct,
            "expectancy_per_exit_order": expectancy,
            "profit_factor": profit_factor,
            "annualized_return_pct": result.annualized_return_pct,
            "annualized_volatility_pct": result.annualized_volatility_pct,
            "sharpe": result.sharpe_ratio,
            "sortino": result.sortino_ratio,
            "calmar": result.calmar_ratio,
            "max_drawdown_recovery_hours": result.max_drawdown_recovery_hours,
            "win_rate_pct": result.win_rate_pct,
            "trade_count": result.trade_count,
            "expectancy_per_exit_order": result.expectancy_per_exit_order,
            "turnover_quote": result.turnover_quote,
            "average_exposure_pct": result.average_exposure_pct,
            "max_drawdown_pct": result.max_drawdown_pct,
            "fees_paid": result.fees_paid,
            "slippage_paid": result.slippage_paid,
            "market_impact_paid": result.market_impact_paid,
            "net_funding_cashflow": result.net_funding_cashflow,
            "funding_settlements": result.funding_settlements,
            "cost_stress": result.execution_stress_scenarios,
            "unfilled_pending_order": result.unfilled_pending_order.is_some(),
        })
    }

#[allow(clippy::too_many_arguments)]
    fn run_adaptive_with_state(
        events: Vec<ReplayEvent>,
        mut config: AdaptiveConfig,
        initial_state: Option<AdaptiveModelState>,
        informed_prior: bool,
        offline_training_mode: bool,
        engine: &EngineConfig,
        fees: f64,
        slippage: f64,
        latency: i64,
        participation: f64,
        impact: f64,
    ) -> Result<ReplayResult, String> {
        config.offline_training_mode = offline_training_mode;
        replay_with_adaptive_v2_from_state(
            events, engine, "adaptive-v2-walk-forward", config, initial_state, informed_prior,
            10_000.0, fees, slippage, latency, participation, impact,
        )
    }

#[allow(clippy::too_many_arguments)]
    fn run_adaptive(
        events: Vec<ReplayEvent>,
        config: AdaptiveConfig,
        engine: &EngineConfig,
        fees: f64,
        slippage: f64,
        latency: i64,
        participation: f64,
        impact: f64,
    ) -> Result<ReplayResult, String> {
        run_adaptive_with_state(
            events, config, None, false, true, engine,
            fees, slippage, latency, participation, impact,
        )
    }

    #[test]
    fn cost_stress_scales_funding_outflows_but_not_funding_credits() {
        let (stressed_cost, stressed_cashflow) = stress_funding_cashflow(-10.0, 1.5);
        assert!((stressed_cost - 15.0).abs() < 1e-12);
        assert!((stressed_cashflow + 15.0).abs() < 1e-12);

        let (credit_cost, credit_cashflow) = stress_funding_cashflow(10.0, 1.5);
        assert_eq!(credit_cost, 0.0);
        assert_eq!(credit_cashflow, 10.0);
    }

    #[test]
    fn multiple_testing_penalty_increases_with_configuration_count() {
        let unadjusted = multiple_testing_adjusted_score(1.0, 0.2, 1).unwrap();
        let corrected = multiple_testing_adjusted_score(1.0, 0.2, 100).unwrap();
        assert!((unadjusted - 1.0).abs() < 1e-12);
        assert!(corrected < unadjusted);
        assert!(multiple_testing_adjusted_score(1.0, -0.1, 10).is_none());
        assert!(multiple_testing_adjusted_score(f64::NAN, 0.1, 10).is_none());
    }

    /// Run manually with QOIN_ADAPTIVE_DATASET_JSON pointing to an immutable
    /// JSON array of ReplayEvent records. Parameters are selected only on each
    /// fold's expanding historical prefix; the next block is held out.
    #[test]
    #[ignore = "requires an immutable market-event dataset; run via scripts/run-adaptive-evaluation.ps1"]
    fn adaptive_walk_forward_harness_from_dataset() -> Result<(), String> {
        let dataset_path = std::env::var("QOIN_ADAPTIVE_DATASET_JSON")
            .expect("set QOIN_ADAPTIVE_DATASET_JSON to a persisted ReplayEvent JSON array");
        let bytes = std::fs::read(&dataset_path).expect("read immutable replay dataset");
        let mut events: Vec<ReplayEvent> = serde_json::from_slice(&bytes)
            .expect("dataset must be a JSON array of ReplayEvent objects");
        events.sort_by(|left, right| left.ts_ms.cmp(&right.ts_ms)
            .then_with(|| left.event_id.cmp(&right.event_id)));
        assert!(events.len() >= 5, "dataset must contain at least five chronological blocks");
        let instrument = (events[0].venue.clone(), events[0].symbol.clone());
        assert!(events.iter().all(|event| event.venue == instrument.0 && event.symbol == instrument.1),
            "run the adaptive evaluation once per venue/symbol instrument");

        let fees = std::env::var("QOIN_REPLAY_FEE_BPS").ok().and_then(|v| v.parse().ok()).unwrap_or(6.0);
        let slippage = std::env::var("QOIN_REPLAY_SLIPPAGE_BPS").ok().and_then(|v| v.parse().ok()).unwrap_or(4.0);
        let latency = std::env::var("QOIN_REPLAY_LATENCY_MS").ok().and_then(|v| v.parse().ok()).unwrap_or(250);
        let participation = std::env::var("QOIN_REPLAY_MAX_PARTICIPATION").ok().and_then(|v| v.parse().ok()).unwrap_or(0.10);
        let impact = std::env::var("QOIN_REPLAY_MARKET_IMPACT_BPS").ok().and_then(|v| v.parse().ok()).unwrap_or(5.0);
        let engine = EngineConfig::default();
        let block_size = events.len() / 5;
        const PURGE_EMBARGO_MS: i64 = 900_000;
        let mut configuration_trials = 0usize;
        let mut selection_configuration_trials = 0usize;
        let mut replay_runs = 0usize;
        let mut walk_forward = Vec::new();
        let mut final_test_events = Vec::new();
        let mut final_training_events = Vec::new();
        let mut final_validation_events = Vec::new();
        let mut final_selected_config = AdaptiveConfig::default();
        let mut final_selected_state: Option<AdaptiveModelState> = None;
        let mut final_test_result: Option<ReplayResult> = None;
        const LEARNING_RATE_CANDIDATES: [f64; 3] = [0.001, 0.005, 0.01];
        const MIN_BATCH_CANDIDATES: [usize; 2] = [16, 32];
        const LABEL_HORIZON_CANDIDATES: [i64; 2] = [300_000, 900_000];

        for fold in 2..5 {
            let train_end = block_size * fold;
            let test_end = if fold == 4 { events.len() } else { block_size * (fold + 1) };
            let validation_start = train_end * 4 / 5;
            let training_embargo_start = events[validation_start].ts_ms.saturating_sub(PURGE_EMBARGO_MS);
            let validation_embargo_start = events[train_end].ts_ms.saturating_sub(PURGE_EMBARGO_MS);
            let training = events[..validation_start].iter()
                .filter(|event| event.ts_ms < training_embargo_start).cloned().collect::<Vec<_>>();
            let training_embargo = events[..validation_start].iter()
                .filter(|event| event.ts_ms >= training_embargo_start).cloned().collect::<Vec<_>>();
            let validation = events[validation_start..train_end].iter()
                .filter(|event| event.ts_ms < validation_embargo_start).cloned().collect::<Vec<_>>();
            let validation_embargo = events[validation_start..train_end].iter()
                .filter(|event| event.ts_ms >= validation_embargo_start).cloned().collect::<Vec<_>>();
            let test = events[train_end..test_end].to_vec();
            if training.is_empty() || validation.is_empty() || test.is_empty() { continue; }

            let mut best: Option<(f64, AdaptiveConfig, serde_json::Value, serde_json::Value, AdaptiveModelState)> = None;
            let fold_candidate_count = LEARNING_RATE_CANDIDATES.len()
                * MIN_BATCH_CANDIDATES.len() * LABEL_HORIZON_CANDIDATES.len();
            let fold_selection_trial_count = selection_configuration_trials + fold_candidate_count;
            for learning_rate in LEARNING_RATE_CANDIDATES {
                for min_batch in MIN_BATCH_CANDIDATES {
                    for horizon in LABEL_HORIZON_CANDIDATES {
                        let config = AdaptiveConfig {
                            enable_learned_influence: true,
                            learning_rate,
                            min_outcome_batch: min_batch,
                            label_horizon_ms: horizon,
                            ..AdaptiveConfig::default()
                        };
                        let training_result = run_adaptive(training.clone(), config.clone(), &engine,
                            fees, slippage, latency, participation, impact)
                            .expect("historical training replay");
                        replay_runs += 1;
                        let mut state_after_training = training_result.adaptive_v2_state.clone()
                            .expect("training replay must return adaptive state");
                        replay_runs += 1;
                        if !training_embargo.is_empty() {
                            let embargo_result = run_adaptive_with_state(
                                training_embargo.clone(), config.clone(), Some(state_after_training),
                                false, true, &engine, fees, slippage, latency, participation, impact,
                            ).expect("training embargo replay");
                            replay_runs += 1;
                            state_after_training = embargo_result.adaptive_v2_state
                                .expect("training embargo must return adaptive state");
                        }
                        let validation_result = run_adaptive_with_state(
                            validation.clone(), config.clone(), Some(state_after_training),
                            false, true, &engine, fees, slippage, latency, participation, impact,
                        ).expect("chronological validation replay");
                        replay_runs += 1;
                        let mut selected_state = validation_result.adaptive_v2_state.clone()
                            .expect("validation replay must return adaptive state");
                        if !validation_embargo.is_empty() {
                            let embargo_result = run_adaptive_with_state(
                                validation_embargo.clone(), config.clone(), Some(selected_state),
                                false, true, &engine, fees, slippage, latency, participation, impact,
                            ).expect("validation embargo replay");
                            replay_runs += 1;
                            selected_state = embargo_result.adaptive_v2_state
                                .expect("validation embargo must return adaptive state");
                        }
                        configuration_trials += 1;
                        selection_configuration_trials += 1;
                        let Some(score) = validation_selection_score(
                            &validation_result, fold_selection_trial_count,
                        ) else {
                            continue;
                        };
                        let training_summary = summary(&training_result);
                        let validation_summary = summary(&validation_result);
                        if best.as_ref().is_none_or(|(best_score, _, _, _, _)| score > *best_score) {
                            best = Some((score, config, training_summary, validation_summary, selected_state));
                        }
                    }
                }
            }
            let (selected_validation_score, selected, training_summary, validation_summary, selected_state) =
                best.ok_or_else(|| format!(
                    "walk-forward fold {} has no validation candidate with at least two completed exit orders for multiple-testing selection",
                    fold - 1,
                ))?;
            let test_result = run_adaptive_with_state(
                test.clone(), selected.clone(), Some(selected_state.clone()), false, false,
                &engine, fees, slippage, latency, participation, impact,
            ).expect("held-out carry-over adaptive replay");
            replay_runs += 1;
            walk_forward.push(serde_json::json!({
                "fold": fold - 1,
                "training_events": training.len(),
                "training_end_ts_ms": training.last().map(|event| event.ts_ms),
                "training_embargo_events": training_embargo.len(),
                "validation_events": validation.len(),
                "validation_end_ts_ms": validation.last().map(|event| event.ts_ms),
                "validation_embargo_events": validation_embargo.len(),
                "purge_embargo_ms": PURGE_EMBARGO_MS,
                "test_events": test.len(),
                "test_start_ts_ms": test.first().map(|event| event.ts_ms),
                "selected_config": selected,
                "training_result": training_summary,
                "validation_selection_result": validation_summary,
                "multiple_testing_adjusted_validation_score": selected_validation_score,
                "selection_trial_count": fold_selection_trial_count,
                "out_of_sample_result": summary(&test_result),
                "parameters_frozen_before_test": true,
                "episode_mode": "carry_over_from_training_and_validation",
                "test_weight_updates_enabled": false,
            }));
            final_test_events = test;
            final_training_events = training;
            final_training_events.extend(training_embargo);
            final_validation_events = validation;
            final_validation_events.extend(validation_embargo);
            final_selected_config = selected;
            final_selected_state = Some(selected_state);
            final_test_result = Some(test_result);
        }

        assert!(!final_test_events.is_empty(), "no non-empty out-of-sample fold");
        let carry_over_result = final_test_result.expect("final carry-over OOS replay");
        let trained_state = final_selected_state.clone().expect("final validation must return adaptive state");
        let fresh_reset_result = run_adaptive_with_state(
            final_test_events.clone(), final_selected_config.clone(), None, false, false,
            &engine, fees, slippage, latency, participation, impact,
        ).expect("fresh-reset OOS replay");
        configuration_trials += 1;
        replay_runs += 1;
        let informed_prior_result = run_adaptive_with_state(
            final_test_events.clone(), final_selected_config.clone(), Some(trained_state.clone()), true, false,
            &engine, fees, slippage, latency, participation, impact,
        ).expect("informed-prior OOS replay");
        configuration_trials += 1;
        replay_runs += 1;
        let v1 = replay_with_vector_engine(final_test_events.clone(), &engine, "qoin-vector-v1",
            10_000.0, fees, slippage, latency, participation, impact).expect("V1 baseline replay");
        configuration_trials += 1;
        replay_runs += 1;
        let ofi = replay_with_order_flow_baseline(final_test_events.clone(),
            10_000.0, fees, slippage, latency, participation, impact, 0.20)
            .expect("one-variable order-flow baseline replay");
        configuration_trials += 1;
        replay_runs += 1;
        let buy_hold = replay_buy_and_hold(final_test_events.clone(),
            10_000.0, fees, slippage, latency, participation, impact)
            .expect("buy-and-hold baseline replay");
        configuration_trials += 1;
        replay_runs += 1;
        let no_trade = replay_no_trade(final_test_events.clone(),
            10_000.0, fees, slippage, latency, participation, impact)
            .expect("no-trade baseline replay");
        configuration_trials += 1;
        replay_runs += 1;
        let linear = replay_with_linear_baseline(final_test_events.clone(),
            10_000.0, fees, slippage, latency, participation, impact, 0.20)
            .expect("simple linear baseline replay");
        configuration_trials += 1;

        let mut ablations = serde_json::Map::new();
        let mut zero_learned = final_selected_config.clone();
        zero_learned.live_weight = 1.0;
        zero_learned.learned_weight = 0.0;
        zero_learned.enable_learned_influence = true;
        let zero_result = run_adaptive_with_state(
            final_test_events.clone(), zero_learned, Some(trained_state.clone()), false, false,
            &engine, fees, slippage, latency, participation, impact,
        ).expect("zero learned-weight ablation");
        configuration_trials += 1;
        replay_runs += 1;
        ablations.insert("learned_weight_0_percent".into(), summary(&zero_result));

        let mut twenty_learned = final_selected_config.clone();
        twenty_learned.live_weight = 0.80;
        twenty_learned.learned_weight = 0.20;
        twenty_learned.enable_learned_influence = true;
        let twenty_result = run_adaptive_with_state(
            final_test_events.clone(), twenty_learned, Some(trained_state.clone()), false, false,
            &engine, fees, slippage, latency, participation, impact,
        ).expect("20 percent learned-weight ablation");
        configuration_trials += 1;
        replay_runs += 1;
        ablations.insert("learned_weight_20_percent".into(), summary(&twenty_result));

        let mut no_interactions = final_selected_config.clone();
        no_interactions.enable_interactions = false;
        let no_interaction_training = run_adaptive(final_training_events.clone(), no_interactions.clone(), &engine,
            fees, slippage, latency, participation, impact).expect("no-interactions training");
        let no_interaction_validation = run_adaptive_with_state(
            final_validation_events.clone(), no_interactions.clone(),
            no_interaction_training.adaptive_v2_state.clone(), false, true,
            &engine, fees, slippage, latency, participation, impact,
        ).expect("no-interactions validation");
        let no_interaction_result = run_adaptive_with_state(
            final_test_events.clone(), no_interactions,
            no_interaction_validation.adaptive_v2_state.clone(), false, false,
            &engine, fees, slippage, latency, participation, impact,
        ).expect("no-interactions OOS test");
        configuration_trials += 1;
        replay_runs += 3;
        ablations.insert("no_interactions".into(), serde_json::json!({
            "training": summary(&no_interaction_training),
            "validation": summary(&no_interaction_validation),
            "test": summary(&no_interaction_result),
        }));

        let mut variable_ablations = serde_json::Map::new();
        for feature in qoin_set_theoretic_attention::QUALIFIED_FEATURES {
            let mut config = final_selected_config.clone();
            config.excluded_features = vec![feature];
            let training_result = run_adaptive(final_training_events.clone(), config.clone(), &engine,
                fees, slippage, latency, participation, impact)
                .unwrap_or_else(|error| panic!("train remove-{} ablation failed: {error}", feature.as_str()));
            let validation_result = run_adaptive_with_state(
                final_validation_events.clone(), config.clone(), training_result.adaptive_v2_state.clone(),
                false, true, &engine, fees, slippage, latency, participation, impact,
            ).unwrap_or_else(|error| panic!("validate remove-{} ablation failed: {error}", feature.as_str()));
            let test_result = run_adaptive_with_state(
                final_test_events.clone(), config, validation_result.adaptive_v2_state.clone(),
                false, false, &engine, fees, slippage, latency, participation, impact,
            ).unwrap_or_else(|error| panic!("test remove-{} ablation failed: {error}", feature.as_str()));
            configuration_trials += 1;
            replay_runs += 3;
            variable_ablations.insert(feature.as_str().into(), serde_json::json!({
                "training": summary(&training_result),
                "validation": summary(&validation_result),
                "test": summary(&test_result),
            }));
        }

        let report = serde_json::json!({
            "dataset": dataset_path,
            "event_count": events.len(),
            "venue": events.first().map(|event| event.venue.as_str()),
            "symbol": events.first().map(|event| event.symbol.as_str()),
            "event_range": {
                "from_ts_ms": events.first().map(|event| event.ts_ms),
                "to_ts_ms": events.last().map(|event| event.ts_ms),
            },
            "configuration_trials": configuration_trials,
            "selection_configuration_trials": selection_configuration_trials,
            "multiple_testing_correction": {
                "method": "one-sided sub-Gaussian union-bound penalty: mean net exit contribution minus standard error times sqrt(2 ln N)",
                "selection_trials": selection_configuration_trials,
                "not_deflated_sharpe": true,
                "risk_adjusted_metrics": "event-time mark-to-market estimates; interpret against the included timestamped equity curve and source cadence",
            },
            "replay_runs": replay_runs,
            "walk_forward": walk_forward,
            "episode_comparison": {
                "carry_over_from_train_validation": summary(&carry_over_result),
                "fresh_reset": summary(&fresh_reset_result),
                "informed_prior_preserving_weights": summary(&informed_prior_result),
                "test_weight_updates_enabled": false,
                "parameters_frozen_before_test": true,
            },
            "baselines": {
                "v1_seven_force": summary(&v1),
                "one_variable_order_flow": summary(&ofi),
                "buy_and_hold": summary(&buy_hold),
                "no_trade": summary(&no_trade),
                "simple_linear_ofi_liquidity": summary(&linear),
            },
            "ablations": ablations,
            "remove_each_variable": variable_ablations,
            "cost_stress_multiplier_1_5": "see moderate_cost_stress in each replay result",
            "probability_calibration": "not_applicable_score_only_no_probability_output",
            "real_money_execution": "disabled",
            "results_are_research_only": true,
            "residual_limitations": [
                "The harness runs one venue/symbol per invocation; repeat it for every instrument under evaluation.",
                "The replay simulator's 1.5x and 2.0x cost scenarios are cost-only estimates; fills are not recomputed under stressed liquidity.",
                "Sharpe, Sortino and Calmar are calculated from timestamped mark-to-market equity observations; sparse or insufficient histories can leave ratios null."
            ]
        });
        let rendered = serde_json::to_string_pretty(&report).expect("serialize readiness report");
        let output_path = std::env::var("QOIN_ADAPTIVE_REPORT_PATH")
            .unwrap_or_else(|_| "adaptive-readiness-output.json".into());
        std::fs::write(&output_path, &rendered).expect("write adaptive evaluation report");
        println!("{rendered}");
        println!("configuration_trials={configuration_trials}");
        println!("replay_runs={replay_runs}");
        Ok(())
    }
}

#[cfg(test)]
mod replay_metrics_tests {
    use super::*;

    #[test]
    fn event_time_metrics_and_completed_trade_statistics_are_reported() {
        let curve = vec![
            ReplayEquityPoint { ts_ms: 1_000, equity: 10_000.0, mark_price: 100.0, exposure_pct: 0.0 },
            ReplayEquityPoint { ts_ms: 86_401_000, equity: 10_500.0, mark_price: 105.0, exposure_pct: 50.0 },
            ReplayEquityPoint { ts_ms: 172_801_000, equity: 10_200.0, mark_price: 102.0, exposure_pct: 25.0 },
        ];
        let fills = vec![
            ReplayFill {
                order_id: "closed-1".into(), status: ReplayOrderStatus::Filled, ts_ms: 172_801_000,
                event_id: "exit-1".into(), action: "SELL".into(), price: 102.0, quantity: 1.0,
                fee: 1.0, slippage_cost: 0.5, realized_pnl: 18.5, equity_after: 10_200.0,
                reason: "test".into(), decision_ts_ms: 1000, decision_event_id: "decision-1".into(),
                submitted_ts_ms: 1000, submitted_event_id: "decision-1".into(),
                target_quantity: 1.0, filled_quantity: 1.0, remaining_quantity: 0.0,
                market_impact_bps: 0.0, market_impact_cost: 0.0,
            },
        ];
        let metrics = replay_statistics(&curve, &fills, 10_000.0);
        assert_eq!(metrics.trade_count, 1);
        assert_eq!(metrics.win_rate_pct, Some(100.0));
        assert_eq!(metrics.expectancy_per_exit_order, Some(18.5));
        assert!(metrics.sharpe_ratio.is_some());
        assert!(metrics.sortino_ratio.is_none() || metrics.sortino_ratio.unwrap().is_finite());
        assert!(metrics.annualized_return_pct.is_some());
        assert!(metrics.annualized_volatility_pct.is_some());
        assert_eq!(metrics.max_drawdown_recovery_hours, Some(24.0));
        assert_eq!(metrics.average_exposure_pct, Some(25.0));
        assert_eq!(metrics.turnover_quote, 102.0);
    }

    #[test]
    fn research_baselines_share_the_execution_engine_and_no_trade_stays_flat() {
        let events = vec![
            ReplayEvent { event_id:"t1".into(), venue:"test".into(), symbol:"TEST".into(),
                event_type:"trade".into(), ts_ms:1_000, price:Some(100.0), size:Some(10.0),
                side:Some("buy".into()), bid:None, ask:None, bid_size:None, ask_size:None,
                funding_rate:None, open_interest:None, liquidation_side:None },
            ReplayEvent { event_id:"t2".into(), venue:"test".into(), symbol:"TEST".into(),
                event_type:"trade".into(), ts_ms:2_000, price:Some(101.0), size:Some(10.0),
                side:Some("buy".into()), bid:None, ask:None, bid_size:None, ask_size:None,
                funding_rate:None, open_interest:None, liquidation_side:None },
            ReplayEvent { event_id:"t3".into(), venue:"test".into(), symbol:"TEST".into(),
                event_type:"trade".into(), ts_ms:3_000, price:Some(102.0), size:Some(10.0),
                side:Some("buy".into()), bid:None, ask:None, bid_size:None, ask_size:None,
                funding_rate:None, open_interest:None, liquidation_side:None },
        ];
        let no_trade = replay_baseline(events.clone(), "no_trade", 1_000.0, 0.0, 0.0, 0, 1.0, 0.0).unwrap();
        assert!(no_trade.fills.is_empty());
        assert!((no_trade.final_equity - 1_000.0).abs() < 1e-9);

        let buy_hold = replay_baseline(events.clone(), "buy_and_hold", 1_000.0, 0.0, 0.0, 0, 1.0, 0.0).unwrap();
        assert!(buy_hold.fills.iter().any(|fill| fill.action == "BUY"));
        assert_eq!(buy_hold.fills.iter().filter(|fill| fill.action == "SELL").count(), 0);

        let linear = replay_baseline(events, "linear_momentum", 1_000.0, 0.0, 0.0, 0, 1.0, 0.0).unwrap();
        assert!(linear.fills.iter().any(|fill| fill.action == "BUY"));
    }

    #[test]
    fn replay_frames_keep_event_time_and_server_computed_mechanics_in_lockstep() {
        let events = vec![
            ReplayEvent { event_id:"frame-1".into(), venue:"test".into(), symbol:"TEST".into(),
                event_type:"trade".into(), ts_ms:1_000, price:Some(100.0), size:Some(10.0),
                side:Some("buy".into()), bid:None, ask:None, bid_size:None, ask_size:None,
                funding_rate:None, open_interest:None, liquidation_side:None },
            ReplayEvent { event_id:"frame-2".into(), venue:"test".into(), symbol:"TEST".into(),
                event_type:"trade".into(), ts_ms:2_500, price:Some(101.0), size:Some(12.0),
                side:Some("sell".into()), bid:None, ask:None, bid_size:None, ask_size:None,
                funding_rate:None, open_interest:None, liquidation_side:None },
            ReplayEvent { event_id:"frame-3".into(), venue:"test".into(), symbol:"TEST".into(),
                event_type:"trade".into(), ts_ms:5_000, price:Some(102.0), size:Some(14.0),
                side:Some("buy".into()), bid:None, ask:None, bid_size:None, ask_size:None,
                funding_rate:None, open_interest:None, liquidation_side:None },
        ];
        let result = replay_with_algorithm(
            events, "qoin-vector-baseline", &EngineConfig::default(), "test-v1",
            1_000.0, 0.0, 0.0, 0, 1.0, 0.0,
        ).unwrap();

        assert_eq!(result.frames.len(), 3);
        for (frame, (ts_ms, event_id)) in result.frames.iter().zip([
            (1_000, "frame-1"), (2_500, "frame-2"), (5_000, "frame-3"),
        ]) {
            assert_eq!(frame.event_ts_ms, ts_ms);
            assert_eq!(frame.event_id, event_id);
            assert_eq!(frame.decision.engine_mechanics.as_ref().and_then(|value| value.get("input_event"))
                .and_then(|value| value.get("event_ts_ms")).and_then(serde_json::Value::as_i64), Some(ts_ms));
            assert_eq!(frame.mechanics_3d.len(), 7);
            assert!(frame.mechanics_3d.iter().all(|point| {
                [point.x, point.y, point.z, point.vx, point.vy, point.vz].iter().all(|value| value.is_finite())
                    && (-2.0..=2.0).contains(&point.x)
                    && (-2.0..=2.0).contains(&point.y)
                    && (-2.0..=2.0).contains(&point.z)
            }));
        }
    }

    #[test]
    fn equity_curve_downsampling_preserves_endpoints() {
        let curve = (0..100).map(|index| ReplayEquityPoint {
            ts_ms: index, equity: 100.0 + index as f64, mark_price: 1.0, exposure_pct: 0.0,
        }).collect::<Vec<_>>();
        let sampled = downsample_equity_curve(&curve, 10);
        assert_eq!(sampled.len(), 10);
        assert_eq!(sampled.first().unwrap().ts_ms, 0);
        assert_eq!(sampled.last().unwrap().ts_ms, 99);
    }
}


#[cfg(test)]
mod state_paced_decision_tests {
    use super::*;
    use crate::state_paced_backtest::StatePacedBacktestDecision;

    fn event(ts_ms: i64, price: f64) -> ReplayEvent {
        ReplayEvent {
            event_id: format!("event-{ts_ms}"),
            venue: "fixture".into(),
            symbol: "EURUSD".into(),
            event_type: "trade".into(),
            ts_ms,
            price: Some(price),
            size: Some(100_000.0),
            side: Some("buy".into()),
            bid: None,
            ask: None,
            bid_size: None,
            ask_size: None,
            funding_rate: None,
            open_interest: None,
            liquidation_side: None,
        }
    }

    fn decision(ts_ms: i64, action: &str) -> StatePacedBacktestDecision {
        StatePacedBacktestDecision {
            decision_at_ms: ts_ms,
            decision_event_id: format!("event-{ts_ms}"),
            window_start_ms: ts_ms - 1_000,
            window_end_ms: ts_ms,
            valid_windows: 8,
            action: action.into(),
            score: Some(0.75),
            reason: Some("fixture state-paced boundary".into()),
            entry_trace: None,
            vector_trace: None,
            market_mechanics: None,
            adaptive_mechanics: None,
            ..Default::default()
        }
    }

    #[test]
    fn state_paced_decisions_drive_the_shared_execution_simulator() {
        let events = vec![
            event(1_000, 1.1000),
            event(2_000, 1.1010),
            event(3_000, 1.1020),
            event(4_000, 1.1030),
        ];
        let decisions = vec![decision(1_000, "buy"), decision(3_000, "sell")];
        let result = replay_with_state_paced_decisions(
            events,
            &decisions,
            "state-paced-test-v1",
            10_000.0,
            1.0,
            0.0,
            0,
            1.0,
            0.0,
        ).unwrap();

        assert_eq!(result.algorithm_version, "state-paced-test-v1");
        assert_eq!(result.decisions, 4);
        assert_eq!(result.buy_decisions, 1);
        assert_eq!(result.sell_decisions, 1);
        assert_eq!(result.fills.len(), 2);
        assert_eq!(result.fills[0].action, "BUY");
        assert_eq!(result.fills[1].action, "SELL");
        assert!(result.unfilled_pending_order.is_none());
        assert!(result.fills.iter().all(|fill| fill.ts_ms > fill.decision_ts_ms));
        assert!(result.final_equity.is_finite());
        assert!(result.equity_curve.len() >= 2);
    }

    #[test]
    fn state_paced_execution_rejects_decisions_without_source_events() {
        let events = vec![event(1_000, 1.1000), event(2_000, 1.1010)];
        let decisions = vec![decision(1_500, "buy")];
        assert!(replay_with_state_paced_decisions(
            events, &decisions, "state-paced-test-v1",
            10_000.0, 1.0, 0.0, 0, 1.0, 0.0,
        ).is_err());
    }

    #[test]
    fn quote_only_provider_does_not_invent_missing_displayed_depth() {
        let quote = ReplayEvent {
            event_id: "quote-1".into(),
            venue: "exness".into(),
            symbol: "EURUSD".into(),
            event_type: "book".into(),
            ts_ms: 1_000,
            price: Some(1.1000),
            size: None,
            side: None,
            bid: Some(1.0999),
            ask: Some(1.1001),
            bid_size: None,
            ask_size: None,
            funding_rate: None,
            open_interest: None,
            liquidation_side: None,
        };
        assert!(event_available_liquidity(&quote, "buy").is_none());
        assert_eq!(event_execution_price(&quote, "buy"), Some(1.1001));
        assert_eq!(event_execution_price(&quote, "sell"), Some(1.0999));
    }
}


#[cfg(test)]
mod signed_position_backtest_tests {
    use super::*;

    fn book_event(event_id: &str, ts_ms: i64, price: f64) -> ReplayEvent {
        ReplayEvent {
            event_id: event_id.to_owned(),
            venue: "TEST".to_owned(),
            symbol: "EURUSD".to_owned(),
            event_type: "book".to_owned(),
            ts_ms,
            price: Some(price),
            size: None,
            side: None,
            bid: Some(price),
            ask: Some(price),
            bid_size: Some(1_000.0),
            ask_size: Some(1_000.0),
            funding_rate: None,
            open_interest: None,
            liquidation_side: None,
        }
    }

    #[test]
    fn sell_opens_short_and_buy_covers_it_causally() {
        let events = vec![
            book_event("short-signal", 1_000, 100.0),
            book_event("cover-signal", 2_000, 90.0),
            book_event("cover-fill", 3_000, 80.0),
        ];
        let result = replay_with_decider(
            events,
            "test".into(),
            "test-v1".into(),
            |_symbol, _state, event| Ok(ReplayDecision {
                action: match event.event_id.as_str() {
                    "short-signal" => "sell",
                    "cover-signal" => "buy",
                    _ => "wait",
                }.into(),
                reason: "test directional signal".into(),
                score: None,
                alignment: None,
                angle_radians: None,
                feature_trace: None,
                measure_trace: None,
                engine_mechanics: None, market_mechanics: None,
            }),
            10_000.0, 0.0, 0.0, 0, 1.0, 0.0,
            &mut |_, _| Ok(()),
        ).expect("short replay should succeed");

        assert_eq!(result.fills.len(), 2);
        assert_eq!(result.fills[0].action, "SELL_SHORT");
        assert_eq!(result.fills[1].action, "BUY_TO_COVER");
        assert!((result.final_equity - 11_000.0).abs() < 1e-8);
        assert!((result.net_pnl - 1_000.0).abs() < 1e-8);
    }

    #[test]
    fn long_only_policy_does_not_open_a_short_from_a_sell_signal() {
        let events = vec![
            book_event("sell-signal", 1_000, 100.0),
            book_event("next-observation", 2_000, 90.0),
        ];
        let result = replay_with_decider_policy(
            events,
            "spot-test".into(),
            "spot-test-v1".into(),
            |_symbol, _state, event| Ok(ReplayDecision {
                action: (if event.event_id == "sell-signal" { "sell" } else { "wait" }).into(),
                reason: "long-only policy test".into(),
                score: None,
                alignment: None,
                angle_radians: None,
                feature_trace: None,
                measure_trace: None,
                engine_mechanics: None, market_mechanics: None,
            }),
            1_000.0, 0.0, 0.0, 0, 1.0, 0.0, false, None,
            &mut |_, _| Ok(()),
        ).expect("long-only replay should succeed");
        assert!(result.fills.is_empty());
        assert!((result.final_equity - 1_000.0).abs() < 1e-9);
        assert!(result.unfilled_pending_order.is_none());
    }

    #[test]
    fn positive_funding_rate_credits_short_positions() {
        assert!((funding_cashflow(-100.0, 90.0, 0.001) - 9.0).abs() < 1e-10);
        assert!((funding_cashflow(100.0, 90.0, 0.001) + 9.0).abs() < 1e-10);
    }
    #[test]
    fn replay_deduplicates_exact_event_retries() {
        let event = book_event("same-book", 1_000, 100.0);
        let result = replay_with_decider(
            vec![event.clone(), event],
            "test".into(), "test-v1".into(),
            |_symbol, _state, _event| Ok(ReplayDecision {
                action: "wait".into(), reason: "test".into(), score: None,
                alignment: None, angle_radians: None, feature_trace: None,
                measure_trace: None, engine_mechanics: None, market_mechanics: None,
            }),
            10_000.0, 0.0, 0.0, 0, 1.0, 0.0, &mut |_, _| Ok(()),
        ).unwrap();
        assert_eq!(result.events_replayed, 1);
    }

    #[test]
    fn replay_rejects_conflicting_reuse_of_event_id() {
        let original = book_event("collision", 1_000, 100.0);
        let conflicting = book_event("collision", 1_000, 101.0);
        let result = replay_with_decider(
            vec![original, conflicting],
            "test".into(), "test-v1".into(),
            |_symbol, _state, _event| Ok(ReplayDecision {
                action: "wait".into(), reason: "test".into(), score: None,
                alignment: None, angle_radians: None, feature_trace: None,
                measure_trace: None, engine_mechanics: None, market_mechanics: None,
            }),
            10_000.0, 0.0, 0.0, 0, 1.0, 0.0, &mut |_, _| Ok(()),
        ).unwrap_err();
        assert!(result.contains("conflicting historical records reuse event ID"));
    }

}

#[cfg(test)]
mod standard_risk_ratio_tests {
    use super::{replay_statistics,ReplayEquityPoint};
    const YEAR_MS:i64=36_525*24*60*60*1_000/100;

    #[test]
    fn sortino_uses_annualized_downside_deviation_and_calmar_uses_geometric_annual_return_over_max_drawdown(){
        let curve=vec![
            ReplayEquityPoint{ts_ms:1,equity:100.0,mark_price:1.0,exposure_pct:0.0},
            ReplayEquityPoint{ts_ms:1+YEAR_MS,equity:110.0,mark_price:1.0,exposure_pct:0.0},
            ReplayEquityPoint{ts_ms:1+2*YEAR_MS,equity:99.0,mark_price:1.0,exposure_pct:0.0},
        ];
        let metrics=replay_statistics(&curve,&[],100.0);
        let expected_annual_return=(99.0_f64/100.0).powf(0.5)-1.0;
        assert!(metrics.sortino_ratio.unwrap().abs()<1e-12);
        assert!((metrics.calmar_ratio.unwrap()-expected_annual_return/0.10).abs()<1e-12);
    }

    #[test]
    fn sortino_and_calmar_are_unavailable_when_their_denominators_are_zero(){
        let curve=vec![
            ReplayEquityPoint{ts_ms:1,equity:100.0,mark_price:1.0,exposure_pct:0.0},
            ReplayEquityPoint{ts_ms:1+YEAR_MS,equity:110.0,mark_price:1.0,exposure_pct:0.0},
            ReplayEquityPoint{ts_ms:1+2*YEAR_MS,equity:121.0,mark_price:1.0,exposure_pct:0.0},
        ];
        let metrics=replay_statistics(&curve,&[],100.0);
        assert_eq!(metrics.sortino_ratio,None);
        assert_eq!(metrics.calmar_ratio,None);
    }
}

#[cfg(test)]
mod standard_risk_adjusted_metric_tests {
    use super::{replay_statistics, ReplayEquityPoint};

    #[test]
    fn calmar_is_compounded_annual_return_divided_by_fractional_max_drawdown() {
        const YEAR_MS:i64=36525*24*60*60*1_000/100;
        let curve=vec![
            ReplayEquityPoint{ts_ms:1_000,equity:100.0,mark_price:1.0,exposure_pct:0.0},
            ReplayEquityPoint{ts_ms:1_000+YEAR_MS/3,equity:110.0,mark_price:1.0,exposure_pct:0.0},
            ReplayEquityPoint{ts_ms:1_000+2*YEAR_MS/3,equity:100.0,mark_price:1.0,exposure_pct:0.0},
            ReplayEquityPoint{ts_ms:1_000+YEAR_MS,equity:121.0,mark_price:1.0,exposure_pct:0.0},
        ];
        let metrics=replay_statistics(&curve,&[],100.0);
        let cagr=121.0_f64/100.0-1.0;
        let drawdown=1.0-100.0/110.0;
        assert!((metrics.calmar_ratio.unwrap()-cagr/drawdown).abs()<1e-10);
    }

    #[test]
    fn sortino_uses_zero_target_downside_deviation_in_event_time() {
        const YEAR_MS:i64=36525*24*60*60*1_000/100;
        let curve=vec![
            ReplayEquityPoint{ts_ms:1_000,equity:100.0,mark_price:1.0,exposure_pct:0.0},
            ReplayEquityPoint{ts_ms:1_000+YEAR_MS/3,equity:110.0,mark_price:1.0,exposure_pct:0.0},
            ReplayEquityPoint{ts_ms:1_000+2*YEAR_MS/3,equity:100.0,mark_price:1.0,exposure_pct:0.0},
            ReplayEquityPoint{ts_ms:1_000+YEAR_MS,equity:121.0,mark_price:1.0,exposure_pct:0.0},
        ];
        let metrics=replay_statistics(&curve,&[],100.0);
        let drift=0.10+(100.0/110.0-1.0)+0.21;
        let downside=(100.0_f64/110.0-1.0).powi(2);
        let expected=drift/downside.sqrt();
        assert!((metrics.sortino_ratio.unwrap()-expected).abs()<1e-9);
    }
}
