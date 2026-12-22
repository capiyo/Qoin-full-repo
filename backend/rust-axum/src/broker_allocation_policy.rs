//! Equal-share broker routing policy.
//!
//! Every selected account receives exactly 1/N of the parent portfolio notional.
//! A multi-account plan is rejected unless every selected account passes adapter,
//! account, margin, instrument-minimum, sizing and quote-freshness checks. Quantity
//! rounding residuals remain unallocated; no account is skipped, consolidated into,
//! or given another account's share. This module only plans; it never submits orders.

use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[cfg(test)]
use crate::broker_allocation::{
    allocate_equal_notional, AllocationTarget, EqualAllocation,
    MAX_FANOUT_ACCOUNTS,
};

#[cfg(test)]
const BASIS_POINTS: i64 = 10_000;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg(test)]
pub struct BrokerExecutionQuote {
    pub target: AllocationTarget,
    /// False until a real, authenticated execution adapter is available.
    pub adapter_ready: bool,
    /// Account health, permissions and trading status from a fresh snapshot.
    pub account_healthy: bool,
    /// Available margin converted into the portfolio currency.
    pub available_margin_portfolio: Decimal,
    /// Estimated margin required per unit of allocated notional, in bps.
    pub margin_requirement_bps: Decimal,
    /// Variable fee estimate in basis points.
    pub fee_bps: Decimal,
    /// Minimum commission/fee charged by this account for one child order,
    /// already converted to portfolio currency.
    pub minimum_fee_portfolio: Decimal,
    /// Expected spread/slippage in bps if this account receives the full parent order.
    pub slippage_bps: Decimal,
    /// Expected spread/slippage in bps for its equal-split child order. This
    /// must be estimated for the smaller child size from a fresh depth/quote
    /// snapshot; it is not assumed to equal the full-order estimate.
    pub split_slippage_bps: Decimal,
    /// Currency conversion cost in bps, excluding the conversion rate itself.
    pub conversion_cost_bps: Decimal,
    /// Age of the oldest account, instrument, market-depth, fee or FX input
    /// used to build this quote. The caller computes this from source timestamps.
    pub oldest_input_age_ms: i64,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[cfg(test)]
pub struct AllocationPolicy {
    /// Operational/reconciliation overhead included in the reported multi-account
    /// estimated cost. It never changes the selected equal-share recipients.
    pub multi_broker_overhead_portfolio: Decimal,
    /// All inputs to every selected account quote must be this fresh or fresher.
    pub max_quote_age_ms: i64,
}

impl Default for AllocationPolicy {
    fn default() -> Self {
        Self {
            multi_broker_overhead_portfolio: Decimal::ZERO,
            max_quote_age_ms: 5_000,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[cfg(test)]
pub struct BrokerCost {
    pub broker_id: String,
    pub account_id: String,
    pub allocated_notional_portfolio: Decimal,
    pub estimated_fee_portfolio: Decimal,
    pub estimated_slippage_portfolio: Decimal,
    pub estimated_conversion_cost_portfolio: Decimal,
    pub estimated_margin_required_portfolio: Decimal,
    pub total_estimated_execution_cost_portfolio: Decimal,
}

/// Explicitly records non-routed selections for legacy/explicit consolidated
/// plan records. The current equal-share planner never emits a multi-account
/// consolidated plan; every selected account must pass or the whole plan fails.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[cfg(test)]
pub struct UnroutedAccount {
    pub broker_id: String,
    pub account_id: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "mode", rename_all = "snake_case")]
#[cfg(test)]
pub enum ExecutionPlan {
    Consolidated {
        broker_id: String,
        account_id: String,
        allocation: EqualAllocation,
        cost: BrokerCost,
        /// Must be empty. Consolidation is only valid when exactly one account
        /// was selected; multi-account consolidation is rejected by the fan-out boundary.
        #[serde(default)]
        unrouted_accounts: Vec<UnroutedAccount>,
        reason: String,
    },
    EqualSplit {
        allocation: EqualAllocation,
        costs: Vec<BrokerCost>,
        estimated_total_cost_portfolio: Decimal,
        single_broker_comparator_cost_portfolio: Option<Decimal>,
        reason: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RoutingError {
    InvalidPolicy(String),
    NoFeasibleAccount,
    NoFeasibleMultiBrokerPlan,
    Allocation(String),
    Arithmetic(String),
    AggregateRiskRejected(String),
    StaleQuote(String),
}

impl std::fmt::Display for RoutingError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidPolicy(message) => write!(f, "invalid allocation policy: {message}"),
            Self::NoFeasibleAccount => write!(f, "no selected broker account can execute the full order"),
            Self::NoFeasibleMultiBrokerPlan => write!(f, "selected accounts cannot all accept an equal allocation"),
            Self::Allocation(message) => write!(f, "allocation failed: {message}"),
            Self::Arithmetic(message) => write!(f, "routing arithmetic failed: {message}"),
            Self::AggregateRiskRejected(message) => write!(f, "aggregate portfolio risk rejected: {message}"),
            Self::StaleQuote(message) => write!(f, "broker quote is stale: {message}"),
        }
    }
}
impl std::error::Error for RoutingError {}


/// A single portfolio-level snapshot aggregated across every account and
/// normalized into the portfolio currency. The caller must source it from
/// fresh authenticated broker snapshots; this module never fabricates it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AggregatePortfolioSnapshot {
    pub equity_portfolio: Decimal,
    pub gross_exposure_portfolio: Decimal,
    pub daily_loss_portfolio: Decimal,
    pub open_positions: usize,
    pub observed_at_ms: i64,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct AggregateRiskPolicy {
    pub max_risk_fraction: Decimal,
    pub max_order_notional_fraction: Decimal,
    pub max_gross_leverage: Decimal,
    pub max_daily_loss_fraction: Decimal,
    pub max_open_positions: usize,
    pub max_snapshot_age_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AggregateRiskRequest {
    pub instrument_id: String,
    pub parent_notional_portfolio: Decimal,
    /// Maximum loss at the protective stop, already converted to portfolio currency.
    /// Set to zero only for a broker-enforced reduce-only order.
    pub maximum_loss_at_stop_portfolio: Decimal,
    pub market_data_observed_at_ms: i64,
    pub now_ms: i64,
    pub reduce_only: bool,
    /// Number of new broker-account positions this parent can open. Must be
    /// zero for reduce-only and equal the routed child count otherwise.
    pub additional_open_positions: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AggregateRiskApproval {
    pub instrument_id: String,
    pub parent_notional_portfolio: Decimal,
    pub maximum_loss_at_stop_portfolio: Decimal,
    pub reduce_only: bool,
    pub projected_gross_exposure_portfolio: Decimal,
    /// Current daily loss plus this order's maximum stop loss.
    pub projected_daily_loss_portfolio: Decimal,
    pub additional_open_positions: usize,
    pub projected_open_positions: usize,
    /// Daily-loss headroom remaining after reserving this order's stop loss.
    pub remaining_daily_loss_budget_portfolio: Decimal,
    pub snapshot_observed_at_ms: i64,
    pub market_data_observed_at_ms: i64,
    pub approved_at_ms: i64,
}

/// Validate total portfolio risk once, before any child is dispatched. Per-child
/// adapter risk checks remain mandatory as a second independent gate.
pub fn validate_aggregate_portfolio_risk(
    snapshot: &AggregatePortfolioSnapshot,
    policy: AggregateRiskPolicy,
    request: &AggregateRiskRequest,
) -> Result<AggregateRiskApproval, RoutingError> {
    if snapshot.equity_portfolio <= Decimal::ZERO
        || snapshot.gross_exposure_portfolio < Decimal::ZERO
        || snapshot.daily_loss_portfolio < Decimal::ZERO
        || snapshot.observed_at_ms <= 0
    {
        return Err(RoutingError::AggregateRiskRejected("portfolio snapshot contains invalid values".into()));
    }
    if policy.max_risk_fraction <= Decimal::ZERO
        || policy.max_risk_fraction > Decimal::ONE
        || policy.max_order_notional_fraction <= Decimal::ZERO
        || policy.max_order_notional_fraction > Decimal::ONE
        || policy.max_gross_leverage <= Decimal::ZERO
        || policy.max_daily_loss_fraction <= Decimal::ZERO
        || policy.max_daily_loss_fraction > Decimal::ONE
        || policy.max_open_positions == 0
        || policy.max_snapshot_age_ms < 0
    {
        return Err(RoutingError::InvalidPolicy("aggregate risk policy is invalid".into()));
    }
    if request.instrument_id.trim().is_empty()
        || request.parent_notional_portfolio <= Decimal::ZERO
        || request.maximum_loss_at_stop_portfolio < Decimal::ZERO
        || (!request.reduce_only && request.maximum_loss_at_stop_portfolio <= Decimal::ZERO)
        || (request.reduce_only && request.maximum_loss_at_stop_portfolio != Decimal::ZERO)
        || (request.reduce_only && request.additional_open_positions != 0)
        || (!request.reduce_only && request.additional_open_positions == 0)
        || request.additional_open_positions > MAX_FANOUT_ACCOUNTS
        || request.now_ms <= 0
        || request.market_data_observed_at_ms <= 0
        || snapshot.observed_at_ms > request.now_ms
        || request.market_data_observed_at_ms > request.now_ms
        || request.now_ms - snapshot.observed_at_ms > policy.max_snapshot_age_ms
        || request.now_ms - request.market_data_observed_at_ms > policy.max_snapshot_age_ms
    {
        return Err(RoutingError::AggregateRiskRejected("identity, order risk or snapshot freshness is invalid".into()));
    }

    let notional_cap = snapshot.equity_portfolio
        .checked_mul(policy.max_order_notional_fraction)
        .ok_or_else(|| RoutingError::Arithmetic("aggregate notional cap overflow".into()))?;
    let leverage_cap = snapshot.equity_portfolio
        .checked_mul(policy.max_gross_leverage)
        .ok_or_else(|| RoutingError::Arithmetic("aggregate leverage cap overflow".into()))?;
    let daily_loss_cap = snapshot.equity_portfolio
        .checked_mul(policy.max_daily_loss_fraction)
        .ok_or_else(|| RoutingError::Arithmetic("aggregate daily loss cap overflow".into()))?;
    let risk_cap = snapshot.equity_portfolio
        .checked_mul(policy.max_risk_fraction)
        .ok_or_else(|| RoutingError::Arithmetic("aggregate risk cap overflow".into()))?;

    if !request.reduce_only && request.parent_notional_portfolio > notional_cap {
        return Err(RoutingError::AggregateRiskRejected("parent notional exceeds the portfolio order budget".into()));
    }
    if !request.reduce_only && request.maximum_loss_at_stop_portfolio > risk_cap {
        return Err(RoutingError::AggregateRiskRejected("parent stop loss exceeds the portfolio risk budget".into()));
    }
    let projected_daily_loss = snapshot.daily_loss_portfolio
        .checked_add(request.maximum_loss_at_stop_portfolio)
        .ok_or_else(|| RoutingError::Arithmetic("projected daily loss overflow".into()))?;
    if !request.reduce_only && projected_daily_loss >= daily_loss_cap {
        return Err(RoutingError::AggregateRiskRejected(
            "current daily loss plus this order's stop loss would reach or exceed the daily loss limit".into()
        ));
    }
    let projected_open_positions = snapshot.open_positions
        .checked_add(request.additional_open_positions)
        .ok_or_else(|| RoutingError::Arithmetic("projected open-position count overflow".into()))?;
    if !request.reduce_only && projected_open_positions > policy.max_open_positions {
        return Err(RoutingError::AggregateRiskRejected(
            "parent order would exceed the portfolio open-position limit across its routed children".into()
        ));
    }

    // A reduce-only flag must also be enforced by the broker. Without a
    // position-level snapshot, do not assume that a closing order reduces
    // exposure by a guessed amount; conservatively leave gross exposure flat.
    let projected_gross = if request.reduce_only {
        snapshot.gross_exposure_portfolio
    } else {
        snapshot.gross_exposure_portfolio
            .checked_add(request.parent_notional_portfolio)
            .ok_or_else(|| RoutingError::Arithmetic("aggregate gross exposure overflow".into()))?
    };
    if !request.reduce_only && projected_gross > leverage_cap {
        return Err(RoutingError::AggregateRiskRejected("projected gross exposure exceeds portfolio leverage limit".into()));
    }
    let remaining_daily = if projected_daily_loss >= daily_loss_cap {
        Decimal::ZERO
    } else {
        daily_loss_cap.checked_sub(projected_daily_loss)
            .ok_or_else(|| RoutingError::Arithmetic("remaining daily loss budget underflow".into()))?
    };

    Ok(AggregateRiskApproval {
        instrument_id: request.instrument_id.trim().to_string(),
        parent_notional_portfolio: request.parent_notional_portfolio,
        maximum_loss_at_stop_portfolio: request.maximum_loss_at_stop_portfolio,
        reduce_only: request.reduce_only,
        projected_gross_exposure_portfolio: projected_gross,
        projected_daily_loss_portfolio: projected_daily_loss,
        additional_open_positions: request.additional_open_positions,
        projected_open_positions,
        remaining_daily_loss_budget_portfolio: remaining_daily,
        snapshot_observed_at_ms: snapshot.observed_at_ms,
        market_data_observed_at_ms: request.market_data_observed_at_ms,
        approved_at_ms: request.now_ms,
    })
}

#[cfg(test)]
fn validate_quote(quote: &BrokerExecutionQuote, max_quote_age_ms: i64) -> Result<(), RoutingError> {
    if quote.oldest_input_age_ms < 0 || quote.oldest_input_age_ms > max_quote_age_ms {
        return Err(RoutingError::StaleQuote(format!(
            "{}/{} input age {}ms exceeds {}ms",
            quote.target.broker_id, quote.target.account_id, quote.oldest_input_age_ms, max_quote_age_ms
        )));
    }
    let values = [
        ("available margin", quote.available_margin_portfolio),
        ("margin requirement", quote.margin_requirement_bps),
        ("fee", quote.fee_bps),
        ("minimum fee", quote.minimum_fee_portfolio),
        ("full-order slippage", quote.slippage_bps),
        ("split-order slippage", quote.split_slippage_bps),
        ("conversion cost", quote.conversion_cost_bps),
    ];
    for (name, value) in values {
        if value < Decimal::ZERO {
            return Err(RoutingError::InvalidPolicy(format!("{name} cannot be negative")));
        }
    }
    Ok(())
}

#[cfg(test)]
fn cost_for(
    quote: &BrokerExecutionQuote,
    notional: Decimal,
    split_order: bool,
) -> Result<BrokerCost, RoutingError> {
    let margin = notional.checked_mul(quote.margin_requirement_bps)
        .and_then(|v| v.checked_div(Decimal::from(BASIS_POINTS)))
        .ok_or_else(|| RoutingError::Arithmetic("margin estimate overflow".into()))?;
    let variable_fee = notional.checked_mul(quote.fee_bps)
        .and_then(|v| v.checked_div(Decimal::from(BASIS_POINTS)))
        .ok_or_else(|| RoutingError::Arithmetic("fee estimate overflow".into()))?;
    let fee = variable_fee.max(quote.minimum_fee_portfolio);
    let slippage_bps = if split_order { quote.split_slippage_bps } else { quote.slippage_bps };
    let slippage = notional.checked_mul(slippage_bps)
        .and_then(|v| v.checked_div(Decimal::from(BASIS_POINTS)))
        .ok_or_else(|| RoutingError::Arithmetic("slippage estimate overflow".into()))?;
    let conversion = notional.checked_mul(quote.conversion_cost_bps)
        .and_then(|v| v.checked_div(Decimal::from(BASIS_POINTS)))
        .ok_or_else(|| RoutingError::Arithmetic("conversion cost overflow".into()))?;
    let total = fee.checked_add(slippage)
        .and_then(|v| v.checked_add(conversion))
        .ok_or_else(|| RoutingError::Arithmetic("estimated execution cost overflow".into()))?;
    if margin > quote.available_margin_portfolio {
        return Err(RoutingError::NoFeasibleAccount);
    }
    Ok(BrokerCost {
        broker_id: quote.target.broker_id.clone(),
        account_id: quote.target.account_id.clone(),
        allocated_notional_portfolio: notional,
        estimated_fee_portfolio: fee,
        estimated_slippage_portfolio: slippage,
        estimated_conversion_cost_portfolio: conversion,
        estimated_margin_required_portfolio: margin,
        total_estimated_execution_cost_portfolio: total,
    })
}

/// Build a routing plan that preserves the user's selected equal-share contract.
///
/// One selected account receives the full parent notional. With multiple selected
/// accounts, every one must be ready and able to accept its equal child; otherwise
/// the whole plan fails closed. Cost estimates are reported for transparency but
/// never cause silent consolidation or target omission.
#[cfg(test)]
pub fn choose_execution_plan(
    parent_notional_portfolio: Decimal,
    selected: &[BrokerExecutionQuote],
    policy: AllocationPolicy,
) -> Result<ExecutionPlan, RoutingError> {
    if parent_notional_portfolio <= Decimal::ZERO {
        return Err(RoutingError::InvalidPolicy("parent notional must be positive".into()));
    }
    if policy.multi_broker_overhead_portfolio < Decimal::ZERO || policy.max_quote_age_ms <= 0 {
        return Err(RoutingError::InvalidPolicy("multi-broker overhead must be non-negative and quote age must be positive".into()));
    }
    if selected.is_empty() || selected.len() > MAX_FANOUT_ACCOUNTS {
        return Err(RoutingError::InvalidPolicy("select between 1 and 20 broker accounts".into()));
    }

    let mut selected_accounts = HashSet::with_capacity(selected.len());
    for quote in selected {
        let broker_id = quote.target.broker_id.trim().to_ascii_lowercase();
        let account_id = quote.target.account_id.trim().to_string();
        if broker_id.is_empty() || account_id.is_empty()
            || !selected_accounts.insert((broker_id, account_id))
        {
            return Err(RoutingError::InvalidPolicy(
                "selected broker/account targets must be non-empty and unique".into()
            ));
        }
        validate_quote(quote, policy.max_quote_age_ms)?;
    }

    if selected.len() == 1 {
        let quote = &selected[0];
        if !quote.adapter_ready || !quote.account_healthy {
            return Err(RoutingError::NoFeasibleAccount);
        }
        let allocation = allocate_equal_notional(
            parent_notional_portfolio,
            std::slice::from_ref(&quote.target),
        ).map_err(|error| RoutingError::Allocation(error.to_string()))?;
        let cost = cost_for(quote, allocation.allocated_notional_portfolio, false)?;
        return Ok(ExecutionPlan::Consolidated {
            broker_id: cost.broker_id.clone(),
            account_id: cost.account_id.clone(),
            allocation,
            cost,
            unrouted_accounts: Vec::new(),
            reason: "Exactly one account was selected; it receives the full parent notional".into(),
        });
    }

    if selected.iter().any(|quote| !quote.adapter_ready || !quote.account_healthy) {
        return Err(RoutingError::NoFeasibleMultiBrokerPlan);
    }

    let targets = selected.iter().map(|quote| quote.target.clone()).collect::<Vec<_>>();
    let allocation = allocate_equal_notional(parent_notional_portfolio, &targets)
        .map_err(|error| RoutingError::Allocation(error.to_string()))?;

    let mut costs = Vec::with_capacity(selected.len());
    let mut total_cost = Decimal::ZERO;
    for (quote, child) in selected.iter().zip(allocation.children.iter()) {
        let cost = cost_for(quote, child.allocated_notional_portfolio, true)
            .map_err(|error| match error {
                RoutingError::NoFeasibleAccount => RoutingError::NoFeasibleMultiBrokerPlan,
                other => other,
            })?;
        total_cost = total_cost.checked_add(cost.total_estimated_execution_cost_portfolio)
            .ok_or_else(|| RoutingError::Arithmetic("aggregate execution cost overflow".into()))?;
        costs.push(cost);
    }
    let estimated_total_cost = total_cost.checked_add(policy.multi_broker_overhead_portfolio)
        .ok_or_else(|| RoutingError::Arithmetic("multi-broker overhead overflow".into()))?;

    Ok(ExecutionPlan::EqualSplit {
        allocation,
        costs,
        estimated_total_cost_portfolio: estimated_total_cost,
        single_broker_comparator_cost_portfolio: None,
        reason: "Every selected account passed equal-child sizing, readiness and margin checks. Each receives 1/N of the parent notional; no selected account is consolidated, skipped or given another account's share. Quantity-step residual remains unallocated".into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::str::FromStr;

    fn d(value: &str) -> Decimal { Decimal::from_str(value).unwrap() }

    fn quote(index: usize, fee: &str, slippage: &str, ready: bool) -> BrokerExecutionQuote {
        BrokerExecutionQuote {
            target: AllocationTarget {
                broker_id: format!("broker-{index}"),
                account_id: format!("account-{index}"),
                instrument_id: "instrument".into(),
                native_unit_value_portfolio: d("1"),
                quantity_step: d("0.01"),
                minimum_quantity: d("0.01"),
                minimum_notional_portfolio: Some(d("10")),
            },
            adapter_ready: ready,
            account_healthy: true,
            available_margin_portfolio: d("100000"),
            margin_requirement_bps: d("1000"),
            fee_bps: d(fee),
            minimum_fee_portfolio: Decimal::ZERO,
            slippage_bps: d(slippage),
            split_slippage_bps: d(slippage),
            conversion_cost_bps: d("0"),
            oldest_input_age_ms: 100,
        }
    }


    fn aggregate_snapshot() -> AggregatePortfolioSnapshot {
        AggregatePortfolioSnapshot {
            equity_portfolio: d("10000"),
            gross_exposure_portfolio: d("5000"),
            daily_loss_portfolio: d("100"),
            open_positions: 2,
            observed_at_ms: 9_900,
        }
    }

    fn aggregate_policy() -> AggregateRiskPolicy {
        AggregateRiskPolicy {
            max_risk_fraction: d("0.0025"),
            max_order_notional_fraction: d("0.25"),
            max_gross_leverage: d("2"),
            max_daily_loss_fraction: d("0.02"),
            max_open_positions: 5,
            max_snapshot_age_ms: 5_000,
        }
    }

    fn aggregate_request() -> AggregateRiskRequest {
        AggregateRiskRequest {
            instrument_id: "EURUSD".into(),
            parent_notional_portfolio: d("1000"),
            maximum_loss_at_stop_portfolio: d("20"),
            market_data_observed_at_ms: 9_950,
            now_ms: 10_000,
            reduce_only: false,
            additional_open_positions: 1,
        }
    }

    #[test]
    fn aggregate_risk_approval_covers_parent_notional_and_stop_loss() {
        let approval = validate_aggregate_portfolio_risk(
            &aggregate_snapshot(), aggregate_policy(), &aggregate_request()
        ).unwrap();
        assert_eq!(approval.parent_notional_portfolio, d("1000"));
        assert_eq!(approval.maximum_loss_at_stop_portfolio, d("20"));
        assert_eq!(approval.projected_gross_exposure_portfolio, d("6000"));
        assert_eq!(approval.projected_daily_loss_portfolio, d("120"));
        assert_eq!(approval.additional_open_positions, 1);
        assert_eq!(approval.projected_open_positions, 3);
        assert_eq!(approval.remaining_daily_loss_budget_portfolio, d("80"));
    }

    #[test]
    fn aggregate_risk_rejects_parent_risk_even_if_each_child_margin_is_available() {
        let mut request = aggregate_request();
        request.maximum_loss_at_stop_portfolio = d("26");
        assert!(matches!(
            validate_aggregate_portfolio_risk(&aggregate_snapshot(), aggregate_policy(), &request),
            Err(RoutingError::AggregateRiskRejected(_))
        ));
    }

    #[test]
    fn aggregate_risk_reserves_parent_stop_loss_against_daily_loss_budget() {
        let mut snapshot = aggregate_snapshot();
        snapshot.daily_loss_portfolio = d("190");
        assert!(matches!(
            validate_aggregate_portfolio_risk(&snapshot, aggregate_policy(), &aggregate_request()),
            Err(RoutingError::AggregateRiskRejected(_))
        ));
    }

    #[test]
    fn aggregate_risk_rejects_stale_portfolio_or_market_snapshots() {
        let mut snapshot = aggregate_snapshot();
        snapshot.observed_at_ms = 1;
        assert!(matches!(
            validate_aggregate_portfolio_risk(&snapshot, aggregate_policy(), &aggregate_request()),
            Err(RoutingError::AggregateRiskRejected(_))
        ));
        let mut request = aggregate_request();
        request.market_data_observed_at_ms = 1;
        assert!(matches!(
            validate_aggregate_portfolio_risk(&aggregate_snapshot(), aggregate_policy(), &request),
            Err(RoutingError::AggregateRiskRejected(_))
        ));
    }

    #[test]
    fn reduce_only_request_cannot_claim_a_nonzero_stop_loss() {
        let mut request = aggregate_request();
        request.reduce_only = true;
        request.additional_open_positions = 0;
        assert!(matches!(
            validate_aggregate_portfolio_risk(&aggregate_snapshot(), aggregate_policy(), &request),
            Err(RoutingError::AggregateRiskRejected(_))
        ));
    }

    #[test]
    fn reduce_only_orders_remain_available_when_portfolio_limits_are_already_breached() {
        let mut snapshot = aggregate_snapshot();
        snapshot.gross_exposure_portfolio = d("30000");
        snapshot.daily_loss_portfolio = d("250");
        let mut request = aggregate_request();
        request.parent_notional_portfolio = d("5000");
        request.maximum_loss_at_stop_portfolio = Decimal::ZERO;
        request.reduce_only = true;
        request.additional_open_positions = 0;
        let approval = validate_aggregate_portfolio_risk(&snapshot, aggregate_policy(), &request).unwrap();
        assert_eq!(approval.projected_gross_exposure_portfolio, d("30000"));
        assert_eq!(approval.projected_daily_loss_portfolio, d("250"));
        assert_eq!(approval.projected_open_positions, 2);
        assert_eq!(approval.remaining_daily_loss_budget_portfolio, Decimal::ZERO);
    }

    #[test]
    fn aggregate_risk_rejects_leverage_and_daily_loss_overruns() {
        let mut snapshot = aggregate_snapshot();
        snapshot.gross_exposure_portfolio = d("19500");
        assert!(matches!(
            validate_aggregate_portfolio_risk(&snapshot, aggregate_policy(), &aggregate_request()),
            Err(RoutingError::AggregateRiskRejected(_))
        ));
        snapshot = aggregate_snapshot();
        snapshot.daily_loss_portfolio = d("200");
        assert!(matches!(
            validate_aggregate_portfolio_risk(&snapshot, aggregate_policy(), &aggregate_request()),
            Err(RoutingError::AggregateRiskRejected(_))
        ));
    }

    #[test]
    fn aggregate_open_position_limit_counts_each_routed_child() {
        let mut snapshot = aggregate_snapshot();
        snapshot.open_positions = 4;
        let mut request = aggregate_request();
        request.additional_open_positions = 2;
        assert!(matches!(
            validate_aggregate_portfolio_risk(&snapshot, aggregate_policy(), &request),
            Err(RoutingError::AggregateRiskRejected(_))
        ));

        request.additional_open_positions = 1;
        let approval = validate_aggregate_portfolio_risk(&snapshot, aggregate_policy(), &request).unwrap();
        assert_eq!(approval.projected_open_positions, 5);

        snapshot.open_positions = 5;
        assert!(matches!(
            validate_aggregate_portfolio_risk(&snapshot, aggregate_policy(), &request),
            Err(RoutingError::AggregateRiskRejected(_))
        ));
    }

    #[test]
    fn duplicate_selected_account_is_rejected_instead_of_silently_consolidated() {
        let mut quotes = vec![quote(0, "1", "1", true), quote(1, "1", "1", true)];
        quotes[1].target.broker_id = quotes[0].target.broker_id.clone();
        quotes[1].target.account_id = quotes[0].target.account_id.clone();
        assert!(matches!(
            choose_execution_plan(d("1000"), &quotes, AllocationPolicy::default()),
            Err(RoutingError::InvalidPolicy(_))
        ));
    }

    #[test]
    fn small_capital_fails_closed_when_an_equal_share_is_below_minimum() {
        let quotes = (0..20).map(|i| quote(i, "1", "1", true)).collect::<Vec<_>>();
        assert!(matches!(choose_execution_plan(d("100"), &quotes, AllocationPolicy::default()), Err(RoutingError::Allocation(_))));
    }

    #[test]
    fn multi_broker_route_preserves_equal_shares_without_a_cost_comparator() {
        let mut quotes = vec![quote(0, "0", "100", true), quote(1, "0", "100", true)];
        for item in &mut quotes { item.split_slippage_bps = d("1"); }
        let plan = choose_execution_plan(d("1000"), &quotes, AllocationPolicy::default()).unwrap();
        match plan {
            ExecutionPlan::EqualSplit { allocation, single_broker_comparator_cost_portfolio, .. } => {
                assert_eq!(allocation.children.len(), 2);
                assert_eq!(allocation.children[0].target_notional_portfolio, d("500"));
                assert_eq!(allocation.children[1].target_notional_portfolio, d("500"));
                assert_eq!(single_broker_comparator_cost_portfolio, None);
            }
            _ => panic!("expected an equal share for every selected account"),
        }
    }

    #[test]
    fn single_selected_account_receives_the_full_parent_notional() {
        let quotes = vec![quote(0, "1", "1", true)];
        let plan = choose_execution_plan(d("1000"), &quotes, AllocationPolicy::default()).unwrap();
        match plan {
            ExecutionPlan::Consolidated { allocation, unrouted_accounts, .. } => {
                assert_eq!(allocation.children.len(), 1);
                assert_eq!(allocation.children[0].target_notional_portfolio, d("1000"));
                assert!(unrouted_accounts.is_empty());
            }
            _ => panic!("one selected account must receive the full parent notional"),
        }
    }

    #[test]
    fn multi_broker_route_fails_closed_when_one_adapter_is_not_ready() {
        let quotes = vec![quote(0, "10", "10", true), quote(1, "1", "1", false)];
        assert!(matches!(choose_execution_plan(d("1000"), &quotes, AllocationPolicy::default()), Err(RoutingError::NoFeasibleMultiBrokerPlan)));
    }

    #[test]
    fn every_selected_account_must_be_ready_for_equal_split() {
        let mut quotes = vec![
            quote(0, "1", "1", true),
            quote(1, "1", "1", false),
            quote(2, "20", "20", true),
        ];
        quotes[2].account_healthy = false;
        assert!(matches!(choose_execution_plan(d("1000"), &quotes, AllocationPolicy::default()), Err(RoutingError::NoFeasibleMultiBrokerPlan)));
    }

    #[test]
    fn equal_split_fails_closed_when_any_selected_child_lacks_margin() {
        let mut quotes = vec![quote(0, "1", "1", true), quote(1, "1", "1", true)];
        quotes[1].available_margin_portfolio = d("1");
        assert!(matches!(choose_execution_plan(d("1000"), &quotes, AllocationPolicy::default()), Err(RoutingError::NoFeasibleMultiBrokerPlan)));
    }

    #[test]
    fn operational_overhead_is_reported_but_does_not_change_selected_shares() {
        let quotes = vec![quote(0, "10", "10", true), quote(1, "1", "1", true)];
        let policy = AllocationPolicy { multi_broker_overhead_portfolio: d("3"), max_quote_age_ms: 5_000 };
        let plan = choose_execution_plan(d("1000"), &quotes, policy).unwrap();
        match plan { ExecutionPlan::EqualSplit { allocation, estimated_total_cost_portfolio, .. } => { assert_eq!(allocation.children.len(), 2); assert!(estimated_total_cost_portfolio >= d("3")); }, _ => panic!("expected every selected account to retain its equal share") }
    }

    #[test]
    fn margin_shortfall_disqualifies_the_complete_multi_broker_plan() {
        let mut quotes = vec![quote(0, "10", "10", true), quote(1, "1", "1", true)];
        quotes[1].available_margin_portfolio = d("1");
        assert!(matches!(choose_execution_plan(d("1000"), &quotes, AllocationPolicy::default()), Err(RoutingError::NoFeasibleMultiBrokerPlan)));
    }

    #[test]
    fn stale_account_market_depth_or_fx_inputs_fail_closed_before_routing() {
        let mut quotes = vec![quote(0, "1", "1", true), quote(1, "1", "1", true)];
        quotes[1].oldest_input_age_ms = 5_001;
        assert!(matches!(
            choose_execution_plan(d("1000"), &quotes, AllocationPolicy::default()),
            Err(RoutingError::StaleQuote(_))
        ));
    }

    #[test]
    fn minimum_commissions_are_counted_without_redistributing_selected_shares() {
        let mut quotes = vec![quote(0, "0", "10", true), quote(1, "0", "10", true)];
        for item in &mut quotes { item.split_slippage_bps = d("0.1"); }
        quotes[0].minimum_fee_portfolio = d("0.10");
        quotes[1].minimum_fee_portfolio = d("5");
        let plan = choose_execution_plan(d("1000"), &quotes, AllocationPolicy::default()).unwrap();
        match plan { ExecutionPlan::EqualSplit { costs, .. } => assert_eq!(costs[1].estimated_fee_portfolio, d("5")), _ => panic!("minimum commission must not change equal-share routing") }
    }

    #[test]
    fn fanout_cost_includes_each_account_minimum_commission() {
        let mut quotes = vec![quote(0, "0", "100", true), quote(1, "0", "100", true)];
        for item in &mut quotes { item.split_slippage_bps = d("1"); }
        quotes[1].minimum_fee_portfolio = d("0.25");
        let plan = choose_execution_plan(d("1000"), &quotes, AllocationPolicy::default()).unwrap();
        match plan {
            ExecutionPlan::EqualSplit { costs, .. } => {
                assert_eq!(costs[1].estimated_fee_portfolio, d("0.25"));
            }
            _ => panic!("expected an equal split when its full estimated cost is lower"),
        }
    }

    #[test]
    fn quantity_step_residual_stays_unallocated_without_changing_equal_targets() {
        let mut quotes = vec![quote(0, "1", "0", true), quote(1, "1", "0", true)];
        for item in &mut quotes { item.target.native_unit_value_portfolio = d("100"); }
        quotes[1].target.quantity_step = d("4");
        quotes[1].target.minimum_quantity = d("4");
        let plan = choose_execution_plan(d("1000"), &quotes, AllocationPolicy::default()).unwrap();
        match plan { ExecutionPlan::EqualSplit { allocation, .. } => { assert_eq!(allocation.children.len(), 2); assert_eq!(allocation.children[0].target_notional_portfolio, d("500")); assert_eq!(allocation.children[1].target_notional_portfolio, d("500")); assert_eq!(allocation.unallocated_remainder_portfolio, d("100")); }, _ => panic!("expected equal shares with the rounding remainder left unallocated") }
    }

    #[test]
    fn fifteen_accounts_can_split_when_large_order_size_makes_it_economical() {
        let mut quotes = (0..20).map(|i| quote(i, "0", "100", true)).collect::<Vec<_>>();
        for item in &mut quotes { item.split_slippage_bps = d("1"); }
        let plan = choose_execution_plan(d("20000"), &quotes, AllocationPolicy::default()).unwrap();
        match plan {
            ExecutionPlan::EqualSplit { allocation, .. } => {
                assert_eq!(allocation.children.len(), 20);
                assert!(allocation.children.iter().all(|child| child.target_notional_portfolio == d("1000")));
            }
            _ => panic!("expected a 20-account split when all accounts are feasible and child-size execution cost is lower"),
        }
    }

    #[test]
    fn split_can_be_feasible_when_no_single_account_has_enough_margin() {
        let mut quotes = vec![quote(0, "1", "1", true), quote(1, "1", "1", true)];
        for item in &mut quotes {
            item.available_margin_portfolio = d("60");
            item.margin_requirement_bps = d("1000");
        }
        let plan = choose_execution_plan(d("1000"), &quotes, AllocationPolicy::default()).unwrap();
        match plan {
            ExecutionPlan::EqualSplit { allocation, single_broker_comparator_cost_portfolio, .. } => {
                assert_eq!(allocation.children.len(), 2);
                assert_eq!(single_broker_comparator_cost_portfolio, None);
            }
            _ => panic!("a feasible split should be selected when no single account can carry the parent order"),
        }
    }

    #[test]
    fn invalid_negative_cost_estimate_fails_closed() {
        let mut quotes = vec![quote(0, "1", "1", true)];
        quotes[0].fee_bps = d("-1");
        assert!(matches!(choose_execution_plan(d("100"), &quotes, AllocationPolicy::default()), Err(RoutingError::InvalidPolicy(_))));
    }
}
