//! Forward, event-driven paper execution for the operating-cycle session.
//! This module never submits broker orders. Each configured venue/symbol pair
//! has an isolated quote-currency ledger; capital is never silently shared
//! across instruments or currencies.
use crate::MarketEvent;
use qoin_vector_engine::{Decision, DecisionDiagnostics, RejectReason, Signal};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use crate::instrument_workers::InstrumentWorkerKey;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PaperAccountConfig {
    pub symbol: String,
    pub venue: String,
    pub quote_currency: String,
    pub initial_cash: f64,
    pub notional_per_trade: f64,
    #[serde(default = "default_multiplier")]
    pub contract_multiplier: f64,
    #[serde(default = "default_quantity_step")]
    pub quantity_step: f64,
    #[serde(default = "default_true")]
    pub reinvest_profits: bool,
    #[serde(default = "default_fee")]
    pub fee_bps: f64,
    #[serde(default = "default_slippage")]
    pub slippage_bps: f64,
    #[serde(default)]
    pub stop_loss_bps: Option<f64>,
    #[serde(default)]
    pub take_profit_bps: Option<f64>,
    #[serde(default)]
    pub trailing_stop_bps: Option<f64>,
}
fn default_multiplier() -> f64 { 1.0 }
fn default_quantity_step() -> f64 { 0.000001 }
fn default_true() -> bool { true }
fn default_fee() -> f64 { 10.0 }
fn default_slippage() -> f64 { 5.0 }

fn floor_to_quantity_step(value: f64, step: f64) -> f64 {
    if !value.is_finite() || !step.is_finite() || value <= 0.0 || step <= 0.0 {
        return 0.0;
    }
    let units = value / step;
    let tolerance = f64::EPSILON * units.abs().max(1.0) * 8.0;
    (units + tolerance).floor() * step
}

