//! Provider-neutral entry point for historical execution simulation.
//!
//! The current implementation delegates to the established replay engine so
//! provider adapters share one execution boundary and preserve its causal fill
//! ordering. Provider-specific contract, margin, and session models are not yet
//! represented by this boundary; callers must continue to record their assumptions.
pub(crate) use crate::backtest::{ReplayEvent, ReplayResult};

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
    crate::backtest::replay_with_state_paced_decisions(
        events, decisions, model_version, initial_capital, fee_bps, slippage_bps,
        latency_ms, max_participation_rate, market_impact_bps,
    )
}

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
    crate::backtest::replay_with_state_paced_decisions_with_policy(
        events, decisions, model_version, initial_capital, fee_bps, slippage_bps,
        latency_ms, max_participation_rate, market_impact_bps, allow_short,
    )
}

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
    crate::backtest::replay_with_coinm_inverse_state_paced_decisions(
        events, decisions, model_version, initial_capital_settlement_coin,
        contract_size_quote, fee_bps, slippage_bps, latency_ms,
        max_participation_rate, market_impact_bps, quantity_step_contracts,
    )
}