impl PaperAccountConfig {
    pub fn validate(&self) -> Result<(), String> {
        if self.symbol.trim().is_empty() || self.venue.trim().is_empty() || self.quote_currency.trim().is_empty() {
            return Err("paper account requires symbol, exact venue, and quote currency".into());
        }
        if self.symbol.chars().any(|value| value == '.' || value == '
        if !self.initial_cash.is_finite() || self.initial_cash <= 0.0 {
            return Err(format!("{} initial_cash must be positive", self.symbol));
        }
        if !self.notional_per_trade.is_finite() || self.notional_per_trade <= 0.0 || self.notional_per_trade > self.initial_cash {
            return Err(format!("{} notional_per_trade must be positive and no greater than initial_cash", self.symbol));
        }
        if !self.contract_multiplier.is_finite() || self.contract_multiplier <= 0.0
            || !self.quantity_step.is_finite() || self.quantity_step <= 0.0 {
            return Err(format!("{} contract_multiplier and quantity_step must be finite and positive", self.symbol));
        }
        if !self.fee_bps.is_finite() || !(0.0..=100.0).contains(&self.fee_bps)
            || !self.slippage_bps.is_finite() || !(0.0..=100.0).contains(&self.slippage_bps) {
            return Err(format!("{} fee and slippage must be between 0 and 100 bps", self.symbol));
        }
        for (name, value) in [("stop_loss_bps", self.stop_loss_bps), ("take_profit_bps", self.take_profit_bps), ("trailing_stop_bps", self.trailing_stop_bps)] {
            if value.is_some_and(|bps| !bps.is_finite() || bps <= 0.0 || bps > 10_000.0) {
                return Err(format!("{} {} must be greater than 0 and at most 10000 bps", self.symbol, name));
            }
        }
        Ok(())
    }
    fn key(&self) -> String { format!("{}::{}", self.venue, self.symbol) }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
struct OpenPosition {
    entry_ts_ms: i64,
    entry_event_id: String,
    strategy_version: String,
    quantity: f64,
    entry_price: f64,
    entry_fee: f64,
    #[serde(default)]
    stop_loss_price: Option<f64>,
    #[serde(default)]
    take_profit_price: Option<f64>,
    #[serde(default)]
    trailing_stop_price: Option<f64>,
    #[serde(default)]
    highest_bid: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PendingAction {
    action: String,
    signal_ts_ms: i64,
    #[serde(default)]
    remaining_quantity: Option<f64>,
}

/// Persisted simulated-order state. This ledger is independent of the Live
/// execution lifecycle and can never be dispatched to a broker adapter.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PaperOrderLifecycle {
    pub order_id: String,
    pub side: String,
    pub status: String,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
    pub requested_quantity: Option<f64>,
    pub filled_quantity: Option<f64>,
    pub remaining_quantity: Option<f64>,
    pub average_fill_price: Option<f64>,
    pub fees_paid: f64,
    pub reject_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PaperAccount {
    config: PaperAccountConfig,
    cash: f64,
    realized_pnl: f64,
    fees_paid: f64,
    position: Option<OpenPosition>,
    pending: Option<PendingAction>,
    #[serde(default)]
    latest_order: Option<PaperOrderLifecycle>,
    #[serde(default)]
    order_history: Vec<PaperOrderLifecycle>,
    events: u64,
    decisions: u64,
    buy_signals: u64,
    sell_signals: u64,
    wait_signals: u64,
    entries: u64,
    exits: u64,
    #[serde(default)]
    wins: u64,
    #[serde(default)]
    losses: u64,
    #[serde(default)]
    net_winning_pnl: f64,
    #[serde(default)]
    net_losing_pnl: f64,
    skipped_entries: u64,
    peak_equity: f64,
    max_drawdown_pct: f64,
    last_bid: Option<f64>,
    /// Last accepted source event key. Persisted with the paper account so
    /// redelivered or out-of-order events cannot execute twice after recovery.
    #[serde(default)]
    last_event_ts_ms: Option<i64>,
    #[serde(default)]
    last_event_id: Option<String>,
    /// Poke owns a distinct adaptive learner for this owner-scoped instrument account.
    #[serde(default)]
    adaptive_schema: Option<crate::adaptive_mechanics::AdaptiveVariableSchema>,
    #[serde(default)]
    adaptive_learner: Option<crate::adaptive_mechanics::AdaptiveRelationshipState>,
    #[serde(default)]
    adaptive_edge: Option<crate::edge_lifecycle::EdgeLifecycleState>,
    #[serde(default)]
    adaptive_edge_history: Vec<crate::edge_lifecycle::EdgeLifecycleState>,
    #[serde(default)]
    latest_adaptive_decision: Option<crate::adaptive_mechanics::AdaptiveMechanicsDecision>,
    #[serde(default)]
    latest_adaptive_summary: Option<PokeAdaptiveDecisionSummary>,
    #[serde(default)]
    latest_adaptive_decision_ts_ms: Option<i64>,
    #[serde(default)]
    last_adaptive_checkpoint_ts_ms: Option<i64>,
    #[serde(default)]
    last_adaptive_tick_event_time_ms: Option<i64>,
    #[serde(default)]
    last_adaptive_price: Option<(i64, f64)>,
}

impl PaperAccount {
    fn new(config: PaperAccountConfig) -> Self {
        Self {
            cash: config.initial_cash, peak_equity: config.initial_cash, config,
            realized_pnl: 0.0, fees_paid: 0.0, position: None, pending: None,
            latest_order: None, order_history: Vec::new(),
            events: 0, decisions: 0, buy_signals: 0, sell_signals: 0, wait_signals: 0,
            entries: 0, exits: 0, wins: 0, losses: 0, net_winning_pnl: 0.0, net_losing_pnl: 0.0,
            skipped_entries: 0, max_drawdown_pct: 0.0, last_bid: None,
            last_event_ts_ms: None, last_event_id: None,
            adaptive_schema: None, adaptive_learner: None, adaptive_edge: None,
            adaptive_edge_history: Vec::new(), latest_adaptive_decision: None,
            latest_adaptive_summary: None, latest_adaptive_decision_ts_ms: None,
            last_adaptive_checkpoint_ts_ms: None, last_adaptive_tick_event_time_ms: None,
            last_adaptive_price: None,
        }
    }
    fn unrealized_pnl(&self) -> f64 {
        self.position.as_ref().map(|position| {
            let bid = self.last_bid.unwrap_or(position.entry_price);
            let exit_price = bid * (1.0 - self.config.slippage_bps / 10_000.0);
            let exit_fee = position.quantity * exit_price * self.config.contract_multiplier * self.config.fee_bps / 10_000.0;
            position.quantity * (exit_price - position.entry_price) * self.config.contract_multiplier - position.entry_fee - exit_fee
        }).unwrap_or(0.0)
    }
    fn equity(&self) -> f64 {
        let marked = self.position.as_ref().map(|p| {
            let bid = self.last_bid.unwrap_or(p.entry_price);
            let exit = bid * (1.0 - self.config.slippage_bps / 10_000.0);
            let fee = p.quantity * exit * self.config.contract_multiplier * self.config.fee_bps / 10_000.0;
            p.quantity * exit * self.config.contract_multiplier - fee
        }).unwrap_or(0.0);
        self.cash + marked
    }
    fn observe_adaptive_tick(
        &mut self,
        event: &MarketEvent,
        schema: &crate::adaptive_mechanics::AdaptiveVariableSchema,
        tick: &crate::adaptive_mechanics::AdaptiveTickSnapshot,
        config: &crate::adaptive_mechanics::AdaptiveMechanicsConfig,
    ) -> Result<Option<crate::adaptive_mechanics::AdaptiveMechanicsDecision>, String> {
        if event.symbol != self.config.symbol || event.venue != self.config.venue
            || tick.instrument_id != schema.instrument_id || tick.venue_id != schema.venue_id
        {
            return Ok(None);
        }
        if self.last_adaptive_tick_event_time_ms.is_some_and(|last| tick.event_time_ms <= last) {
            return Ok(None);
        }
        let schema_changed = self.adaptive_schema.as_ref()
            .is_some_and(|previous| previous.schema_fingerprint != schema.schema_fingerprint);
        if self.adaptive_learner.is_none() || schema_changed {
            let learner = match (self.adaptive_schema.as_ref(), self.adaptive_learner.as_ref()) {
                (Some(previous_schema), Some(previous_learner)) if schema_changed => {
                    previous_learner.migrate_to_schema(previous_schema, schema)
                        .map_err(|error| format!("Poke learner schema migration failed: {error}"))?
                }
                _ => crate::adaptive_mechanics::AdaptiveRelationshipState::new(schema)
                    .map_err(|error| format!("Poke learner initialization failed: {error}"))?,
            };
            self.adaptive_schema = Some(schema.clone());
            self.adaptive_learner = Some(learner);
        }
        let price = event.price.or_else(|| match (event.bid, event.ask) {
            (Some(bid), Some(ask)) if bid.is_finite() && ask.is_finite() && bid > 0.0 && ask >= bid =>
                Some((bid + ask) / 2.0),
            _ => None,
        }).filter(|value| value.is_finite() && *value > 0.0);
        let learner = self.adaptive_learner.as_mut()
            .ok_or_else(|| "Poke learner state is unavailable".to_owned())?;
        if let Some((previous_at, previous_price)) = self.last_adaptive_price {
            if let Some((label_price, label_available_at_ms)) =
                crate::adaptive_mechanics::causal_forward_price_observation(
                    event.price, event.ts_ms, Some(previous_price), Some(previous_at), 30_000,
                )
            {
                learner.mature_directional_outcomes(schema, label_available_at_ms, label_price)
                    .map_err(|error| format!("Poke forward outcome maturation failed: {error}"))?;
            }
        }
        let mut decision = crate::adaptive_mechanics::evaluate_adaptive_tick_snapshot(
            schema, learner, tick, config,
        ).map_err(|error| format!("Poke adaptive tick evaluation failed: {error}"))?;
        let window_view = crate::adaptive_mechanics::AdaptiveWindowSnapshot {
            instrument_id: tick.instrument_id.clone(),
            venue_id: tick.venue_id.clone(),
            window_start_ms: tick.event_time_ms.saturating_sub(crate::adaptive_mechanics::ADAPTIVE_WINDOW_DURATION_MS),
            event_time_cutoff_ms: tick.event_time_ms,
            variables: tick.variables.clone(),
            spread_bps: tick.spread_bps,
            spread_age_ms: tick.spread_age_ms,
        };
        let previous_edge = self.adaptive_edge.clone();
        let edge = crate::edge_lifecycle::advance_edge_with_calibration(
            previous_edge.clone(), &window_view, &decision, config.minimum_coverage,
            &learner.temporal_calibration,
        ).map_err(|error| format!("Poke edge lifecycle update failed: {error}"))?;
        let eligible = decision.evidence_readiness.ready
            && decision.temporal.decision_eligible
            && decision.action != "neutral"
            && edge.lifecycle_status == "VALIDATED"
            && edge.decision_eligible_at_ms.is_some_and(|at| at <= tick.event_time_ms);
        if !eligible {
            decision.action = "neutral".to_owned();
            decision.reason = format!(
                "Poke edge is not independently eligible: evidence_ready={}, temporal_eligible={}, edge_status={}",
                decision.evidence_readiness.ready, decision.temporal.decision_eligible, edge.lifecycle_status,
            );
        } else if let Some(reference_price) = price {
            let horizon_ms = crate::adaptive_mechanics::ADAPTIVE_WINDOW_DURATION_MS
                .saturating_mul(decision.temporal.decision_horizon_windows.clamp(1, 288) as i64);
            learner.record_directional_decision(
                schema, &window_view, &decision, &edge.edge_id, reference_price, horizon_ms,
            ).map_err(|error| format!("Poke forward decision queue rejected: {error}"))?;
        }
        if edge.lifecycle_status == "EXPIRED" || edge.lifecycle_status == "INVALIDATED" {
            let was_terminal = previous_edge.as_ref().is_some_and(|previous|
                previous.lifecycle_status == "EXPIRED" || previous.lifecycle_status == "INVALIDATED"
            );
            if !was_terminal {
                learner.record_completed_edge(
                    edge.first_detectable_at_ms, edge.first_mature_at_ms, edge.peak_strength_at_ms,
                    tick.event_time_ms, edge.maximum_strength, edge.decay_progression,
                    edge.decision_eligible_at_ms, edge.first_deterioration_at_ms, &[],
                ).map_err(|error| format!("Poke timing calibration update failed: {error}"))?;
            }
        }
        learner.observe_tick(schema, tick)
            .map_err(|error| format!("Poke relationship observation rejected: {error}"))?;
        self.adaptive_edge = Some(edge.clone());
        self.adaptive_edge_history.push(edge);
        if self.adaptive_edge_history.len() > 128 { self.adaptive_edge_history.remove(0); }
        self.latest_adaptive_decision = Some(decision.clone());
        self.latest_adaptive_summary = Some(PokeAdaptiveDecisionSummary {
            instrument_id: decision.instrument_id.clone(),
            venue_id: decision.venue_id.clone(),
            schema_fingerprint: decision.schema_fingerprint.clone(),
            action: decision.action.clone(),
            score: decision.score,
            edge_id: Some(edge.edge_id.clone()),
            edge_status: Some(edge.lifecycle_status.clone()),
            evidence_ready: decision.evidence_readiness.ready,
            warmup_complete: decision.warmup_complete,
            directional_outcomes_matured: decision.directional_outcomes_matured,
            decision_eligible: decision.temporal.decision_eligible,
            decision_horizon_windows: decision.temporal.decision_horizon_windows,
            edge_validity_horizon_windows: decision.temporal.edge_validity_horizon_windows,
            temporal_confidence: decision.temporal.temporal_confidence,
        });
        self.latest_adaptive_decision_ts_ms = Some(tick.event_time_ms);
        self.last_adaptive_tick_event_time_ms = Some(tick.event_time_ms);
        if let Some(price) = price { self.last_adaptive_price = Some((event.ts_ms, price)); }
        Ok(Some(decision))
    }

    fn process(&mut self, event: &MarketEvent, decision: &Signal, cycle_id: &str, strategy_version: &str, adaptive_decision: Option<&crate::adaptive_mechanics::AdaptiveMechanicsDecision>) -> (PaperMirrorRecord, Option<PaperTradeRecord>) {
        self.events = self.events.saturating_add(1);
        self.decisions = self.decisions.saturating_add(1);
        match decision.action.as_str() { "buy" => self.buy_signals += 1, "sell" => self.sell_signals += 1, _ => self.wait_signals += 1 }
        let quote = match (event.bid, event.ask) {
            (Some(bid), Some(ask)) if bid.is_finite() && ask.is_finite() && bid > 0.0 && ask >= bid => {
                self.last_bid = Some(bid); Some((bid, ask))
            }
            _ => None,
        };
        let mut execution = "no_action".to_owned();
        let mut trade = None;
        let mut exit_reason: Option<&str> = None;
        let mut action_to_execute: Option<PendingAction> = None;
        let mut order_context: Option<(String, i64, String)> = None;
        let mut order_requested_quantity: Option<f64> = None;
        let mut order_fill_quantity: Option<f64> = None;
        let mut order_remaining_quantity: Option<f64> = None;
        let mut order_fill_price: Option<f64> = None;
        let mut order_fees = 0.0_f64;
        if let Some((bid, _)) = quote {
            if let Some(position) = self.position.as_mut() {
                let highest_bid = position.highest_bid.unwrap_or(position.entry_price).max(bid);
                position.highest_bid = Some(highest_bid);
                if let Some(trailing_bps) = self.config.trailing_stop_bps {
                    let next_trailing = highest_bid * (1.0 - trailing_bps / 10_000.0);
                    position.trailing_stop_price = Some(position.trailing_stop_price.unwrap_or(next_trailing).max(next_trailing));
                }
                exit_reason = if position.stop_loss_price.is_some_and(|price| bid <= price) { Some("stop_loss") }
                    else if position.take_profit_price.is_some_and(|price| bid >= price) { Some("take_profit") }
                    else if position.trailing_stop_price.is_some_and(|price| bid <= price) { Some("trailing_stop") }
                    else { None };
                if let Some(reason) = exit_reason {
                    let pending_sell = self.pending.take()
                        .filter(|pending| pending.action == "sell");
                    let remaining = pending_sell.as_ref().and_then(|pending| pending.remaining_quantity);
                    let order_signal_ts_ms = pending_sell.as_ref()
                        .map(|pending| pending.signal_ts_ms).unwrap_or(event.ts_ms);
                    self.pending = None;
                    order_context = Some(("sell".to_owned(), order_signal_ts_ms, "filled".to_owned()));
                    action_to_execute = Some(PendingAction {
                        action: "sell".into(), signal_ts_ms: order_signal_ts_ms,
                        remaining_quantity: remaining,
                    });
                    execution = reason.to_owned();
                }
            }
        }
        if action_to_execute.is_none() {
            if let Some(pending) = self.pending.take() {
            let opposite = (pending.action == "buy" && decision.action == "sell")
                || (pending.action == "sell" && decision.action == "buy");
            if opposite {
                execution = format!("cancelled_pending_{}", pending.action);
                let cancelled = PaperOrderLifecycle {
                    order_id: format!("poke:{}:{}:{}:{}", cycle_id, self.config.venue,
                        self.config.symbol, pending.signal_ts_ms),
                    side: pending.action.clone(),
                    status: "cancelled".to_owned(),
                    created_at_ms: pending.signal_ts_ms,
                    updated_at_ms: event.ts_ms,
                    requested_quantity: pending.remaining_quantity,
                    filled_quantity: None,
                    remaining_quantity: pending.remaining_quantity,
                    average_fill_price: None,
                    fees_paid: 0.0,
                    reject_reason: None,
                };
                self.latest_order = Some(cancelled.clone());
                self.order_history.push(cancelled);
                if self.order_history.len() > 100 { self.order_history.remove(0); }
            } else if quote.is_some() {
                order_context = Some((pending.action.clone(), pending.signal_ts_ms, "filled".to_owned()));
                action_to_execute = Some(pending);
            } else {
                self.pending = Some(pending);
            }
            }
        }
        if action_to_execute.is_none() && self.pending.is_none() {
            let eligible = (decision.action == "buy" && self.position.is_none())
                || (decision.action == "sell" && self.position.is_some());
            if eligible {
                if quote.is_some() {
                    order_context = Some((decision.action.to_owned(), event.ts_ms, "filled".to_owned()));
                    action_to_execute = Some(PendingAction {
                    action: decision.action.to_owned(), signal_ts_ms: event.ts_ms,
                    remaining_quantity: None,
                });
                } else {
                    self.pending = Some(PendingAction {
                        action: decision.action.to_owned(), signal_ts_ms: event.ts_ms,
                        remaining_quantity: None,
                    });
                    order_context = Some((decision.action.to_owned(), event.ts_ms, "pending_market_data".to_owned()));
                    execution = format!("queued_{}_waiting_for_quote", decision.action);
                }
            }
        }
        if let (Some(action), Some((bid, ask))) = (action_to_execute, quote) {
            if action.action == "buy" {
                let entry_price = ask * (1.0 + self.config.slippage_bps / 10_000.0);
                let raw_notional = if self.config.reinvest_profits {
                    self.config.notional_per_trade * (self.cash / self.config.initial_cash)
                } else { self.config.notional_per_trade };
                let notional = raw_notional.min(self.cash / (1.0 + self.config.fee_bps / 10_000.0));
                let desired_quantity = action.remaining_quantity.unwrap_or_else(|| {
                    notional / (entry_price * self.config.contract_multiplier)
                });
                let available = match event.ask_size {
                    Some(size) if size.is_finite() && size >= 0.0 => size,
                    Some(_) => 0.0,
                    None => desired_quantity,
                };
                let quantity = floor_to_quantity_step(
                    desired_quantity.min(available), self.config.quantity_step,
                );
                let remaining = (desired_quantity - quantity).max(0.0);
                let filled_notional = quantity * entry_price * self.config.contract_multiplier;
                let fee = filled_notional * self.config.fee_bps / 10_000.0;
                let debit = filled_notional + fee;
                order_requested_quantity = Some(desired_quantity);
                order_remaining_quantity = Some(remaining);
                if debit <= self.cash && quantity.is_finite() && quantity > 0.0 {
                    self.cash -= debit; self.fees_paid += fee;
                    self.entries = self.entries.saturating_add(if self.position.is_none() { 1 } else { 0 });
                    if let Some(position) = self.position.as_mut() {
                        let total_quantity = position.quantity + quantity;
                        position.entry_price = ((position.entry_price * position.quantity)
                            + (entry_price * quantity)) / total_quantity;
                        position.quantity = total_quantity;
                        position.entry_fee += fee;
                        position.highest_bid = Some(position.highest_bid.unwrap_or(bid).max(bid));
                        position.stop_loss_price = self.config.stop_loss_bps
                            .map(|bps| position.entry_price * (1.0 - bps / 10_000.0));
                        position.take_profit_price = self.config.take_profit_bps
                            .map(|bps| position.entry_price * (1.0 + bps / 10_000.0));
                    } else {
                        self.position = Some(OpenPosition {
                            entry_ts_ms: event.ts_ms, entry_event_id: event.event_id.clone(),
                            strategy_version: strategy_version.to_owned(), quantity, entry_price,
                            entry_fee: fee,
                            stop_loss_price: self.config.stop_loss_bps.map(|bps| entry_price * (1.0 - bps / 10_000.0)),
                            take_profit_price: self.config.take_profit_bps.map(|bps| entry_price * (1.0 + bps / 10_000.0)),
                            trailing_stop_price: self.config.trailing_stop_bps.map(|bps| bid * (1.0 - bps / 10_000.0)),
                            highest_bid: Some(bid),
                        });
                    }
                    order_fill_quantity = Some(quantity);
                    order_fill_price = Some(entry_price);
                    order_fees = fee;
                    if remaining >= self.config.quantity_step {
                        self.pending = Some(PendingAction {
                            action: "buy".into(), signal_ts_ms: action.signal_ts_ms,
                            remaining_quantity: Some(remaining),
                        });
                        if let Some(context) = order_context.as_mut() { context.2 = "partially_filled".to_owned(); }
                        execution = "partially_filled_buy".into();
                    } else {
                        order_remaining_quantity = Some(0.0);
                        execution = if action.signal_ts_ms == event.ts_ms { "entered_long" } else { "filled_pending_buy" }.into();
                    }
                } else if quantity <= 0.0 && available >= 0.0 && notional.is_finite() && notional > 0.0 {
                    self.pending = Some(PendingAction {
                        action: "buy".into(), signal_ts_ms: action.signal_ts_ms,
                        remaining_quantity: Some(desired_quantity),
                    });
                    if let Some(context) = order_context.as_mut() { context.2 = "partially_filled".to_owned(); }
                    execution = "pending_buy_insufficient_depth".into();
                } else {
                    self.skipped_entries += 1;
                    if let Some(context) = order_context.as_mut() { context.2 = "rejected".to_owned(); }
                    execution = "skipped_insufficient_cash".into();
                }
            } else if action.action == "sell" {
                if let Some(mut open) = self.position.take() {
                    let exit_price = bid * (1.0 - self.config.slippage_bps / 10_000.0);
                    let desired_quantity = action.remaining_quantity.unwrap_or(open.quantity).min(open.quantity);
                    let available = match event.bid_size {
                        Some(size) if size.is_finite() && size >= 0.0 => size,
                        Some(_) => 0.0,
                        None => desired_quantity,
                    };
                    let fill_quantity = floor_to_quantity_step(
                        desired_quantity.min(available), self.config.quantity_step,
                    );
                    let remaining_order_quantity = (desired_quantity - fill_quantity).max(0.0);
                    order_requested_quantity = Some(desired_quantity);
                    order_remaining_quantity = Some(remaining_order_quantity);
                    if fill_quantity > 0.0 {
                        let entry_fee = open.entry_fee * (fill_quantity / open.quantity);
                        let gross = fill_quantity * (exit_price - open.entry_price) * self.config.contract_multiplier;
                        let exit_fee = fill_quantity * exit_price * self.config.contract_multiplier * self.config.fee_bps / 10_000.0;
                        let net = gross - entry_fee - exit_fee;
                        self.cash += fill_quantity * exit_price * self.config.contract_multiplier - exit_fee;
                        self.fees_paid += exit_fee; self.realized_pnl += net;
                        self.exits = self.exits.saturating_add(1);
                        order_fill_quantity = Some(fill_quantity);
                        order_fill_price = Some(exit_price);
                        order_fees = exit_fee;
                        if net > 0.0 { self.wins = self.wins.saturating_add(1); self.net_winning_pnl += net; }
                        else if net < 0.0 { self.losses = self.losses.saturating_add(1); self.net_losing_pnl += -net; }
                        trade = Some(PaperTradeRecord {
                            cycle_id: cycle_id.to_owned(), symbol: self.config.symbol.clone(), venue: self.config.venue.clone(),
                            quote_currency: self.config.quote_currency.to_uppercase(), strategy_version: open.strategy_version.clone(),
                            entry_event_id: open.entry_event_id.clone(), exit_event_id: event.event_id.clone(), entry_ts_ms: open.entry_ts_ms,
                            exit_ts_ms: event.ts_ms, quantity: fill_quantity, contract_multiplier: self.config.contract_multiplier,
                            quantity_step: self.config.quantity_step, fee_bps: self.config.fee_bps, slippage_bps: self.config.slippage_bps,
                            reinvest_profits: self.config.reinvest_profits, entry_price: open.entry_price,
                            exit_price, gross_pnl: gross, fees: entry_fee + exit_fee, net_pnl: net,
                            return_pct: net / (fill_quantity * open.entry_price * self.config.contract_multiplier) * 100.0,
                            exit_reason: if remaining_order_quantity >= self.config.quantity_step {
                                "partial_exit".to_owned()
                            } else { exit_reason.unwrap_or("strategy_sell").to_owned() },
                        });
                        let remaining_position = (open.quantity - fill_quantity).max(0.0);
                        if remaining_position >= self.config.quantity_step {
                            open.quantity = remaining_position;
                            open.entry_fee = (open.entry_fee - entry_fee).max(0.0);
                            self.position = Some(open);
                            if remaining_order_quantity >= self.config.quantity_step {
                                self.pending = Some(PendingAction {
                                    action: "sell".into(), signal_ts_ms: action.signal_ts_ms,
                                    remaining_quantity: Some(remaining_order_quantity),
                                });
                                if let Some(context) = order_context.as_mut() { context.2 = "partially_filled".to_owned(); }
                                execution = "partially_filled_sell".into();
                            } else {
                                execution = "partially_closed_position".into();
                            }
                        } else {
                            order_remaining_quantity = Some(0.0);
                            execution = exit_reason.map(str::to_owned).unwrap_or_else(|| if action.signal_ts_ms == event.ts_ms { "exited_long" } else { "filled_pending_sell" }.into());
                        }
                    } else {
                        self.position = Some(open);
                        self.pending = Some(PendingAction {
                            action: "sell".into(), signal_ts_ms: action.signal_ts_ms,
                            remaining_quantity: Some(desired_quantity),
                        });
                        if let Some(context) = order_context.as_mut() { context.2 = "partially_filled".to_owned(); }
                        execution = "pending_sell_insufficient_depth".into();
                    }
                }
            }
        }
        if let Some((side, created_at_ms, mut status)) = order_context {
            if status == "filled" && order_fill_quantity.is_none() {
                status = if execution == "skipped_insufficient_cash" { "rejected" } else { "filled" }.to_owned();
            }
            let order_id = format!("poke:{}:{}:{}:{}", cycle_id, self.config.venue,
                self.config.symbol, created_at_ms);
            let order = PaperOrderLifecycle {
                order_id, side, status: status.clone(), created_at_ms,
                updated_at_ms: event.ts_ms, requested_quantity: order_requested_quantity,
                filled_quantity: order_fill_quantity, remaining_quantity: order_remaining_quantity,
                average_fill_price: order_fill_price, fees_paid: order_fees,
                reject_reason: (status == "rejected").then(|| "insufficient_cash_or_quantity".to_owned()),
            };
            self.latest_order = Some(order.clone());
            self.order_history.push(order);
            if self.order_history.len() > 100 { self.order_history.remove(0); }
        }
        let equity = self.equity();
        self.peak_equity = self.peak_equity.max(equity);
        if self.peak_equity > 0.0 {
            self.max_drawdown_pct = self.max_drawdown_pct.max((self.peak_equity - equity) / self.peak_equity * 100.0);
        }
        let spread_bps = match (event.bid, event.ask) {
            (Some(bid), Some(ask)) if bid + ask > 0.0 => Some((ask - bid) / ((ask + bid) / 2.0) * 10_000.0),
            _ => None,
        };
        let record = PaperMirrorRecord {
            cycle_id: cycle_id.to_owned(), event_id: event.event_id.clone(), venue: event.venue.clone(),
            symbol: event.symbol.clone(), quote_currency: self.config.quote_currency.to_uppercase(),
            contract_multiplier: self.config.contract_multiplier, quantity_step: self.config.quantity_step,
            notional_per_trade: self.config.notional_per_trade, reinvest_profits: self.config.reinvest_profits,
            fee_bps: self.config.fee_bps, slippage_bps: self.config.slippage_bps,
            ts_ms: event.ts_ms, strategy_version: strategy_version.to_owned(),
            config_fingerprint: decision.config_fingerprint.clone(), reject_reason: decision.reject_reason,
            bullish_weights: BTreeMap::new(), bearish_weights: BTreeMap::new(), action: decision.action.clone(),
            reason: adaptive_decision.map(|value| value.reason.clone()).unwrap_or_else(|| decision.rationale.clone()),
            adaptive_decision: adaptive_decision.map(|value| PokeAdaptiveDecisionSummary {
                instrument_id: value.instrument_id.clone(),
                venue_id: value.venue_id.clone(),
                schema_fingerprint: value.schema_fingerprint.clone(),
                action: value.action.clone(),
                score: value.score,
                edge_id: self.adaptive_edge.as_ref().map(|edge| edge.edge_id.clone()),
                edge_status: self.adaptive_edge.as_ref().map(|edge| edge.lifecycle_status.clone()),
                evidence_ready: value.evidence_readiness.ready,
                warmup_complete: value.warmup_complete,
                directional_outcomes_matured: value.directional_outcomes_matured,
                decision_eligible: value.temporal.decision_eligible,
                decision_horizon_windows: value.temporal.decision_horizon_windows,
                edge_validity_horizon_windows: value.temporal.edge_validity_horizon_windows,
                temporal_confidence: value.temporal.temporal_confidence,
            }),
            features: decision.features.clone(), attention: decision.attention.clone(),
            attended_features: decision.attended_features.clone(), decision_vector: decision.decision_vector,
            magnitude: decision.magnitude, angle_radians: decision.angle_radians, spread_bps, execution,
            equity, cash: self.cash, realized_pnl: self.realized_pnl, fees_paid: self.fees_paid,
            open_position: self.position.is_some(),
            order: self.latest_order.clone(),
        };
        (record, trade)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PokeAdaptiveDecisionSummary {
    pub instrument_id: String,
    pub venue_id: String,
    pub schema_fingerprint: String,
    pub action: String,
    pub score: f64,
    pub edge_id: Option<String>,
    pub edge_status: Option<String>,
    pub evidence_ready: bool,
    pub warmup_complete: bool,
    pub directional_outcomes_matured: u64,
    pub decision_eligible: bool,
    pub decision_horizon_windows: u64,
    pub edge_validity_horizon_windows: u64,
    pub temporal_confidence: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PaperMirrorRecord {
    pub cycle_id: String, pub event_id: String, pub venue: String, pub symbol: String,
    pub quote_currency: String, pub contract_multiplier: f64, pub quantity_step: f64,
    pub notional_per_trade: f64, pub reinvest_profits: bool, pub fee_bps: f64, pub slippage_bps: f64,
    pub ts_ms: i64, pub strategy_version: String,
    #[serde(default)] pub config_fingerprint: String,
    #[serde(default)] pub reject_reason: Option<RejectReason>,
    #[serde(default)] pub adaptive_decision: Option<PokeAdaptiveDecisionSummary>,
    pub bullish_weights: BTreeMap<String, f64>, pub bearish_weights: BTreeMap<String, f64>, pub action: String,
    pub reason: String, pub features: BTreeMap<String, f64>, pub attention: Vec<Vec<f64>>,
    pub attended_features: Vec<f64>, pub decision_vector: [f64; 2], pub magnitude: f64,
    pub angle_radians: f64, pub spread_bps: Option<f64>, pub execution: String,
    #[serde(default)] pub order: Option<PaperOrderLifecycle>,
    pub equity: f64, pub cash: f64, pub realized_pnl: f64, pub fees_paid: f64, pub open_position: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PaperTradeRecord {
    pub cycle_id: String, pub symbol: String, pub venue: String, pub quote_currency: String,
    pub strategy_version: String, pub entry_event_id: String, pub exit_event_id: String,
    pub entry_ts_ms: i64, pub exit_ts_ms: i64, pub quantity: f64, pub contract_multiplier: f64,
    pub quantity_step: f64, pub fee_bps: f64, pub slippage_bps: f64, pub reinvest_profits: bool, pub entry_price: f64,
    pub exit_price: f64, pub gross_pnl: f64, pub fees: f64, pub net_pnl: f64,
    pub return_pct: f64, pub exit_reason: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct PaperOpenPositionSnapshot {
    pub entry_ts_ms: i64, pub entry_event_id: String, pub strategy_version: String, pub quantity: f64, pub contract_multiplier: f64, pub entry_price: f64, pub entry_fee: f64,
    pub stop_loss_price: Option<f64>, pub take_profit_price: Option<f64>, pub trailing_stop_price: Option<f64>,
    pub unrealized_pnl: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct PaperAccountSnapshot {
    pub symbol: String, pub venue: String, pub quote_currency: String,
    pub contract_multiplier: f64, pub quantity_step: f64,
    pub initial_cash: f64, pub cash: f64, pub equity: f64, pub net_pnl: f64,
    pub realized_pnl: f64, pub unrealized_pnl: f64, pub fees_paid: f64, pub max_drawdown_pct: f64,
    pub events: u64, pub decisions: u64, pub buy_signals: u64, pub sell_signals: u64,
    pub wait_signals: u64, pub entries: u64, pub exits: u64, pub wins: u64, pub losses: u64,
    pub win_rate_pct: f64, pub net_winning_pnl: f64, pub net_losing_pnl: f64, pub profit_factor: Option<f64>, pub skipped_entries: u64,
    pub has_open_position: bool, pub open_position: Option<PaperOpenPositionSnapshot>, pub pending_action: Option<String>,
    pub adaptive_edge_status: Option<String>,
    pub latest_adaptive_decision: Option<crate::adaptive_mechanics::AdaptiveMechanicsDecision>,
    pub latest_order: Option<PaperOrderLifecycle>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PaperSessionSnapshot {
    pub cycle_id: Option<String>, pub active: bool, pub paused: bool, pub accounts: Vec<PaperAccountSnapshot>,
    pub live_execution_enabled: bool, pub note: &'static str,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct PaperSession {
    cycle_id: Option<String>,
    active: bool,
    #[serde(default)]
    paused: bool,
    accounts: BTreeMap<String, PaperAccount>,
}

impl PaperSession {
    pub fn start(cycle_id: String, configs: &[PaperAccountConfig]) -> Result<Self, String> {
        if configs.is_empty() { return Err("add at least one paper account before starting a paper cycle".into()); }
        if configs.len() > 50 { return Err("a paper cycle supports at most 50 configured instruments".into()); }
        let mut accounts = BTreeMap::new();
        for config in configs {
            config.validate()?;
            let key = config.key();
            if accounts.contains_key(&key) { return Err(format!("duplicate paper account for {}", key)); }
            accounts.insert(key, PaperAccount::new(config.clone()));
        }
        Ok(Self { cycle_id: Some(cycle_id), active: true, paused: false, accounts })
    }
    pub fn stop(&mut self) { self.active = false; self.paused = false; }
    pub fn pause(&mut self) { if self.active { self.paused = true; } }
    pub fn resume(&mut self) { if self.active { self.paused = false; } }
    pub fn is_active(&self) -> bool { self.active && !self.paused }
    pub fn is_paused(&self) -> bool { self.active && self.paused }

    /// Stable virtual worker identities for this session. The cycle ID is
    /// namespaced as a Poke-only account and never aliases a broker account.
    pub fn instrument_worker_keys(&self, owner_uid: &str) -> Vec<InstrumentWorkerKey> {
        let Some(cycle_id) = self.cycle_id.as_deref() else { return Vec::new(); };
        if !self.is_active() || owner_uid.trim().is_empty() { return Vec::new(); }
        self.accounts.values().map(|account| InstrumentWorkerKey {
            owner: owner_uid.to_owned(),
            broker: account.config.venue.clone(),
            account: format!("poke:{cycle_id}"),
            instrument: account.config.symbol.clone(),
        }).collect()
    }

    pub fn cycle_id_owned(&self) -> Option<String> { self.cycle_id.clone() }

    pub fn adaptive_checkpoint_due(&self, event: &MarketEvent) -> bool {
        let key = format!("{}::{}", event.venue, event.symbol);
        self.accounts.get(&key).is_some_and(|account|
            account.latest_adaptive_decision_ts_ms == Some(event.ts_ms)
                && account.last_adaptive_checkpoint_ts_ms.is_none_or(|last|
                    event.ts_ms.saturating_sub(last) >= crate::adaptive_mechanics::ADAPTIVE_WINDOW_DURATION_MS
                )
        )
    }

    pub fn mark_adaptive_checkpointed(&mut self, event: &MarketEvent) {
        let key = format!("{}::{}", event.venue, event.symbol);
        if let Some(account) = self.accounts.get_mut(&key) {
            account.last_adaptive_checkpoint_ts_ms = Some(event.ts_ms);
        }
    }
    #[allow(dead_code)]
    pub fn cycle_id(&self) -> Option<&str> { self.cycle_id.as_deref() }
    #[allow(dead_code)]
    pub fn has_unsettled_state(&self) -> bool {
        self.accounts.values().any(|account| account.position.is_some() || account.pending.is_some())
    }
    pub fn observe_adaptive_tick(
        &mut self,
        event: &MarketEvent,
        schema: &crate::adaptive_mechanics::AdaptiveVariableSchema,
        tick: &crate::adaptive_mechanics::AdaptiveTickSnapshot,
        config: &crate::adaptive_mechanics::AdaptiveMechanicsConfig,
    ) -> Result<Option<crate::adaptive_mechanics::AdaptiveMechanicsDecision>, String> {
        if !self.is_active() { return Ok(None); }
        let key = format!("{}::{}", event.venue, event.symbol);
        let Some(account) = self.accounts.get_mut(&key) else { return Ok(None); };
        account.observe_adaptive_tick(event, schema, tick, config)
    }

    pub fn process_event(&mut self, event: &MarketEvent, decision: &Signal, strategy_version: &str) -> Option<(PaperMirrorRecord, Option<PaperTradeRecord>)> {
        self.process_event_internal(event, decision, strategy_version, None, false)
    }

    pub fn process_event_with_adaptive_decision(
        &mut self,
        event: &MarketEvent,
        decision: &Signal,
        strategy_version: &str,
        adaptive_decision: Option<&crate::adaptive_mechanics::AdaptiveMechanicsDecision>,
    ) -> Option<(PaperMirrorRecord, Option<PaperTradeRecord>)> {
        self.process_event_internal(event, decision, strategy_version, adaptive_decision, true)
    }

    fn process_event_internal(
        &mut self,
        event: &MarketEvent,
        decision: &Signal,
        strategy_version: &str,
        adaptive_decision: Option<&crate::adaptive_mechanics::AdaptiveMechanicsDecision>,
        require_poke_decision: bool,
    ) -> Option<(PaperMirrorRecord, Option<PaperTradeRecord>)> {
        if !self.is_active() { return None; }
        let key = format!("{}::{}", event.venue, event.symbol);
        let account = self.accounts.get_mut(&key)?;
        if event.event_id.trim().is_empty() || event.ts_ms <= 0 {
            return None;
        }
        let event_key = (event.ts_ms, event.event_id.as_str());
        if account.last_event_ts_ms.zip(account.last_event_id.as_deref())
            .is_some_and(|previous| event_key <= previous)
        {
            return None;
        }
        account.last_event_ts_ms = Some(event.ts_ms);
        account.last_event_id = Some(event.event_id.clone());
        let cycle_id = self.cycle_id.as_deref().unwrap_or("unknown");
        let mut poke_signal = decision.clone();
        if require_poke_decision {
            // Poke is fail-closed: a missing/invalid Poke-owned adaptive decision
            // cannot fall back to the shared Live signal.
            poke_signal.action = adaptive_decision.map(|value| value.action.as_str())
                .filter(|action| matches!(*action, "buy" | "sell"))
                .unwrap_or("neutral").to_owned();
            if let Some(adaptive) = adaptive_decision {
                poke_signal.rationale = adaptive.reason.clone();
                poke_signal.score = adaptive.score;
            } else {
                poke_signal.rationale = "Poke-owned adaptive decision unavailable; execution held neutral".to_owned();
            }
        }
        Some(account.process(event, &poke_signal, cycle_id, strategy_version, adaptive_decision))
    }
    pub fn snapshot(&self) -> PaperSessionSnapshot {
        let accounts = self.accounts.values().map(|account| {
            let equity = account.equity();
            PaperAccountSnapshot {
                symbol: account.config.symbol.clone(), venue: account.config.venue.clone(),
                quote_currency: account.config.quote_currency.to_uppercase(),
                contract_multiplier: account.config.contract_multiplier, quantity_step: account.config.quantity_step,
                initial_cash: account.config.initial_cash, cash: account.cash, equity,
                net_pnl: equity - account.config.initial_cash, realized_pnl: account.realized_pnl,
                unrealized_pnl: account.unrealized_pnl(), fees_paid: account.fees_paid, max_drawdown_pct: account.max_drawdown_pct,
                events: account.events, decisions: account.decisions, buy_signals: account.buy_signals,
                sell_signals: account.sell_signals, wait_signals: account.wait_signals,
                entries: account.entries, exits: account.exits, wins: account.wins, losses: account.losses,
                win_rate_pct: if account.exits > 0 { account.wins as f64 / account.exits as f64 * 100.0 } else { 0.0 },
                net_winning_pnl: account.net_winning_pnl, net_losing_pnl: account.net_losing_pnl,
                profit_factor: if account.net_losing_pnl > 0.0 { Some(account.net_winning_pnl / account.net_losing_pnl) } else { None },
                skipped_entries: account.skipped_entries,
                has_open_position: account.position.is_some(),
                open_position: account.position.as_ref().map(|position| PaperOpenPositionSnapshot {
                    entry_ts_ms: position.entry_ts_ms, entry_event_id: position.entry_event_id.clone(), strategy_version: position.strategy_version.clone(),
                    quantity: position.quantity, contract_multiplier: account.config.contract_multiplier, entry_price: position.entry_price,
                    entry_fee: position.entry_fee, stop_loss_price: position.stop_loss_price, take_profit_price: position.take_profit_price,
                    trailing_stop_price: position.trailing_stop_price, unrealized_pnl: account.unrealized_pnl(),
                }),
                pending_action: account.pending.as_ref().map(|pending| pending.action.clone()),
                adaptive_edge_status: account.adaptive_edge.as_ref().map(|edge| edge.lifecycle_status.clone()),
                latest_adaptive_decision: account.latest_adaptive_summary.clone(),
                latest_order: account.latest_order.clone(),
            }
        }).collect();
        PaperSessionSnapshot {
            cycle_id: self.cycle_id.clone(), active: self.is_active(), paused: self.is_paused(), accounts,
            live_execution_enabled: false,
            note: "Isolated quote-currency paper ledgers; marketable fills use observed bid/ask plus configured slippage and fees. No broker orders are sent.",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use qoin_vector_engine::{Decision, DecisionDiagnostics};
    fn config() -> PaperAccountConfig {
        PaperAccountConfig { symbol: "BTCUSDT".into(), venue: "venue-a".into(), quote_currency: "USDT".into(),
            initial_cash: 20_000.0, notional_per_trade: 2_000.0, contract_multiplier: 1.0, quantity_step: 0.000001, reinvest_profits: true, fee_bps: 10.0, slippage_bps: 5.0,
            stop_loss_bps: None, take_profit_bps: None, trailing_stop_bps: None }
    }
    fn event(ts_ms: i64, bid: Option<f64>, ask: Option<f64>) -> MarketEvent {
        MarketEvent { event_id: format!("e{ts_ms}"), venue: "venue-a".into(), symbol: "BTCUSDT".into(),
            event_type: "book".into(), ts_ms, price: None, size: None, side: None, bid, ask,
            bid_size: None, ask_size: None, funding_rate: None, open_interest: None, liquidation_side: None }
    }
    fn decision(action: &'static str) -> Signal {
        let decision = match action {
            "buy" => Decision::Buy,
            "sell" => Decision::Sell,
            _ => Decision::Wait,
        };
        Signal {
            decision,
            action: action.to_owned(),
            score: 1.0,
            alignment: 1.0,
            angle_radians: 0.1,
            angle_degrees: 5.7295779513,
            active_force_count: 7,
            strategy_version: "test-v1".into(),
            config_fingerprint: "0000000000000001".into(),
            reject_reason: None,
            rationale: "paper-session test signal".into(),
            feature_names: vec![],
            raw_inputs: BTreeMap::new(),
            features: BTreeMap::new(),
            attention: vec![],
            attend: vec![],
            pulse: [0.0, 0.0],
            attended_features: vec![],
            feature_trace: vec![],
            decision_vector: [0.8, 0.1],
            magnitude: 0.8,
            interaction_contribution: 0.0,
            diagnostics: DecisionDiagnostics {
                spread_present: true,
                spread_within_limit: true,
                spread_fresh: true,
                alignment_passed: true,
                magnitude_passed: true,
                angle_passed: true,
                active_force_count: 7,
                spread_limit_bps: 20.0,
                signal_threshold: 0.1,
                alignment_threshold: 0.1,
                angle_limit_radians: 0.5,
            },
        }
    }
    #[test]
    fn poke_worker_identity_isolated_by_owner_and_session_and_survives_restore() {
        let first = PaperSession::start("cycle-owner-a".into(), &[config()]).unwrap();
        let second = PaperSession::start("cycle-owner-b".into(), &[config()]).unwrap();
        let first_key = first.instrument_worker_keys("owner-a").pop().unwrap();
        let second_key = second.instrument_worker_keys("owner-b").pop().unwrap();
        assert_eq!(first_key.owner, "owner-a");
        assert_eq!(first_key.broker, "venue-a");
        assert_eq!(first_key.instrument, "BTCUSDT");
        assert_eq!(first_key.account, "poke:cycle-owner-a");
        assert_ne!(first_key, second_key);
        let restored: PaperSession = serde_json::from_slice(
            &serde_json::to_vec(&first).unwrap(),
        ).unwrap();
        assert_eq!(restored.instrument_worker_keys("owner-a"), vec![first_key]);
    }

    #[test]
    fn paused_poke_session_does_not_expose_runnable_worker_keys() {
        let mut session = PaperSession::start("cycle-pause-workers".into(), &[config()]).unwrap();
        assert_eq!(session.instrument_worker_keys("owner").len(), 1);
        session.pause();
        assert!(session.instrument_worker_keys("owner").is_empty());
        session.resume();
        assert_eq!(session.instrument_worker_keys("owner").len(), 1);
    }

    #[test]
    fn poke_worker_identity_is_virtual_and_never_uses_a_real_broker_account() {
        let session = PaperSession::start("cycle-virtual".into(), &[config()]).unwrap();
        let key = session.instrument_worker_keys("owner").pop().unwrap();
        assert!(key.account.starts_with("poke:"));
        assert_ne!(key.account, "venue-a");
        assert_eq!(key.owner, "owner");
    }

    #[test]
    fn forward_price_and_adaptive_state_are_isolated_per_owner_and_instrument() {
        let mut eth = config();
        eth.symbol = "ETHUSDT".into();
        let mut owner_a = PaperSession::start("cycle-owner-a".into(), &[config(), eth]).unwrap();
        let owner_b = PaperSession::start("cycle-owner-b".into(), &[config()]).unwrap();
        owner_a.accounts.get_mut("venue-a::BTCUSDT").unwrap().last_adaptive_price = Some((10, 100.0));
        assert_eq!(owner_a.accounts.get("venue-a::ETHUSDT").unwrap().last_adaptive_price, None);
        assert_eq!(owner_b.accounts.get("venue-a::BTCUSDT").unwrap().last_adaptive_price, None);
        let restored: PaperSession = serde_json::from_slice(
            &serde_json::to_vec(&owner_a).unwrap(),
        ).unwrap();
        assert_eq!(restored.accounts.get("venue-a::BTCUSDT").unwrap().last_adaptive_price, Some((10, 100.0)));
        assert_eq!(restored.accounts.get("venue-a::ETHUSDT").unwrap().last_adaptive_price, None);
    }

    #[test]
    fn production_poke_path_holds_neutral_without_its_own_adaptive_decision() {
        let mut session = PaperSession::start("cycle-poke-fail-closed".into(), &[config()]).unwrap();
        let (record, trade) = session.process_event_with_adaptive_decision(
            &event(1, Some(99.9), Some(100.1)),
            &decision("buy"),
            "test-v1",
            None,
        ).unwrap();
        assert_eq!(record.action, "neutral");
        assert_eq!(record.execution, "no_action");
        assert!(!session.snapshot().live_execution_enabled);
        assert!(trade.is_none());
        assert!(!session.snapshot().accounts[0].has_open_position);
    }

    #[test]
    fn stop_loss_closes_only_on_a_later_observed_bid() {
        let mut cfg = config();
        cfg.stop_loss_bps = Some(100.0);
        let mut session = PaperSession::start("cycle-stop-loss".into(), &[cfg]).unwrap();
        session.process_event(&event(1, Some(100.0), Some(100.1)), &decision("buy"), "v1").unwrap();
        let (_, trade) = session.process_event(&event(2, Some(98.9), Some(99.0)), &decision("wait"), "v1").unwrap();
        assert_eq!(trade.unwrap().exit_reason, "stop_loss");
        assert!(!session.snapshot().accounts[0].has_open_position);
    }

    #[test]
    fn take_profit_closes_only_on_an_observed_market_quote() {
        let mut cfg = config();
        cfg.take_profit_bps = Some(100.0);
        let mut session = PaperSession::start("cycle-take-profit".into(), &[cfg]).unwrap();
        session.process_event(&event(1, Some(100.0), Some(100.1)), &decision("buy"), "v1").unwrap();
        let (_, trade) = session.process_event(&event(2, Some(101.2), Some(101.3)), &decision("wait"), "v1").unwrap();
        assert_eq!(trade.unwrap().exit_reason, "take_profit");
        assert!(!session.snapshot().accounts[0].has_open_position);
    }

    #[test]
    fn trailing_stop_only_moves_up_and_exits_on_a_later_observed_bid() {
        let mut cfg = config();
        cfg.trailing_stop_bps = Some(100.0);
        let mut session = PaperSession::start("cycle-trailing-stop".into(), &[cfg]).unwrap();
        session.process_event(&event(1, Some(100.0), Some(100.1)), &decision("buy"), "v1").unwrap();
        session.process_event(&event(2, Some(102.0), Some(102.1)), &decision("wait"), "v1").unwrap();
        let (_, trade) = session.process_event(&event(3, Some(100.9), Some(101.0)), &decision("wait"), "v1").unwrap();
        assert_eq!(trade.unwrap().exit_reason, "trailing_stop");
        assert!(!session.snapshot().accounts[0].has_open_position);
    }

    #[test]
    fn pause_blocks_event_processing_and_resume_reopens_the_same_ledger() {
        let mut session = PaperSession::start("cycle-pause".into(), &[config()]).unwrap();
        let before = session.snapshot().accounts[0].events;
        session.pause();
        assert!(session.is_paused());
        assert!(!session.is_active());
        let encoded = serde_json::to_vec(&session).unwrap();
        let mut restored: PaperSession = serde_json::from_slice(&encoded).unwrap();
        assert!(restored.is_paused());
        assert!(restored.process_event(&event(1, Some(100.0), Some(100.1)), &decision("buy"), "v1").is_none());
        assert_eq!(restored.snapshot().accounts[0].events, before);
        restored.resume();
        assert!(restored.is_active());
        assert!(!restored.is_paused());
        assert!(restored.process_event(&event(2, Some(100.0), Some(100.1)), &decision("buy"), "v1").is_some());
    }

    #[test]
    fn paper_account_fills_only_on_observed_two_sided_quote_and_closes_on_sell() {
        let mut session = PaperSession::start("cycle-1".into(), &[config()]).unwrap();
        let (entry, trade) = session.process_event(&event(1000, Some(99.9), Some(100.1)), &decision("buy"), "test-v1").unwrap();
        assert_eq!(entry.execution, "entered_long");
        assert_eq!(entry.order.as_ref().unwrap().status, "filled");
        assert!(entry.order.as_ref().unwrap().filled_quantity.unwrap() > 0.0);
        assert!(trade.is_none());
        let (exit, trade) = session.process_event(&event(2000, Some(101.0), Some(101.2)), &decision("sell"), "test-v1").unwrap();
        assert_eq!(exit.execution, "exited_long");
        assert_eq!(exit.order.as_ref().unwrap().status, "filled");
        assert!(exit.order.as_ref().unwrap().average_fill_price.unwrap() > 0.0);
        assert!(trade.unwrap().net_pnl.is_finite());
        let snapshot = session.snapshot();
        assert_eq!(snapshot.accounts[0].entries, 1);
        assert_eq!(snapshot.accounts[0].exits, 1);
        assert!(!snapshot.accounts[0].has_open_position);
    }
    #[test]
    fn simulated_order_records_insufficient_cash_rejection() {
        let mut session = PaperSession::start("cycle-rejected-order".into(), &[config()]).unwrap();
        session.accounts.get_mut("venue-a::BTCUSDT").unwrap().cash = 0.0;
        let (record, trade) = session.process_event(
            &event(1_000, Some(99.9), Some(100.1)), &decision("buy"), "v1",
        ).unwrap();
        assert_eq!(record.execution, "skipped_insufficient_cash");
        let order = record.order.unwrap();
        assert_eq!(order.status, "rejected");
        assert!(order.reject_reason.is_some());
        assert!(trade.is_none());
        assert!(!session.snapshot().accounts[0].has_open_position);
    }

    #[test]
    fn simulated_orders_partially_fill_against_observed_quote_depth() {
        let mut session = PaperSession::start("cycle-depth-fills".into(), &[config()]).unwrap();
        let mut entry = event(1_000, Some(99.9), Some(100.1));
        entry.ask_size = Some(0.01);
        let (first, _) = session.process_event(&entry, &decision("buy"), "v1").unwrap();
        assert_eq!(first.order.as_ref().unwrap().status, "partially_filled");
        assert!((first.order.as_ref().unwrap().filled_quantity.unwrap() - 0.01).abs() < 1e-9);
        assert!(first.order.as_ref().unwrap().remaining_quantity.unwrap() > 0.0);
        assert!((session.snapshot().accounts[0].open_position.as_ref().unwrap().quantity - 0.01).abs() < 1e-9);

        let mut next = event(2_000, Some(99.9), Some(100.1));
        next.ask_size = Some(0.02);
        let (second, _) = session.process_event(&next, &decision("wait"), "v1").unwrap();
        assert_eq!(second.order.as_ref().unwrap().status, "partially_filled");
        assert!((session.snapshot().accounts[0].open_position.as_ref().unwrap().quantity - 0.03).abs() < 1e-9);

        let mut exit = event(3_000, Some(101.0), Some(101.1));
        exit.bid_size = Some(0.005);
        let (partial_exit, trade) = session.process_event(&exit, &decision("sell"), "v1").unwrap();
        assert_eq!(partial_exit.order.as_ref().unwrap().status, "partially_filled");
        assert_eq!(trade.unwrap().exit_reason, "partial_exit");
        assert!((session.snapshot().accounts[0].open_position.as_ref().unwrap().quantity - 0.025).abs() < 1e-9);

        let mut next_exit = event(4_000, Some(101.0), Some(101.1));
        next_exit.bid_size = Some(0.01);
        let (continued_exit, _) = session.process_event(&next_exit, &decision("wait"), "v1").unwrap();
        assert_eq!(continued_exit.order.as_ref().unwrap().status, "partially_filled");
        assert!((session.snapshot().accounts[0].open_position.as_ref().unwrap().quantity - 0.015).abs() < 1e-9);
    }

    #[test]
    fn partial_fill_and_remaining_order_survive_restart() {
        let mut session = PaperSession::start("cycle-partial-restart".into(), &[config()]).unwrap();
        let mut first_event = event(1_000, Some(99.9), Some(100.1));
        first_event.ask_size = Some(0.01);
        let (first, _) = session.process_event(&first_event, &decision("buy"), "v1").unwrap();
        assert_eq!(first.order.as_ref().unwrap().status, "partially_filled");

        let mut restored: PaperSession = serde_json::from_slice(
            &serde_json::to_vec(&session).unwrap(),
        ).unwrap();
        let mut next_event = event(2_000, Some(99.9), Some(100.1));
        next_event.ask_size = Some(0.02);
        let (continued, _) = restored.process_event(&next_event, &decision("wait"), "v1").unwrap();
        assert_eq!(continued.order.as_ref().unwrap().status, "partially_filled");
        assert!((restored.snapshot().accounts[0].open_position.as_ref().unwrap().quantity - 0.03).abs() < 1e-9);
        assert!(continued.order.as_ref().unwrap().remaining_quantity.unwrap() > 0.0);
    }

    #[test]
    fn pending_simulated_order_is_durable_and_opposite_signal_cancels_it() {
        let mut session = PaperSession::start("cycle-order-state".into(), &[config()]).unwrap();
        let (queued, _) = session.process_event(
            &event(10, None, None), &decision("buy"), "v1",
        ).unwrap();
        assert_eq!(queued.order.as_ref().unwrap().status, "pending_market_data");
        assert!(queued.order.as_ref().unwrap().filled_quantity.is_none());

        let (cancelled, _) = session.process_event(
            &event(20, None, None), &decision("sell"), "v1",
        ).unwrap();
        assert_eq!(cancelled.execution, "cancelled_pending_buy");
        assert_eq!(cancelled.order.as_ref().unwrap().status, "cancelled");
        let restored: PaperSession = serde_json::from_slice(
            &serde_json::to_vec(&session).unwrap(),
        ).unwrap();
        let latest = restored.snapshot().accounts[0].latest_order.clone().unwrap();
        assert_eq!(latest.status, "cancelled");
        assert_eq!(latest.side, "buy");
    }

    #[test]
    fn duplicate_and_out_of_order_events_cannot_execute_twice() {
        let mut session = PaperSession::start("cycle-idempotent".into(), &[config()]).unwrap();
        let first = event(1_000, Some(99.9), Some(100.1));
        let (entry, _) = session.process_event(&first, &decision("buy"), "test-v1").unwrap();
        assert_eq!(entry.execution, "entered_long");

        // A broker/feed retry of the same event must not increment counters
        // or create another fill after the session state has been persisted.
        assert!(session.process_event(&first, &decision("buy"), "test-v1").is_none());

        // A late event older than the last accepted source key is also ignored.
        let stale = event(900, Some(98.9), Some(99.1));
        assert!(session.process_event(&stale, &decision("sell"), "test-v1").is_none());

        let snapshot = session.snapshot();
        assert_eq!(snapshot.accounts[0].events, 1);
        assert_eq!(snapshot.accounts[0].entries, 1);
        assert_eq!(snapshot.accounts[0].exits, 0);
        assert!(snapshot.accounts[0].has_open_position);
    }

    #[test]
    fn persisted_event_watermark_survives_session_serialization() {
        let mut session = PaperSession::start("cycle-recovery".into(), &[config()]).unwrap();
        let first = event(1_000, Some(99.9), Some(100.1));
        session.process_event(&first, &decision("buy"), "test-v1").unwrap();

        let encoded = serde_json::to_vec(&session).unwrap();
        let mut restored: PaperSession = serde_json::from_slice(&encoded).unwrap();
        assert!(restored.process_event(&first, &decision("buy"), "test-v1").is_none());
        assert_eq!(restored.snapshot().accounts[0].events, 1);
        assert_eq!(restored.snapshot().accounts[0].entries, 1);
    }

    #[test]
    fn no_quote_queues_signal_and_next_valid_quote_fills() {
        let mut session = PaperSession::start("cycle-1".into(), &[config()]).unwrap();
        let (queued, _) = session.process_event(&event(1000, None, None), &decision("buy"), "test-v1").unwrap();
        assert_eq!(queued.execution, "queued_buy_waiting_for_quote");
        let (filled, _) = session.process_event(&event(2000, Some(99.9), Some(100.1)), &decision("wait"), "test-v1").unwrap();
        assert_eq!(filled.execution, "filled_pending_buy");
    }
    #[test]
    fn applies_contract_multiplier_and_rounds_to_venue_quantity_step() {
        let mut instrument = config();
        instrument.contract_multiplier = 10.0;
        instrument.quantity_step = 0.5;
        let mut session = PaperSession::start("cycle-multiplier".into(), &[instrument]).unwrap();
        session.process_event(&event(1_000, Some(99.9), Some(100.1)), &decision("buy"), "test-v1").unwrap();
        let (_, trade) = session.process_event(&event(2_000, Some(101.0), Some(101.2)), &decision("sell"), "test-v1").unwrap();
        let trade = trade.unwrap();
        assert_eq!(trade.quantity, 1.5);
        assert_eq!(trade.contract_multiplier, 10.0);
        assert!((trade.gross_pnl - 11.99175).abs() < 1e-8);
        let snapshot = session.snapshot();
        assert!((snapshot.accounts[0].cash - (20_000.0 + trade.net_pnl)).abs() < 1e-8);
        assert_eq!(snapshot.accounts[0].wins, 1);
        assert_eq!(snapshot.accounts[0].losses, 0);
        assert!((snapshot.accounts[0].win_rate_pct - 100.0).abs() < 1e-8);
    }

    #[test]
    fn paused_session_preserves_open_positions_for_same_cycle_resume() {
        let mut session = PaperSession::start("cycle-resume".into(), &[config()]).unwrap();
        session.process_event(&event(1_000, Some(99.9), Some(100.1)), &decision("buy"), "test-v1").unwrap();
        assert!(session.has_unsettled_state());
        session.stop();
        assert!(!session.is_active());
        assert_eq!(session.cycle_id(), Some("cycle-resume"));
        session.resume();
        assert!(session.is_active());
        assert!(session.snapshot().accounts[0].has_open_position);
        session.process_event(&event(2_000, Some(101.0), Some(101.2)), &decision("sell"), "test-v1").unwrap();
        assert!(!session.has_unsettled_state());
    }

    #[test]
    fn rejects_duplicate_and_overallocated_accounts() {
        assert!(PaperSession::start("cycle".into(), &[config(), config()]).is_err());
        let mut invalid = config(); invalid.notional_per_trade = 20_001.0;
        assert!(PaperSession::start("cycle".into(), &[invalid]).is_err());
    }
}
)
            || self.venue.chars().any(|value| value == '.' || value == '
        if !self.initial_cash.is_finite() || self.initial_cash <= 0.0 {
            return Err(format!("{} initial_cash must be positive", self.symbol));
        }
        if !self.notional_per_trade.is_finite() || self.notional_per_trade <= 0.0 || self.notional_per_trade > self.initial_cash {
            return Err(format!("{} notional_per_trade must be positive and no greater than initial_cash", self.symbol));
        }
        if !self.contract_multiplier.is_finite() || self.contract_multiplier <= 0.0
            || !self.quantity_step.is_finite() || self.quantity_step <= 0.0 {
            return Err(format!("{} contract_multiplier and quantity_step must be finite and positive", self.symbol));
        }
        if !self.fee_bps.is_finite() || !(0.0..=100.0).contains(&self.fee_bps)
            || !self.slippage_bps.is_finite() || !(0.0..=100.0).contains(&self.slippage_bps) {
            return Err(format!("{} fee and slippage must be between 0 and 100 bps", self.symbol));
        }
        for (name, value) in [("stop_loss_bps", self.stop_loss_bps), ("take_profit_bps", self.take_profit_bps), ("trailing_stop_bps", self.trailing_stop_bps)] {
            if value.is_some_and(|bps| !bps.is_finite() || bps <= 0.0 || bps > 10_000.0) {
                return Err(format!("{} {} must be greater than 0 and at most 10000 bps", self.symbol, name));
            }
        }
        Ok(())
    }
    fn key(&self) -> String { format!("{}::{}", self.venue, self.symbol) }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
struct OpenPosition {
    entry_ts_ms: i64,
    entry_event_id: String,
    strategy_version: String,
    quantity: f64,
    entry_price: f64,
    entry_fee: f64,
    #[serde(default)]
    stop_loss_price: Option<f64>,
    #[serde(default)]
    take_profit_price: Option<f64>,
    #[serde(default)]
    trailing_stop_price: Option<f64>,
    #[serde(default)]
    highest_bid: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PendingAction {
    action: String,
    signal_ts_ms: i64,
    #[serde(default)]
    remaining_quantity: Option<f64>,
}

/// Persisted simulated-order state. This ledger is independent of the Live
/// execution lifecycle and can never be dispatched to a broker adapter.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PaperOrderLifecycle {
    pub order_id: String,
    pub side: String,
    pub status: String,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
    pub requested_quantity: Option<f64>,
    pub filled_quantity: Option<f64>,
    pub remaining_quantity: Option<f64>,
    pub average_fill_price: Option<f64>,
    pub fees_paid: f64,
    pub reject_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PaperAccount {
    config: PaperAccountConfig,
    cash: f64,
    realized_pnl: f64,
    fees_paid: f64,
    position: Option<OpenPosition>,
    pending: Option<PendingAction>,
    #[serde(default)]
    latest_order: Option<PaperOrderLifecycle>,
    #[serde(default)]
    order_history: Vec<PaperOrderLifecycle>,
    events: u64,
    decisions: u64,
    buy_signals: u64,
    sell_signals: u64,
    wait_signals: u64,
    entries: u64,
    exits: u64,
    #[serde(default)]
    wins: u64,
    #[serde(default)]
    losses: u64,
    #[serde(default)]
    net_winning_pnl: f64,
    #[serde(default)]
    net_losing_pnl: f64,
    skipped_entries: u64,
    peak_equity: f64,
    max_drawdown_pct: f64,
    last_bid: Option<f64>,
    /// Last accepted source event key. Persisted with the paper account so
    /// redelivered or out-of-order events cannot execute twice after recovery.
    #[serde(default)]
    last_event_ts_ms: Option<i64>,
    #[serde(default)]
    last_event_id: Option<String>,
    /// Poke owns a distinct adaptive learner for this owner-scoped instrument account.
    #[serde(default)]
    adaptive_schema: Option<crate::adaptive_mechanics::AdaptiveVariableSchema>,
    #[serde(default)]
    adaptive_learner: Option<crate::adaptive_mechanics::AdaptiveRelationshipState>,
    #[serde(default)]
    adaptive_edge: Option<crate::edge_lifecycle::EdgeLifecycleState>,
    #[serde(default)]
    adaptive_edge_history: Vec<crate::edge_lifecycle::EdgeLifecycleState>,
    #[serde(default)]
    latest_adaptive_decision: Option<crate::adaptive_mechanics::AdaptiveMechanicsDecision>,
    #[serde(default)]
    latest_adaptive_decision_ts_ms: Option<i64>,
    #[serde(default)]
    last_adaptive_tick_event_time_ms: Option<i64>,
    #[serde(default)]
    last_adaptive_price: Option<(i64, f64)>,
}

impl PaperAccount {
    fn new(config: PaperAccountConfig) -> Self {
        Self {
            cash: config.initial_cash, peak_equity: config.initial_cash, config,
            realized_pnl: 0.0, fees_paid: 0.0, position: None, pending: None,
            latest_order: None, order_history: Vec::new(),
            events: 0, decisions: 0, buy_signals: 0, sell_signals: 0, wait_signals: 0,
            entries: 0, exits: 0, wins: 0, losses: 0, net_winning_pnl: 0.0, net_losing_pnl: 0.0,
            skipped_entries: 0, max_drawdown_pct: 0.0, last_bid: None,
            last_event_ts_ms: None, last_event_id: None,
            adaptive_schema: None, adaptive_learner: None, adaptive_edge: None,
            adaptive_edge_history: Vec::new(), latest_adaptive_decision: None,
            latest_adaptive_decision_ts_ms: None, last_adaptive_tick_event_time_ms: None,
            last_adaptive_price: None,
        }
    }
    fn unrealized_pnl(&self) -> f64 {
        self.position.as_ref().map(|position| {
            let bid = self.last_bid.unwrap_or(position.entry_price);
            let exit_price = bid * (1.0 - self.config.slippage_bps / 10_000.0);
            let exit_fee = position.quantity * exit_price * self.config.contract_multiplier * self.config.fee_bps / 10_000.0;
            position.quantity * (exit_price - position.entry_price) * self.config.contract_multiplier - position.entry_fee - exit_fee
        }).unwrap_or(0.0)
    }
    fn equity(&self) -> f64 {
        let marked = self.position.as_ref().map(|p| {
            let bid = self.last_bid.unwrap_or(p.entry_price);
            let exit = bid * (1.0 - self.config.slippage_bps / 10_000.0);
            let fee = p.quantity * exit * self.config.contract_multiplier * self.config.fee_bps / 10_000.0;
            p.quantity * exit * self.config.contract_multiplier - fee
        }).unwrap_or(0.0);
        self.cash + marked
    }
    fn observe_adaptive_tick(
        &mut self,
        event: &MarketEvent,
        schema: &crate::adaptive_mechanics::AdaptiveVariableSchema,
        tick: &crate::adaptive_mechanics::AdaptiveTickSnapshot,
        config: &crate::adaptive_mechanics::AdaptiveMechanicsConfig,
    ) -> Result<Option<crate::adaptive_mechanics::AdaptiveMechanicsDecision>, String> {
        if event.symbol != self.config.symbol || event.venue != self.config.venue
            || tick.instrument_id != schema.instrument_id || tick.venue_id != schema.venue_id
        {
            return Ok(None);
        }
        if self.last_adaptive_tick_event_time_ms.is_some_and(|last| tick.event_time_ms <= last) {
            return Ok(None);
        }
        let schema_changed = self.adaptive_schema.as_ref()
            .is_some_and(|previous| previous.schema_fingerprint != schema.schema_fingerprint);
        if self.adaptive_learner.is_none() || schema_changed {
            let learner = match (self.adaptive_schema.as_ref(), self.adaptive_learner.as_ref()) {
                (Some(previous_schema), Some(previous_learner)) if schema_changed => {
                    previous_learner.migrate_to_schema(previous_schema, schema)
                        .map_err(|error| format!("Poke learner schema migration failed: {error}"))?
                }
                _ => crate::adaptive_mechanics::AdaptiveRelationshipState::new(schema)
                    .map_err(|error| format!("Poke learner initialization failed: {error}"))?,
            };
            self.adaptive_schema = Some(schema.clone());
            self.adaptive_learner = Some(learner);
        }
        let price = event.price.or_else(|| match (event.bid, event.ask) {
            (Some(bid), Some(ask)) if bid.is_finite() && ask.is_finite() && bid > 0.0 && ask >= bid =>
                Some((bid + ask) / 2.0),
            _ => None,
        }).filter(|value| value.is_finite() && *value > 0.0);
        let learner = self.adaptive_learner.as_mut()
            .ok_or_else(|| "Poke learner state is unavailable".to_owned())?;
        if let Some((previous_at, previous_price)) = self.last_adaptive_price {
            if let Some((label_price, label_available_at_ms)) =
                crate::adaptive_mechanics::causal_forward_price_observation(
                    event.price, event.ts_ms, Some(previous_price), Some(previous_at), 30_000,
                )
            {
                learner.mature_directional_outcomes(schema, label_available_at_ms, label_price)
                    .map_err(|error| format!("Poke forward outcome maturation failed: {error}"))?;
            }
        }
        let mut decision = crate::adaptive_mechanics::evaluate_adaptive_tick_snapshot(
            schema, learner, tick, config,
        ).map_err(|error| format!("Poke adaptive tick evaluation failed: {error}"))?;
        let window_view = crate::adaptive_mechanics::AdaptiveWindowSnapshot {
            instrument_id: tick.instrument_id.clone(),
            venue_id: tick.venue_id.clone(),
            window_start_ms: tick.event_time_ms.saturating_sub(crate::adaptive_mechanics::ADAPTIVE_WINDOW_DURATION_MS),
            event_time_cutoff_ms: tick.event_time_ms,
            variables: tick.variables.clone(),
            spread_bps: tick.spread_bps,
            spread_age_ms: tick.spread_age_ms,
        };
        let previous_edge = self.adaptive_edge.clone();
        let edge = crate::edge_lifecycle::advance_edge_with_calibration(
            previous_edge.clone(), &window_view, &decision, config.minimum_coverage,
            &learner.temporal_calibration,
        ).map_err(|error| format!("Poke edge lifecycle update failed: {error}"))?;
        let eligible = decision.evidence_readiness.ready
            && decision.temporal.decision_eligible
            && decision.action != "neutral"
            && edge.lifecycle_status == "VALIDATED"
            && edge.decision_eligible_at_ms.is_some_and(|at| at <= tick.event_time_ms);
        if !eligible {
            decision.action = "neutral".to_owned();
            decision.reason = format!(
                "Poke edge is not independently eligible: evidence_ready={}, temporal_eligible={}, edge_status={}",
                decision.evidence_readiness.ready, decision.temporal.decision_eligible, edge.lifecycle_status,
            );
        } else if let Some(reference_price) = price {
            let horizon_ms = crate::adaptive_mechanics::ADAPTIVE_WINDOW_DURATION_MS
                .saturating_mul(decision.temporal.decision_horizon_windows.clamp(1, 288) as i64);
            learner.record_directional_decision(
                schema, &window_view, &decision, &edge.edge_id, reference_price, horizon_ms,
            ).map_err(|error| format!("Poke forward decision queue rejected: {error}"))?;
        }
        if edge.lifecycle_status == "EXPIRED" || edge.lifecycle_status == "INVALIDATED" {
            let was_terminal = previous_edge.as_ref().is_some_and(|previous|
                previous.lifecycle_status == "EXPIRED" || previous.lifecycle_status == "INVALIDATED"
            );
            if !was_terminal {
                learner.record_completed_edge(
                    edge.first_detectable_at_ms, edge.first_mature_at_ms, edge.peak_strength_at_ms,
                    tick.event_time_ms, edge.maximum_strength, edge.decay_progression,
                    edge.decision_eligible_at_ms, edge.first_deterioration_at_ms, &[],
                ).map_err(|error| format!("Poke timing calibration update failed: {error}"))?;
            }
        }
        learner.observe_tick(schema, tick)
            .map_err(|error| format!("Poke relationship observation rejected: {error}"))?;
        self.adaptive_edge = Some(edge.clone());
        self.adaptive_edge_history.push(edge);
        if self.adaptive_edge_history.len() > 128 { self.adaptive_edge_history.remove(0); }
        self.latest_adaptive_decision = Some(decision.clone());
        self.latest_adaptive_decision_ts_ms = Some(tick.event_time_ms);
        self.last_adaptive_tick_event_time_ms = Some(tick.event_time_ms);
        if let Some(price) = price { self.last_adaptive_price = Some((event.ts_ms, price)); }
        Ok(Some(decision))
    }

    fn process(&mut self, event: &MarketEvent, decision: &Signal, cycle_id: &str, strategy_version: &str, adaptive_decision: Option<&crate::adaptive_mechanics::AdaptiveMechanicsDecision>) -> (PaperMirrorRecord, Option<PaperTradeRecord>) {
        self.events = self.events.saturating_add(1);
        self.decisions = self.decisions.saturating_add(1);
        match decision.action.as_str() { "buy" => self.buy_signals += 1, "sell" => self.sell_signals += 1, _ => self.wait_signals += 1 }
        let quote = match (event.bid, event.ask) {
            (Some(bid), Some(ask)) if bid.is_finite() && ask.is_finite() && bid > 0.0 && ask >= bid => {
                self.last_bid = Some(bid); Some((bid, ask))
            }
            _ => None,
        };
        let mut execution = "no_action".to_owned();
        let mut trade = None;
        let mut exit_reason: Option<&str> = None;
        let mut action_to_execute: Option<PendingAction> = None;
        let mut order_context: Option<(String, i64, String)> = None;
        let mut order_requested_quantity: Option<f64> = None;
        let mut order_fill_quantity: Option<f64> = None;
        let mut order_remaining_quantity: Option<f64> = None;
        let mut order_fill_price: Option<f64> = None;
        let mut order_fees = 0.0_f64;
        if let Some((bid, _)) = quote {
            if let Some(position) = self.position.as_mut() {
                let highest_bid = position.highest_bid.unwrap_or(position.entry_price).max(bid);
                position.highest_bid = Some(highest_bid);
                if let Some(trailing_bps) = self.config.trailing_stop_bps {
                    let next_trailing = highest_bid * (1.0 - trailing_bps / 10_000.0);
                    position.trailing_stop_price = Some(position.trailing_stop_price.unwrap_or(next_trailing).max(next_trailing));
                }
                exit_reason = if position.stop_loss_price.is_some_and(|price| bid <= price) { Some("stop_loss") }
                    else if position.take_profit_price.is_some_and(|price| bid >= price) { Some("take_profit") }
                    else if position.trailing_stop_price.is_some_and(|price| bid <= price) { Some("trailing_stop") }
                    else { None };
                if let Some(reason) = exit_reason {
                    let pending_sell = self.pending.take()
                        .filter(|pending| pending.action == "sell");
                    let remaining = pending_sell.as_ref().and_then(|pending| pending.remaining_quantity);
                    let order_signal_ts_ms = pending_sell.as_ref()
                        .map(|pending| pending.signal_ts_ms).unwrap_or(event.ts_ms);
                    self.pending = None;
                    order_context = Some(("sell".to_owned(), order_signal_ts_ms, "filled".to_owned()));
                    action_to_execute = Some(PendingAction {
                        action: "sell".into(), signal_ts_ms: order_signal_ts_ms,
                        remaining_quantity: remaining,
                    });
                    execution = reason.to_owned();
                }
            }
        }
        if action_to_execute.is_none() {
            if let Some(pending) = self.pending.take() {
            let opposite = (pending.action == "buy" && decision.action == "sell")
                || (pending.action == "sell" && decision.action == "buy");
            if opposite {
                execution = format!("cancelled_pending_{}", pending.action);
                order_context = Some((pending.action, pending.signal_ts_ms, "cancelled".to_owned()));
            } else if quote.is_some() {
                order_context = Some((pending.action.clone(), pending.signal_ts_ms, "filled".to_owned()));
                action_to_execute = Some(pending);
            } else {
                self.pending = Some(pending);
            }
            }
        }
        if action_to_execute.is_none() && self.pending.is_none() {
            let eligible = (decision.action == "buy" && self.position.is_none())
                || (decision.action == "sell" && self.position.is_some());
            if eligible {
                if quote.is_some() {
                    order_context = Some((decision.action.to_owned(), event.ts_ms, "filled".to_owned()));
                    action_to_execute = Some(PendingAction {
                    action: decision.action.to_owned(), signal_ts_ms: event.ts_ms,
                    remaining_quantity: None,
                });
                } else {
                    self.pending = Some(PendingAction {
                        action: decision.action.to_owned(), signal_ts_ms: event.ts_ms,
                        remaining_quantity: None,
                    });
                    order_context = Some((decision.action.to_owned(), event.ts_ms, "pending_market_data".to_owned()));
                    execution = format!("queued_{}_waiting_for_quote", decision.action);
                }
            }
        }
        if let (Some(action), Some((bid, ask))) = (action_to_execute, quote) {
            if action.action == "buy" {
                let entry_price = ask * (1.0 + self.config.slippage_bps / 10_000.0);
                let raw_notional = if self.config.reinvest_profits {
                    self.config.notional_per_trade * (self.cash / self.config.initial_cash)
                } else { self.config.notional_per_trade };
                let notional = raw_notional.min(self.cash / (1.0 + self.config.fee_bps / 10_000.0));
                let desired_quantity = action.remaining_quantity.unwrap_or_else(|| {
                    notional / (entry_price * self.config.contract_multiplier)
                });
                let available = match event.ask_size {
                    Some(size) if size.is_finite() && size >= 0.0 => size,
                    Some(_) => 0.0,
                    None => desired_quantity,
                };
                let quantity = (desired_quantity.min(available) / self.config.quantity_step).floor()
                    * self.config.quantity_step;
                let remaining = (desired_quantity - quantity).max(0.0);
                let filled_notional = quantity * entry_price * self.config.contract_multiplier;
                let fee = filled_notional * self.config.fee_bps / 10_000.0;
                let debit = filled_notional + fee;
                order_requested_quantity = Some(desired_quantity);
                order_remaining_quantity = Some(remaining);
                if debit <= self.cash && quantity.is_finite() && quantity > 0.0 {
                    self.cash -= debit; self.fees_paid += fee;
                    self.entries = self.entries.saturating_add(if self.position.is_none() { 1 } else { 0 });
                    if let Some(position) = self.position.as_mut() {
                        let total_quantity = position.quantity + quantity;
                        position.entry_price = ((position.entry_price * position.quantity)
                            + (entry_price * quantity)) / total_quantity;
                        position.quantity = total_quantity;
                        position.entry_fee += fee;
                        position.highest_bid = Some(position.highest_bid.unwrap_or(bid).max(bid));
                        position.stop_loss_price = self.config.stop_loss_bps
                            .map(|bps| position.entry_price * (1.0 - bps / 10_000.0));
                        position.take_profit_price = self.config.take_profit_bps
                            .map(|bps| position.entry_price * (1.0 + bps / 10_000.0));
                    } else {
                        self.position = Some(OpenPosition {
                            entry_ts_ms: event.ts_ms, entry_event_id: event.event_id.clone(),
                            strategy_version: strategy_version.to_owned(), quantity, entry_price,
                            entry_fee: fee,
                            stop_loss_price: self.config.stop_loss_bps.map(|bps| entry_price * (1.0 - bps / 10_000.0)),
                            take_profit_price: self.config.take_profit_bps.map(|bps| entry_price * (1.0 + bps / 10_000.0)),
                            trailing_stop_price: self.config.trailing_stop_bps.map(|bps| bid * (1.0 - bps / 10_000.0)),
                            highest_bid: Some(bid),
                        });
                    }
                    order_fill_quantity = Some(quantity);
                    order_fill_price = Some(entry_price);
                    order_fees = fee;
                    if remaining >= self.config.quantity_step {
                        self.pending = Some(PendingAction {
                            action: "buy".into(), signal_ts_ms: action.signal_ts_ms,
                            remaining_quantity: Some(remaining),
                        });
                        if let Some(context) = order_context.as_mut() { context.2 = "partially_filled".to_owned(); }
                        execution = "partially_filled_buy".into();
                    } else {
                        order_remaining_quantity = Some(0.0);
                        execution = if action.signal_ts_ms == event.ts_ms { "entered_long" } else { "filled_pending_buy" }.into();
                    }
                } else if quantity <= 0.0 && available >= 0.0 {
                    self.pending = Some(action.clone());
                    if let Some(context) = order_context.as_mut() { context.2 = "partially_filled".to_owned(); }
                    execution = "pending_buy_insufficient_depth".into();
                } else {
                    self.skipped_entries += 1;
                    if let Some(context) = order_context.as_mut() { context.2 = "rejected".to_owned(); }
                    execution = "skipped_insufficient_cash".into();
                }
            } else if action.action == "sell" {
                if let Some(mut open) = self.position.take() {
                    let exit_price = bid * (1.0 - self.config.slippage_bps / 10_000.0);
                    let desired_quantity = action.remaining_quantity.unwrap_or(open.quantity).min(open.quantity);
                    let available = match event.bid_size {
                        Some(size) if size.is_finite() && size >= 0.0 => size,
                        Some(_) => 0.0,
                        None => desired_quantity,
                    };
                    let fill_quantity = (desired_quantity.min(available) / self.config.quantity_step).floor()
                        * self.config.quantity_step;
                    let remaining_order_quantity = (desired_quantity - fill_quantity).max(0.0);
                    order_requested_quantity = Some(desired_quantity);
                    order_remaining_quantity = Some(remaining_order_quantity);
                    if fill_quantity > 0.0 {
                        let entry_fee = open.entry_fee * (fill_quantity / open.quantity);
                        let gross = fill_quantity * (exit_price - open.entry_price) * self.config.contract_multiplier;
                        let exit_fee = fill_quantity * exit_price * self.config.contract_multiplier * self.config.fee_bps / 10_000.0;
                        let net = gross - entry_fee - exit_fee;
                        self.cash += fill_quantity * exit_price * self.config.contract_multiplier - exit_fee;
                        self.fees_paid += exit_fee; self.realized_pnl += net;
                        self.exits = self.exits.saturating_add(1);
                        order_fill_quantity = Some(fill_quantity);
                        order_fill_price = Some(exit_price);
                        order_fees = exit_fee;
                        if net > 0.0 { self.wins = self.wins.saturating_add(1); self.net_winning_pnl += net; }
                        else if net < 0.0 { self.losses = self.losses.saturating_add(1); self.net_losing_pnl += -net; }
                        trade = Some(PaperTradeRecord {
                            cycle_id: cycle_id.to_owned(), symbol: self.config.symbol.clone(), venue: self.config.venue.clone(),
                            quote_currency: self.config.quote_currency.to_uppercase(), strategy_version: open.strategy_version.clone(),
                            entry_event_id: open.entry_event_id.clone(), exit_event_id: event.event_id.clone(), entry_ts_ms: open.entry_ts_ms,
                            exit_ts_ms: event.ts_ms, quantity: fill_quantity, contract_multiplier: self.config.contract_multiplier,
                            quantity_step: self.config.quantity_step, fee_bps: self.config.fee_bps, slippage_bps: self.config.slippage_bps,
                            reinvest_profits: self.config.reinvest_profits, entry_price: open.entry_price,
                            exit_price, gross_pnl: gross, fees: entry_fee + exit_fee, net_pnl: net,
                            return_pct: net / (fill_quantity * open.entry_price * self.config.contract_multiplier) * 100.0,
                            exit_reason: if remaining_order_quantity >= self.config.quantity_step {
                                "partial_exit".to_owned()
                            } else { exit_reason.unwrap_or("strategy_sell").to_owned() },
                        });
                        let remaining_position = (open.quantity - fill_quantity).max(0.0);
                        if remaining_position >= self.config.quantity_step {
                            open.quantity = remaining_position;
                            open.entry_fee = (open.entry_fee - entry_fee).max(0.0);
                            self.position = Some(open);
                            if remaining_order_quantity >= self.config.quantity_step {
                                self.pending = Some(PendingAction {
                                    action: "sell".into(), signal_ts_ms: action.signal_ts_ms,
                                    remaining_quantity: Some(remaining_order_quantity),
                                });
                                if let Some(context) = order_context.as_mut() { context.2 = "partially_filled".to_owned(); }
                                execution = "partially_filled_sell".into();
                            } else {
                                execution = "partially_closed_position".into();
                            }
                        } else {
                            order_remaining_quantity = Some(0.0);
                            execution = exit_reason.map(str::to_owned).unwrap_or_else(|| if action.signal_ts_ms == event.ts_ms { "exited_long" } else { "filled_pending_sell" }.into());
                        }
                    } else {
                        self.position = Some(open);
                        self.pending = Some(action.clone());
                        if let Some(context) = order_context.as_mut() { context.2 = "partially_filled".to_owned(); }
                        execution = "pending_sell_insufficient_depth".into();
                    }
                }
            }
        }
        if let Some((side, created_at_ms, mut status)) = order_context {
            if status == "filled" && order_fill_quantity.is_none() {
                status = if execution == "skipped_insufficient_cash" { "rejected" } else { "filled" }.to_owned();
            }
            let order_id = format!("poke:{}:{}:{}:{}", cycle_id, self.config.venue,
                self.config.symbol, created_at_ms);
            let order = PaperOrderLifecycle {
                order_id, side, status: status.clone(), created_at_ms,
                updated_at_ms: event.ts_ms, requested_quantity: order_requested_quantity,
                filled_quantity: order_fill_quantity, remaining_quantity: order_remaining_quantity,
                average_fill_price: order_fill_price, fees_paid: order_fees,
                reject_reason: (status == "rejected").then(|| "insufficient_cash_or_quantity".to_owned()),
            };
            self.latest_order = Some(order.clone());
            self.order_history.push(order);
            if self.order_history.len() > 100 { self.order_history.remove(0); }
        }
        let equity = self.equity();
        self.peak_equity = self.peak_equity.max(equity);
        if self.peak_equity > 0.0 {
            self.max_drawdown_pct = self.max_drawdown_pct.max((self.peak_equity - equity) / self.peak_equity * 100.0);
        }
        let spread_bps = match (event.bid, event.ask) {
            (Some(bid), Some(ask)) if bid + ask > 0.0 => Some((ask - bid) / ((ask + bid) / 2.0) * 10_000.0),
            _ => None,
        };
        let record = PaperMirrorRecord {
            cycle_id: cycle_id.to_owned(), event_id: event.event_id.clone(), venue: event.venue.clone(),
            symbol: event.symbol.clone(), quote_currency: self.config.quote_currency.to_uppercase(),
            contract_multiplier: self.config.contract_multiplier, quantity_step: self.config.quantity_step,
            notional_per_trade: self.config.notional_per_trade, reinvest_profits: self.config.reinvest_profits,
            fee_bps: self.config.fee_bps, slippage_bps: self.config.slippage_bps,
            ts_ms: event.ts_ms, strategy_version: strategy_version.to_owned(),
            config_fingerprint: decision.config_fingerprint.clone(), reject_reason: decision.reject_reason,
            bullish_weights: BTreeMap::new(), bearish_weights: BTreeMap::new(), action: decision.action.clone(),
            reason: adaptive_decision.map(|value| value.reason.clone()).unwrap_or_else(|| decision.rationale.clone()),
            adaptive_decision: adaptive_decision.map(|value| PokeAdaptiveDecisionSummary {
                instrument_id: value.instrument_id.clone(),
                venue_id: value.venue_id.clone(),
                schema_fingerprint: value.schema_fingerprint.clone(),
                action: value.action.clone(),
                score: value.score,
                edge_id: self.adaptive_edge.as_ref().map(|edge| edge.edge_id.clone()),
                edge_status: self.adaptive_edge.as_ref().map(|edge| edge.lifecycle_status.clone()),
                evidence_ready: value.evidence_readiness.ready,
                warmup_complete: value.warmup_complete,
                directional_outcomes_matured: value.directional_outcomes_matured,
                decision_eligible: value.temporal.decision_eligible,
                decision_horizon_windows: value.temporal.decision_horizon_windows,
                edge_validity_horizon_windows: value.temporal.edge_validity_horizon_windows,
                temporal_confidence: value.temporal.temporal_confidence,
            }),
            features: decision.features.clone(), attention: decision.attention.clone(),
            attended_features: decision.attended_features.clone(), decision_vector: decision.decision_vector,
            magnitude: decision.magnitude, angle_radians: decision.angle_radians, spread_bps, execution,
            equity, cash: self.cash, realized_pnl: self.realized_pnl, fees_paid: self.fees_paid,
            open_position: self.position.is_some(),
            order: self.latest_order.clone(),
        };
        (record, trade)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PokeAdaptiveDecisionSummary {
    pub instrument_id: String,
    pub venue_id: String,
    pub schema_fingerprint: String,
    pub action: String,
    pub score: f64,
    pub edge_id: Option<String>,
    pub edge_status: Option<String>,
    pub evidence_ready: bool,
    pub warmup_complete: bool,
    pub directional_outcomes_matured: u64,
    pub decision_eligible: bool,
    pub decision_horizon_windows: u64,
    pub edge_validity_horizon_windows: u64,
    pub temporal_confidence: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PaperMirrorRecord {
    pub cycle_id: String, pub event_id: String, pub venue: String, pub symbol: String,
    pub quote_currency: String, pub contract_multiplier: f64, pub quantity_step: f64,
    pub notional_per_trade: f64, pub reinvest_profits: bool, pub fee_bps: f64, pub slippage_bps: f64,
    pub ts_ms: i64, pub strategy_version: String,
    #[serde(default)] pub config_fingerprint: String,
    #[serde(default)] pub reject_reason: Option<RejectReason>,
    #[serde(default)] pub adaptive_decision: Option<PokeAdaptiveDecisionSummary>,
    pub bullish_weights: BTreeMap<String, f64>, pub bearish_weights: BTreeMap<String, f64>, pub action: String,
    pub reason: String, pub features: BTreeMap<String, f64>, pub attention: Vec<Vec<f64>>,
    pub attended_features: Vec<f64>, pub decision_vector: [f64; 2], pub magnitude: f64,
    pub angle_radians: f64, pub spread_bps: Option<f64>, pub execution: String,
    #[serde(default)] pub order: Option<PaperOrderLifecycle>,
    pub equity: f64, pub cash: f64, pub realized_pnl: f64, pub fees_paid: f64, pub open_position: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PaperTradeRecord {
    pub cycle_id: String, pub symbol: String, pub venue: String, pub quote_currency: String,
    pub strategy_version: String, pub entry_event_id: String, pub exit_event_id: String,
    pub entry_ts_ms: i64, pub exit_ts_ms: i64, pub quantity: f64, pub contract_multiplier: f64,
    pub quantity_step: f64, pub fee_bps: f64, pub slippage_bps: f64, pub reinvest_profits: bool, pub entry_price: f64,
    pub exit_price: f64, pub gross_pnl: f64, pub fees: f64, pub net_pnl: f64,
    pub return_pct: f64, pub exit_reason: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct PaperOpenPositionSnapshot {
    pub entry_ts_ms: i64, pub entry_event_id: String, pub strategy_version: String, pub quantity: f64, pub contract_multiplier: f64, pub entry_price: f64, pub entry_fee: f64,
    pub stop_loss_price: Option<f64>, pub take_profit_price: Option<f64>, pub trailing_stop_price: Option<f64>,
    pub unrealized_pnl: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct PaperAccountSnapshot {
    pub symbol: String, pub venue: String, pub quote_currency: String,
    pub contract_multiplier: f64, pub quantity_step: f64,
    pub initial_cash: f64, pub cash: f64, pub equity: f64, pub net_pnl: f64,
    pub realized_pnl: f64, pub unrealized_pnl: f64, pub fees_paid: f64, pub max_drawdown_pct: f64,
    pub events: u64, pub decisions: u64, pub buy_signals: u64, pub sell_signals: u64,
    pub wait_signals: u64, pub entries: u64, pub exits: u64, pub wins: u64, pub losses: u64,
    pub win_rate_pct: f64, pub net_winning_pnl: f64, pub net_losing_pnl: f64, pub profit_factor: Option<f64>, pub skipped_entries: u64,
    pub has_open_position: bool, pub open_position: Option<PaperOpenPositionSnapshot>, pub pending_action: Option<String>,
    pub adaptive_edge_status: Option<String>,
    pub latest_adaptive_decision: Option<crate::adaptive_mechanics::AdaptiveMechanicsDecision>,
    pub latest_order: Option<PaperOrderLifecycle>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PaperSessionSnapshot {
    pub cycle_id: Option<String>, pub active: bool, pub paused: bool, pub accounts: Vec<PaperAccountSnapshot>,
    pub live_execution_enabled: bool, pub note: &'static str,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct PaperSession {
    cycle_id: Option<String>,
    active: bool,
    #[serde(default)]
    paused: bool,
    accounts: BTreeMap<String, PaperAccount>,
}

impl PaperSession {
    pub fn start(cycle_id: String, configs: &[PaperAccountConfig]) -> Result<Self, String> {
        if configs.is_empty() { return Err("add at least one paper account before starting a paper cycle".into()); }
        if configs.len() > 50 { return Err("a paper cycle supports at most 50 configured instruments".into()); }
        let mut accounts = BTreeMap::new();
        for config in configs {
            config.validate()?;
            let key = config.key();
            if accounts.contains_key(&key) { return Err(format!("duplicate paper account for {}", key)); }
            accounts.insert(key, PaperAccount::new(config.clone()));
        }
        Ok(Self { cycle_id: Some(cycle_id), active: true, paused: false, accounts })
    }
    pub fn stop(&mut self) { self.active = false; self.paused = false; }
    pub fn pause(&mut self) { if self.active { self.paused = true; } }
    pub fn resume(&mut self) { if self.active { self.paused = false; } }
    pub fn is_active(&self) -> bool { self.active && !self.paused }
    pub fn is_paused(&self) -> bool { self.active && self.paused }

    /// Stable virtual worker identities for this session. The cycle ID is
    /// namespaced as a Poke-only account and never aliases a broker account.
    pub fn instrument_worker_keys(&self, owner_uid: &str) -> Vec<InstrumentWorkerKey> {
        let Some(cycle_id) = self.cycle_id.as_deref() else { return Vec::new(); };
        if !self.active || owner_uid.trim().is_empty() { return Vec::new(); }
        self.accounts.values().map(|account| InstrumentWorkerKey {
            owner: owner_uid.to_owned(),
            broker: account.config.venue.clone(),
            account: format!("poke:{cycle_id}"),
            instrument: account.config.symbol.clone(),
        }).collect()
    }

    pub fn cycle_id_owned(&self) -> Option<String> { self.cycle_id.clone() }
    #[allow(dead_code)]
    pub fn cycle_id(&self) -> Option<&str> { self.cycle_id.as_deref() }
    #[allow(dead_code)]
    pub fn has_unsettled_state(&self) -> bool {
        self.accounts.values().any(|account| account.position.is_some() || account.pending.is_some())
    }
    pub fn observe_adaptive_tick(
        &mut self,
        event: &MarketEvent,
        schema: &crate::adaptive_mechanics::AdaptiveVariableSchema,
        tick: &crate::adaptive_mechanics::AdaptiveTickSnapshot,
        config: &crate::adaptive_mechanics::AdaptiveMechanicsConfig,
    ) -> Result<Option<crate::adaptive_mechanics::AdaptiveMechanicsDecision>, String> {
        if !self.is_active() { return Ok(None); }
        let key = format!("{}::{}", event.venue, event.symbol);
        let Some(account) = self.accounts.get_mut(&key) else { return Ok(None); };
        account.observe_adaptive_tick(event, schema, tick, config)
    }

    pub fn process_event(&mut self, event: &MarketEvent, decision: &Signal, strategy_version: &str) -> Option<(PaperMirrorRecord, Option<PaperTradeRecord>)> {
        self.process_event_internal(event, decision, strategy_version, None, false)
    }

    pub fn process_event_with_adaptive_decision(
        &mut self,
        event: &MarketEvent,
        decision: &Signal,
        strategy_version: &str,
        adaptive_decision: Option<&crate::adaptive_mechanics::AdaptiveMechanicsDecision>,
    ) -> Option<(PaperMirrorRecord, Option<PaperTradeRecord>)> {
        self.process_event_internal(event, decision, strategy_version, adaptive_decision, true)
    }

    fn process_event_internal(
        &mut self,
        event: &MarketEvent,
        decision: &Signal,
        strategy_version: &str,
        adaptive_decision: Option<&crate::adaptive_mechanics::AdaptiveMechanicsDecision>,
        require_poke_decision: bool,
    ) -> Option<(PaperMirrorRecord, Option<PaperTradeRecord>)> {
        if !self.is_active() { return None; }
        let key = format!("{}::{}", event.venue, event.symbol);
        let account = self.accounts.get_mut(&key)?;
        if event.event_id.trim().is_empty() || event.ts_ms <= 0 {
            return None;
        }
        let event_key = (event.ts_ms, event.event_id.as_str());
        if account.last_event_ts_ms.zip(account.last_event_id.as_deref())
            .is_some_and(|previous| event_key <= previous)
        {
            return None;
        }
        account.last_event_ts_ms = Some(event.ts_ms);
        account.last_event_id = Some(event.event_id.clone());
        let cycle_id = self.cycle_id.as_deref().unwrap_or("unknown");
        let mut poke_signal = decision.clone();
        if require_poke_decision {
            // Poke is fail-closed: a missing/invalid Poke-owned adaptive decision
            // cannot fall back to the shared Live signal.
            poke_signal.action = adaptive_decision.map(|value| value.action.as_str())
                .filter(|action| matches!(*action, "buy" | "sell"))
                .unwrap_or("neutral").to_owned();
            if let Some(adaptive) = adaptive_decision {
                poke_signal.rationale = adaptive.reason.clone();
                poke_signal.score = adaptive.score;
            } else {
                poke_signal.rationale = "Poke-owned adaptive decision unavailable; execution held neutral".to_owned();
            }
        }
        Some(account.process(event, &poke_signal, cycle_id, strategy_version, adaptive_decision))
    }
    pub fn snapshot(&self) -> PaperSessionSnapshot {
        let accounts = self.accounts.values().map(|account| {
            let equity = account.equity();
            PaperAccountSnapshot {
                symbol: account.config.symbol.clone(), venue: account.config.venue.clone(),
                quote_currency: account.config.quote_currency.to_uppercase(),
                contract_multiplier: account.config.contract_multiplier, quantity_step: account.config.quantity_step,
                initial_cash: account.config.initial_cash, cash: account.cash, equity,
                net_pnl: equity - account.config.initial_cash, realized_pnl: account.realized_pnl,
                unrealized_pnl: account.unrealized_pnl(), fees_paid: account.fees_paid, max_drawdown_pct: account.max_drawdown_pct,
                events: account.events, decisions: account.decisions, buy_signals: account.buy_signals,
                sell_signals: account.sell_signals, wait_signals: account.wait_signals,
                entries: account.entries, exits: account.exits, wins: account.wins, losses: account.losses,
                win_rate_pct: if account.exits > 0 { account.wins as f64 / account.exits as f64 * 100.0 } else { 0.0 },
                net_winning_pnl: account.net_winning_pnl, net_losing_pnl: account.net_losing_pnl,
                profit_factor: if account.net_losing_pnl > 0.0 { Some(account.net_winning_pnl / account.net_losing_pnl) } else { None },
                skipped_entries: account.skipped_entries,
                has_open_position: account.position.is_some(),
                open_position: account.position.as_ref().map(|position| PaperOpenPositionSnapshot {
                    entry_ts_ms: position.entry_ts_ms, entry_event_id: position.entry_event_id.clone(), strategy_version: position.strategy_version.clone(),
                    quantity: position.quantity, contract_multiplier: account.config.contract_multiplier, entry_price: position.entry_price,
                    entry_fee: position.entry_fee, stop_loss_price: position.stop_loss_price, take_profit_price: position.take_profit_price,
                    trailing_stop_price: position.trailing_stop_price, unrealized_pnl: account.unrealized_pnl(),
                }),
                pending_action: account.pending.as_ref().map(|pending| pending.action.clone()),
                adaptive_edge_status: account.adaptive_edge.as_ref().map(|edge| edge.lifecycle_status.clone()),
                latest_adaptive_decision: account.latest_adaptive_decision.clone(),
                latest_order: account.latest_order.clone(),
            }
        }).collect();
        PaperSessionSnapshot {
            cycle_id: self.cycle_id.clone(), active: self.is_active(), paused: self.is_paused(), accounts,
            live_execution_enabled: false,
            note: "Isolated quote-currency paper ledgers; marketable fills use observed bid/ask plus configured slippage and fees. No broker orders are sent.",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use qoin_vector_engine::{Decision, DecisionDiagnostics};
    fn config() -> PaperAccountConfig {
        PaperAccountConfig { symbol: "BTCUSDT".into(), venue: "venue-a".into(), quote_currency: "USDT".into(),
            initial_cash: 20_000.0, notional_per_trade: 2_000.0, contract_multiplier: 1.0, quantity_step: 0.000001, reinvest_profits: true, fee_bps: 10.0, slippage_bps: 5.0,
            stop_loss_bps: None, take_profit_bps: None, trailing_stop_bps: None }
    }
    fn event(ts_ms: i64, bid: Option<f64>, ask: Option<f64>) -> MarketEvent {
        MarketEvent { event_id: format!("e{ts_ms}"), venue: "venue-a".into(), symbol: "BTCUSDT".into(),
            event_type: "book".into(), ts_ms, price: None, size: None, side: None, bid, ask,
            bid_size: None, ask_size: None, funding_rate: None, open_interest: None, liquidation_side: None }
    }
    fn decision(action: &'static str) -> Signal {
        let decision = match action {
            "buy" => Decision::Buy,
            "sell" => Decision::Sell,
            _ => Decision::Wait,
        };
        Signal {
            decision,
            action: action.to_owned(),
            score: 1.0,
            alignment: 1.0,
            angle_radians: 0.1,
            angle_degrees: 5.7295779513,
            active_force_count: 7,
            strategy_version: "test-v1".into(),
            config_fingerprint: "0000000000000001".into(),
            reject_reason: None,
            rationale: "paper-session test signal".into(),
            feature_names: vec![],
            raw_inputs: BTreeMap::new(),
            features: BTreeMap::new(),
            attention: vec![],
            attend: vec![],
            pulse: [0.0, 0.0],
            attended_features: vec![],
            feature_trace: vec![],
            decision_vector: [0.8, 0.1],
            magnitude: 0.8,
            interaction_contribution: 0.0,
            diagnostics: DecisionDiagnostics {
                spread_present: true,
                spread_within_limit: true,
                spread_fresh: true,
                alignment_passed: true,
                magnitude_passed: true,
                angle_passed: true,
                active_force_count: 7,
                spread_limit_bps: 20.0,
                signal_threshold: 0.1,
                alignment_threshold: 0.1,
                angle_limit_radians: 0.5,
            },
        }
    }
    #[test]
    fn poke_worker_identity_isolated_by_owner_and_session_and_survives_restore() {
        let first = PaperSession::start("cycle-owner-a".into(), &[config()]).unwrap();
        let second = PaperSession::start("cycle-owner-b".into(), &[config()]).unwrap();
        let first_key = first.instrument_worker_keys("owner-a").pop().unwrap();
        let second_key = second.instrument_worker_keys("owner-b").pop().unwrap();
        assert_eq!(first_key.owner, "owner-a");
        assert_eq!(first_key.broker, "venue-a");
        assert_eq!(first_key.instrument, "BTCUSDT");
        assert_eq!(first_key.account, "poke:cycle-owner-a");
        assert_ne!(first_key, second_key);
        let restored: PaperSession = serde_json::from_slice(
            &serde_json::to_vec(&first).unwrap(),
        ).unwrap();
        assert_eq!(restored.instrument_worker_keys("owner-a"), vec![first_key]);
    }

    #[test]
    fn poke_worker_identity_is_virtual_and_never_uses_a_real_broker_account() {
        let session = PaperSession::start("cycle-virtual".into(), &[config()]).unwrap();
        let key = session.instrument_worker_keys("owner").pop().unwrap();
        assert!(key.account.starts_with("poke:"));
        assert_ne!(key.account, "venue-a");
        assert_eq!(key.owner, "owner");
    }

    #[test]
    fn production_poke_path_holds_neutral_without_its_own_adaptive_decision() {
        let mut session = PaperSession::start("cycle-poke-fail-closed".into(), &[config()]).unwrap();
        let (record, trade) = session.process_event_with_adaptive_decision(
            &event(1, Some(99.9), Some(100.1)),
            &decision("buy"),
            "test-v1",
            None,
        ).unwrap();
        assert_eq!(record.action, "neutral");
        assert_eq!(record.execution, "no_action");
        assert!(trade.is_none());
        assert!(!session.snapshot().accounts[0].has_open_position);
    }

    #[test]
    fn stop_loss_closes_only_on_a_later_observed_bid() {
        let mut cfg = config();
        cfg.stop_loss_bps = Some(100.0);
        let mut session = PaperSession::start("cycle-stop-loss".into(), &[cfg]).unwrap();
        session.process_event(&event(1, Some(100.0), Some(100.1)), &decision("buy"), "v1").unwrap();
        let (_, trade) = session.process_event(&event(2, Some(98.9), Some(99.0)), &decision("wait"), "v1").unwrap();
        assert_eq!(trade.unwrap().exit_reason, "stop_loss");
        assert!(!session.snapshot().accounts[0].has_open_position);
    }

    #[test]
    fn take_profit_closes_only_on_an_observed_market_quote() {
        let mut cfg = config();
        cfg.take_profit_bps = Some(100.0);
        let mut session = PaperSession::start("cycle-take-profit".into(), &[cfg]).unwrap();
        session.process_event(&event(1, Some(100.0), Some(100.1)), &decision("buy"), "v1").unwrap();
        let (_, trade) = session.process_event(&event(2, Some(101.2), Some(101.3)), &decision("wait"), "v1").unwrap();
        assert_eq!(trade.unwrap().exit_reason, "take_profit");
        assert!(!session.snapshot().accounts[0].has_open_position);
    }

    #[test]
    fn trailing_stop_only_moves_up_and_exits_on_a_later_observed_bid() {
        let mut cfg = config();
        cfg.trailing_stop_bps = Some(100.0);
        let mut session = PaperSession::start("cycle-trailing-stop".into(), &[cfg]).unwrap();
        session.process_event(&event(1, Some(100.0), Some(100.1)), &decision("buy"), "v1").unwrap();
        session.process_event(&event(2, Some(102.0), Some(102.1)), &decision("wait"), "v1").unwrap();
        let (_, trade) = session.process_event(&event(3, Some(100.9), Some(101.0)), &decision("wait"), "v1").unwrap();
        assert_eq!(trade.unwrap().exit_reason, "trailing_stop");
        assert!(!session.snapshot().accounts[0].has_open_position);
    }

    #[test]
    fn pause_blocks_event_processing_and_resume_reopens_the_same_ledger() {
        let mut session = PaperSession::start("cycle-pause".into(), &[config()]).unwrap();
        let before = session.snapshot().accounts[0].events;
        session.pause();
        assert!(session.is_paused());
        assert!(!session.is_active());
        let encoded = serde_json::to_vec(&session).unwrap();
        let mut restored: PaperSession = serde_json::from_slice(&encoded).unwrap();
        assert!(restored.is_paused());
        assert!(restored.process_event(&event(1, Some(100.0), Some(100.1)), &decision("buy"), "v1").is_none());
        assert_eq!(restored.snapshot().accounts[0].events, before);
        restored.resume();
        assert!(restored.is_active());
        assert!(!restored.is_paused());
        assert!(restored.process_event(&event(2, Some(100.0), Some(100.1)), &decision("buy"), "v1").is_some());
    }

    #[test]
    fn paper_account_fills_only_on_observed_two_sided_quote_and_closes_on_sell() {
        let mut session = PaperSession::start("cycle-1".into(), &[config()]).unwrap();
        let (entry, trade) = session.process_event(&event(1000, Some(99.9), Some(100.1)), &decision("buy"), "test-v1").unwrap();
        assert_eq!(entry.execution, "entered_long");
        assert_eq!(entry.order.as_ref().unwrap().status, "filled");
        assert!(entry.order.as_ref().unwrap().filled_quantity.unwrap() > 0.0);
        assert!(trade.is_none());
        let (exit, trade) = session.process_event(&event(2000, Some(101.0), Some(101.2)), &decision("sell"), "test-v1").unwrap();
        assert_eq!(exit.execution, "exited_long");
        assert_eq!(exit.order.as_ref().unwrap().status, "filled");
        assert!(exit.order.as_ref().unwrap().average_fill_price.unwrap() > 0.0);
        assert!(trade.unwrap().net_pnl.is_finite());
        let snapshot = session.snapshot();
        assert_eq!(snapshot.accounts[0].entries, 1);
        assert_eq!(snapshot.accounts[0].exits, 1);
        assert!(!snapshot.accounts[0].has_open_position);
    }
    #[test]
    fn simulated_orders_partially_fill_against_observed_quote_depth() {
        let mut session = PaperSession::start("cycle-depth-fills".into(), &[config()]).unwrap();
        let mut entry = event(1_000, Some(99.9), Some(100.1));
        entry.ask_size = Some(0.01);
        let (first, _) = session.process_event(&entry, &decision("buy"), "v1").unwrap();
        assert_eq!(first.order.as_ref().unwrap().status, "partially_filled");
        assert!((first.order.as_ref().unwrap().filled_quantity.unwrap() - 0.01).abs() < 1e-9);
        assert!(first.order.as_ref().unwrap().remaining_quantity.unwrap() > 0.0);
        assert!((session.snapshot().accounts[0].open_position.as_ref().unwrap().quantity - 0.01).abs() < 1e-9);

        let mut next = event(2_000, Some(99.9), Some(100.1));
        next.ask_size = Some(0.02);
        let (second, _) = session.process_event(&next, &decision("wait"), "v1").unwrap();
        assert_eq!(second.order.as_ref().unwrap().status, "partially_filled");
        assert!((session.snapshot().accounts[0].open_position.as_ref().unwrap().quantity - 0.03).abs() < 1e-9);

        let mut exit = event(3_000, Some(101.0), Some(101.1));
        exit.bid_size = Some(0.005);
        let (partial_exit, trade) = session.process_event(&exit, &decision("sell"), "v1").unwrap();
        assert_eq!(partial_exit.order.as_ref().unwrap().status, "partially_filled");
        assert_eq!(trade.unwrap().exit_reason, "partial_exit");
        assert!((session.snapshot().accounts[0].open_position.as_ref().unwrap().quantity - 0.025).abs() < 1e-9);

        let mut next_exit = event(4_000, Some(101.0), Some(101.1));
        next_exit.bid_size = Some(0.01);
        let (continued_exit, _) = session.process_event(&next_exit, &decision("wait"), "v1").unwrap();
        assert_eq!(continued_exit.order.as_ref().unwrap().status, "partially_filled");
        assert!((session.snapshot().accounts[0].open_position.as_ref().unwrap().quantity - 0.015).abs() < 1e-9);
    }

    #[test]
    fn pending_simulated_order_is_durable_and_opposite_signal_cancels_it() {
        let mut session = PaperSession::start("cycle-order-state".into(), &[config()]).unwrap();
        let (queued, _) = session.process_event(
            &event(10, None, None), &decision("buy"), "v1",
        ).unwrap();
        assert_eq!(queued.order.as_ref().unwrap().status, "pending_market_data");
        assert!(queued.order.as_ref().unwrap().filled_quantity.is_none());

        let (cancelled, _) = session.process_event(
            &event(20, None, None), &decision("sell"), "v1",
        ).unwrap();
        assert_eq!(cancelled.execution, "cancelled_pending_buy");
        assert_eq!(cancelled.order.as_ref().unwrap().status, "cancelled");
        let restored: PaperSession = serde_json::from_slice(
            &serde_json::to_vec(&session).unwrap(),
        ).unwrap();
        let latest = restored.snapshot().accounts[0].latest_order.clone().unwrap();
        assert_eq!(latest.status, "cancelled");
        assert_eq!(latest.side, "buy");
    }

    #[test]
    fn duplicate_and_out_of_order_events_cannot_execute_twice() {
        let mut session = PaperSession::start("cycle-idempotent".into(), &[config()]).unwrap();
        let first = event(1_000, Some(99.9), Some(100.1));
        let (entry, _) = session.process_event(&first, &decision("buy"), "test-v1").unwrap();
        assert_eq!(entry.execution, "entered_long");

        // A broker/feed retry of the same event must not increment counters
        // or create another fill after the session state has been persisted.
        assert!(session.process_event(&first, &decision("buy"), "test-v1").is_none());

        // A late event older than the last accepted source key is also ignored.
        let stale = event(900, Some(98.9), Some(99.1));
        assert!(session.process_event(&stale, &decision("sell"), "test-v1").is_none());

        let snapshot = session.snapshot();
        assert_eq!(snapshot.accounts[0].events, 1);
        assert_eq!(snapshot.accounts[0].entries, 1);
        assert_eq!(snapshot.accounts[0].exits, 0);
        assert!(snapshot.accounts[0].has_open_position);
    }

    #[test]
    fn persisted_event_watermark_survives_session_serialization() {
        let mut session = PaperSession::start("cycle-recovery".into(), &[config()]).unwrap();
        let first = event(1_000, Some(99.9), Some(100.1));
        session.process_event(&first, &decision("buy"), "test-v1").unwrap();

        let encoded = serde_json::to_vec(&session).unwrap();
        let mut restored: PaperSession = serde_json::from_slice(&encoded).unwrap();
        assert!(restored.process_event(&first, &decision("buy"), "test-v1").is_none());
        assert_eq!(restored.snapshot().accounts[0].events, 1);
        assert_eq!(restored.snapshot().accounts[0].entries, 1);
    }

    #[test]
    fn no_quote_queues_signal_and_next_valid_quote_fills() {
        let mut session = PaperSession::start("cycle-1".into(), &[config()]).unwrap();
        let (queued, _) = session.process_event(&event(1000, None, None), &decision("buy"), "test-v1").unwrap();
        assert_eq!(queued.execution, "queued_buy_waiting_for_quote");
        let (filled, _) = session.process_event(&event(2000, Some(99.9), Some(100.1)), &decision("wait"), "test-v1").unwrap();
        assert_eq!(filled.execution, "filled_pending_buy");
    }
    #[test]
    fn applies_contract_multiplier_and_rounds_to_venue_quantity_step() {
        let mut instrument = config();
        instrument.contract_multiplier = 10.0;
        instrument.quantity_step = 0.5;
        let mut session = PaperSession::start("cycle-multiplier".into(), &[instrument]).unwrap();
        session.process_event(&event(1_000, Some(99.9), Some(100.1)), &decision("buy"), "test-v1").unwrap();
        let (_, trade) = session.process_event(&event(2_000, Some(101.0), Some(101.2)), &decision("sell"), "test-v1").unwrap();
        let trade = trade.unwrap();
        assert_eq!(trade.quantity, 1.5);
        assert_eq!(trade.contract_multiplier, 10.0);
        assert!((trade.gross_pnl - 11.99175).abs() < 1e-8);
        let snapshot = session.snapshot();
        assert!((snapshot.accounts[0].cash - (20_000.0 + trade.net_pnl)).abs() < 1e-8);
        assert_eq!(snapshot.accounts[0].wins, 1);
        assert_eq!(snapshot.accounts[0].losses, 0);
        assert!((snapshot.accounts[0].win_rate_pct - 100.0).abs() < 1e-8);
    }

    #[test]
    fn paused_session_preserves_open_positions_for_same_cycle_resume() {
        let mut session = PaperSession::start("cycle-resume".into(), &[config()]).unwrap();
        session.process_event(&event(1_000, Some(99.9), Some(100.1)), &decision("buy"), "test-v1").unwrap();
        assert!(session.has_unsettled_state());
        session.stop();
        assert!(!session.is_active());
        assert_eq!(session.cycle_id(), Some("cycle-resume"));
        session.resume();
        assert!(session.is_active());
        assert!(session.snapshot().accounts[0].has_open_position);
        session.process_event(&event(2_000, Some(101.0), Some(101.2)), &decision("sell"), "test-v1").unwrap();
        assert!(!session.has_unsettled_state());
    }

    #[test]
    fn rejects_duplicate_and_overallocated_accounts() {
        assert!(PaperSession::start("cycle".into(), &[config(), config()]).is_err());
        let mut invalid = config(); invalid.notional_per_trade = 20_001.0;
        assert!(PaperSession::start("cycle".into(), &[invalid]).is_err());
    }
}
)
        {
            return Err("paper account venue and symbol cannot contain MongoDB field-path metacharacters".into());
        }
        if !self.initial_cash.is_finite() || self.initial_cash <= 0.0 {
            return Err(format!("{} initial_cash must be positive", self.symbol));
        }
        if !self.notional_per_trade.is_finite() || self.notional_per_trade <= 0.0 || self.notional_per_trade > self.initial_cash {
            return Err(format!("{} notional_per_trade must be positive and no greater than initial_cash", self.symbol));
        }
        if !self.contract_multiplier.is_finite() || self.contract_multiplier <= 0.0
            || !self.quantity_step.is_finite() || self.quantity_step <= 0.0 {
            return Err(format!("{} contract_multiplier and quantity_step must be finite and positive", self.symbol));
        }
        if !self.fee_bps.is_finite() || !(0.0..=100.0).contains(&self.fee_bps)
            || !self.slippage_bps.is_finite() || !(0.0..=100.0).contains(&self.slippage_bps) {
            return Err(format!("{} fee and slippage must be between 0 and 100 bps", self.symbol));
        }
        for (name, value) in [("stop_loss_bps", self.stop_loss_bps), ("take_profit_bps", self.take_profit_bps), ("trailing_stop_bps", self.trailing_stop_bps)] {
            if value.is_some_and(|bps| !bps.is_finite() || bps <= 0.0 || bps > 10_000.0) {
                return Err(format!("{} {} must be greater than 0 and at most 10000 bps", self.symbol, name));
            }
        }
        Ok(())
    }
    fn key(&self) -> String { format!("{}::{}", self.venue, self.symbol) }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
struct OpenPosition {
    entry_ts_ms: i64,
    entry_event_id: String,
    strategy_version: String,
    quantity: f64,
    entry_price: f64,
    entry_fee: f64,
    #[serde(default)]
    stop_loss_price: Option<f64>,
    #[serde(default)]
    take_profit_price: Option<f64>,
    #[serde(default)]
    trailing_stop_price: Option<f64>,
    #[serde(default)]
    highest_bid: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PendingAction {
    action: String,
    signal_ts_ms: i64,
    #[serde(default)]
    remaining_quantity: Option<f64>,
}

/// Persisted simulated-order state. This ledger is independent of the Live
/// execution lifecycle and can never be dispatched to a broker adapter.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PaperOrderLifecycle {
    pub order_id: String,
    pub side: String,
    pub status: String,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
    pub requested_quantity: Option<f64>,
    pub filled_quantity: Option<f64>,
    pub remaining_quantity: Option<f64>,
    pub average_fill_price: Option<f64>,
    pub fees_paid: f64,
    pub reject_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PaperAccount {
    config: PaperAccountConfig,
    cash: f64,
    realized_pnl: f64,
    fees_paid: f64,
    position: Option<OpenPosition>,
    pending: Option<PendingAction>,
    #[serde(default)]
    latest_order: Option<PaperOrderLifecycle>,
    #[serde(default)]
    order_history: Vec<PaperOrderLifecycle>,
    events: u64,
    decisions: u64,
    buy_signals: u64,
    sell_signals: u64,
    wait_signals: u64,
    entries: u64,
    exits: u64,
    #[serde(default)]
    wins: u64,
    #[serde(default)]
    losses: u64,
    #[serde(default)]
    net_winning_pnl: f64,
    #[serde(default)]
    net_losing_pnl: f64,
    skipped_entries: u64,
    peak_equity: f64,
    max_drawdown_pct: f64,
    last_bid: Option<f64>,
    /// Last accepted source event key. Persisted with the paper account so
    /// redelivered or out-of-order events cannot execute twice after recovery.
    #[serde(default)]
    last_event_ts_ms: Option<i64>,
    #[serde(default)]
    last_event_id: Option<String>,
    /// Poke owns a distinct adaptive learner for this owner-scoped instrument account.
    #[serde(default)]
    adaptive_schema: Option<crate::adaptive_mechanics::AdaptiveVariableSchema>,
    #[serde(default)]
    adaptive_learner: Option<crate::adaptive_mechanics::AdaptiveRelationshipState>,
    #[serde(default)]
    adaptive_edge: Option<crate::edge_lifecycle::EdgeLifecycleState>,
    #[serde(default)]
    adaptive_edge_history: Vec<crate::edge_lifecycle::EdgeLifecycleState>,
    #[serde(default)]
    latest_adaptive_decision: Option<crate::adaptive_mechanics::AdaptiveMechanicsDecision>,
    #[serde(default)]
    latest_adaptive_decision_ts_ms: Option<i64>,
    #[serde(default)]
    last_adaptive_tick_event_time_ms: Option<i64>,
    #[serde(default)]
    last_adaptive_price: Option<(i64, f64)>,
}

impl PaperAccount {
    fn new(config: PaperAccountConfig) -> Self {
        Self {
            cash: config.initial_cash, peak_equity: config.initial_cash, config,
            realized_pnl: 0.0, fees_paid: 0.0, position: None, pending: None,
            latest_order: None, order_history: Vec::new(),
            events: 0, decisions: 0, buy_signals: 0, sell_signals: 0, wait_signals: 0,
            entries: 0, exits: 0, wins: 0, losses: 0, net_winning_pnl: 0.0, net_losing_pnl: 0.0,
            skipped_entries: 0, max_drawdown_pct: 0.0, last_bid: None,
            last_event_ts_ms: None, last_event_id: None,
            adaptive_schema: None, adaptive_learner: None, adaptive_edge: None,
            adaptive_edge_history: Vec::new(), latest_adaptive_decision: None,
            latest_adaptive_decision_ts_ms: None, last_adaptive_tick_event_time_ms: None,
            last_adaptive_price: None,
        }
    }
    fn unrealized_pnl(&self) -> f64 {
        self.position.as_ref().map(|position| {
            let bid = self.last_bid.unwrap_or(position.entry_price);
            let exit_price = bid * (1.0 - self.config.slippage_bps / 10_000.0);
            let exit_fee = position.quantity * exit_price * self.config.contract_multiplier * self.config.fee_bps / 10_000.0;
            position.quantity * (exit_price - position.entry_price) * self.config.contract_multiplier - position.entry_fee - exit_fee
        }).unwrap_or(0.0)
    }
    fn equity(&self) -> f64 {
        let marked = self.position.as_ref().map(|p| {
            let bid = self.last_bid.unwrap_or(p.entry_price);
            let exit = bid * (1.0 - self.config.slippage_bps / 10_000.0);
            let fee = p.quantity * exit * self.config.contract_multiplier * self.config.fee_bps / 10_000.0;
            p.quantity * exit * self.config.contract_multiplier - fee
        }).unwrap_or(0.0);
        self.cash + marked
    }
    fn observe_adaptive_tick(
        &mut self,
        event: &MarketEvent,
        schema: &crate::adaptive_mechanics::AdaptiveVariableSchema,
        tick: &crate::adaptive_mechanics::AdaptiveTickSnapshot,
        config: &crate::adaptive_mechanics::AdaptiveMechanicsConfig,
    ) -> Result<Option<crate::adaptive_mechanics::AdaptiveMechanicsDecision>, String> {
        if event.symbol != self.config.symbol || event.venue != self.config.venue
            || tick.instrument_id != schema.instrument_id || tick.venue_id != schema.venue_id
        {
            return Ok(None);
        }
        if self.last_adaptive_tick_event_time_ms.is_some_and(|last| tick.event_time_ms <= last) {
            return Ok(None);
        }
        let schema_changed = self.adaptive_schema.as_ref()
            .is_some_and(|previous| previous.schema_fingerprint != schema.schema_fingerprint);
        if self.adaptive_learner.is_none() || schema_changed {
            let learner = match (self.adaptive_schema.as_ref(), self.adaptive_learner.as_ref()) {
                (Some(previous_schema), Some(previous_learner)) if schema_changed => {
                    previous_learner.migrate_to_schema(previous_schema, schema)
                        .map_err(|error| format!("Poke learner schema migration failed: {error}"))?
                }
                _ => crate::adaptive_mechanics::AdaptiveRelationshipState::new(schema)
                    .map_err(|error| format!("Poke learner initialization failed: {error}"))?,
            };
            self.adaptive_schema = Some(schema.clone());
            self.adaptive_learner = Some(learner);
        }
        let price = event.price.or_else(|| match (event.bid, event.ask) {
            (Some(bid), Some(ask)) if bid.is_finite() && ask.is_finite() && bid > 0.0 && ask >= bid =>
                Some((bid + ask) / 2.0),
            _ => None,
        }).filter(|value| value.is_finite() && *value > 0.0);
        let learner = self.adaptive_learner.as_mut()
            .ok_or_else(|| "Poke learner state is unavailable".to_owned())?;
        if let Some((previous_at, previous_price)) = self.last_adaptive_price {
            if let Some((label_price, label_available_at_ms)) =
                crate::adaptive_mechanics::causal_forward_price_observation(
                    event.price, event.ts_ms, Some(previous_price), Some(previous_at), 30_000,
                )
            {
                learner.mature_directional_outcomes(schema, label_available_at_ms, label_price)
                    .map_err(|error| format!("Poke forward outcome maturation failed: {error}"))?;
            }
        }
        let mut decision = crate::adaptive_mechanics::evaluate_adaptive_tick_snapshot(
            schema, learner, tick, config,
        ).map_err(|error| format!("Poke adaptive tick evaluation failed: {error}"))?;
        let window_view = crate::adaptive_mechanics::AdaptiveWindowSnapshot {
            instrument_id: tick.instrument_id.clone(),
            venue_id: tick.venue_id.clone(),
            window_start_ms: tick.event_time_ms.saturating_sub(crate::adaptive_mechanics::ADAPTIVE_WINDOW_DURATION_MS),
            event_time_cutoff_ms: tick.event_time_ms,
            variables: tick.variables.clone(),
            spread_bps: tick.spread_bps,
            spread_age_ms: tick.spread_age_ms,
        };
        let previous_edge = self.adaptive_edge.clone();
        let edge = crate::edge_lifecycle::advance_edge_with_calibration(
            previous_edge.clone(), &window_view, &decision, config.minimum_coverage,
            &learner.temporal_calibration,
        ).map_err(|error| format!("Poke edge lifecycle update failed: {error}"))?;
        let eligible = decision.evidence_readiness.ready
            && decision.temporal.decision_eligible
            && decision.action != "neutral"
            && edge.lifecycle_status == "VALIDATED"
            && edge.decision_eligible_at_ms.is_some_and(|at| at <= tick.event_time_ms);
        if !eligible {
            decision.action = "neutral".to_owned();
            decision.reason = format!(
                "Poke edge is not independently eligible: evidence_ready={}, temporal_eligible={}, edge_status={}",
                decision.evidence_readiness.ready, decision.temporal.decision_eligible, edge.lifecycle_status,
            );
        } else if let Some(reference_price) = price {
            let horizon_ms = crate::adaptive_mechanics::ADAPTIVE_WINDOW_DURATION_MS
                .saturating_mul(decision.temporal.decision_horizon_windows.clamp(1, 288) as i64);
            learner.record_directional_decision(
                schema, &window_view, &decision, &edge.edge_id, reference_price, horizon_ms,
            ).map_err(|error| format!("Poke forward decision queue rejected: {error}"))?;
        }
        if edge.lifecycle_status == "EXPIRED" || edge.lifecycle_status == "INVALIDATED" {
            let was_terminal = previous_edge.as_ref().is_some_and(|previous|
                previous.lifecycle_status == "EXPIRED" || previous.lifecycle_status == "INVALIDATED"
            );
            if !was_terminal {
                learner.record_completed_edge(
                    edge.first_detectable_at_ms, edge.first_mature_at_ms, edge.peak_strength_at_ms,
                    tick.event_time_ms, edge.maximum_strength, edge.decay_progression,
                    edge.decision_eligible_at_ms, edge.first_deterioration_at_ms, &[],
                ).map_err(|error| format!("Poke timing calibration update failed: {error}"))?;
            }
        }
        learner.observe_tick(schema, tick)
            .map_err(|error| format!("Poke relationship observation rejected: {error}"))?;
        self.adaptive_edge = Some(edge.clone());
        self.adaptive_edge_history.push(edge);
        if self.adaptive_edge_history.len() > 128 { self.adaptive_edge_history.remove(0); }
        self.latest_adaptive_decision = Some(decision.clone());
        self.latest_adaptive_decision_ts_ms = Some(tick.event_time_ms);
        self.last_adaptive_tick_event_time_ms = Some(tick.event_time_ms);
        if let Some(price) = price { self.last_adaptive_price = Some((event.ts_ms, price)); }
        Ok(Some(decision))
    }

    fn process(&mut self, event: &MarketEvent, decision: &Signal, cycle_id: &str, strategy_version: &str, adaptive_decision: Option<&crate::adaptive_mechanics::AdaptiveMechanicsDecision>) -> (PaperMirrorRecord, Option<PaperTradeRecord>) {
        self.events = self.events.saturating_add(1);
        self.decisions = self.decisions.saturating_add(1);
        match decision.action.as_str() { "buy" => self.buy_signals += 1, "sell" => self.sell_signals += 1, _ => self.wait_signals += 1 }
        let quote = match (event.bid, event.ask) {
            (Some(bid), Some(ask)) if bid.is_finite() && ask.is_finite() && bid > 0.0 && ask >= bid => {
                self.last_bid = Some(bid); Some((bid, ask))
            }
            _ => None,
        };
        let mut execution = "no_action".to_owned();
        let mut trade = None;
        let mut exit_reason: Option<&str> = None;
        let mut action_to_execute: Option<PendingAction> = None;
        let mut order_context: Option<(String, i64, String)> = None;
        let mut order_requested_quantity: Option<f64> = None;
        let mut order_fill_quantity: Option<f64> = None;
        let mut order_remaining_quantity: Option<f64> = None;
        let mut order_fill_price: Option<f64> = None;
        let mut order_fees = 0.0_f64;
        if let Some((bid, _)) = quote {
            if let Some(position) = self.position.as_mut() {
                let highest_bid = position.highest_bid.unwrap_or(position.entry_price).max(bid);
                position.highest_bid = Some(highest_bid);
                if let Some(trailing_bps) = self.config.trailing_stop_bps {
                    let next_trailing = highest_bid * (1.0 - trailing_bps / 10_000.0);
                    position.trailing_stop_price = Some(position.trailing_stop_price.unwrap_or(next_trailing).max(next_trailing));
                }
                exit_reason = if position.stop_loss_price.is_some_and(|price| bid <= price) { Some("stop_loss") }
                    else if position.take_profit_price.is_some_and(|price| bid >= price) { Some("take_profit") }
                    else if position.trailing_stop_price.is_some_and(|price| bid <= price) { Some("trailing_stop") }
                    else { None };
                if let Some(reason) = exit_reason {
                    let pending_sell = self.pending.take()
                        .filter(|pending| pending.action == "sell");
                    let remaining = pending_sell.as_ref().and_then(|pending| pending.remaining_quantity);
                    let order_signal_ts_ms = pending_sell.as_ref()
                        .map(|pending| pending.signal_ts_ms).unwrap_or(event.ts_ms);
                    self.pending = None;
                    order_context = Some(("sell".to_owned(), order_signal_ts_ms, "filled".to_owned()));
                    action_to_execute = Some(PendingAction {
                        action: "sell".into(), signal_ts_ms: order_signal_ts_ms,
                        remaining_quantity: remaining,
                    });
                    execution = reason.to_owned();
                }
            }
        }
        if action_to_execute.is_none() {
            if let Some(pending) = self.pending.take() {
            let opposite = (pending.action == "buy" && decision.action == "sell")
                || (pending.action == "sell" && decision.action == "buy");
            if opposite {
                execution = format!("cancelled_pending_{}", pending.action);
                order_context = Some((pending.action, pending.signal_ts_ms, "cancelled".to_owned()));
            } else if quote.is_some() {
                order_context = Some((pending.action.clone(), pending.signal_ts_ms, "filled".to_owned()));
                action_to_execute = Some(pending);
            } else {
                self.pending = Some(pending);
            }
            }
        }
        if action_to_execute.is_none() && self.pending.is_none() {
            let eligible = (decision.action == "buy" && self.position.is_none())
                || (decision.action == "sell" && self.position.is_some());
            if eligible {
                if quote.is_some() {
                    order_context = Some((decision.action.to_owned(), event.ts_ms, "filled".to_owned()));
                    action_to_execute = Some(PendingAction {
                    action: decision.action.to_owned(), signal_ts_ms: event.ts_ms,
                    remaining_quantity: None,
                });
                } else {
                    self.pending = Some(PendingAction {
                        action: decision.action.to_owned(), signal_ts_ms: event.ts_ms,
                        remaining_quantity: None,
                    });
                    order_context = Some((decision.action.to_owned(), event.ts_ms, "pending_market_data".to_owned()));
                    execution = format!("queued_{}_waiting_for_quote", decision.action);
                }
            }
        }
        if let (Some(action), Some((bid, ask))) = (action_to_execute, quote) {
            if action.action == "buy" {
                let entry_price = ask * (1.0 + self.config.slippage_bps / 10_000.0);
                let raw_notional = if self.config.reinvest_profits {
                    self.config.notional_per_trade * (self.cash / self.config.initial_cash)
                } else { self.config.notional_per_trade };
                let notional = raw_notional.min(self.cash / (1.0 + self.config.fee_bps / 10_000.0));
                let desired_quantity = action.remaining_quantity.unwrap_or_else(|| {
                    notional / (entry_price * self.config.contract_multiplier)
                });
                let available = match event.ask_size {
                    Some(size) if size.is_finite() && size >= 0.0 => size,
                    Some(_) => 0.0,
                    None => desired_quantity,
                };
                let quantity = (desired_quantity.min(available) / self.config.quantity_step).floor()
                    * self.config.quantity_step;
                let remaining = (desired_quantity - quantity).max(0.0);
                let filled_notional = quantity * entry_price * self.config.contract_multiplier;
                let fee = filled_notional * self.config.fee_bps / 10_000.0;
                let debit = filled_notional + fee;
                order_requested_quantity = Some(desired_quantity);
                order_remaining_quantity = Some(remaining);
                if debit <= self.cash && quantity.is_finite() && quantity > 0.0 {
                    self.cash -= debit; self.fees_paid += fee;
                    self.entries = self.entries.saturating_add(if self.position.is_none() { 1 } else { 0 });
                    if let Some(position) = self.position.as_mut() {
                        let total_quantity = position.quantity + quantity;
                        position.entry_price = ((position.entry_price * position.quantity)
                            + (entry_price * quantity)) / total_quantity;
                        position.quantity = total_quantity;
                        position.entry_fee += fee;
                        position.highest_bid = Some(position.highest_bid.unwrap_or(bid).max(bid));
                        position.stop_loss_price = self.config.stop_loss_bps
                            .map(|bps| position.entry_price * (1.0 - bps / 10_000.0));
                        position.take_profit_price = self.config.take_profit_bps
                            .map(|bps| position.entry_price * (1.0 + bps / 10_000.0));
                    } else {
                        self.position = Some(OpenPosition {
                            entry_ts_ms: event.ts_ms, entry_event_id: event.event_id.clone(),
                            strategy_version: strategy_version.to_owned(), quantity, entry_price,
                            entry_fee: fee,
                            stop_loss_price: self.config.stop_loss_bps.map(|bps| entry_price * (1.0 - bps / 10_000.0)),
                            take_profit_price: self.config.take_profit_bps.map(|bps| entry_price * (1.0 + bps / 10_000.0)),
                            trailing_stop_price: self.config.trailing_stop_bps.map(|bps| bid * (1.0 - bps / 10_000.0)),
                            highest_bid: Some(bid),
                        });
                    }
                    order_fill_quantity = Some(quantity);
                    order_fill_price = Some(entry_price);
                    order_fees = fee;
                    if remaining >= self.config.quantity_step {
                        self.pending = Some(PendingAction {
                            action: "buy".into(), signal_ts_ms: action.signal_ts_ms,
                            remaining_quantity: Some(remaining),
                        });
                        if let Some(context) = order_context.as_mut() { context.2 = "partially_filled".to_owned(); }
                        execution = "partially_filled_buy".into();
                    } else {
                        order_remaining_quantity = Some(0.0);
                        execution = if action.signal_ts_ms == event.ts_ms { "entered_long" } else { "filled_pending_buy" }.into();
                    }
                } else if quantity <= 0.0 && available >= 0.0 {
                    self.pending = Some(action.clone());
                    if let Some(context) = order_context.as_mut() { context.2 = "partially_filled".to_owned(); }
                    execution = "pending_buy_insufficient_depth".into();
                } else {
                    self.skipped_entries += 1;
                    if let Some(context) = order_context.as_mut() { context.2 = "rejected".to_owned(); }
                    execution = "skipped_insufficient_cash".into();
                }
            } else if action.action == "sell" {
                if let Some(mut open) = self.position.take() {
                    let exit_price = bid * (1.0 - self.config.slippage_bps / 10_000.0);
                    let desired_quantity = action.remaining_quantity.unwrap_or(open.quantity).min(open.quantity);
                    let available = match event.bid_size {
                        Some(size) if size.is_finite() && size >= 0.0 => size,
                        Some(_) => 0.0,
                        None => desired_quantity,
                    };
                    let fill_quantity = (desired_quantity.min(available) / self.config.quantity_step).floor()
                        * self.config.quantity_step;
                    let remaining_order_quantity = (desired_quantity - fill_quantity).max(0.0);
                    order_requested_quantity = Some(desired_quantity);
                    order_remaining_quantity = Some(remaining_order_quantity);
                    if fill_quantity > 0.0 {
                        let entry_fee = open.entry_fee * (fill_quantity / open.quantity);
                        let gross = fill_quantity * (exit_price - open.entry_price) * self.config.contract_multiplier;
                        let exit_fee = fill_quantity * exit_price * self.config.contract_multiplier * self.config.fee_bps / 10_000.0;
                        let net = gross - entry_fee - exit_fee;
                        self.cash += fill_quantity * exit_price * self.config.contract_multiplier - exit_fee;
                        self.fees_paid += exit_fee; self.realized_pnl += net;
                        self.exits = self.exits.saturating_add(1);
                        order_fill_quantity = Some(fill_quantity);
                        order_fill_price = Some(exit_price);
                        order_fees = exit_fee;
                        if net > 0.0 { self.wins = self.wins.saturating_add(1); self.net_winning_pnl += net; }
                        else if net < 0.0 { self.losses = self.losses.saturating_add(1); self.net_losing_pnl += -net; }
                        trade = Some(PaperTradeRecord {
                            cycle_id: cycle_id.to_owned(), symbol: self.config.symbol.clone(), venue: self.config.venue.clone(),
                            quote_currency: self.config.quote_currency.to_uppercase(), strategy_version: open.strategy_version.clone(),
                            entry_event_id: open.entry_event_id.clone(), exit_event_id: event.event_id.clone(), entry_ts_ms: open.entry_ts_ms,
                            exit_ts_ms: event.ts_ms, quantity: fill_quantity, contract_multiplier: self.config.contract_multiplier,
                            quantity_step: self.config.quantity_step, fee_bps: self.config.fee_bps, slippage_bps: self.config.slippage_bps,
                            reinvest_profits: self.config.reinvest_profits, entry_price: open.entry_price,
                            exit_price, gross_pnl: gross, fees: entry_fee + exit_fee, net_pnl: net,
                            return_pct: net / (fill_quantity * open.entry_price * self.config.contract_multiplier) * 100.0,
                            exit_reason: if remaining_order_quantity >= self.config.quantity_step {
                                "partial_exit".to_owned()
                            } else { exit_reason.unwrap_or("strategy_sell").to_owned() },
                        });
                        let remaining_position = (open.quantity - fill_quantity).max(0.0);
                        if remaining_position >= self.config.quantity_step {
                            open.quantity = remaining_position;
                            open.entry_fee = (open.entry_fee - entry_fee).max(0.0);
                            self.position = Some(open);
                            if remaining_order_quantity >= self.config.quantity_step {
                                self.pending = Some(PendingAction {
                                    action: "sell".into(), signal_ts_ms: action.signal_ts_ms,
                                    remaining_quantity: Some(remaining_order_quantity),
                                });
                                if let Some(context) = order_context.as_mut() { context.2 = "partially_filled".to_owned(); }
                                execution = "partially_filled_sell".into();
                            } else {
                                execution = "partially_closed_position".into();
                            }
                        } else {
                            order_remaining_quantity = Some(0.0);
                            execution = exit_reason.map(str::to_owned).unwrap_or_else(|| if action.signal_ts_ms == event.ts_ms { "exited_long" } else { "filled_pending_sell" }.into());
                        }
                    } else {
                        self.position = Some(open);
                        self.pending = Some(action.clone());
                        if let Some(context) = order_context.as_mut() { context.2 = "partially_filled".to_owned(); }
                        execution = "pending_sell_insufficient_depth".into();
                    }
                }
            }
        }
        if let Some((side, created_at_ms, mut status)) = order_context {
            if status == "filled" && order_fill_quantity.is_none() {
                status = if execution == "skipped_insufficient_cash" { "rejected" } else { "filled" }.to_owned();
            }
            let order_id = format!("poke:{}:{}:{}:{}", cycle_id, self.config.venue,
                self.config.symbol, created_at_ms);
            let order = PaperOrderLifecycle {
                order_id, side, status: status.clone(), created_at_ms,
                updated_at_ms: event.ts_ms, requested_quantity: order_requested_quantity,
                filled_quantity: order_fill_quantity, remaining_quantity: order_remaining_quantity,
                average_fill_price: order_fill_price, fees_paid: order_fees,
                reject_reason: (status == "rejected").then(|| "insufficient_cash_or_quantity".to_owned()),
            };
            self.latest_order = Some(order.clone());
            self.order_history.push(order);
            if self.order_history.len() > 100 { self.order_history.remove(0); }
        }
        let equity = self.equity();
        self.peak_equity = self.peak_equity.max(equity);
        if self.peak_equity > 0.0 {
            self.max_drawdown_pct = self.max_drawdown_pct.max((self.peak_equity - equity) / self.peak_equity * 100.0);
        }
        let spread_bps = match (event.bid, event.ask) {
            (Some(bid), Some(ask)) if bid + ask > 0.0 => Some((ask - bid) / ((ask + bid) / 2.0) * 10_000.0),
            _ => None,
        };
        let record = PaperMirrorRecord {
            cycle_id: cycle_id.to_owned(), event_id: event.event_id.clone(), venue: event.venue.clone(),
            symbol: event.symbol.clone(), quote_currency: self.config.quote_currency.to_uppercase(),
            contract_multiplier: self.config.contract_multiplier, quantity_step: self.config.quantity_step,
            notional_per_trade: self.config.notional_per_trade, reinvest_profits: self.config.reinvest_profits,
            fee_bps: self.config.fee_bps, slippage_bps: self.config.slippage_bps,
            ts_ms: event.ts_ms, strategy_version: strategy_version.to_owned(),
            config_fingerprint: decision.config_fingerprint.clone(), reject_reason: decision.reject_reason,
            bullish_weights: BTreeMap::new(), bearish_weights: BTreeMap::new(), action: decision.action.clone(),
            reason: adaptive_decision.map(|value| value.reason.clone()).unwrap_or_else(|| decision.rationale.clone()),
            adaptive_decision: adaptive_decision.map(|value| PokeAdaptiveDecisionSummary {
                instrument_id: value.instrument_id.clone(),
                venue_id: value.venue_id.clone(),
                schema_fingerprint: value.schema_fingerprint.clone(),
                action: value.action.clone(),
                score: value.score,
                edge_id: self.adaptive_edge.as_ref().map(|edge| edge.edge_id.clone()),
                edge_status: self.adaptive_edge.as_ref().map(|edge| edge.lifecycle_status.clone()),
                evidence_ready: value.evidence_readiness.ready,
                warmup_complete: value.warmup_complete,
                directional_outcomes_matured: value.directional_outcomes_matured,
                decision_eligible: value.temporal.decision_eligible,
                decision_horizon_windows: value.temporal.decision_horizon_windows,
                edge_validity_horizon_windows: value.temporal.edge_validity_horizon_windows,
                temporal_confidence: value.temporal.temporal_confidence,
            }),
            features: decision.features.clone(), attention: decision.attention.clone(),
            attended_features: decision.attended_features.clone(), decision_vector: decision.decision_vector,
            magnitude: decision.magnitude, angle_radians: decision.angle_radians, spread_bps, execution,
            equity, cash: self.cash, realized_pnl: self.realized_pnl, fees_paid: self.fees_paid,
            open_position: self.position.is_some(),
            order: self.latest_order.clone(),
        };
        (record, trade)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PokeAdaptiveDecisionSummary {
    pub instrument_id: String,
    pub venue_id: String,
    pub schema_fingerprint: String,
    pub action: String,
    pub score: f64,
    pub edge_id: Option<String>,
    pub edge_status: Option<String>,
    pub evidence_ready: bool,
    pub warmup_complete: bool,
    pub directional_outcomes_matured: u64,
    pub decision_eligible: bool,
    pub decision_horizon_windows: u64,
    pub edge_validity_horizon_windows: u64,
    pub temporal_confidence: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PaperMirrorRecord {
    pub cycle_id: String, pub event_id: String, pub venue: String, pub symbol: String,
    pub quote_currency: String, pub contract_multiplier: f64, pub quantity_step: f64,
    pub notional_per_trade: f64, pub reinvest_profits: bool, pub fee_bps: f64, pub slippage_bps: f64,
    pub ts_ms: i64, pub strategy_version: String,
    #[serde(default)] pub config_fingerprint: String,
    #[serde(default)] pub reject_reason: Option<RejectReason>,
    #[serde(default)] pub adaptive_decision: Option<PokeAdaptiveDecisionSummary>,
    pub bullish_weights: BTreeMap<String, f64>, pub bearish_weights: BTreeMap<String, f64>, pub action: String,
    pub reason: String, pub features: BTreeMap<String, f64>, pub attention: Vec<Vec<f64>>,
    pub attended_features: Vec<f64>, pub decision_vector: [f64; 2], pub magnitude: f64,
    pub angle_radians: f64, pub spread_bps: Option<f64>, pub execution: String,
    #[serde(default)] pub order: Option<PaperOrderLifecycle>,
    pub equity: f64, pub cash: f64, pub realized_pnl: f64, pub fees_paid: f64, pub open_position: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PaperTradeRecord {
    pub cycle_id: String, pub symbol: String, pub venue: String, pub quote_currency: String,
    pub strategy_version: String, pub entry_event_id: String, pub exit_event_id: String,
    pub entry_ts_ms: i64, pub exit_ts_ms: i64, pub quantity: f64, pub contract_multiplier: f64,
    pub quantity_step: f64, pub fee_bps: f64, pub slippage_bps: f64, pub reinvest_profits: bool, pub entry_price: f64,
    pub exit_price: f64, pub gross_pnl: f64, pub fees: f64, pub net_pnl: f64,
    pub return_pct: f64, pub exit_reason: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct PaperOpenPositionSnapshot {
    pub entry_ts_ms: i64, pub entry_event_id: String, pub strategy_version: String, pub quantity: f64, pub contract_multiplier: f64, pub entry_price: f64, pub entry_fee: f64,
    pub stop_loss_price: Option<f64>, pub take_profit_price: Option<f64>, pub trailing_stop_price: Option<f64>,
    pub unrealized_pnl: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct PaperAccountSnapshot {
    pub symbol: String, pub venue: String, pub quote_currency: String,
    pub contract_multiplier: f64, pub quantity_step: f64,
    pub initial_cash: f64, pub cash: f64, pub equity: f64, pub net_pnl: f64,
    pub realized_pnl: f64, pub unrealized_pnl: f64, pub fees_paid: f64, pub max_drawdown_pct: f64,
    pub events: u64, pub decisions: u64, pub buy_signals: u64, pub sell_signals: u64,
    pub wait_signals: u64, pub entries: u64, pub exits: u64, pub wins: u64, pub losses: u64,
    pub win_rate_pct: f64, pub net_winning_pnl: f64, pub net_losing_pnl: f64, pub profit_factor: Option<f64>, pub skipped_entries: u64,
    pub has_open_position: bool, pub open_position: Option<PaperOpenPositionSnapshot>, pub pending_action: Option<String>,
    pub adaptive_edge_status: Option<String>,
    pub latest_adaptive_decision: Option<crate::adaptive_mechanics::AdaptiveMechanicsDecision>,
    pub latest_order: Option<PaperOrderLifecycle>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PaperSessionSnapshot {
    pub cycle_id: Option<String>, pub active: bool, pub paused: bool, pub accounts: Vec<PaperAccountSnapshot>,
    pub live_execution_enabled: bool, pub note: &'static str,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct PaperSession {
    cycle_id: Option<String>,
    active: bool,
    #[serde(default)]
    paused: bool,
    accounts: BTreeMap<String, PaperAccount>,
}

impl PaperSession {
    pub fn start(cycle_id: String, configs: &[PaperAccountConfig]) -> Result<Self, String> {
        if configs.is_empty() { return Err("add at least one paper account before starting a paper cycle".into()); }
        if configs.len() > 50 { return Err("a paper cycle supports at most 50 configured instruments".into()); }
        let mut accounts = BTreeMap::new();
        for config in configs {
            config.validate()?;
            let key = config.key();
            if accounts.contains_key(&key) { return Err(format!("duplicate paper account for {}", key)); }
            accounts.insert(key, PaperAccount::new(config.clone()));
        }
        Ok(Self { cycle_id: Some(cycle_id), active: true, paused: false, accounts })
    }
    pub fn stop(&mut self) { self.active = false; self.paused = false; }
    pub fn pause(&mut self) { if self.active { self.paused = true; } }
    pub fn resume(&mut self) { if self.active { self.paused = false; } }
    pub fn is_active(&self) -> bool { self.active && !self.paused }
    pub fn is_paused(&self) -> bool { self.active && self.paused }

    /// Stable virtual worker identities for this session. The cycle ID is
    /// namespaced as a Poke-only account and never aliases a broker account.
    pub fn instrument_worker_keys(&self, owner_uid: &str) -> Vec<InstrumentWorkerKey> {
        let Some(cycle_id) = self.cycle_id.as_deref() else { return Vec::new(); };
        if !self.active || owner_uid.trim().is_empty() { return Vec::new(); }
        self.accounts.values().map(|account| InstrumentWorkerKey {
            owner: owner_uid.to_owned(),
            broker: account.config.venue.clone(),
            account: format!("poke:{cycle_id}"),
            instrument: account.config.symbol.clone(),
        }).collect()
    }

    pub fn cycle_id_owned(&self) -> Option<String> { self.cycle_id.clone() }
    #[allow(dead_code)]
    pub fn cycle_id(&self) -> Option<&str> { self.cycle_id.as_deref() }
    #[allow(dead_code)]
    pub fn has_unsettled_state(&self) -> bool {
        self.accounts.values().any(|account| account.position.is_some() || account.pending.is_some())
    }
    pub fn observe_adaptive_tick(
        &mut self,
        event: &MarketEvent,
        schema: &crate::adaptive_mechanics::AdaptiveVariableSchema,
        tick: &crate::adaptive_mechanics::AdaptiveTickSnapshot,
        config: &crate::adaptive_mechanics::AdaptiveMechanicsConfig,
    ) -> Result<Option<crate::adaptive_mechanics::AdaptiveMechanicsDecision>, String> {
        if !self.is_active() { return Ok(None); }
        let key = format!("{}::{}", event.venue, event.symbol);
        let Some(account) = self.accounts.get_mut(&key) else { return Ok(None); };
        account.observe_adaptive_tick(event, schema, tick, config)
    }

    pub fn process_event(&mut self, event: &MarketEvent, decision: &Signal, strategy_version: &str) -> Option<(PaperMirrorRecord, Option<PaperTradeRecord>)> {
        self.process_event_internal(event, decision, strategy_version, None, false)
    }

    pub fn process_event_with_adaptive_decision(
        &mut self,
        event: &MarketEvent,
        decision: &Signal,
        strategy_version: &str,
        adaptive_decision: Option<&crate::adaptive_mechanics::AdaptiveMechanicsDecision>,
    ) -> Option<(PaperMirrorRecord, Option<PaperTradeRecord>)> {
        self.process_event_internal(event, decision, strategy_version, adaptive_decision, true)
    }

    fn process_event_internal(
        &mut self,
        event: &MarketEvent,
        decision: &Signal,
        strategy_version: &str,
        adaptive_decision: Option<&crate::adaptive_mechanics::AdaptiveMechanicsDecision>,
        require_poke_decision: bool,
    ) -> Option<(PaperMirrorRecord, Option<PaperTradeRecord>)> {
        if !self.is_active() { return None; }
        let key = format!("{}::{}", event.venue, event.symbol);
        let account = self.accounts.get_mut(&key)?;
        if event.event_id.trim().is_empty() || event.ts_ms <= 0 {
            return None;
        }
        let event_key = (event.ts_ms, event.event_id.as_str());
        if account.last_event_ts_ms.zip(account.last_event_id.as_deref())
            .is_some_and(|previous| event_key <= previous)
        {
            return None;
        }
        account.last_event_ts_ms = Some(event.ts_ms);
        account.last_event_id = Some(event.event_id.clone());
        let cycle_id = self.cycle_id.as_deref().unwrap_or("unknown");
        let mut poke_signal = decision.clone();
        if require_poke_decision {
            // Poke is fail-closed: a missing/invalid Poke-owned adaptive decision
            // cannot fall back to the shared Live signal.
            poke_signal.action = adaptive_decision.map(|value| value.action.as_str())
                .filter(|action| matches!(*action, "buy" | "sell"))
                .unwrap_or("neutral").to_owned();
            if let Some(adaptive) = adaptive_decision {
                poke_signal.rationale = adaptive.reason.clone();
                poke_signal.score = adaptive.score;
            } else {
                poke_signal.rationale = "Poke-owned adaptive decision unavailable; execution held neutral".to_owned();
            }
        }
        Some(account.process(event, &poke_signal, cycle_id, strategy_version, adaptive_decision))
    }
    pub fn snapshot(&self) -> PaperSessionSnapshot {
        let accounts = self.accounts.values().map(|account| {
            let equity = account.equity();
            PaperAccountSnapshot {
                symbol: account.config.symbol.clone(), venue: account.config.venue.clone(),
                quote_currency: account.config.quote_currency.to_uppercase(),
                contract_multiplier: account.config.contract_multiplier, quantity_step: account.config.quantity_step,
                initial_cash: account.config.initial_cash, cash: account.cash, equity,
                net_pnl: equity - account.config.initial_cash, realized_pnl: account.realized_pnl,
                unrealized_pnl: account.unrealized_pnl(), fees_paid: account.fees_paid, max_drawdown_pct: account.max_drawdown_pct,
                events: account.events, decisions: account.decisions, buy_signals: account.buy_signals,
                sell_signals: account.sell_signals, wait_signals: account.wait_signals,
                entries: account.entries, exits: account.exits, wins: account.wins, losses: account.losses,
                win_rate_pct: if account.exits > 0 { account.wins as f64 / account.exits as f64 * 100.0 } else { 0.0 },
                net_winning_pnl: account.net_winning_pnl, net_losing_pnl: account.net_losing_pnl,
                profit_factor: if account.net_losing_pnl > 0.0 { Some(account.net_winning_pnl / account.net_losing_pnl) } else { None },
                skipped_entries: account.skipped_entries,
                has_open_position: account.position.is_some(),
                open_position: account.position.as_ref().map(|position| PaperOpenPositionSnapshot {
                    entry_ts_ms: position.entry_ts_ms, entry_event_id: position.entry_event_id.clone(), strategy_version: position.strategy_version.clone(),
                    quantity: position.quantity, contract_multiplier: account.config.contract_multiplier, entry_price: position.entry_price,
                    entry_fee: position.entry_fee, stop_loss_price: position.stop_loss_price, take_profit_price: position.take_profit_price,
                    trailing_stop_price: position.trailing_stop_price, unrealized_pnl: account.unrealized_pnl(),
                }),
                pending_action: account.pending.as_ref().map(|pending| pending.action.clone()),
                adaptive_edge_status: account.adaptive_edge.as_ref().map(|edge| edge.lifecycle_status.clone()),
                latest_adaptive_decision: account.latest_adaptive_decision.clone(),
                latest_order: account.latest_order.clone(),
            }
        }).collect();
        PaperSessionSnapshot {
            cycle_id: self.cycle_id.clone(), active: self.is_active(), paused: self.is_paused(), accounts,
            live_execution_enabled: false,
            note: "Isolated quote-currency paper ledgers; marketable fills use observed bid/ask plus configured slippage and fees. No broker orders are sent.",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use qoin_vector_engine::{Decision, DecisionDiagnostics};
    fn config() -> PaperAccountConfig {
        PaperAccountConfig { symbol: "BTCUSDT".into(), venue: "venue-a".into(), quote_currency: "USDT".into(),
            initial_cash: 20_000.0, notional_per_trade: 2_000.0, contract_multiplier: 1.0, quantity_step: 0.000001, reinvest_profits: true, fee_bps: 10.0, slippage_bps: 5.0,
            stop_loss_bps: None, take_profit_bps: None, trailing_stop_bps: None }
    }
    fn event(ts_ms: i64, bid: Option<f64>, ask: Option<f64>) -> MarketEvent {
        MarketEvent { event_id: format!("e{ts_ms}"), venue: "venue-a".into(), symbol: "BTCUSDT".into(),
            event_type: "book".into(), ts_ms, price: None, size: None, side: None, bid, ask,
            bid_size: None, ask_size: None, funding_rate: None, open_interest: None, liquidation_side: None }
    }
    fn decision(action: &'static str) -> Signal {
        let decision = match action {
            "buy" => Decision::Buy,
            "sell" => Decision::Sell,
            _ => Decision::Wait,
        };
        Signal {
            decision,
            action: action.to_owned(),
            score: 1.0,
            alignment: 1.0,
            angle_radians: 0.1,
            angle_degrees: 5.7295779513,
            active_force_count: 7,
            strategy_version: "test-v1".into(),
            config_fingerprint: "0000000000000001".into(),
            reject_reason: None,
            rationale: "paper-session test signal".into(),
            feature_names: vec![],
            raw_inputs: BTreeMap::new(),
            features: BTreeMap::new(),
            attention: vec![],
            attend: vec![],
            pulse: [0.0, 0.0],
            attended_features: vec![],
            feature_trace: vec![],
            decision_vector: [0.8, 0.1],
            magnitude: 0.8,
            interaction_contribution: 0.0,
            diagnostics: DecisionDiagnostics {
                spread_present: true,
                spread_within_limit: true,
                spread_fresh: true,
                alignment_passed: true,
                magnitude_passed: true,
                angle_passed: true,
                active_force_count: 7,
                spread_limit_bps: 20.0,
                signal_threshold: 0.1,
                alignment_threshold: 0.1,
                angle_limit_radians: 0.5,
            },
        }
    }
    #[test]
    fn poke_worker_identity_isolated_by_owner_and_session_and_survives_restore() {
        let first = PaperSession::start("cycle-owner-a".into(), &[config()]).unwrap();
        let second = PaperSession::start("cycle-owner-b".into(), &[config()]).unwrap();
        let first_key = first.instrument_worker_keys("owner-a").pop().unwrap();
        let second_key = second.instrument_worker_keys("owner-b").pop().unwrap();
        assert_eq!(first_key.owner, "owner-a");
        assert_eq!(first_key.broker, "venue-a");
        assert_eq!(first_key.instrument, "BTCUSDT");
        assert_eq!(first_key.account, "poke:cycle-owner-a");
        assert_ne!(first_key, second_key);
        let restored: PaperSession = serde_json::from_slice(
            &serde_json::to_vec(&first).unwrap(),
        ).unwrap();
        assert_eq!(restored.instrument_worker_keys("owner-a"), vec![first_key]);
    }

    #[test]
    fn poke_worker_identity_is_virtual_and_never_uses_a_real_broker_account() {
        let session = PaperSession::start("cycle-virtual".into(), &[config()]).unwrap();
        let key = session.instrument_worker_keys("owner").pop().unwrap();
        assert!(key.account.starts_with("poke:"));
        assert_ne!(key.account, "venue-a");
        assert_eq!(key.owner, "owner");
    }

    #[test]
    fn production_poke_path_holds_neutral_without_its_own_adaptive_decision() {
        let mut session = PaperSession::start("cycle-poke-fail-closed".into(), &[config()]).unwrap();
        let (record, trade) = session.process_event_with_adaptive_decision(
            &event(1, Some(99.9), Some(100.1)),
            &decision("buy"),
            "test-v1",
            None,
        ).unwrap();
        assert_eq!(record.action, "neutral");
        assert_eq!(record.execution, "no_action");
        assert!(trade.is_none());
        assert!(!session.snapshot().accounts[0].has_open_position);
    }

    #[test]
    fn stop_loss_closes_only_on_a_later_observed_bid() {
        let mut cfg = config();
        cfg.stop_loss_bps = Some(100.0);
        let mut session = PaperSession::start("cycle-stop-loss".into(), &[cfg]).unwrap();
        session.process_event(&event(1, Some(100.0), Some(100.1)), &decision("buy"), "v1").unwrap();
        let (_, trade) = session.process_event(&event(2, Some(98.9), Some(99.0)), &decision("wait"), "v1").unwrap();
        assert_eq!(trade.unwrap().exit_reason, "stop_loss");
        assert!(!session.snapshot().accounts[0].has_open_position);
    }

    #[test]
    fn take_profit_closes_only_on_an_observed_market_quote() {
        let mut cfg = config();
        cfg.take_profit_bps = Some(100.0);
        let mut session = PaperSession::start("cycle-take-profit".into(), &[cfg]).unwrap();
        session.process_event(&event(1, Some(100.0), Some(100.1)), &decision("buy"), "v1").unwrap();
        let (_, trade) = session.process_event(&event(2, Some(101.2), Some(101.3)), &decision("wait"), "v1").unwrap();
        assert_eq!(trade.unwrap().exit_reason, "take_profit");
        assert!(!session.snapshot().accounts[0].has_open_position);
    }

    #[test]
    fn trailing_stop_only_moves_up_and_exits_on_a_later_observed_bid() {
        let mut cfg = config();
        cfg.trailing_stop_bps = Some(100.0);
        let mut session = PaperSession::start("cycle-trailing-stop".into(), &[cfg]).unwrap();
        session.process_event(&event(1, Some(100.0), Some(100.1)), &decision("buy"), "v1").unwrap();
        session.process_event(&event(2, Some(102.0), Some(102.1)), &decision("wait"), "v1").unwrap();
        let (_, trade) = session.process_event(&event(3, Some(100.9), Some(101.0)), &decision("wait"), "v1").unwrap();
        assert_eq!(trade.unwrap().exit_reason, "trailing_stop");
        assert!(!session.snapshot().accounts[0].has_open_position);
    }

    #[test]
    fn pause_blocks_event_processing_and_resume_reopens_the_same_ledger() {
        let mut session = PaperSession::start("cycle-pause".into(), &[config()]).unwrap();
        let before = session.snapshot().accounts[0].events;
        session.pause();
        assert!(session.is_paused());
        assert!(!session.is_active());
        let encoded = serde_json::to_vec(&session).unwrap();
        let mut restored: PaperSession = serde_json::from_slice(&encoded).unwrap();
        assert!(restored.is_paused());
        assert!(restored.process_event(&event(1, Some(100.0), Some(100.1)), &decision("buy"), "v1").is_none());
        assert_eq!(restored.snapshot().accounts[0].events, before);
        restored.resume();
        assert!(restored.is_active());
        assert!(!restored.is_paused());
        assert!(restored.process_event(&event(2, Some(100.0), Some(100.1)), &decision("buy"), "v1").is_some());
    }

    #[test]
    fn paper_account_fills_only_on_observed_two_sided_quote_and_closes_on_sell() {
        let mut session = PaperSession::start("cycle-1".into(), &[config()]).unwrap();
        let (entry, trade) = session.process_event(&event(1000, Some(99.9), Some(100.1)), &decision("buy"), "test-v1").unwrap();
        assert_eq!(entry.execution, "entered_long");
        assert_eq!(entry.order.as_ref().unwrap().status, "filled");
        assert!(entry.order.as_ref().unwrap().filled_quantity.unwrap() > 0.0);
        assert!(trade.is_none());
        let (exit, trade) = session.process_event(&event(2000, Some(101.0), Some(101.2)), &decision("sell"), "test-v1").unwrap();
        assert_eq!(exit.execution, "exited_long");
        assert_eq!(exit.order.as_ref().unwrap().status, "filled");
        assert!(exit.order.as_ref().unwrap().average_fill_price.unwrap() > 0.0);
        assert!(trade.unwrap().net_pnl.is_finite());
        let snapshot = session.snapshot();
        assert_eq!(snapshot.accounts[0].entries, 1);
        assert_eq!(snapshot.accounts[0].exits, 1);
        assert!(!snapshot.accounts[0].has_open_position);
    }
    #[test]
    fn simulated_orders_partially_fill_against_observed_quote_depth() {
        let mut session = PaperSession::start("cycle-depth-fills".into(), &[config()]).unwrap();
        let mut entry = event(1_000, Some(99.9), Some(100.1));
        entry.ask_size = Some(0.01);
        let (first, _) = session.process_event(&entry, &decision("buy"), "v1").unwrap();
        assert_eq!(first.order.as_ref().unwrap().status, "partially_filled");
        assert!((first.order.as_ref().unwrap().filled_quantity.unwrap() - 0.01).abs() < 1e-9);
        assert!(first.order.as_ref().unwrap().remaining_quantity.unwrap() > 0.0);
        assert!((session.snapshot().accounts[0].open_position.as_ref().unwrap().quantity - 0.01).abs() < 1e-9);

        let mut next = event(2_000, Some(99.9), Some(100.1));
        next.ask_size = Some(0.02);
        let (second, _) = session.process_event(&next, &decision("wait"), "v1").unwrap();
        assert_eq!(second.order.as_ref().unwrap().status, "partially_filled");
        assert!((session.snapshot().accounts[0].open_position.as_ref().unwrap().quantity - 0.03).abs() < 1e-9);

        let mut exit = event(3_000, Some(101.0), Some(101.1));
        exit.bid_size = Some(0.005);
        let (partial_exit, trade) = session.process_event(&exit, &decision("sell"), "v1").unwrap();
        assert_eq!(partial_exit.order.as_ref().unwrap().status, "partially_filled");
        assert_eq!(trade.unwrap().exit_reason, "partial_exit");
        assert!((session.snapshot().accounts[0].open_position.as_ref().unwrap().quantity - 0.025).abs() < 1e-9);

        let mut next_exit = event(4_000, Some(101.0), Some(101.1));
        next_exit.bid_size = Some(0.01);
        let (continued_exit, _) = session.process_event(&next_exit, &decision("wait"), "v1").unwrap();
        assert_eq!(continued_exit.order.as_ref().unwrap().status, "partially_filled");
        assert!((session.snapshot().accounts[0].open_position.as_ref().unwrap().quantity - 0.015).abs() < 1e-9);
    }

    #[test]
    fn pending_simulated_order_is_durable_and_opposite_signal_cancels_it() {
        let mut session = PaperSession::start("cycle-order-state".into(), &[config()]).unwrap();
        let (queued, _) = session.process_event(
            &event(10, None, None), &decision("buy"), "v1",
        ).unwrap();
        assert_eq!(queued.order.as_ref().unwrap().status, "pending_market_data");
        assert!(queued.order.as_ref().unwrap().filled_quantity.is_none());

        let (cancelled, _) = session.process_event(
            &event(20, None, None), &decision("sell"), "v1",
        ).unwrap();
        assert_eq!(cancelled.execution, "cancelled_pending_buy");
        assert_eq!(cancelled.order.as_ref().unwrap().status, "cancelled");
        let restored: PaperSession = serde_json::from_slice(
            &serde_json::to_vec(&session).unwrap(),
        ).unwrap();
        let latest = restored.snapshot().accounts[0].latest_order.clone().unwrap();
        assert_eq!(latest.status, "cancelled");
        assert_eq!(latest.side, "buy");
    }

    #[test]
    fn duplicate_and_out_of_order_events_cannot_execute_twice() {
        let mut session = PaperSession::start("cycle-idempotent".into(), &[config()]).unwrap();
        let first = event(1_000, Some(99.9), Some(100.1));
        let (entry, _) = session.process_event(&first, &decision("buy"), "test-v1").unwrap();
        assert_eq!(entry.execution, "entered_long");

        // A broker/feed retry of the same event must not increment counters
        // or create another fill after the session state has been persisted.
        assert!(session.process_event(&first, &decision("buy"), "test-v1").is_none());

        // A late event older than the last accepted source key is also ignored.
        let stale = event(900, Some(98.9), Some(99.1));
        assert!(session.process_event(&stale, &decision("sell"), "test-v1").is_none());

        let snapshot = session.snapshot();
        assert_eq!(snapshot.accounts[0].events, 1);
        assert_eq!(snapshot.accounts[0].entries, 1);
        assert_eq!(snapshot.accounts[0].exits, 0);
        assert!(snapshot.accounts[0].has_open_position);
    }

    #[test]
    fn persisted_event_watermark_survives_session_serialization() {
        let mut session = PaperSession::start("cycle-recovery".into(), &[config()]).unwrap();
        let first = event(1_000, Some(99.9), Some(100.1));
        session.process_event(&first, &decision("buy"), "test-v1").unwrap();

        let encoded = serde_json::to_vec(&session).unwrap();
        let mut restored: PaperSession = serde_json::from_slice(&encoded).unwrap();
        assert!(restored.process_event(&first, &decision("buy"), "test-v1").is_none());
        assert_eq!(restored.snapshot().accounts[0].events, 1);
        assert_eq!(restored.snapshot().accounts[0].entries, 1);
    }

    #[test]
    fn no_quote_queues_signal_and_next_valid_quote_fills() {
        let mut session = PaperSession::start("cycle-1".into(), &[config()]).unwrap();
        let (queued, _) = session.process_event(&event(1000, None, None), &decision("buy"), "test-v1").unwrap();
        assert_eq!(queued.execution, "queued_buy_waiting_for_quote");
        let (filled, _) = session.process_event(&event(2000, Some(99.9), Some(100.1)), &decision("wait"), "test-v1").unwrap();
        assert_eq!(filled.execution, "filled_pending_buy");
    }
    #[test]
    fn applies_contract_multiplier_and_rounds_to_venue_quantity_step() {
        let mut instrument = config();
        instrument.contract_multiplier = 10.0;
        instrument.quantity_step = 0.5;
        let mut session = PaperSession::start("cycle-multiplier".into(), &[instrument]).unwrap();
        session.process_event(&event(1_000, Some(99.9), Some(100.1)), &decision("buy"), "test-v1").unwrap();
        let (_, trade) = session.process_event(&event(2_000, Some(101.0), Some(101.2)), &decision("sell"), "test-v1").unwrap();
        let trade = trade.unwrap();
        assert_eq!(trade.quantity, 1.5);
        assert_eq!(trade.contract_multiplier, 10.0);
        assert!((trade.gross_pnl - 11.99175).abs() < 1e-8);
        let snapshot = session.snapshot();
        assert!((snapshot.accounts[0].cash - (20_000.0 + trade.net_pnl)).abs() < 1e-8);
        assert_eq!(snapshot.accounts[0].wins, 1);
        assert_eq!(snapshot.accounts[0].losses, 0);
        assert!((snapshot.accounts[0].win_rate_pct - 100.0).abs() < 1e-8);
    }

    #[test]
    fn paused_session_preserves_open_positions_for_same_cycle_resume() {
        let mut session = PaperSession::start("cycle-resume".into(), &[config()]).unwrap();
        session.process_event(&event(1_000, Some(99.9), Some(100.1)), &decision("buy"), "test-v1").unwrap();
        assert!(session.has_unsettled_state());
        session.stop();
        assert!(!session.is_active());
        assert_eq!(session.cycle_id(), Some("cycle-resume"));
        session.resume();
        assert!(session.is_active());
        assert!(session.snapshot().accounts[0].has_open_position);
        session.process_event(&event(2_000, Some(101.0), Some(101.2)), &decision("sell"), "test-v1").unwrap();
        assert!(!session.has_unsettled_state());
    }

    #[test]
    fn rejects_duplicate_and_overallocated_accounts() {
        assert!(PaperSession::start("cycle".into(), &[config(), config()]).is_err());
        let mut invalid = config(); invalid.notional_per_trade = 20_001.0;
        assert!(PaperSession::start("cycle".into(), &[invalid]).is_err());
    }
}
