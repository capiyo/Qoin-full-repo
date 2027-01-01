//! Forward, event-driven paper execution for the operating-cycle session.
//! This module never submits broker orders. Each configured venue/symbol pair
//! has an isolated quote-currency ledger; capital is never silently shared
//! across instruments or currencies.
use crate::MarketEvent;
use qoin_vector_engine::{Decision, RejectReason, Signal};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use crate::instrument_workers::InstrumentWorkerKey;

/// A causal, owner/session-scoped instruction emitted by the Scanner's
/// Adaptive Mechanics stage and consumed by Poke's paper risk/execution stage.
/// It is bound to one accepted provider event and cannot be replayed for a
/// different instrument, owner, session, or later event.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScannerPokeDecision {
    pub decision_id: String,
    pub owner_uid: String,
    pub cycle_id: String,
    pub venue_id: String,
    pub instrument_id: String,
    pub source_event_id: String,
    pub decision_at_ms: i64,
    pub expires_at_ms: i64,
    pub source: String,
    pub adaptive_decision: crate::adaptive_mechanics::AdaptiveMechanicsDecision,
}

impl ScannerPokeDecision {
    fn valid_for(&self, owner_uid: &str, cycle_id: &str, event: &MarketEvent) -> bool {
        !owner_uid.trim().is_empty()
            && self.owner_uid == owner_uid
            && self.cycle_id == cycle_id
            && self.venue_id.eq_ignore_ascii_case(&event.venue)
            && self.instrument_id.eq_ignore_ascii_case(&event.symbol)
            && self.source_event_id == event.event_id
            && self.decision_at_ms == event.ts_ms
            && self.expires_at_ms >= event.ts_ms
            && self.expires_at_ms.saturating_sub(self.decision_at_ms) <= 120_000
            && self.source == "scanner_adaptive_mechanics"
            && self.adaptive_decision.venue_id.eq_ignore_ascii_case(&event.venue)
            && self.adaptive_decision.instrument_id.eq_ignore_ascii_case(&event.symbol)
    }
}

fn adaptive_edge_requires_position_exit(
    entry_edge_id: Option<&str>,
    current_edge_id: &str,
    lifecycle_status: &str,
    decision_eligible_at_ms: Option<i64>,
    event_time_ms: i64,
) -> bool {
    entry_edge_id.is_some_and(|entry_id| {
        entry_id != current_edge_id
            || lifecycle_status != "VALIDATED"
            || !decision_eligible_at_ms.is_some_and(|eligible_at| eligible_at <= event_time_ms)
    })
}

fn poke_execution_rejection(signal: &Signal) -> Option<RejectReason> {
    match signal.reject_reason {
        Some(RejectReason::SpreadMissingOrWide) => Some(RejectReason::SpreadMissingOrWide),
        Some(RejectReason::SpreadStale) => Some(RejectReason::SpreadStale),
        _ if !signal.diagnostics.spread_present || !signal.diagnostics.spread_within_limit =>
            Some(RejectReason::SpreadMissingOrWide),
        _ if !signal.diagnostics.spread_fresh => Some(RejectReason::SpreadStale),
        // Directional/magnitude rejections belong to the shared Live vector
        // signal. Poke has its own eligible adaptive direction and must not
        // inherit another learner's directional rejection.
        _ => None,
    }
}

fn build_poke_signal(
    event: &MarketEvent,
    adaptive: Option<&crate::adaptive_mechanics::AdaptiveMechanicsDecision>,
) -> (Signal, String) {
    // Poke uses only the provider quote and its own Scanner decision. Live
    // directional output and Live spread diagnostics are never execution inputs.
    let (spread_present, spread_within_limit, quote_available, reject_reason) =
        match (event.bid, event.ask) {
            (None, None) => (false, false, false, None),
            (Some(bid), Some(ask))
                if bid.is_finite() && ask.is_finite() && bid > 0.0 && ask >= bid =>
            {
                let midpoint = (bid + ask) / 2.0;
                let spread = if midpoint > 0.0 { (ask - bid) / midpoint * 10_000.0 } else { f64::INFINITY };
                let within = spread.is_finite() && spread <= 25.0;
                (true, within, true, (!within).then_some(RejectReason::SpreadMissingOrWide))
            }
            _ => (false, false, false, Some(RejectReason::SpreadMissingOrWide)),
        };
    let mut signal = Signal {
        decision: Decision::Wait, action: "neutral".to_owned(), score: 0.0,
        alignment: 0.0, angle_radians: 0.0, angle_degrees: 0.0,
        active_force_count: 0, strategy_version: "poke-adaptive-unavailable".to_owned(),
        config_fingerprint: "poke-provider-quote-gate-v1".to_owned(), reject_reason,
        rationale: "Poke awaits its own eligible Scanner decision and a valid provider quote".to_owned(),
        feature_names: Vec::new(), raw_inputs: BTreeMap::new(), features: BTreeMap::new(),
        attention: Vec::new(), attend: Vec::new(), pulse: [0.0, 0.0],
        attended_features: Vec::new(), feature_trace: Vec::new(),
        decision_vector: [0.0, 0.0], magnitude: 0.0, interaction_contribution: 0.0,
        diagnostics: qoin_vector_engine::DecisionDiagnostics {
            spread_present, spread_within_limit, spread_fresh: true,
            alignment_passed: false, magnitude_passed: false, angle_passed: false,
            active_force_count: 0, spread_limit_bps: 25.0,
            signal_threshold: 0.0, alignment_threshold: 0.0,
            angle_limit_radians: std::f64::consts::PI,
        },
    };
    let eligible = adaptive.filter(|value| {
        quote_available && spread_within_limit
            && value.instrument_id.eq_ignore_ascii_case(&event.symbol)
            && value.venue_id.eq_ignore_ascii_case(&event.venue)
            && value.evidence_readiness.ready && value.evidence_readiness.data_fresh
            && value.warmup_complete && value.temporal.decision_eligible
            && value.score.is_finite()
            && value.directional_contributions.iter().all(|part| part.is_finite())
            && matches!(value.action.as_str(), "buy" | "sell")
    });
    if let Some(value) = eligible {
        signal.decision = if value.action == "buy" { Decision::Buy } else { Decision::Sell };
        signal.action = value.action.clone();
        signal.score = value.score;
        signal.rationale = value.reason.clone();
        signal.strategy_version = format!("poke-adaptive:{}", value.schema_fingerprint);
        signal.config_fingerprint = value.schema_fingerprint.clone();
        signal.feature_names = value.feature_names.clone();
        signal.features = value.feature_names.iter().zip(value.feature_values.iter())
            .filter_map(|(name, feature)| match feature {
                Some(number) if number.is_finite() => Some((name.clone(), *number)),
                _ => None,
            }).collect();
        signal.attended_features = value.attended_features.iter().copied()
            .filter(|number| number.is_finite()).collect();
        let mut vector = [0.0_f64, 0.0_f64];
        for part in &value.directional_contributions {
            if *part >= 0.0 { vector[0] += *part; } else { vector[1] += part.abs(); }
        }
        if vector == [0.0, 0.0] {
            vector = [value.score.max(0.0), (-value.score).max(0.0)];
        }
        if !vector.iter().all(|part| part.is_finite()) {
            signal.reject_reason = Some(RejectReason::LowMagnitude);
            signal.rationale = "Poke adaptive directional pressure is non-finite".to_owned();
            return (signal, "poke-adaptive-invalid-directional-pressure".to_owned());
        }
        signal.decision_vector = vector;
        signal.magnitude = value.score.abs();
        signal.angle_radians = vector[1].atan2(vector[0]);
        signal.angle_degrees = signal.angle_radians.to_degrees();
        signal.active_force_count = value.feature_names.len();
        signal.pulse = vector;
        signal.diagnostics.active_force_count = value.feature_names.len();
        (signal, format!("poke-adaptive:{}", value.schema_fingerprint))
    } else {
        signal.rationale = adaptive.map(|value| value.reason.clone())
            .unwrap_or_else(|| "Poke-owned Scanner decision unavailable; execution held neutral".to_owned());
        (signal, "poke-adaptive-unavailable".to_owned())
    }
}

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
    // Deliberately required: absent transaction-cost input must not become a
    // fabricated zero or a silent default assumption during JSON deserialization.
    pub fee_bps: f64,
    pub slippage_bps: f64,
    #[serde(default)]
    pub stop_loss_bps: Option<f64>,
    #[serde(default)]
    pub take_profit_bps: Option<f64>,
    #[serde(default)]
    pub trailing_stop_bps: Option<f64>,
    /// Optional owner-configured account drawdown threshold. No limit is
    /// assumed when this field is absent.
    #[serde(default)]
    pub max_drawdown_pct_limit: Option<f64>,
    #[serde(default)]
    pub execution_latency_ms: i64,
    #[serde(default = "default_order_ttl_ms")]
    pub max_order_age_ms: i64,
    #[serde(default = "default_activity_unit")]
    pub activity_unit: crate::adaptive_timing::ActivityUnit,
    #[serde(default)]
    pub activity_threshold: Option<f64>,
    /// SHA-256 of the complete canonical provider instrument definition used
    /// to resolve this account. A changed contract invalidates saved workers.
    #[serde(default)]
    pub provider_metadata_fingerprint: Option<String>,
    #[serde(default)]
    pub funding_interval_ms: Option<i64>,
    #[serde(default)]
    pub cost_overrides: crate::providers::cost_schedule::ProviderCostOverrides,
    #[serde(default)]
    pub cost_schedule: Option<crate::providers::cost_schedule::ProviderCostSchedule>,
}
fn default_multiplier() -> f64 { 1.0 }
fn default_quantity_step() -> f64 { 0.000001 }
fn default_true() -> bool { true }
fn default_order_ttl_ms() -> i64 { 60_000 }
fn default_activity_unit() -> crate::adaptive_timing::ActivityUnit {
    crate::adaptive_timing::ActivityUnit::Ticks
}

fn floor_to_quantity_step(value: f64, step: f64) -> f64 {
    if !value.is_finite() || !step.is_finite() || value <= 0.0 || step <= 0.0 { return 0.0; }
    let units = value / step;
    let tolerance = f64::EPSILON * units.abs().max(1.0) * 8.0;
    (units + tolerance).floor() * step
}

impl PaperAccountConfig {
    pub fn validate(&self) -> Result<(), String> {
        if self.symbol.trim().is_empty() || self.venue.trim().is_empty() || self.quote_currency.trim().is_empty() {
            return Err("paper account requires symbol, exact venue, and quote currency".into());
        }
        if self.symbol.contains("::") || self.venue.contains("::") || self.symbol.chars().any(|v| v == '.' || v == '$') || self.venue.chars().any(|v| v == '.' || v == '$') {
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
        if self.activity_unit == crate::adaptive_timing::ActivityUnit::Volume
            && !self.activity_threshold.is_some_and(|value| value.is_finite() && value > 0.0)
        {
            return Err(format!("{} volume timing requires a positive provider activity threshold", self.symbol));
        }
        if self.execution_latency_ms < 0 || self.max_order_age_ms <= 0
            || self.execution_latency_ms > self.max_order_age_ms {
            return Err(format!("{} execution latency must be nonnegative and no greater than a positive order age limit", self.symbol));
        }
        if !self.fee_bps.is_finite() || !(0.0..=100.0).contains(&self.fee_bps)
            || !self.slippage_bps.is_finite() || !(0.0..=100.0).contains(&self.slippage_bps) {
            return Err(format!("{} fee and slippage must be between 0 and 100 bps", self.symbol));
        }
        if self.max_drawdown_pct_limit.is_some_and(|limit| !limit.is_finite() || !(0.0..=100.0).contains(&limit) || limit == 0.0) {
            return Err(format!("{} max drawdown limit must be greater than 0 and no greater than 100 percent", self.symbol));
        }
        if self.funding_interval_ms.is_some_and(|interval| interval <= 0) {
            return Err(format!("{} funding interval must be positive", self.symbol));
        }
        let schedule = self.cost_schedule.as_ref()
            .ok_or_else(|| format!("{} has no persisted provider cost schedule; Poke execution is blocked", self.symbol))?;
        schedule.validate()?;
        if !schedule.provider_id.eq_ignore_ascii_case(&self.venue) || schedule.instrument_id.trim().is_empty() {
            return Err(format!("{} provider cost schedule identity does not match the configured provider", self.symbol));
        }
        if schedule.commission.availability != crate::providers::cost_schedule::CostAvailability::Available
            || schedule.slippage.availability != crate::providers::cost_schedule::CostAvailability::Available
        {
            return Err(format!("{} commission and slippage costs must be available before Poke execution", self.symbol));
        }
        if schedule.commission.value != Some(self.fee_bps)
            || schedule.slippage.value != Some(self.slippage_bps)
        {
            return Err(format!("{} fee/slippage inputs do not match the persisted provider cost schedule", self.symbol));
        }
        if schedule.funding.availability == crate::providers::cost_schedule::CostAvailability::Unavailable {
            return Err(format!("{} funding/financing costs are unavailable; Poke execution is blocked", self.symbol));
        }
        if schedule.funding.availability == crate::providers::cost_schedule::CostAvailability::Available
            && !self.funding_interval_ms.is_some_and(|interval| interval > 0)
        {
            return Err(format!("{} provider funding schedule has no validated positive interval", self.symbol));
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
    /// Exact Poke Mechanics prediction that authorized this position.
    /// Legacy positions have no execution-linked learning label.
    #[serde(default)]
    adaptive_decision_id: Option<String>,
    /// Edge lifecycle identity that authorized the entry; an invalidated or
    /// superseded edge triggers a durable paper exit instruction.
    #[serde(default)]
    adaptive_edge_id: Option<String>,
    /// Immutable opening notional used to normalize the completed net result.
    #[serde(default)]
    adaptive_risk_budget: f64,
    /// Net P&L already realized by partial exits of this position.
    #[serde(default)]
    adaptive_realized_net_pnl: f64,
    #[serde(default)]
    funding_paid: f64,
    #[serde(default)]
    last_funding_accrual_ms: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PendingAction {
    action: String,
    signal_ts_ms: i64,
    #[serde(default)] remaining_quantity: Option<f64>,
    #[serde(default)] order_id: String,
    #[serde(default)] eligible_after_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PaperOrderLifecycle {
    pub order_id: String, pub side: String, pub status: String,
    pub created_at_ms: i64, pub updated_at_ms: i64,
    pub requested_quantity: Option<f64>, pub filled_quantity: Option<f64>,
    pub remaining_quantity: Option<f64>, pub average_fill_price: Option<f64>,
    pub fees_paid: f64, pub reject_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PaperFundingCostRecord {
    pub event_id: String,
    pub ts_ms: i64,
    pub funding_rate: f64,
    pub interval_count: u32,
    pub position_notional: f64,
    /// Positive is a cost paid; negative is a funding credit received.
    pub amount: f64,
    pub source: String,
    pub source_reference: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PendingPaperAdaptiveExecutionOutcome {
    decision_id: String,
    entry_ts_ms: i64,
    available_at_ms: i64,
    risk_budget: f64,
    realized_net_pnl: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PaperAccount {
    config: PaperAccountConfig,
    cash: f64,
    realized_pnl: f64,
    fees_paid: f64,
    #[serde(default)]
    funding_paid: f64,
    #[serde(default)]
    funding_cost_history: Vec<PaperFundingCostRecord>,
    position: Option<OpenPosition>,
    pending: Option<PendingAction>,
    /// Durable exit intent survives missing liquidity and process restarts.
    #[serde(default)]
    pending_exit_reason: Option<String>,
    #[serde(default)] latest_order: Option<PaperOrderLifecycle>,
    #[serde(default)] order_history: Vec<PaperOrderLifecycle>,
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
    /// Bounded durable idempotency cursor. Unlike ordering event IDs lexically,
    /// this accepts distinct provider events sharing one millisecond timestamp
    /// while still rejecting redelivery after later siblings have arrived.
    #[serde(default)]
    processed_event_ids: Vec<String>,
    /// Poke owns a distinct adaptive learner for this owner-scoped instrument account.
    /// Closed-position outcomes survive transient learner/checkpoint failures.
    /// They are retried against the exact pending decision after restart.
    #[serde(default)]
    pending_adaptive_execution_outcomes: Vec<PendingPaperAdaptiveExecutionOutcome>,
    #[serde(default)]
    adaptive_schema: Option<crate::adaptive_mechanics::AdaptiveVariableSchema>,
    #[serde(default)]
    adaptive_learner: Option<crate::adaptive_mechanics::AdaptiveRelationshipState>,
    #[serde(default)]
    adaptive_edge: Option<crate::edge_lifecycle::EdgeLifecycleState>,
    #[serde(default)]
    adaptive_edge_history: Vec<crate::edge_lifecycle::EdgeLifecycleState>,
    #[serde(default)] latest_adaptive_summary: Option<PokeAdaptiveDecisionSummary>,
    #[serde(default)] latest_adaptive_decision: Option<PokeAdaptiveDecisionReplay>,
    #[serde(default)] latest_adaptive_decision_ts_ms: Option<i64>,
    // A timestamp alone is not an event identity: providers can emit distinct
    // events with the same millisecond timestamp. Keep the exact source ID
    // beside the compact replay so retries cannot borrow a sibling decision.
    #[serde(default)] latest_adaptive_decision_event_id: Option<String>,
    #[serde(default)] latest_decision_authority: Option<String>,
    #[serde(default)] latest_scanner_decision_id: Option<String>,
    #[serde(default)] latest_scanner_decision_event_id: Option<String>,
    #[serde(default)] latest_scanner_decision_at_ms: Option<i64>,
    #[serde(default)] latest_decision_action: Option<String>,
    #[serde(default)] latest_decision_reason: Option<String>,
    #[serde(default)] last_adaptive_checkpoint_ts_ms: Option<i64>,
    #[serde(default)]
    last_adaptive_tick_event_time_ms: Option<i64>,
    #[serde(default)]
    last_adaptive_price: Option<(i64, f64)>,
}

impl PaperAccount {
    fn can_accept_provider_event(&self, event: &MarketEvent) -> bool {
        !event.event_id.trim().is_empty()
            && event.ts_ms > 0
            && !self.last_event_ts_ms.is_some_and(|last| event.ts_ms < last)
            && !self.processed_event_ids.iter().any(|id| id == &event.event_id)
    }

    fn record_provider_event(&mut self, event: &MarketEvent) {
        const MAX_RECENT_EVENT_IDS: usize = 4096;
        self.processed_event_ids.push(event.event_id.clone());
        if self.processed_event_ids.len() > MAX_RECENT_EVENT_IDS {
            let excess = self.processed_event_ids.len() - MAX_RECENT_EVENT_IDS;
            self.processed_event_ids.drain(..excess);
        }
        if self.last_event_ts_ms.is_none_or(|last| event.ts_ms >= last) {
            self.last_event_ts_ms = Some(event.ts_ms);
            self.last_event_id = Some(event.event_id.clone());
        }
    }

    fn new(config: PaperAccountConfig) -> Self {
        Self {
            cash: config.initial_cash, peak_equity: config.initial_cash, config,
            realized_pnl: 0.0, fees_paid: 0.0, funding_paid: 0.0,
            funding_cost_history: Vec::new(), position: None, pending: None,
            pending_exit_reason: None, latest_order: None, order_history: Vec::new(),
            events: 0, decisions: 0, buy_signals: 0, sell_signals: 0, wait_signals: 0,
            entries: 0, exits: 0, wins: 0, losses: 0, net_winning_pnl: 0.0, net_losing_pnl: 0.0,
            skipped_entries: 0, max_drawdown_pct: 0.0, last_bid: None,
            last_event_ts_ms: None, last_event_id: None, processed_event_ids: Vec::new(),
            pending_adaptive_execution_outcomes: Vec::new(),
            adaptive_schema: None, adaptive_learner: None, adaptive_edge: None,
            adaptive_edge_history: Vec::new(), latest_adaptive_summary: None,
            latest_adaptive_decision: None, latest_adaptive_decision_ts_ms: None,
            latest_adaptive_decision_event_id: None,
            latest_decision_authority: None, latest_scanner_decision_id: None,
            latest_scanner_decision_event_id: None, latest_scanner_decision_at_ms: None,
            latest_decision_action: None, latest_decision_reason: None,
            last_adaptive_checkpoint_ts_ms: None, last_adaptive_tick_event_time_ms: None,
            last_adaptive_price: None,
        }
    }
    /// Train only the exact prediction that opened a now fully closed paper
    /// position, using the cumulative realized result after all partial exits.
    /// The normalized target is net P&L divided by the immutable opening
    /// notional; the learner enforces decision identity and one-time maturity.
    fn enqueue_completed_paper_outcome(
        &mut self,
        position: &OpenPosition,
        available_at_ms: i64,
    ) {
        let Some(decision_id) = position.adaptive_decision_id.as_deref() else { return; };
        if decision_id.trim().is_empty()
            || !position.adaptive_risk_budget.is_finite()
            || position.adaptive_risk_budget <= 0.0
            || !position.adaptive_realized_net_pnl.is_finite()
            || available_at_ms <= position.entry_ts_ms
        {
            return;
        }
        let outcome = PendingPaperAdaptiveExecutionOutcome {
            decision_id: decision_id.to_owned(),
            entry_ts_ms: position.entry_ts_ms,
            available_at_ms,
            risk_budget: position.adaptive_risk_budget,
            realized_net_pnl: position.adaptive_realized_net_pnl,
        };
        if !self.pending_adaptive_execution_outcomes.iter().any(|pending|
            pending.decision_id == outcome.decision_id
                && pending.available_at_ms == outcome.available_at_ms
        ) {
            self.pending_adaptive_execution_outcomes.push(outcome);
        }
    }

    /// Retry durable execution outcomes until the exact learner sample is
    /// matured. A transient learner/schema failure never discards the label.
    /// Missing samples are cleared only when the learner's persisted maturity marker proves exact prior application.
    fn retry_pending_paper_outcomes(&mut self) {
        if self.pending_adaptive_execution_outcomes.is_empty() { return; }
        let Some(schema) = self.adaptive_schema.clone() else { return; };
        let Some(learner) = self.adaptive_learner.as_mut() else { return; };
        let mut remaining = Vec::new();
        for pending in self.pending_adaptive_execution_outcomes.drain(..) {
            if !pending.risk_budget.is_finite() || pending.risk_budget <= 0.0
                || !pending.realized_net_pnl.is_finite()
                || pending.available_at_ms <= pending.entry_ts_ms
            {
                remaining.push(pending);
                continue;
            }
            let target = (pending.realized_net_pnl / pending.risk_budget).clamp(-1.0, 1.0);
            let sample_pending = learner.pending_directional_outcomes.iter()
                .any(|sample| sample.decision_id == pending.decision_id);
            if !sample_pending {
                // A persisted learner marker proves this exact decision was
                // already applied before a crash interrupted paper-state
                // acknowledgement. Its normalized result must also match;
                // conflicting economics stay pending for reconciliation.
                if learner.matured_live_position_outcomes.iter().any(|applied|
                    applied.decision_id == pending.decision_id
                        && (applied.signed_net_outcome - target).abs() <= f64::EPSILON
                ) {
                    continue;
                }
                remaining.push(pending);
                continue;
            }
            match learner.mature_live_position_outcome(
                &schema, &pending.decision_id, pending.available_at_ms, target,
            ) {
                Ok(true) => {}
                Ok(false) | Err(_) => {
                    // Keep the exact immutable outcome for a later retry.
                    remaining.push(pending);
                }
            }
        }
        self.pending_adaptive_execution_outcomes = remaining;
    }

    fn apply_funding_costs(&mut self, event: &MarketEvent) -> Result<(), String> {
        let is_funding_event = matches!(
            event.event_type.trim().to_ascii_lowercase().as_str(),
            "funding" | "funding_rate" | "funding_payment"
        ) || event.event_id.starts_with("funding:");
        let Some(schedule) = self.config.cost_schedule.as_ref() else {
            return if is_funding_event {
                Err("provider funding event received without a persisted Poke cost schedule".to_owned())
            } else { Ok(()) };
        };
        if schedule.funding.availability == crate::providers::cost_schedule::CostAvailability::NotApplicable {
            return if is_funding_event {
                Err("unexpected funding event for an instrument whose provider schedule marks funding not applicable".to_owned())
            } else { Ok(()) };
        }
        if schedule.funding.availability != crate::providers::cost_schedule::CostAvailability::Available {
            return Err("funding/financing cost schedule is unavailable".to_owned());
        }
        let multiplier = self.config.contract_multiplier;
        let venue = self.config.venue.clone();
        let symbol = self.config.symbol.clone();
        let actual_rate = if is_funding_event {
            Some(event.funding_rate
                .filter(|rate| rate.is_finite() && *rate > -1.0 && *rate < 1.0)
                .ok_or_else(|| "provider funding event is missing a finite rate in (-1, 1)".to_owned())?)
        } else { None };
        let (rate, interval_count, source, source_reference, next_funding_ts_ms) = if let Some(rate) = actual_rate {
            let provider_reference = match venue.as_str() {
                "binance_usdm" => "https://fapi.binance.com/fapi/v1/fundingRate",
                "binance_coinm" => "https://dapi.binance.com/dapi/v1/fundingRate",
                _ => return Err(format!("provider {venue} has no registered funding-rate provenance URL")),
            };
            let reference = format!("{provider_reference}; provider event {venue}:{symbol}:{} at {}", event.event_id, event.ts_ms);
            // Keep the immutable provider/account baseline schedule unchanged.
            // The exact observed rate and URL provenance are recorded per event
            // below; this also preserves the Assumed fallback for a later interval
            // if the live provider feed misses a subsequent settlement event.
            (rate, 1_u32, "published".to_owned(), reference, Some(event.ts_ms))
        } else if is_funding_event {
            let schedule = self.config.cost_schedule.as_ref().expect("validated cost schedule");
            let rate = schedule.funding.value
                .ok_or_else(|| "assumed provider funding schedule has no per-interval rate".to_owned())? / 10_000.0;
            let reference = schedule.funding.source_reference.clone()
                .unwrap_or_else(|| "provider default assumed funding schedule".to_owned());
            (rate, 1_u32, "assumed".to_owned(), reference, Some(event.ts_ms))
        } else {
            let schedule = self.config.cost_schedule.as_ref().expect("validated cost schedule");
            if schedule.funding.source != Some(crate::providers::cost_schedule::CostSource::Assumed) {
                return Ok(());
            }
            let interval_ms = self.config.funding_interval_ms
                .filter(|interval| *interval > 0)
                .ok_or_else(|| "assumed funding schedule has no validated interval".to_owned())?;
            let Some(position) = self.position.as_ref() else { return Ok(()); };
            let last = position.last_funding_accrual_ms.unwrap_or(position.entry_ts_ms);
            let intervals = event.ts_ms.saturating_sub(last) / interval_ms;
            if intervals <= 0 { return Ok(()); }
            let count = u32::try_from(intervals).unwrap_or(u32::MAX);
            let rate = schedule.funding.value
                .ok_or_else(|| "assumed provider funding schedule has no per-interval rate".to_owned())? / 10_000.0;
            let reference = schedule.funding.source_reference.clone()
                .unwrap_or_else(|| "provider default assumed funding schedule".to_owned());
            (rate, count, "assumed".to_owned(), reference, Some(last.saturating_add(i64::from(count).saturating_mul(interval_ms))))
        };
        if !rate.is_finite() || rate <= -1.0 || rate >= 1.0 || interval_count == 0 {
            return Err("funding rate or interval count is outside its valid range".to_owned());
        }
        let Some(position) = self.position.as_ref() else {
            // A funding observation with no open Poke position has no cash
            // effect and must not create a fabricated zero-cost ledger row.
            return Ok(());
        };
        let (observed_mark, mark_price_source) = if let Some(price) =
            event.price.filter(|price| price.is_finite() && *price > 0.0) {
            (price, "provider_event_mark")
        } else if let (Some(bid), Some(ask)) = (event.bid, event.ask) {
            if bid.is_finite() && ask.is_finite() && bid > 0.0 && ask >= bid {
                ((bid + ask) / 2.0, "current_event_quote_mid")
            } else {
                return Err("funding event quote is invalid; no funding amount was fabricated".to_owned());
            }
        } else if let Some(bid) = event.bid.filter(|price| price.is_finite() && *price > 0.0) {
            (bid, "current_event_bid")
        } else if let Some(bid) = self.last_bid.filter(|price| price.is_finite() && *price > 0.0) {
            (bid, "last_observed_bid_estimate")
        } else {
            return Err("funding cost requires an observed positive mark/quote price; no funding amount was fabricated".to_owned());
        };
        let source_reference = format!("{source_reference}; mark_price_source={mark_price_source}");
        let mark_price = observed_mark;
        let position_notional = position.quantity * mark_price * multiplier;
        if !position_notional.is_finite() || position_notional <= 0.0 {
            return Err("funding cost requires a positive finite open-position notional".to_owned());
        }
        let amount = position_notional * rate * f64::from(interval_count);
        if !amount.is_finite() { return Err("funding cost calculation is non-finite".to_owned()); }
        if let Some(position) = self.position.as_mut() {
            position.funding_paid += amount;
            position.adaptive_realized_net_pnl -= amount;
            position.last_funding_accrual_ms = next_funding_ts_ms;
        }
        self.cash -= amount;
        self.realized_pnl -= amount;
        self.funding_paid += amount;
        self.funding_cost_history.push(PaperFundingCostRecord {
            event_id: event.event_id.clone(), ts_ms: event.ts_ms, funding_rate: rate,
            interval_count, position_notional, amount, source, source_reference,
        });
        if self.funding_cost_history.len() > 500 {
            let excess = self.funding_cost_history.len() - 500;
            self.funding_cost_history.drain(0..excess);
        }
        Ok(())
    }

    fn cancel_pending_entry_for_pause(&mut self, event_ts_ms: i64, cycle_id: &str) {
        let Some(pending) = self.pending.take() else { return; };
        if pending.action != "buy" {
            self.pending = Some(pending);
            return;
        }
        self.record_order(PaperOrderLifecycle {
            order_id: if pending.order_id.is_empty() {
                format!("poke:{}:{}:{}:{}", cycle_id, self.config.venue,
                    self.config.symbol, pending.signal_ts_ms)
            } else { pending.order_id.clone() },
            side: "buy".to_owned(), status: "cancelled".to_owned(),
            created_at_ms: pending.signal_ts_ms, updated_at_ms: event_ts_ms,
            requested_quantity: pending.remaining_quantity, filled_quantity: None,
            remaining_quantity: pending.remaining_quantity, average_fill_price: None,
            fees_paid: 0.0, reject_reason: Some("cancelled_by_session_pause".to_owned()),
        });
    }

    fn record_order(&mut self, mut order: PaperOrderLifecycle) {
        if let Some(previous) = self.latest_order.as_ref()
            .filter(|previous| previous.order_id == order.order_id).cloned() {
            order.created_at_ms = previous.created_at_ms;
            order.requested_quantity = previous.requested_quantity.or(order.requested_quantity);
            let previous_filled = previous.filled_quantity.unwrap_or(0.0);
            let current_filled = order.filled_quantity.unwrap_or(0.0);
            let total_filled = previous_filled + current_filled;
            if total_filled > 0.0 {
                let previous_notional = previous.average_fill_price.unwrap_or(0.0) * previous_filled;
                let current_notional = order.average_fill_price.unwrap_or(0.0) * current_filled;
                order.average_fill_price = Some((previous_notional + current_notional) / total_filled);
                order.filled_quantity = Some(total_filled);
                // A later quote gap must not make a partially executed order
                // appear unfilled/pending. Terminal cancellation/expiry/reject
                // states remain terminal while retaining their cumulative fill.
                if order.remaining_quantity.unwrap_or(0.0) > 0.0
                    && matches!(order.status.as_str(), "pending_market_data" | "pending_latency" | "pending_liquidity") {
                    order.status = "partially_filled".to_owned();
                }
            } else {
                order.filled_quantity = previous.filled_quantity;
                order.average_fill_price = previous.average_fill_price;
            }
            order.fees_paid += previous.fees_paid;
            if order.reject_reason.is_none() { order.reject_reason = previous.reject_reason; }
        }
        self.order_history.retain(|existing| existing.order_id != order.order_id);
        self.order_history.push(order.clone());
        if self.order_history.len() > 100 { self.order_history.remove(0); }
        self.latest_order = Some(order);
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
        // Re-attempt persisted completed-position labels whenever the exact
        // Mechanics worker resumes producing ticks after a restart.
        self.retry_pending_paper_outcomes();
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
                    price, event.ts_ms, Some(previous_price), Some(previous_at), 30_000,
                )
            {
                // While a paper position is open, its exact decision must be
                // trained from the completed fee-inclusive execution, not from
                // a proxy forward-price label that could mature before exit.
                let held_decision_id = self.position.as_ref()
                    .and_then(|position| position.adaptive_decision_id.as_deref())
                    .map(str::to_owned);
                let held_decision_ts_ms = held_decision_id.as_deref()
                    .and_then(|decision_id| learner.pending_directional_outcomes.iter()
                        .find(|sample| sample.decision_id == decision_id)
                        .map(|sample| sample.decision_ts_ms))
                    .or_else(|| self.pending.as_ref()
                        .filter(|pending| pending.action == "buy")
                        .map(|pending| pending.signal_ts_ms));
                let held_sample = held_decision_ts_ms.and_then(|decision_ts_ms| {
                    learner.pending_directional_outcomes.iter()
                        .position(|sample| sample.decision_ts_ms == decision_ts_ms)
                        .map(|index| learner.pending_directional_outcomes.remove(index))
                });
                let maturity = learner.mature_directional_outcomes(
                    schema, label_available_at_ms, label_price,
                );
                if let Some(sample) = held_sample {
                    learner.pending_directional_outcomes.push(sample);
                    learner.pending_directional_outcomes.sort_by_key(|sample| sample.decision_ts_ms);
                }
                maturity.map_err(|error| format!("Poke forward outcome maturation failed: {error}"))?;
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
        if let Some(entry_edge_id) = self.position.as_ref()
            .and_then(|position| position.adaptive_edge_id.as_deref())
        {
            if adaptive_edge_requires_position_exit(
                Some(entry_edge_id), &edge.edge_id, &edge.lifecycle_status,
                edge.decision_eligible_at_ms, tick.event_time_ms,
            ) {
                self.pending_exit_reason = Some("adaptive_edge_invalidated".to_owned());
            }
        }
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
        self.adaptive_edge_history.push(edge.clone());
        if self.adaptive_edge_history.len() > 128 { self.adaptive_edge_history.remove(0); }
        self.latest_adaptive_decision = Some(PokeAdaptiveDecisionReplay::from(&decision));
        self.latest_adaptive_summary = Some(PokeAdaptiveDecisionSummary {
            instrument_id: decision.instrument_id.clone(), venue_id: decision.venue_id.clone(), schema_fingerprint: decision.schema_fingerprint.clone(),
            action: decision.action.clone(), score: decision.score, edge_id: Some(edge.edge_id.clone()), edge_status: Some(edge.lifecycle_status.clone()),
            evidence_ready: decision.evidence_readiness.ready, warmup_complete: decision.warmup_complete,
            directional_outcomes_matured: decision.directional_outcomes_matured, decision_eligible: decision.temporal.decision_eligible,
            decision_horizon_windows: decision.temporal.decision_horizon_windows, edge_validity_horizon_windows: decision.temporal.edge_validity_horizon_windows,
            temporal_confidence: decision.temporal.temporal_confidence,
        });
        self.latest_adaptive_decision_ts_ms = Some(tick.event_time_ms);
        self.latest_adaptive_decision_event_id = Some(event.event_id.clone());
        self.last_adaptive_tick_event_time_ms = Some(tick.event_time_ms);
        if let Some(price) = price { self.last_adaptive_price = Some((event.ts_ms, price)); }
        Ok(Some(decision))
    }

    fn process(&mut self, event: &MarketEvent, decision: &Signal, cycle_id: &str, strategy_version: &str, adaptive_decision: Option<&crate::adaptive_mechanics::AdaptiveMechanicsDecision>, scanner_decision: Option<&ScannerPokeDecision>) -> (PaperMirrorRecord, Option<PaperTradeRecord>) {
        let pending_exit_reason = self.pending_exit_reason.clone();
        let mut forced_exit_decision;
        let decision = if self.position.is_some() && pending_exit_reason.is_some() {
            forced_exit_decision = decision.clone();
            forced_exit_decision.decision = Decision::Sell;
            forced_exit_decision.action = "sell".to_owned();
            forced_exit_decision.rationale = format!(
                "Poke exit required: {}",
                pending_exit_reason.as_deref().unwrap_or("risk_limit"),
            );
            &forced_exit_decision
        } else {
            decision
        };
        self.events = self.events.saturating_add(1);
        self.decisions = self.decisions.saturating_add(1);
        self.latest_decision_authority = Some(if scanner_decision.is_some() {
            "scanner_adaptive_mechanics".to_owned()
        } else { "none".to_owned() });
        self.latest_scanner_decision_id = scanner_decision.map(|value| value.decision_id.clone());
        self.latest_scanner_decision_event_id = scanner_decision.map(|value| value.source_event_id.clone());
        self.latest_scanner_decision_at_ms = scanner_decision.map(|value| value.decision_at_ms);
        self.latest_decision_action = Some(decision.action.clone());
        self.latest_decision_reason = Some(adaptive_decision.map(|value| value.reason.clone())
            .unwrap_or_else(|| decision.rationale.clone()));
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
        let mut order_context: Option<(String, i64, String, String)> = None;
        let mut order_requested_quantity: Option<f64> = None;
        let mut order_fill_quantity: Option<f64> = None;
        let mut order_remaining_quantity: Option<f64> = None;
        let mut order_fill_price: Option<f64> = None;
        let mut order_fees = 0.0_f64;
        // A quote-less trade/funding event is not a spread failure. It
        // cannot authorize an entry, but it must not cancel an existing pending
        // paper order solely because this event carries no quote.
        let drawdown_limit_breached = self.config.max_drawdown_pct_limit
            .is_some_and(|limit| self.max_drawdown_pct >= limit);
        let risk_rejection = if event.bid.is_none() && event.ask.is_none() {
            None
        } else if self.position.is_none() && drawdown_limit_breached {
            Some("max_drawdown_limit".to_owned())
        } else {
            poke_execution_rejection(decision).map(|reason| format!("{reason:?}"))
        };
        if let Some((bid, _)) = quote {
            if let Some(position) = self.position.as_mut() {
                let highest_bid = position.highest_bid.unwrap_or(position.entry_price).max(bid);
                position.highest_bid = Some(highest_bid);
                if let Some(trailing_bps) = self.config.trailing_stop_bps {
                    let next_trailing = highest_bid * (1.0 - trailing_bps / 10_000.0);
                    position.trailing_stop_price = Some(position.trailing_stop_price.unwrap_or(next_trailing).max(next_trailing));
                }
                exit_reason = pending_exit_reason.as_deref()
                    .or_else(|| position.stop_loss_price.is_some_and(|price| bid <= price).then_some("stop_loss"))
                    .or_else(|| position.take_profit_price.is_some_and(|price| bid >= price).then_some("take_profit"))
                    .or_else(|| position.trailing_stop_price.is_some_and(|price| bid <= price).then_some("trailing_stop"));
                if let Some(reason) = exit_reason {
                    let pending_action = self.pending.take();
                    if let Some(pending_buy) = pending_action.as_ref().filter(|pending| pending.action == "buy") {
                        let cancelled = PaperOrderLifecycle {
                            order_id: if pending_buy.order_id.is_empty() {
                                format!("poke:{}:{}:{}:{}", cycle_id, self.config.venue, self.config.symbol, pending_buy.signal_ts_ms)
                            } else { pending_buy.order_id.clone() },
                            side: "buy".into(), status: "cancelled".into(),
                            created_at_ms: pending_buy.signal_ts_ms, updated_at_ms: event.ts_ms,
                            requested_quantity: pending_buy.remaining_quantity, filled_quantity: None,
                            remaining_quantity: pending_buy.remaining_quantity, average_fill_price: None,
                            fees_paid: 0.0, reject_reason: Some("cancelled_by_protective_exit".into()),
                        };
                        self.record_order(cancelled);
                    }
                    let pending_sell = pending_action.filter(|pending| pending.action == "sell");
                    let remaining = pending_sell.as_ref().and_then(|pending| pending.remaining_quantity);
                    let order_signal_ts_ms = pending_sell.as_ref().map(|pending| pending.signal_ts_ms).unwrap_or(event.ts_ms);
                    let order_id = pending_sell.as_ref().map(|pending| pending.order_id.clone())
                        .filter(|value| !value.is_empty())
                        .unwrap_or_else(|| format!("poke:{}:{}:{}:{}:{}", cycle_id, self.config.venue, self.config.symbol, event.ts_ms, event.event_id));
                    self.pending = None;
                    order_context = Some(("sell".to_owned(), order_signal_ts_ms, "filled".to_owned(), order_id.clone()));
                    action_to_execute = Some(PendingAction { action: "sell".into(), signal_ts_ms: order_signal_ts_ms, remaining_quantity: remaining, order_id, eligible_after_ms: event.ts_ms });
                    execution = reason.to_owned();
                }
            }
        }
        if action_to_execute.is_none() && risk_rejection.is_some() {
            if let Some(pending) = self.pending.take() {
                let cancelled = PaperOrderLifecycle {
                    order_id: if pending.order_id.is_empty() {
                        format!("poke:{}:{}:{}:{}", cycle_id, self.config.venue, self.config.symbol, pending.signal_ts_ms)
                    } else { pending.order_id.clone() },
                    side: pending.action.clone(), status: "cancelled".into(),
                    created_at_ms: pending.signal_ts_ms, updated_at_ms: event.ts_ms,
                    requested_quantity: pending.remaining_quantity, filled_quantity: None,
                    remaining_quantity: pending.remaining_quantity, average_fill_price: None,
                    fees_paid: 0.0, reject_reason: Some("cancelled_by_risk_gate".into()),
                };
                self.record_order(cancelled);
            }
            if matches!(decision.action.as_str(), "buy" | "sell") {
                order_context = Some((decision.action.clone(), event.ts_ms, "rejected".into(),
                    format!("poke:{}:{}:{}:{}:{}", cycle_id, self.config.venue, self.config.symbol, event.ts_ms, event.event_id)));
                execution = "rejected_risk_gate".into();
            }
        }
        if action_to_execute.is_none() && risk_rejection.is_none() {
            if let Some(pending) = self.pending.take() {
            let opposite = (pending.action == "buy" && decision.action == "sell")
                || (pending.action == "sell" && decision.action == "buy");
            let expired = event.ts_ms.saturating_sub(pending.signal_ts_ms) > self.config.max_order_age_ms;
            if expired {
                execution = format!("expired_pending_{}", pending.action);
                let expired_order = PaperOrderLifecycle {
                    order_id: if pending.order_id.is_empty() {
                        format!("poke:{}:{}:{}:{}", cycle_id, self.config.venue, self.config.symbol, pending.signal_ts_ms)
                    } else { pending.order_id.clone() },
                    side: pending.action.clone(), status: "expired".into(),
                    created_at_ms: pending.signal_ts_ms, updated_at_ms: event.ts_ms,
                    requested_quantity: pending.remaining_quantity, filled_quantity: None,
                    remaining_quantity: pending.remaining_quantity, average_fill_price: None,
                    fees_paid: 0.0, reject_reason: Some("maximum_order_age_exceeded".into()),
                };
                self.record_order(expired_order);
            } else if opposite {
                execution = format!("cancelled_pending_{}", pending.action);
                let cancelled = PaperOrderLifecycle {
                    order_id: if pending.order_id.is_empty() {
                        format!("poke:{}:{}:{}:{}", cycle_id, self.config.venue, self.config.symbol, pending.signal_ts_ms)
                    } else { pending.order_id.clone() },
                    side: pending.action.clone(), status: "cancelled".into(), created_at_ms: pending.signal_ts_ms,
                    updated_at_ms: event.ts_ms, requested_quantity: pending.remaining_quantity, filled_quantity: None,
                    remaining_quantity: pending.remaining_quantity, average_fill_price: None, fees_paid: 0.0, reject_reason: None,
                };
                self.record_order(cancelled);
            } else if quote.is_some() && event.ts_ms >= pending.eligible_after_ms {
                order_context = Some((pending.action.clone(), pending.signal_ts_ms, "filled".into(),
                    if pending.order_id.is_empty() { format!("poke:{}:{}:{}:{}", cycle_id, self.config.venue, self.config.symbol, pending.signal_ts_ms) } else { pending.order_id.clone() }));
                action_to_execute = Some(pending);
            } else {
                if quote.is_none() && event.ts_ms >= pending.eligible_after_ms {
                    self.record_order(PaperOrderLifecycle {
                        order_id: if pending.order_id.is_empty() {
                            format!("poke:{}:{}:{}:{}", cycle_id, self.config.venue, self.config.symbol, pending.signal_ts_ms)
                        } else { pending.order_id.clone() },
                        side: pending.action.clone(), status: "pending_market_data".into(),
                        created_at_ms: pending.signal_ts_ms, updated_at_ms: event.ts_ms,
                        requested_quantity: pending.remaining_quantity, filled_quantity: None,
                        remaining_quantity: pending.remaining_quantity, average_fill_price: None,
                        fees_paid: 0.0, reject_reason: None,
                    });
                }
                self.pending = Some(pending);
            }
            }
        }
        if action_to_execute.is_none() && self.pending.is_none() && risk_rejection.is_none() {
            let eligible = (decision.action == "buy" && self.position.is_none())
                || (decision.action == "sell" && self.position.is_some());
            if eligible {
                if quote.is_some() {
                    let order_id = format!("poke:{}:{}:{}:{}:{}", cycle_id, self.config.venue, self.config.symbol, event.ts_ms, event.event_id);
                    let eligible_after_ms = event.ts_ms.saturating_add(self.config.execution_latency_ms);
                    if eligible_after_ms > event.ts_ms {
                        self.pending = Some(PendingAction { action: decision.action.to_owned(), signal_ts_ms: event.ts_ms,
                            remaining_quantity: None, order_id: order_id.clone(), eligible_after_ms });
                        order_context = Some((decision.action.to_owned(), event.ts_ms, "pending_latency".into(), order_id));
                    } else {
                        order_context = Some((decision.action.to_owned(), event.ts_ms, "filled".into(), order_id.clone()));
                        action_to_execute = Some(PendingAction { action: decision.action.to_owned(), signal_ts_ms: event.ts_ms,
                            remaining_quantity: None, order_id, eligible_after_ms });
                    }
                } else {
                    let order_id = format!("poke:{}:{}:{}:{}:{}", cycle_id, self.config.venue, self.config.symbol, event.ts_ms, event.event_id);
                    let eligible_after_ms = event.ts_ms.saturating_add(self.config.execution_latency_ms);
                    self.pending = Some(PendingAction { action: decision.action.to_owned(), signal_ts_ms: event.ts_ms,
                        remaining_quantity: None, order_id: order_id.clone(), eligible_after_ms });
                    let status = if eligible_after_ms > event.ts_ms { "pending_latency" } else { "pending_market_data" };
                    order_context = Some((decision.action.to_owned(), event.ts_ms, status.into(), order_id));
                    execution = format!("queued_{}_waiting_for_quote", decision.action);
                }
            }
        }
        if let (Some(action), Some((bid, ask))) = (action_to_execute, quote) {
            if action.action == "buy" {
                let entry_price = ask * (1.0 + self.config.slippage_bps / 10_000.0);
                let raw_notional = if self.config.reinvest_profits { self.config.notional_per_trade * (self.cash / self.config.initial_cash) } else { self.config.notional_per_trade };
                let notional = raw_notional.min(self.cash / (1.0 + self.config.fee_bps / 10_000.0));
                let desired_quantity = action.remaining_quantity.unwrap_or(notional / (entry_price * self.config.contract_multiplier));
                let available = match event.ask_size { Some(size) if size.is_finite() && size >= 0.0 => size, Some(_) | None => 0.0 };
                let quantity = floor_to_quantity_step(desired_quantity.min(available), self.config.quantity_step);
                let remaining = (desired_quantity - quantity).max(0.0);
                let filled_notional = quantity * entry_price * self.config.contract_multiplier;
                let fee = filled_notional * self.config.fee_bps / 10_000.0;
                let debit = filled_notional + fee;
                order_requested_quantity = Some(desired_quantity); order_remaining_quantity = Some(remaining);
                if debit <= self.cash && quantity.is_finite() && quantity > 0.0 {
                    self.cash -= debit; self.fees_paid += fee;
                    if self.position.is_none() { self.pending_exit_reason = None; }
                    self.entries = self.entries.saturating_add(if self.position.is_none() { 1 } else { 0 });
                    if let Some(position) = self.position.as_mut() {
                        let total = position.quantity + quantity;
                        position.entry_price = (position.entry_price * position.quantity + entry_price * quantity) / total;
                        position.quantity = total; position.entry_fee += fee;
                        position.adaptive_risk_budget += filled_notional;
                        position.last_funding_accrual_ms = Some(event.ts_ms);
                        position.highest_bid = Some(position.highest_bid.unwrap_or(bid).max(bid));
                        position.stop_loss_price = self.config.stop_loss_bps.map(|bps| position.entry_price * (1.0 - bps / 10_000.0));
                        position.take_profit_price = self.config.take_profit_bps.map(|bps| position.entry_price * (1.0 + bps / 10_000.0));
                        if let Some(bps) = self.config.trailing_stop_bps {
                            let next = bid * (1.0 - bps / 10_000.0);
                            position.trailing_stop_price = Some(position.trailing_stop_price.unwrap_or(next).max(next));
                        }
                    } else {
                        let adaptive_decision_id = self.adaptive_learner.as_ref()
                            .and_then(|learner| learner.pending_directional_outcomes.iter()
                                .find(|sample| sample.decision_ts_ms == action.signal_ts_ms
                                    && sample.decision_action == "buy"
                                    && sample.edge_id.as_ref().is_some_and(|edge_id| !edge_id.is_empty()))
                                .map(|sample| sample.decision_id.clone()));
                        self.position = Some(OpenPosition {
                            entry_ts_ms: event.ts_ms,
                            entry_event_id: event.event_id.clone(),
                            strategy_version: strategy_version.to_owned(),
                            quantity,
                            entry_price,
                            entry_fee: fee,
                            stop_loss_price: self.config.stop_loss_bps.map(|bps| entry_price * (1.0 - bps / 10_000.0)),
                            take_profit_price: self.config.take_profit_bps.map(|bps| entry_price * (1.0 + bps / 10_000.0)),
                            trailing_stop_price: self.config.trailing_stop_bps.map(|bps| bid * (1.0 - bps / 10_000.0)),
                            highest_bid: Some(bid),
                            adaptive_decision_id,
                            adaptive_edge_id: self.adaptive_edge.as_ref().map(|edge| edge.edge_id.clone()),
                            adaptive_risk_budget: filled_notional,
                            adaptive_realized_net_pnl: 0.0,
                            funding_paid: 0.0,
                            last_funding_accrual_ms: Some(event.ts_ms),
                        });
                    }
                    order_fill_quantity = Some(quantity); order_fill_price = Some(entry_price); order_fees = fee;
                    if remaining >= self.config.quantity_step {
                        self.pending = Some(PendingAction { action: "buy".into(), signal_ts_ms: action.signal_ts_ms, remaining_quantity: Some(remaining), order_id: action.order_id.clone(), eligible_after_ms: action.eligible_after_ms });
                        if let Some(ctx) = order_context.as_mut() { ctx.2 = "partially_filled".into(); }
                        execution = "partially_filled_buy".into();
                    } else {
                        order_remaining_quantity = Some(0.0);
                        execution = if action.signal_ts_ms == event.ts_ms { "entered_long" } else { "filled_pending_buy" }.into();
                    }
                } else if quantity <= 0.0 && available >= 0.0 && notional.is_finite() && notional > 0.0 {
                    self.pending = Some(PendingAction { action: "buy".into(), signal_ts_ms: action.signal_ts_ms, remaining_quantity: Some(desired_quantity), order_id: action.order_id.clone(), eligible_after_ms: action.eligible_after_ms });
                    if let Some(ctx) = order_context.as_mut() { ctx.2 = "partially_filled".into(); }
                    execution = "pending_buy_insufficient_depth".into();
                } else {
                    self.skipped_entries += 1;
                    if let Some(ctx) = order_context.as_mut() { ctx.2 = "rejected".into(); }
                    execution = "skipped_insufficient_cash".into();
                }
            } else if action.action == "sell" {
                if let Some(mut open) = self.position.take() {
                    let exit_price = bid * (1.0 - self.config.slippage_bps / 10_000.0);
                    let desired_quantity = action.remaining_quantity.unwrap_or(open.quantity).min(open.quantity);
                    let available = match event.bid_size { Some(size) if size.is_finite() && size >= 0.0 => size, Some(_) | None => 0.0 };
                    let fill_quantity = floor_to_quantity_step(desired_quantity.min(available), self.config.quantity_step);
                    let remaining_order_quantity = (desired_quantity - fill_quantity).max(0.0);
                    order_requested_quantity = Some(desired_quantity); order_remaining_quantity = Some(remaining_order_quantity);
                    if fill_quantity > 0.0 {
                        let entry_fee = open.entry_fee * (fill_quantity / open.quantity);
                        let gross = fill_quantity * (exit_price - open.entry_price) * self.config.contract_multiplier;
                        let exit_fee = fill_quantity * exit_price * self.config.contract_multiplier * self.config.fee_bps / 10_000.0;
                        let funding_paid = open.funding_paid * (fill_quantity / open.quantity);
                        let net = gross - entry_fee - exit_fee - funding_paid;
                        open.funding_paid -= funding_paid;
                        open.last_funding_accrual_ms = Some(event.ts_ms);
                        self.cash += fill_quantity * exit_price * self.config.contract_multiplier - exit_fee;
                        self.fees_paid += exit_fee; self.realized_pnl += gross - entry_fee - exit_fee; self.exits = self.exits.saturating_add(1);
                        order_fill_quantity = Some(fill_quantity); order_fill_price = Some(exit_price); order_fees = exit_fee;
                        if net > 0.0 { self.wins = self.wins.saturating_add(1); self.net_winning_pnl += net; }
                        else if net < 0.0 { self.losses = self.losses.saturating_add(1); self.net_losing_pnl += -net; }
                        trade = Some(PaperTradeRecord {
                            cycle_id: cycle_id.to_owned(), symbol: self.config.symbol.clone(), venue: self.config.venue.clone(),
                            quote_currency: self.config.quote_currency.to_uppercase(), strategy_version: open.strategy_version.clone(),
                            entry_event_id: open.entry_event_id.clone(), exit_event_id: event.event_id.clone(), entry_ts_ms: open.entry_ts_ms,
                            exit_ts_ms: event.ts_ms, quantity: fill_quantity, contract_multiplier: self.config.contract_multiplier,
                            quantity_step: self.config.quantity_step, fee_bps: self.config.fee_bps, slippage_bps: self.config.slippage_bps,
                            reinvest_profits: self.config.reinvest_profits, entry_price: open.entry_price,
                            exit_price, gross_pnl: gross, fees: entry_fee + exit_fee, funding_paid, net_pnl: net,
                            return_pct: net / (fill_quantity * open.entry_price * self.config.contract_multiplier) * 100.0,
                            exit_reason: if remaining_order_quantity >= self.config.quantity_step { "partial_exit".into() } else { exit_reason.unwrap_or("strategy_sell").into() },
                        });
                        open.adaptive_realized_net_pnl += gross - entry_fee - exit_fee;
                        let remaining_position = (open.quantity - fill_quantity).max(0.0);
                        if remaining_position > 0.0 {
                            // Never erase a sub-step residual position: it remains
                            // visible as dust until a later valid aggregate close.
                            open.quantity = remaining_position;
                            open.entry_fee = (open.entry_fee - entry_fee).max(0.0);
                            self.position = Some(open);
                            if remaining_order_quantity >= self.config.quantity_step {
                                self.pending = Some(PendingAction { action: "sell".into(), signal_ts_ms: action.signal_ts_ms, remaining_quantity: Some(remaining_order_quantity), order_id: action.order_id.clone(), eligible_after_ms: action.eligible_after_ms });
                                if let Some(ctx) = order_context.as_mut() { ctx.2 = "partially_filled".into(); }
                                execution = "partially_filled_sell".into();
                            } else {
                                order_remaining_quantity = Some(remaining_position);
                                if let Some(ctx) = order_context.as_mut() { ctx.2 = "partially_filled".into(); }
                                execution = "position_residual_below_quantity_step".into();
                            }
                        } else {
                            order_remaining_quantity = Some(0.0);
                            // A fully closed paper position is the only point at
                            // which execution P&L is complete. Feed its exact,
                            // fee-inclusive result back to the same pending
                            // Mechanics prediction; never train on an open or
                            // partially exited position.
                            // A false result means this exact label was already
                            // matured by the causal forward-price path or the
                            // position predates execution-linked Mechanics labels.
                            self.enqueue_completed_paper_outcome(&open, event.ts_ms);
                            self.retry_pending_paper_outcomes();
                            self.pending_exit_reason = None;
                            execution = exit_reason.map(str::to_owned).unwrap_or_else(|| if action.signal_ts_ms == event.ts_ms { "exited_long" } else { "filled_pending_sell" }.into());
                        }
                    } else {
                        self.position = Some(open);
                        self.pending = Some(PendingAction { action: "sell".into(), signal_ts_ms: action.signal_ts_ms, remaining_quantity: Some(desired_quantity), order_id: action.order_id.clone(), eligible_after_ms: action.eligible_after_ms });
                        if let Some(ctx) = order_context.as_mut() { ctx.2 = "pending_liquidity".into(); }
                        execution = "pending_sell_insufficient_depth".into();
                    }
                }
            }
        }
        if let Some((side, created_at_ms, mut status, order_id)) = order_context {
            if status == "filled" && order_fill_quantity.is_none() { status = if execution == "skipped_insufficient_cash" { "rejected" } else { "filled" }.into(); }
            let order = PaperOrderLifecycle {
                order_id,
                side, status: status.clone(), created_at_ms, updated_at_ms: event.ts_ms,
                requested_quantity: order_requested_quantity, filled_quantity: order_fill_quantity,
                remaining_quantity: order_remaining_quantity, average_fill_price: order_fill_price,
                fees_paid: order_fees,
                reject_reason: (status == "rejected").then(|| risk_rejection.clone().unwrap_or_else(|| "insufficient_cash_or_quantity".to_owned())),
            };
            self.record_order(order);
        }
        let equity = self.equity();
        self.peak_equity = self.peak_equity.max(equity);
        if self.peak_equity > 0.0 {
            self.max_drawdown_pct = self.max_drawdown_pct.max((self.peak_equity - equity) / self.peak_equity * 100.0);
        }
        if self.position.is_some()
            && self.config.max_drawdown_pct_limit.is_some_and(|limit| self.max_drawdown_pct >= limit)
        {
            self.pending_exit_reason.get_or_insert_with(|| "max_drawdown_limit".to_owned());
        }
        let spread_bps = match (event.bid, event.ask) {
            (Some(bid), Some(ask)) if bid + ask > 0.0 => Some((ask - bid) / ((ask + bid) / 2.0) * 10_000.0),
            _ => None,
        };
        let decision_reason = exit_reason.map(str::to_owned)
            .unwrap_or_else(|| adaptive_decision.map(|value| value.reason.clone())
                .unwrap_or_else(|| decision.rationale.clone()));
        self.latest_decision_reason = Some(decision_reason.clone());
        let record = PaperMirrorRecord {
            cycle_id: cycle_id.to_owned(), event_id: event.event_id.clone(), venue: event.venue.clone(),
            symbol: event.symbol.clone(), quote_currency: self.config.quote_currency.to_uppercase(),
            contract_multiplier: self.config.contract_multiplier, quantity_step: self.config.quantity_step,
            notional_per_trade: self.config.notional_per_trade, reinvest_profits: self.config.reinvest_profits,
            fee_bps: self.config.fee_bps, slippage_bps: self.config.slippage_bps,
            ts_ms: event.ts_ms, strategy_version: strategy_version.to_owned(),
            config_fingerprint: decision.config_fingerprint.clone(), reject_reason: decision.reject_reason,
            bullish_weights: BTreeMap::new(), bearish_weights: BTreeMap::new(), action: decision.action.clone(),
            reason: decision_reason,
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
            decision_authority: if scanner_decision.is_some() { "scanner_adaptive_mechanics".to_owned() } else { "none".to_owned() },
            scanner_decision_id: scanner_decision.map(|value| value.decision_id.clone()),
            scanner_decision_event_id: scanner_decision.map(|value| value.source_event_id.clone()),
            scanner_decision_at_ms: scanner_decision.map(|value| value.decision_at_ms),
            features: decision.features.clone(), attention: Vec::new(),
            attended_features: Vec::new(), decision_vector: decision.decision_vector,
            magnitude: decision.magnitude, angle_radians: decision.angle_radians, spread_bps, execution,
            order: self.latest_order.clone(),
            equity, cash: self.cash, realized_pnl: self.realized_pnl, fees_paid: self.fees_paid,
            funding_paid: self.funding_paid,
            open_position: self.position.is_some(),
        };
        (record, trade)
    }
}

/// Compact, event-keyed replay payload for Poke. It keeps only fields
/// required to reproduce the decision and paper execution after a retry;
/// relationship matrices and other large diagnostic tensors stay in memory.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct PokeAdaptiveDecisionReplay {
    instrument_id: String,
    venue_id: String,
    schema_fingerprint: String,
    feature_names: Vec<String>,
    feature_values: Vec<Option<f64>>,
    attended_features: Vec<f64>,
    directional_contributions: Vec<f64>,
    score: f64,
    action: String,
    reason: String,
    warmup_complete: bool,
    evidence_ready: bool,
    directional_outcomes_matured: u64,
    decision_eligible: bool,
    decision_horizon_windows: u64,
    edge_validity_horizon_windows: u64,
    temporal_confidence: f64,
}

impl From<&crate::adaptive_mechanics::AdaptiveMechanicsDecision> for PokeAdaptiveDecisionReplay {
    fn from(value: &crate::adaptive_mechanics::AdaptiveMechanicsDecision) -> Self {
        Self {
            instrument_id: value.instrument_id.clone(),
            venue_id: value.venue_id.clone(),
            schema_fingerprint: value.schema_fingerprint.clone(),
            feature_names: value.feature_names.clone(),
            feature_values: value.feature_values.clone(),
            attended_features: value.attended_features.clone(),
            directional_contributions: value.directional_contributions.clone(),
            score: value.score,
            action: value.action.clone(),
            reason: value.reason.clone(),
            warmup_complete: value.warmup_complete,
            evidence_ready: value.evidence_readiness.ready,
            directional_outcomes_matured: value.directional_outcomes_matured,
            decision_eligible: value.temporal.decision_eligible,
            decision_horizon_windows: value.temporal.decision_horizon_windows,
            edge_validity_horizon_windows: value.temporal.edge_validity_horizon_windows,
            temporal_confidence: value.temporal.temporal_confidence,
        }
    }
}

impl PokeAdaptiveDecisionReplay {
    fn into_decision(self) -> crate::adaptive_mechanics::AdaptiveMechanicsDecision {
        crate::adaptive_mechanics::AdaptiveMechanicsDecision {
            instrument_id: self.instrument_id,
            venue_id: self.venue_id,
            schema_fingerprint: self.schema_fingerprint,
            availability: vec![true; self.feature_names.len()],
            coverage: 1.0,
            feature_names: self.feature_names,
            feature_values: self.feature_values,
            attention: Vec::new(),
            learned_relationships: Vec::new(),
            attended_features: self.attended_features,
            directional_contributions: self.directional_contributions,
            cross_variable_contributions: Vec::new(),
            active_cross_variable_dependencies: Vec::new(),
            directional_weights: Vec::new(),
            directional_weight_observations: Vec::new(),
            directional_outcomes_matured: self.directional_outcomes_matured,
            learned_weighted_features: Vec::new(),
            live_weighted_features: Vec::new(),
            score: self.score,
            action: self.action,
            reason: self.reason,
            warmup_complete: self.warmup_complete,
            evidence_readiness: crate::adaptive_mechanics::EvidenceReadiness {
                ready: self.evidence_ready,
                ..Default::default()
            },
            temporal: crate::adaptive_mechanics::AdaptiveTemporalEstimate {
                decision_eligible: self.decision_eligible,
                decision_horizon_windows: self.decision_horizon_windows,
                edge_validity_horizon_windows: self.edge_validity_horizon_windows,
                temporal_confidence: self.temporal_confidence,
                ..Default::default()
            },
        }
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
    /// Explicit decision provenance: only a validated Scanner envelope may authorize entries.
    #[serde(default)] pub decision_authority: String,
    #[serde(default)] pub scanner_decision_id: Option<String>,
    #[serde(default)] pub scanner_decision_event_id: Option<String>,
    #[serde(default)] pub scanner_decision_at_ms: Option<i64>,
    pub bullish_weights: BTreeMap<String, f64>, pub bearish_weights: BTreeMap<String, f64>, pub action: String,
    pub reason: String, pub features: BTreeMap<String, f64>, pub attention: Vec<Vec<f64>>,
    pub attended_features: Vec<f64>, pub decision_vector: [f64; 2], pub magnitude: f64,
    pub angle_radians: f64, pub spread_bps: Option<f64>, pub execution: String,
    #[serde(default)] pub order: Option<PaperOrderLifecycle>,
    pub equity: f64, pub cash: f64, pub realized_pnl: f64, pub fees_paid: f64,
    #[serde(default)] pub funding_paid: f64,
    pub open_position: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PaperTradeRecord {
    pub cycle_id: String, pub symbol: String, pub venue: String, pub quote_currency: String,
    pub strategy_version: String, pub entry_event_id: String, pub exit_event_id: String,
    pub entry_ts_ms: i64, pub exit_ts_ms: i64, pub quantity: f64, pub contract_multiplier: f64,
    pub quantity_step: f64, pub fee_bps: f64, pub slippage_bps: f64, pub reinvest_profits: bool, pub entry_price: f64,
    pub exit_price: f64, pub gross_pnl: f64, pub fees: f64,
    #[serde(default)] pub funding_paid: f64,
    pub net_pnl: f64,
    pub return_pct: f64, pub exit_reason: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct PaperOpenPositionSnapshot {
    pub entry_ts_ms: i64, pub entry_event_id: String, pub strategy_version: String, pub quantity: f64, pub contract_multiplier: f64, pub entry_price: f64, pub entry_fee: f64,
    pub stop_loss_price: Option<f64>, pub take_profit_price: Option<f64>, pub trailing_stop_price: Option<f64>,
    #[serde(default)] pub adaptive_edge_id: Option<String>,
    #[serde(default)] pub funding_paid: f64,
    pub unrealized_pnl: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct PaperAccountSnapshot {
    pub symbol: String, pub venue: String, pub quote_currency: String,
    pub contract_multiplier: f64, pub quantity_step: f64,
    pub initial_cash: f64, pub cash: f64, pub equity: f64, pub net_pnl: f64,
    pub realized_pnl: f64, pub unrealized_pnl: f64, pub fees_paid: f64,
    #[serde(default)] pub funding_paid: f64,
    #[serde(default)] pub cost_schedule: Option<crate::providers::cost_schedule::ProviderCostSchedule>,
    #[serde(default)] pub funding_cost_history: Vec<PaperFundingCostRecord>,
    pub max_drawdown_pct: f64,
    #[serde(default)] pub max_drawdown_pct_limit: Option<f64>,
    #[serde(default)] pub risk_halt_active: bool,
    pub events: u64, pub decisions: u64, pub buy_signals: u64, pub sell_signals: u64,
    pub wait_signals: u64, pub entries: u64, pub exits: u64, pub wins: u64, pub losses: u64,
    pub win_rate_pct: f64, pub net_winning_pnl: f64, pub net_losing_pnl: f64, pub profit_factor: Option<f64>, pub skipped_entries: u64,
    pub has_open_position: bool, pub open_position: Option<PaperOpenPositionSnapshot>, pub pending_action: Option<String>,
    #[serde(default)] pub pending_exit_reason: Option<String>,
    pub adaptive_edge_status: Option<String>,
    pub latest_adaptive_decision: Option<PokeAdaptiveDecisionSummary>,
    #[serde(default)] pub latest_decision_authority: Option<String>,
    #[serde(default)] pub latest_scanner_decision_id: Option<String>,
    #[serde(default)] pub latest_scanner_decision_event_id: Option<String>,
    #[serde(default)] pub latest_scanner_decision_at_ms: Option<i64>,
    #[serde(default)] pub latest_decision_action: Option<String>,
    #[serde(default)] pub latest_decision_reason: Option<String>,
    #[serde(default)] pub last_event_ts_ms: Option<i64>,
    #[serde(default)] pub last_event_id: Option<String>,
    pub latest_order: Option<PaperOrderLifecycle>,
    pub order_history: Vec<PaperOrderLifecycle>,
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
    pub fn stop(&mut self) {
        self.active = false;
        self.paused = false;
        let stopped_at_ms = chrono::Utc::now().timestamp_millis();
        let cycle_id = self.cycle_id.as_deref().unwrap_or("unknown");
        for account in self.accounts.values_mut() {
            if account.position.is_some() {
                // No synthetic close price is available at a lifecycle mutation.
                // Preserve the open position and its durable exit intent in the
                // archive so it cannot be mistaken for a completed trade.
                account.pending_exit_reason.get_or_insert_with(|| "session_stopped".to_owned());
            }
            if let Some(pending) = account.pending.take() {
                if pending.action == "buy" {
                    account.record_order(PaperOrderLifecycle {
                        order_id: if pending.order_id.is_empty() {
                            format!("poke:{}:{}:{}:{}", cycle_id, account.config.venue, account.config.symbol, pending.signal_ts_ms)
                        } else {
                            pending.order_id.clone()
                        },
                        side: "buy".to_owned(),
                        status: "cancelled".to_owned(),
                        created_at_ms: pending.signal_ts_ms,
                        updated_at_ms: stopped_at_ms,
                        requested_quantity: pending.remaining_quantity,
                        filled_quantity: None,
                        remaining_quantity: pending.remaining_quantity,
                        average_fill_price: None,
                        fees_paid: 0.0,
                        reject_reason: Some("cancelled_by_session_stop".to_owned()),
                    });
                } else {
                    // Retain an existing sell instruction as archived state;
                    // it is not reported as filled without a later provider quote.
                    account.pending = Some(pending);
                }
            }
            if account.position.is_some() {
                account.latest_decision_reason = Some(
                    "Poke session stopped; open paper position archived with an exit pending".to_owned(),
                );
            }
        }
    }
    pub fn pause(&mut self) {
        if !self.active || self.paused { return; }
        self.paused = true;
        let paused_at_ms = chrono::Utc::now().timestamp_millis();
        let cycle_id = self.cycle_id.as_deref().unwrap_or("unknown").to_owned();
        for account in self.accounts.values_mut() {
            // Never let an entry submitted before pause execute after a later
            // resume. Reduce-only exits remain pending and may still fill.
            account.cancel_pending_entry_for_pause(paused_at_ms, &cycle_id);
        }
    }
    pub fn resume(&mut self) { if self.active { self.paused = false; } }
    pub fn is_active(&self) -> bool { self.active && !self.paused }
    pub fn is_running(&self) -> bool { self.active }
    pub fn is_paused(&self) -> bool { self.active && self.paused }

    pub fn instrument_worker_keys(&self, owner_uid: &str) -> Vec<InstrumentWorkerKey> {
        let Some(cycle_id) = self.cycle_id.as_deref() else { return Vec::new(); };
        if !self.active || owner_uid.trim().is_empty() { return Vec::new(); }
        self.accounts.values().map(|account| InstrumentWorkerKey {
            owner: owner_uid.to_owned(), broker: account.config.venue.clone(),
            account: format!("poke:{cycle_id}"), instrument: account.config.symbol.clone(),
        }).collect()
    }

    pub fn cycle_id_owned(&self) -> Option<String> { self.cycle_id.clone() }

    /// Reuse the exact Poke-owned adaptive decision when an event is retried
    /// after the learner advanced but its simulated account checkpoint failed.
    pub fn adaptive_decision_for_event(
        &self,
        event: &MarketEvent,
    ) -> Option<crate::adaptive_mechanics::AdaptiveMechanicsDecision> {
        let account = self.accounts.get(&format!("{}::{}", event.venue, event.symbol))?;
        if account.last_adaptive_tick_event_time_ms != Some(event.ts_ms)
            || account.latest_adaptive_decision_ts_ms != Some(event.ts_ms)
            || account.latest_adaptive_decision_event_id.as_deref() != Some(event.event_id.as_str()) {
            return None;
        }
        account.latest_adaptive_decision.as_ref().filter(|decision| {
            decision.instrument_id.eq_ignore_ascii_case(&event.symbol)
                && decision.venue_id.eq_ignore_ascii_case(&event.venue)
        }).cloned().map(PokeAdaptiveDecisionReplay::into_decision)
    }

    /// Exact owner-scoped Poke edge that queued a forward outcome on this event.
    /// The pending label is read from this session's own adaptive learner.
    pub fn adaptive_edge_outcome_identity_for_event(
        &self,
        event: &MarketEvent,
    ) -> Option<(String, i64)> {
        let account = self.accounts.get(&format!("{}::{}", event.venue, event.symbol))?;
        if account.latest_adaptive_decision_ts_ms != Some(event.ts_ms)
            || account.latest_adaptive_decision_event_id.as_deref() != Some(event.event_id.as_str()) {
            return None;
        }
        let edge = account.adaptive_edge.as_ref()?;
        let learner = account.adaptive_learner.as_ref()?;
        learner.pending_directional_outcomes.iter().find(|sample|
            sample.decision_ts_ms == event.ts_ms
                && sample.edge_id.as_deref() == Some(edge.edge_id.as_str())
        ).map(|sample| (edge.edge_id.clone(), sample.decision_ts_ms))
    }

    /// Net, directional outcomes matured by this exact provider event in this
    /// Poke session. Each tuple is edge ID, decision time, availability time,
    /// and bounded signed net reward.
    pub fn adaptive_matured_edge_outcomes_for_event(
        &self,
        event: &MarketEvent,
    ) -> Vec<(String, i64, i64, f64)> {
        let Some(account) = self.accounts.get(&format!("{}::{}", event.venue, event.symbol)) else {
            return Vec::new();
        };
        let Some(learner) = account.adaptive_learner.as_ref() else { return Vec::new(); };
        learner.directional_outcome_evidence.iter()
            .filter(|sample| sample.available_at_ms == event.ts_ms && !sample.edge_id.trim().is_empty())
            .map(|sample| {
                let net = sample.gross_directional_move_bps - sample.transaction_cost_bps;
                (sample.edge_id.clone(), sample.decision_ts_ms, sample.available_at_ms,
                    (net / 20.0).tanh())
            })
            .filter(|(_, decision_ts_ms, available_at_ms, reward)|
                *available_at_ms > *decision_ts_ms && reward.is_finite())
            .collect()
    }

    pub fn persisted_state_is_newer_than(&self, other: &Self) -> bool {
        let revision = |session: &Self| {
            let mut event_count = 0_u64;
            let mut latest_event_ts = 0_i64;
            let mut latest_adaptive_checkpoint = 0_i64;
            let mut latest_adaptive_tick = 0_i64;
            for account in session.accounts.values() {
                event_count = event_count.saturating_add(account.events);
                latest_event_ts = latest_event_ts.max(account.last_event_ts_ms.unwrap_or(0));
                latest_adaptive_checkpoint = latest_adaptive_checkpoint
                    .max(account.last_adaptive_checkpoint_ts_ms.unwrap_or(0));
                latest_adaptive_tick = latest_adaptive_tick
                    .max(account.last_adaptive_tick_event_time_ms.unwrap_or(0));
            }
            (event_count, latest_event_ts, latest_adaptive_checkpoint, latest_adaptive_tick)
        };
        let persisted = revision(self);
        let local = revision(other);
        persisted.0 > local.0
            || persisted.2 > local.2
            || persisted.3 > local.3
            || (persisted.0 == local.0 && persisted.1 > local.1)
    }

    #[cfg(test)]
    pub fn instrument_activity_unit(&self, key: &InstrumentWorkerKey) -> Option<crate::adaptive_timing::ActivityUnit> {
        self.accounts.values().find(|account|
            account.config.venue == key.broker && account.config.symbol == key.instrument
        ).map(|account| account.config.activity_unit)
    }

    pub fn instrument_account_config(&self, key: &InstrumentWorkerKey) -> Option<PaperAccountConfig> {
        self.accounts.values().find(|account|
            account.config.venue == key.broker && account.config.symbol == key.instrument
        ).map(|account| account.config.clone())
    }


    pub fn adaptive_checkpoint_due(&self, event: &MarketEvent) -> bool {
        let key = format!("{}::{}", event.venue, event.symbol);
        self.accounts.get(&key).is_some_and(|account|
            account.latest_adaptive_decision_ts_ms.is_some_and(|latest| latest <= event.ts_ms)
                && account.last_adaptive_checkpoint_ts_ms.is_none_or(|last| event.ts_ms.saturating_sub(last) >= crate::adaptive_mechanics::ADAPTIVE_WINDOW_DURATION_MS)
        )
    }

    pub fn mark_adaptive_checkpointed(&mut self, event: &MarketEvent) {
        let key = format!("{}::{}", event.venue, event.symbol);
        if let Some(account) = self.accounts.get_mut(&key) {
            account.last_adaptive_checkpoint_ts_ms = Some(
                account.last_adaptive_checkpoint_ts_ms.unwrap_or(i64::MIN).max(event.ts_ms)
            );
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

    /// Build a Poke-owned activity-bar timing prediction from this session's
    /// own edge and matured directional calibration. The prediction is attached
    /// directly to the virtual worker checkpoint; it never enters the funded
    /// Mechanics outbox. Spread-only cost evidence remains explicitly unverified,
    /// so this evidence can train timing but cannot authorize a Live entry.
    pub fn poke_timing_prediction_draft(
        &self,
        event: &MarketEvent,
        decision: &crate::adaptive_mechanics::AdaptiveMechanicsDecision,
        decision_bar: u64,
    ) -> Option<crate::adaptive_timing::TimingPredictionDraft> {
        if event.ts_ms <= 0 || decision_bar == 0
            || !decision.evidence_readiness.ready
            || !decision.temporal.decision_eligible
            || !decision.score.is_finite()
        {
            return None;
        }
        let direction = match decision.action.as_str() {
            "buy" => 1_i8,
            "sell" => -1_i8,
            _ => return None,
        };
        let key = format!("{}::{}", event.venue, event.symbol);
        let account = self.accounts.get(&key)?;
        let edge = account.adaptive_edge.as_ref()?;
        if !matches!(edge.lifecycle_status.as_str(), "VALIDATED" | "DECISION_ELIGIBLE")
            || edge.edge_id.trim().is_empty()
            || edge.model_version.trim().is_empty()
            || edge.relationship_fingerprint.trim().is_empty()
            || edge.instrument_id != decision.instrument_id
            || edge.venue_id != decision.venue_id
            || edge.schema_fingerprint != decision.schema_fingerprint
            || edge.direction != decision.action
            || edge.last_event_time_ms != event.ts_ms
        {
            return None;
        }
        let learner = account.adaptive_learner.as_ref()?;
        let calibration = learner.timing_calibration_for_direction(direction)?;
        let sample = learner.pending_directional_outcomes.iter().rev().find(|sample| {
            sample.decision_ts_ms == event.ts_ms
                && sample.edge_id.as_deref() == Some(edge.edge_id.as_str())
                && sample.decision_action == decision.action
                && sample.label_due_at_ms > event.ts_ms
                && sample.reference_price.is_finite()
                && sample.reference_price > 0.0
                && sample.round_trip_cost_bps.is_finite()
                && sample.round_trip_cost_bps >= 0.0
        })?;
        let cycle_id = self.cycle_id.as_deref()?;
        let prediction_id = format!("poke:{cycle_id}:{}:{}", edge.edge_id, sample.decision_id);
        Some(crate::adaptive_timing::TimingPredictionDraft {
            schema_version: 4,
            prediction_id,
            edge_id: edge.edge_id.clone(),
            pattern_key: edge.relationship_fingerprint.clone(),
            relationship_fingerprint: edge.relationship_fingerprint.clone(),
            model_version: edge.model_version.clone(),
            mechanics_score: decision.score,
            decision_bar,
            decision_ts_ms: event.ts_ms,
            label_due_at_ms: sample.label_due_at_ms,
            reference_price: sample.reference_price,
            pass_id: calibration.validation_pass_id,
            independence_key: sample.decision_id.clone(),
            direction,
            baseline_direction: 0,
            expected_move_bps: calibration.expected_move_bps,
            transaction_cost_bps: sample.round_trip_cost_bps,
            transaction_cost_verified: false,
        })
    }


    /// Build a Scanner instruction only from this exact session's learner output
    /// for the accepted provider event. The owner and cycle are embedded so a
    /// global session decision cannot be reused by a card session (or vice versa).
    pub fn scanner_decision_for_event(
        &self,
        owner_uid: &str,
        event: &MarketEvent,
        adaptive_override: Option<&crate::adaptive_mechanics::AdaptiveMechanicsDecision>,
    ) -> Option<ScannerPokeDecision> {
        if !self.active || self.paused || owner_uid.trim().is_empty()
            || event.event_id.trim().is_empty() || event.ts_ms <= 0 {
            return None;
        }
        let cycle_id = self.cycle_id.as_deref()?;
        let account = self.accounts.get(&format!("{}::{}", event.venue, event.symbol))?;
        if account.last_adaptive_tick_event_time_ms != Some(event.ts_ms)
            || account.latest_adaptive_decision_ts_ms != Some(event.ts_ms)
            || account.latest_adaptive_decision_event_id.as_deref() != Some(event.event_id.as_str()) {
            return None;
        }
        let adaptive_decision = adaptive_override.cloned()
            .or_else(|| self.adaptive_decision_for_event(event))?;
        if !adaptive_decision.instrument_id.eq_ignore_ascii_case(&event.symbol)
            || !adaptive_decision.venue_id.eq_ignore_ascii_case(&event.venue) {
            return None;
        }
        let expires_at_ms = event.ts_ms.saturating_add(120_000);
        Some(ScannerPokeDecision {
            decision_id: format!("poke-scanner:{}:{}:{}:{}:{}", cycle_id, event.venue,
                event.symbol, event.ts_ms, event.event_id),
            owner_uid: owner_uid.to_owned(), cycle_id: cycle_id.to_owned(),
            venue_id: event.venue.clone(), instrument_id: event.symbol.clone(),
            source_event_id: event.event_id.clone(), decision_at_ms: event.ts_ms,
            expires_at_ms, source: "scanner_adaptive_mechanics".to_owned(), adaptive_decision,
        })
    }

    /// Poke's production entry/exit instruction path. An absent, stale, or
    /// cross-owner/cross-session Scanner decision becomes neutral; account-level
    /// protective exits still run inside the paper execution engine.
    pub fn process_event_with_scanner_decision(
        &mut self,
        owner_uid: &str,
        event: &MarketEvent,
        scanner_decision: Option<&ScannerPokeDecision>,
    ) -> Option<(PaperMirrorRecord, Option<PaperTradeRecord>)> {
        let cycle_id = self.cycle_id.as_deref()?;
        let accepted = if self.paused { None } else {
            scanner_decision.filter(|value| value.valid_for(owner_uid, cycle_id, event))
        };
        let adaptive = accepted.map(|value| &value.adaptive_decision);
        self.process_event_internal(event, adaptive, accepted)
    }

    /// Legacy direct injection is test-only. Production handlers must use the
    /// explicit Scanner decision envelope above.
    #[cfg(test)]
    pub fn process_event_with_adaptive_decision(
        &mut self,
        event: &MarketEvent,
        _decision: &Signal,
        _strategy_version: &str,
        adaptive_decision: Option<&crate::adaptive_mechanics::AdaptiveMechanicsDecision>,
    ) -> Option<(PaperMirrorRecord, Option<PaperTradeRecord>)> {
        self.process_event_internal(event, adaptive_decision, None)
    }

    /// Compatibility adapter for legacy unit fixtures. Production ingestion
    /// must use the exact owner/session/event-bound Scanner envelope above.
    #[cfg(test)]
    pub fn process_event(
        &mut self,
        event: &MarketEvent,
        signal: &Signal,
        strategy_version: &str,
    ) -> Option<(PaperMirrorRecord, Option<PaperTradeRecord>)> {
        if !self.is_active() || event.event_id.trim().is_empty() || event.ts_ms <= 0 {
            return None;
        }
        let cycle_id = self.cycle_id.as_deref().unwrap_or("unknown").to_owned();
        let key = format!("{}::{}", event.venue, event.symbol);
        let account = self.accounts.get_mut(&key)?;
        if !account.can_accept_provider_event(event) {
            return None;
        }
        account.apply_funding_costs(event).ok()?;
        account.record_provider_event(event);
        Some(account.process(event, signal, &cycle_id, strategy_version, None, None))
    }

    fn process_event_internal(
        &mut self,
        event: &MarketEvent,
        adaptive_decision: Option<&crate::adaptive_mechanics::AdaptiveMechanicsDecision>,
        scanner_decision: Option<&ScannerPokeDecision>,
    ) -> Option<(PaperMirrorRecord, Option<PaperTradeRecord>)> {
        if !self.active { return None; }
        let paused = self.paused;
        let cycle_id = self.cycle_id.as_deref().unwrap_or("unknown").to_owned();
        let key = format!("{}::{}", event.venue, event.symbol);
        let account = self.accounts.get_mut(&key)?;
        if event.event_id.trim().is_empty() || event.ts_ms <= 0 {
            return None;
        }
        if !account.can_accept_provider_event(event) {
            return None;
        }
        if account.apply_funding_costs(event).is_err() {
            return None;
        }
        account.record_provider_event(event);
        if paused {
            account.cancel_pending_entry_for_pause(event.ts_ms, &cycle_id);
        }
        // An Adaptive Mechanics decision is executable only for the exact
        // provider event whose completed activity window produced and stored it.
        // This prevents a delayed/replayed caller from attaching an older
        // direction to a newer quote, even when instrument and venue match.
        let exact_adaptive_decision = adaptive_decision.filter(|_| {
            account.last_adaptive_tick_event_time_ms == Some(event.ts_ms)
                && account.latest_adaptive_decision_ts_ms == Some(event.ts_ms)
                && account.latest_adaptive_decision_event_id.as_deref() == Some(event.event_id.as_str())
        });
        // Poke builds its execution signal only from the provider event and
        // the exact Scanner decision. No Live signal or Live diagnostics enter.
        let (poke_signal, poke_strategy_version) = build_poke_signal(event, exact_adaptive_decision);
        Some(account.process(event, &poke_signal, &cycle_id, &poke_strategy_version, exact_adaptive_decision, scanner_decision))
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
                unrealized_pnl: account.unrealized_pnl(), fees_paid: account.fees_paid,
                funding_paid: account.funding_paid,
                cost_schedule: account.config.cost_schedule.clone(),
                funding_cost_history: account.funding_cost_history.clone(),
                max_drawdown_pct: account.max_drawdown_pct,
                max_drawdown_pct_limit: account.config.max_drawdown_pct_limit,
                risk_halt_active: account.config.max_drawdown_pct_limit
                    .is_some_and(|limit| account.max_drawdown_pct >= limit),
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
                    trailing_stop_price: position.trailing_stop_price,
                    adaptive_edge_id: position.adaptive_edge_id.clone(),
                    funding_paid: position.funding_paid,
                    unrealized_pnl: account.unrealized_pnl(),
                }),
                pending_action: account.pending.as_ref().map(|pending| pending.action.clone()),
                pending_exit_reason: account.pending_exit_reason.clone(),
                adaptive_edge_status: account.adaptive_edge.as_ref().map(|edge| edge.lifecycle_status.clone()),
                latest_adaptive_decision: account.latest_adaptive_summary.clone(),
                latest_decision_authority: account.latest_decision_authority.clone(),
                latest_scanner_decision_id: account.latest_scanner_decision_id.clone(),
                latest_scanner_decision_event_id: account.latest_scanner_decision_event_id.clone(),
                latest_scanner_decision_at_ms: account.latest_scanner_decision_at_ms,
                latest_decision_action: account.latest_decision_action.clone(),
                latest_decision_reason: account.latest_decision_reason.clone(),
                last_event_ts_ms: account.last_event_ts_ms,
                last_event_id: account.last_event_id.clone(),
                latest_order: account.latest_order.clone(),
                order_history: account.order_history.clone(),
            }
        }).collect();
        PaperSessionSnapshot {
            cycle_id: self.cycle_id.clone(), active: self.is_active(), paused: self.is_paused(), accounts,
            live_execution_enabled: false,
            note: "Isolated owner-scoped paper ledgers; fills use observed bid/ask, resolved commission/slippage and provider funding/financing costs. No broker orders are sent."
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
            stop_loss_bps: None, take_profit_bps: None, trailing_stop_bps: None,
            max_drawdown_pct_limit: None,
            execution_latency_ms: 0, max_order_age_ms: 60_000,
            activity_unit: crate::adaptive_timing::ActivityUnit::Ticks, activity_threshold: None,
            provider_metadata_fingerprint: None, funding_interval_ms: None,
            cost_overrides: Default::default(),
            cost_schedule: Some(crate::providers::cost_schedule::ProviderCostSchedule::conservative_assumed(
                "venue-a", "BTCUSDT", None, false,
            )) }
    }
    #[test]
    fn paper_funding_costs_use_assumed_schedule_then_published_provider_rate_and_survive_restore() {
        let mut cfg = config();
        cfg.venue = "binance_usdm".into();
        cfg.funding_interval_ms = Some(1_000);
        cfg.cost_schedule = Some(crate::providers::cost_schedule::ProviderCostSchedule::conservative_assumed(
            "binance_usdm", "binance_usdm:BTCUSDT", None, true,
        ));
        let mut account = PaperAccount::new(cfg);
        account.last_bid = Some(100.0);
        account.position = Some(OpenPosition {
            entry_ts_ms: 1_000,
            entry_event_id: "entry".into(),
            quantity: 2.0,
            entry_price: 100.0,
            last_funding_accrual_ms: Some(1_000),
            ..OpenPosition::default()
        });

        let assumed_event = event(3_000, Some(99.99), Some(100.01));
        account.apply_funding_costs(&assumed_event).unwrap();
        assert!((account.funding_paid - 0.4).abs() < 1e-9);
        assert!((account.cash - (20_000.0 - 0.4)).abs() < 1e-9);
        assert_eq!(account.funding_cost_history.len(), 1);
        assert_eq!(account.funding_cost_history[0].source, "assumed");
        assert_eq!(account.funding_cost_history[0].interval_count, 2);

        let mut published_event = event(4_000, Some(99.99), Some(100.01));
        // Binance historical funding records can be represented as a
        // mark_price event when the provider supplies the settlement mark.
        published_event.event_id = "funding:4000".into();
        published_event.event_type = "mark_price".into();
        published_event.price = Some(200.0);
        published_event.funding_rate = Some(0.0005);
        account.apply_funding_costs(&published_event).unwrap();
        assert!((account.funding_paid - 0.6).abs() < 1e-9);
        assert!((account.realized_pnl + 0.6).abs() < 1e-9);
        assert_eq!(account.funding_cost_history.len(), 2);
        assert_eq!(account.funding_cost_history[1].source, "published");
        assert!((account.funding_cost_history[1].amount - 0.2).abs() < 1e-9);
        assert_eq!(
            account.config.cost_schedule.as_ref().unwrap().funding.source,
            Some(crate::providers::cost_schedule::CostSource::Assumed)
        );

        let restored: PaperAccount = serde_json::from_value(
            serde_json::to_value(&account).unwrap(),
        ).unwrap();
        assert!((restored.funding_paid - 0.6).abs() < 1e-9);
        assert_eq!(restored.funding_cost_history.len(), 2);
        assert!((restored.position.as_ref().unwrap().funding_paid - 0.6).abs() < 1e-9);
        assert_eq!(
            restored.config.cost_schedule.as_ref().unwrap().funding.source,
            Some(crate::providers::cost_schedule::CostSource::Assumed)
        );
    }

    #[test]
    fn invalid_provider_funding_event_fails_closed_without_changing_paper_cash() {
        let mut cfg = config();
        cfg.venue = "binance_usdm".into();
        cfg.funding_interval_ms = Some(1_000);
        cfg.cost_schedule = Some(crate::providers::cost_schedule::ProviderCostSchedule::conservative_assumed(
            "binance_usdm", "binance_usdm:BTCUSDT", None, true,
        ));
        let mut account = PaperAccount::new(cfg);
        account.position = Some(OpenPosition {
            entry_ts_ms: 1_000,
            entry_event_id: "entry".into(),
            quantity: 2.0,
            entry_price: 100.0,
            last_funding_accrual_ms: Some(1_000),
            ..OpenPosition::default()
        });
        let before_cash = account.cash;
        let mut invalid = event(2_000, Some(99.99), Some(100.01));
        invalid.event_type = "funding".into();
        invalid.funding_rate = Some(1.5);
        assert!(account.apply_funding_costs(&invalid).is_err());
        assert_eq!(account.cash, before_cash);
        assert_eq!(account.funding_cost_history.len(), 0);
    }

    fn event(ts_ms: i64, bid: Option<f64>, ask: Option<f64>) -> MarketEvent {
        MarketEvent { event_id: format!("e{ts_ms}"), venue: "venue-a".into(), symbol: "BTCUSDT".into(),
            event_type: "book".into(), ts_ms, price: None, size: None, side: None, bid, ask,
            bid_size: Some(100.0), ask_size: Some(100.0), funding_rate: None, open_interest: None, liquidation_side: None }
    }
    fn adaptive_decision(instrument: &str, venue: &str, action: &str) -> crate::adaptive_mechanics::AdaptiveMechanicsDecision {
        crate::adaptive_mechanics::AdaptiveMechanicsDecision {
            instrument_id: instrument.into(), venue_id: venue.into(), schema_fingerprint: "test-schema".into(),
            feature_names: vec!["momentum".into()], feature_values: vec![Some(0.8)], availability: vec![true], coverage: 1.0,
            attention: vec![], learned_relationships: vec![], attended_features: vec![0.8],
            directional_contributions: vec![0.9, -0.1], cross_variable_contributions: vec![], active_cross_variable_dependencies: vec![], directional_weights: vec![],
            directional_weight_observations: vec![], directional_outcomes_matured: 12,
            learned_weighted_features: vec![], live_weighted_features: vec![],
            score: 0.9, action: action.into(), reason: "Poke-owned adaptive test decision".into(),
            warmup_complete: true,
            evidence_readiness: crate::adaptive_mechanics::EvidenceReadiness {
                ready: true, data_fresh: true, ..Default::default()
            },
            temporal: crate::adaptive_mechanics::AdaptiveTemporalEstimate {
                decision_eligible: true, ..Default::default()
            },
        }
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
        assert_eq!(first_key.account, "poke:cycle-owner-a"); assert_ne!(first_key, second_key);
        let restored: PaperSession = serde_json::from_slice(&serde_json::to_vec(&first).unwrap()).unwrap();
        assert_eq!(restored.instrument_worker_keys("owner-a"), vec![first_key]);
    }
    #[test]
    fn completed_paper_position_matures_its_exact_mechanics_prediction_once() {
        let schema = crate::adaptive_mechanics::AdaptiveVariableSchema {
            instrument_id: "BTCUSDT".into(),
            venue_id: "venue-a".into(),
            market_type: "crypto".into(),
            variables: vec![crate::adaptive_mechanics::AdaptiveVariableDefinition {
                key: "momentum".into(),
                label: "Momentum".into(),
                source: "provider".into(),
                prior_directional_weight: 1.0,
            }],
            schema_fingerprint: "test-schema".into(),
        };
        let mut account = PaperAccount::new(config());
        account.adaptive_schema = Some(schema.clone());
        let mut learner = crate::adaptive_mechanics::AdaptiveRelationshipState::new(&schema).unwrap();
        learner.pending_directional_outcomes.push(
            crate::adaptive_mechanics::PendingDirectionalOutcome {
                decision_id: "test-schema:1000".into(),
                edge_id: Some("validated-edge".into()),
                decision_action: "buy".into(),
                decision_ts_ms: 1_000,
                label_due_at_ms: 60_000,
                reference_price: 100.0,
                round_trip_cost_bps: 2.0,
                feature_values: vec![Some(0.8)],
                feature_qualities: vec![1.0],
            },
        );
        account.adaptive_learner = Some(learner);
        let position = OpenPosition {
            entry_ts_ms: 1_100,
            entry_event_id: "entry-event".into(),
            strategy_version: "poke-adaptive:test-schema".into(),
            quantity: 10.0,
            entry_price: 100.0,
            entry_fee: 1.0,
            stop_loss_price: None,
            take_profit_price: None,
            trailing_stop_price: None,
            highest_bid: Some(100.0),
            adaptive_decision_id: Some("test-schema:1000".into()),
            adaptive_edge_id: None,
            adaptive_risk_budget: 1_000.0,
            adaptive_realized_net_pnl: 125.0,
            funding_paid: 0.0,
            last_funding_accrual_ms: Some(1_100),
        };

        // Simulate a transient learner/checkpoint gap at close. The completed
        // execution result must remain in the serialized account until the
        // exact decision learner becomes available again.
        let learner = account.adaptive_learner.take().unwrap();
        account.enqueue_completed_paper_outcome(&position, 2_000);
        account.retry_pending_paper_outcomes();
        assert_eq!(account.pending_adaptive_execution_outcomes.len(), 1);
        let restored: PaperAccount = serde_json::from_slice(
            &serde_json::to_vec(&account).unwrap(),
        ).unwrap();
        account = restored;
        account.adaptive_learner = Some(learner);
        account.retry_pending_paper_outcomes();
        assert!(account.pending_adaptive_execution_outcomes.is_empty());
        {
            let learner = account.adaptive_learner.as_ref().unwrap();
            assert!(learner.pending_directional_outcomes.is_empty());
            assert_eq!(learner.directional_outcomes_matured, 1);
            assert_eq!(learner.directional_weight_observations, vec![1]);
        }
        // A duplicate learner delivery cannot advance the matured count.
        assert_eq!(account.adaptive_learner.as_ref().unwrap().directional_outcomes_matured, 1);
        // Simulate a stale paper checkpoint replaying after the learner commit.
        account.enqueue_completed_paper_outcome(&position, 2_100);
        account.retry_pending_paper_outcomes();
        assert!(account.pending_adaptive_execution_outcomes.is_empty());
        assert_eq!(account.adaptive_learner.as_ref().unwrap().directional_outcomes_matured, 1);
        let mut conflicting_position = position.clone();
        conflicting_position.adaptive_realized_net_pnl = 500.0;
        account.enqueue_completed_paper_outcome(&conflicting_position, 2_200);
        account.retry_pending_paper_outcomes();
        assert_eq!(account.pending_adaptive_execution_outcomes.len(), 1);
        assert_eq!(account.adaptive_learner.as_ref().unwrap().directional_outcomes_matured, 1);
    }

    #[test]
    fn partial_order_remains_partial_when_later_market_data_is_missing() {
        let mut account = PaperAccount::new(config());
        account.record_order(PaperOrderLifecycle {
            order_id: "poke-order-1".into(), side: "buy".into(),
            status: "partially_filled".into(), created_at_ms: 1_000, updated_at_ms: 1_100,
            requested_quantity: Some(10.0), filled_quantity: Some(4.0),
            remaining_quantity: Some(6.0), average_fill_price: Some(100.0),
            fees_paid: 0.4, reject_reason: None,
        });
        account.record_order(PaperOrderLifecycle {
            order_id: "poke-order-1".into(), side: "buy".into(),
            status: "pending_market_data".into(), created_at_ms: 1_000, updated_at_ms: 1_200,
            requested_quantity: Some(6.0), filled_quantity: None,
            remaining_quantity: Some(6.0), average_fill_price: None,
            fees_paid: 0.0, reject_reason: None,
        });
        let order = account.latest_order.unwrap();
        assert_eq!(order.status, "partially_filled");
        assert_eq!(order.requested_quantity, Some(10.0));
        assert_eq!(order.filled_quantity, Some(4.0));
        assert_eq!(order.remaining_quantity, Some(6.0));
        assert_eq!(order.average_fill_price, Some(100.0));
        assert_eq!(order.fees_paid, 0.4);
    }

    #[test]
    fn quote_less_event_does_not_cancel_pending_paper_order() {
        let mut account = PaperAccount::new(config());
        account.pending = Some(PendingAction {
            action: "buy".into(),
            signal_ts_ms: 800,
            remaining_quantity: Some(1.0),
            order_id: "poke-pending-no-quote".into(),
            eligible_after_ms: 800,
        });
        let provider_event = event(900, None, None);
        let (signal, version) = build_poke_signal(&provider_event, None);
        let (record, trade) = account.process(
            &provider_event, &signal, "cycle-no-quote-pending", &version, None, None,
        );

        assert_eq!(record.action, "neutral");
        assert_eq!(record.reject_reason, None);
        assert_eq!(record.execution, "no_action");
        assert!(trade.is_none());
        assert_eq!(account.pending.as_ref().map(|pending| pending.action.as_str()), Some("buy"));
        assert_eq!(account.latest_order.as_ref().map(|order| order.status.as_str()), Some("pending_market_data"));
    }

    #[test]
    fn exact_poke_adaptive_decision_survives_restore_for_event_retry() {
        let mut session = PaperSession::start("cycle-decision-retry".into(), &[config()]).unwrap();
        let expected = adaptive_decision("BTCUSDT", "venue-a", "buy");
        let account = session.accounts.get_mut("venue-a::BTCUSDT").unwrap();
        account.latest_adaptive_decision = Some(PokeAdaptiveDecisionReplay::from(&expected));
        account.latest_adaptive_decision_ts_ms = Some(1_000);
        account.latest_adaptive_decision_event_id = Some("e1000".into());
        account.last_adaptive_tick_event_time_ms = Some(1_000);

        let restored: PaperSession =
            serde_json::from_slice(&serde_json::to_vec(&session).unwrap()).unwrap();
        let replayed = restored.adaptive_decision_for_event(
            &event(1_000, Some(99.9), Some(100.1))
        ).unwrap();
        assert_eq!(replayed.action, expected.action);
        assert_eq!(replayed.score, expected.score);
        assert_eq!(replayed.directional_contributions, expected.directional_contributions);
        assert_eq!(replayed.feature_names, expected.feature_names);
        assert!(replayed.evidence_readiness.ready);
        assert!(replayed.temporal.decision_eligible);
        assert!(restored.adaptive_decision_for_event(
            &event(2_000, Some(99.9), Some(100.1))
        ).is_none());
        let mut sibling = event(1_000, Some(99.9), Some(100.1));
        sibling.event_id = "different-event-at-same-time".into();
        assert!(restored.adaptive_decision_for_event(&sibling).is_none());
    }

    #[test]
    fn poke_worker_uses_the_configured_activity_unit_per_instrument() {
        let mut cfg = config();
        cfg.activity_unit = crate::adaptive_timing::ActivityUnit::Volume;
        cfg.activity_threshold = Some(100.0);
        let session = PaperSession::start("cycle-volume-unit".into(), &[cfg]).unwrap();
        let key = session.instrument_worker_keys("owner").pop().unwrap();
        assert_eq!(session.instrument_activity_unit(&key), Some(crate::adaptive_timing::ActivityUnit::Volume));
    }

    #[test]
    fn paused_poke_session_does_not_expose_runnable_worker_keys() {
        let mut session = PaperSession::start("cycle-pause-workers".into(), &[config()]).unwrap();
        assert_eq!(session.instrument_worker_keys("owner").len(), 1);
        session.pause(); assert!(session.instrument_worker_keys("owner").is_empty());
        session.resume(); assert_eq!(session.instrument_worker_keys("owner").len(), 1);
    }
    #[test]
    fn persisted_session_revision_detects_newer_replica_checkpoint() {
        let local = PaperSession::start("cycle-revision".into(), &[config()]).unwrap();
        let mut persisted = local.clone();
        let account = persisted.accounts.get_mut("venue-a::BTCUSDT").unwrap();
        account.events = 2;
        account.last_event_ts_ms = Some(2_000);
        account.last_adaptive_checkpoint_ts_ms = Some(2_000);
        assert!(persisted.persisted_state_is_newer_than(&local));
        assert!(!local.persisted_state_is_newer_than(&persisted));
    }

    #[test]
    fn staged_poke_state_detects_a_newer_uncheckpointed_adaptive_tick() {
        let local = PaperSession::start("cycle-staged-tick".into(), &[config()]).unwrap();
        let mut staged = local.clone();
        staged.accounts.get_mut("venue-a::BTCUSDT").unwrap()
            .last_adaptive_tick_event_time_ms = Some(3_000);
        assert!(staged.persisted_state_is_newer_than(&local));
        assert!(!local.persisted_state_is_newer_than(&staged));
    }

    #[test]
    fn forward_price_and_adaptive_state_are_isolated_per_owner_and_instrument() {
        let mut eth = config(); eth.symbol = "ETHUSDT".into();
        let mut owner_a = PaperSession::start("cycle-owner-a".into(), &[config(), eth]).unwrap();
        let mut owner_b = PaperSession::start("cycle-owner-b".into(), &[config()]).unwrap();
        owner_a.accounts.get_mut("venue-a::BTCUSDT").unwrap().last_adaptive_price = Some((10, 100.0));
        assert_eq!(owner_a.accounts.get("venue-a::ETHUSDT").unwrap().last_adaptive_price, None);
        assert_eq!(owner_b.accounts.get("venue-a::BTCUSDT").unwrap().last_adaptive_price, None);

        let (a_trade, _) = owner_a.process_event(&event(1_000, Some(99.9), Some(100.1)), &decision("buy"), "v1").unwrap();
        let (b_wait, _) = owner_b.process_event(&event(1_000, Some(99.9), Some(100.1)), &decision("wait"), "v1").unwrap();
        let mut eth_event = event(1_000, Some(49.9), Some(50.1));
        eth_event.symbol = "ETHUSDT".into();
        let (eth_wait, _) = owner_a.process_event(&eth_event, &decision("wait"), "v1").unwrap();
        assert_eq!(a_trade.execution, "entered_long");
        assert_eq!(b_wait.execution, "no_action");
        assert_eq!(eth_wait.execution, "no_action");
        assert!(owner_a.accounts["venue-a::BTCUSDT"].position.is_some());
        assert!(owner_a.accounts["venue-a::ETHUSDT"].position.is_none());
        assert!(owner_b.accounts["venue-a::BTCUSDT"].position.is_none());

        let restored: PaperSession = serde_json::from_slice(&serde_json::to_vec(&owner_a).unwrap()).unwrap();
        assert_eq!(restored.accounts.get("venue-a::BTCUSDT").unwrap().last_adaptive_price, Some((10, 100.0)));
        assert!(restored.accounts["venue-a::ETHUSDT"].position.is_none());
        assert!(restored.accounts["venue-a::BTCUSDT"].position.is_some());
    }
    #[test]
    fn simulated_orders_fail_closed_on_engine_risk_rejection() {
        let mut session = PaperSession::start("cycle-risk-reject".into(), &[config()]).unwrap();
        let mut rejected = decision("buy");
        rejected.reject_reason = Some(qoin_vector_engine::RejectReason::SpreadStale);
        let (record, trade) = session.process_event(&event(1_000, Some(99.9), Some(100.1)), &rejected, "v1").unwrap();
        assert_eq!(record.execution, "rejected_risk_gate");
        assert_eq!(record.order.as_ref().unwrap().status, "rejected");
        assert_eq!(record.order.as_ref().unwrap().reject_reason.as_deref(), Some("SpreadStale"));
        assert!(trade.is_none());
        assert!(!session.snapshot().accounts[0].has_open_position);
    }

    #[test]
    fn simulated_order_respects_configured_latency_and_expires() {
        let mut cfg = config();
        cfg.execution_latency_ms = 1_000;
        cfg.max_order_age_ms = 2_000;
        let mut session = PaperSession::start("cycle-order-latency".into(), &[cfg]).unwrap();
        let (submitted, _) = session.process_event(&event(1_000, Some(99.9), Some(100.1)), &decision("buy"), "v1").unwrap();
        assert_eq!(submitted.order.as_ref().unwrap().status, "pending_latency");
        assert!(!session.snapshot().accounts[0].has_open_position);
        let (filled, _) = session.process_event(&event(2_000, Some(99.9), Some(100.1)), &decision("wait"), "v1").unwrap();
        assert_eq!(filled.order.as_ref().unwrap().status, "filled");
        assert!(session.snapshot().accounts[0].has_open_position);

        let mut expiry_cfg = config();
        expiry_cfg.execution_latency_ms = 0;
        expiry_cfg.max_order_age_ms = 500;
        let mut expiring = PaperSession::start("cycle-order-expiry".into(), &[expiry_cfg]).unwrap();
        let (pending, _) = expiring.process_event(&event(10, None, None), &decision("buy"), "v1").unwrap();
        assert_eq!(pending.order.as_ref().unwrap().status, "pending_market_data");
        let (expired, _) = expiring.process_event(&event(511, None, None), &decision("wait"), "v1").unwrap();
        assert_eq!(expired.order.as_ref().unwrap().status, "expired");
        assert!(!expiring.snapshot().accounts[0].has_open_position);
    }

    #[test]
    fn simulated_order_records_insufficient_cash_rejection() {
        let mut session = PaperSession::start("cycle-rejected-order".into(), &[config()]).unwrap();
        session.accounts.get_mut("venue-a::BTCUSDT").unwrap().cash = 0.0;
        let (record, trade) = session.process_event(&event(1_000, Some(99.9), Some(100.1)), &decision("buy"), "v1").unwrap();
        assert_eq!(record.order.as_ref().unwrap().status, "rejected");
        assert!(record.order.as_ref().unwrap().reject_reason.is_some()); assert!(trade.is_none());
    }
    #[test]
    fn missing_or_invalid_quote_depth_never_creates_a_simulated_fill() {
        let mut session = PaperSession::start("cycle-no-depth".into(), &[config()]).unwrap();
        let mut no_depth = event(1_000, Some(99.9), Some(100.1));
        no_depth.ask_size = None;
        let (pending, _) = session.process_event(&no_depth, &decision("buy"), "v1").unwrap();
        assert_eq!(pending.order.as_ref().unwrap().status, "pending_liquidity");
        assert_eq!(pending.order.as_ref().unwrap().filled_quantity, None);
        assert!(!session.snapshot().accounts[0].has_open_position);

        let mut invalid_depth = event(2_000, Some(99.9), Some(100.1));
        invalid_depth.ask_size = Some(f64::NAN);
        let (still_pending, _) = session.process_event(&invalid_depth, &decision("wait"), "v1").unwrap();
        assert_eq!(still_pending.order.as_ref().unwrap().status, "pending_liquidity");
        assert_eq!(still_pending.order.as_ref().unwrap().filled_quantity, None);
        assert!(!session.snapshot().accounts[0].has_open_position);
    }

    #[test]
    fn simulated_orders_partially_fill_against_observed_quote_depth() {
        let mut session = PaperSession::start("cycle-depth-fills".into(), &[config()]).unwrap();
        let mut entry = event(1_000, Some(99.9), Some(100.1)); entry.ask_size = Some(0.01);
        let (first, _) = session.process_event(&entry, &decision("buy"), "v1").unwrap();
        assert_eq!(first.order.as_ref().unwrap().status, "partially_filled");
        assert!((first.order.as_ref().unwrap().filled_quantity.unwrap() - 0.01).abs() < 1e-9);
        let mut next = event(2_000, Some(99.9), Some(100.1)); next.ask_size = Some(0.02);
        let (second, _) = session.process_event(&next, &decision("wait"), "v1").unwrap();
        assert_eq!(second.order.as_ref().unwrap().status, "partially_filled");
        assert!((session.snapshot().accounts[0].open_position.as_ref().unwrap().quantity - 0.03).abs() < 1e-9);
        let mut exit = event(3_000, Some(101.0), Some(101.1)); exit.bid_size = Some(0.005);
        let (partial_exit, trade) = session.process_event(&exit, &decision("sell"), "v1").unwrap();
        assert_eq!(partial_exit.order.as_ref().unwrap().status, "partially_filled");
        assert_eq!(trade.unwrap().exit_reason, "partial_exit");
        assert!((session.snapshot().accounts[0].open_position.as_ref().unwrap().quantity - 0.025).abs() < 1e-9);
        let mut next_exit = event(4_000, Some(101.0), Some(101.1)); next_exit.bid_size = Some(0.01);
        let (continued_exit, _) = session.process_event(&next_exit, &decision("wait"), "v1").unwrap();
        assert_eq!(continued_exit.order.as_ref().unwrap().status, "partially_filled");
        assert!((session.snapshot().accounts[0].open_position.as_ref().unwrap().quantity - 0.015).abs() < 1e-9);
    }
    #[test]
    fn protective_exit_cancels_unfilled_entry_remainder() {
        let mut cfg = config();
        cfg.stop_loss_bps = Some(50.0);
        let mut session = PaperSession::start("cycle-protective-cancel".into(), &[cfg]).unwrap();
        let mut entry = event(1_000, Some(99.9), Some(100.1));
        entry.ask_size = Some(0.01);
        let (opened, _) = session.process_event(&entry, &decision("buy"), "v1").unwrap();
        let entry_order_id = opened.order.as_ref().unwrap().order_id.clone();
        assert_eq!(opened.order.as_ref().unwrap().status, "partially_filled");

        let mut stop = event(2_000, Some(99.0), Some(99.1));
        stop.bid_size = Some(1.0);
        let (exited, _) = session.process_event(&stop, &decision("wait"), "v1").unwrap();
        assert_eq!(exited.execution, "stop_loss");
        let cancelled = session.accounts["venue-a::BTCUSDT"].order_history.iter()
            .find(|order| order.order_id == entry_order_id).unwrap();
        assert_eq!(cancelled.status, "cancelled");
        assert_eq!(cancelled.reject_reason.as_deref(), Some("cancelled_by_protective_exit"));
    }

    #[test]
    fn partial_exit_never_discards_sub_step_position_residual() {
        let mut session = PaperSession::start("cycle-exit-dust".into(), &[config()]).unwrap();
        let mut entry = event(1_000, Some(99.9), Some(100.1));
        entry.ask_size = Some(0.025);
        let (opened, _) = session.process_event(&entry, &decision("buy"), "v1").unwrap();
        assert!(opened.order.as_ref().unwrap().filled_quantity.unwrap() > 0.0);
        // Simulate a fractional residual recovered from an older checkpoint.
        session.accounts.get_mut("venue-a::BTCUSDT").unwrap().position.as_mut().unwrap().quantity = 0.0250005;
        let mut exit = event(2_000, Some(101.0), Some(101.1));
        exit.bid_size = Some(0.025);
        let (closed, _) = session.process_event(&exit, &decision("sell"), "v1").unwrap();
        assert_eq!(closed.order.as_ref().unwrap().status, "partially_filled");
        let remaining = session.snapshot().accounts[0].open_position.as_ref().unwrap().quantity;
        assert!(remaining > 0.0);
        assert!(remaining < config().quantity_step);
    }

    #[test]
    fn partial_fill_and_remaining_order_survive_restart() {
        let mut session = PaperSession::start("cycle-partial-restart".into(), &[config()]).unwrap();
        let mut first = event(1_000, Some(99.9), Some(100.1)); first.ask_size = Some(0.01);
        let (record, _) = session.process_event(&first, &decision("buy"), "v1").unwrap();
        assert_eq!(record.order.as_ref().unwrap().status, "partially_filled");
        let mut restored: PaperSession = serde_json::from_slice(&serde_json::to_vec(&session).unwrap()).unwrap();
        let mut next = event(2_000, Some(99.9), Some(100.1)); next.ask_size = Some(0.02);
        let (continued, _) = restored.process_event(&next, &decision("wait"), "v1").unwrap();
        assert_eq!(continued.order.as_ref().unwrap().status, "partially_filled");
        assert!((restored.snapshot().accounts[0].open_position.as_ref().unwrap().quantity - 0.03).abs() < 1e-9);
        let lifecycle = continued.order.as_ref().unwrap();
        assert!((lifecycle.filled_quantity.unwrap() - 0.03).abs() < 1e-9);
        assert!(lifecycle.requested_quantity.unwrap() > lifecycle.filled_quantity.unwrap());
        assert!(lifecycle.remaining_quantity.unwrap() > 0.0);
        assert_eq!(restored.accounts["venue-a::BTCUSDT"].order_history.len(), 1,
            "partial fills must update one order record, not append duplicate orders");
        assert_eq!(restored.accounts["venue-a::BTCUSDT"].latest_order.as_ref().unwrap().order_id, lifecycle.order_id);
    }
    #[test]
    fn distinct_orders_on_the_same_timestamp_have_distinct_ids() {
        let mut session = PaperSession::start("cycle-same-timestamp".into(), &[config()]).unwrap();
        let mut buy = event(1_000, Some(99.9), Some(100.1));
        buy.event_id = "same-time-a".into();
        let (entry, _) = session.process_event(&buy, &decision("buy"), "v1").unwrap();
        let mut sell = event(1_000, Some(101.0), Some(101.1));
        sell.event_id = "same-time-b".into();
        let (exit, _) = session.process_event(&sell, &decision("sell"), "v1").unwrap();
        assert_ne!(entry.order.unwrap().order_id, exit.order.unwrap().order_id);
        assert_eq!(session.accounts["venue-a::BTCUSDT"].order_history.len(), 2);
    }

    #[test]
    fn same_timestamp_sibling_events_accept_any_id_order_and_reject_redelivery() {
        let mut session = PaperSession::start("cycle-sibling-idempotency".into(), &[config()]).unwrap();
        let mut first = event(1_000, Some(99.9), Some(100.1));
        first.event_id = "z-sibling".into();
        let (entry, _) = session.process_event(&first, &decision("buy"), "v1").unwrap();
        let mut sibling = event(1_000, Some(101.0), Some(101.1));
        sibling.event_id = "a-sibling".into();
        let (exit, _) = session.process_event(&sibling, &decision("sell"), "v1").unwrap();
        assert_ne!(entry.event_id, exit.event_id);
        assert_eq!(session.snapshot().accounts[0].events, 2);
        let checkpoint = serde_json::to_vec(&session).unwrap();
        let mut restored: PaperSession = serde_json::from_slice(&checkpoint).unwrap();
        assert!(restored.process_event(&first, &decision("sell"), "v1").is_none(),
            "a duplicate sibling remains rejected after session restart");
        assert_eq!(restored.snapshot().accounts[0].events, 2);
        let mut stale = event(999, Some(100.0), Some(100.2));
        stale.event_id = "older-event".into();
        assert!(session.process_event(&stale, &decision("buy"), "v1").is_none());
    }

    #[test]
    fn pending_simulated_order_is_durable_and_opposite_signal_cancels_it() {
        let mut session = PaperSession::start("cycle-order-state".into(), &[config()]).unwrap();
        let (queued, _) = session.process_event(&event(10, None, None), &decision("buy"), "v1").unwrap();
        assert_eq!(queued.order.as_ref().unwrap().status, "pending_market_data");
        let (cancelled, _) = session.process_event(&event(20, None, None), &decision("sell"), "v1").unwrap();
        assert_eq!(cancelled.execution, "cancelled_pending_buy");
        assert_eq!(cancelled.order.as_ref().unwrap().status, "cancelled");
    }

    #[test]
    fn poke_matures_directional_outcomes_from_the_newest_book_midpoint() {
        let mut session = PaperSession::start("cycle-poke-book-outcome".into(), &[config()]).unwrap();
        let schema = crate::adaptive_mechanics::AdaptiveVariableSchema {
            instrument_id: "BTCUSDT".into(),
            venue_id: "venue-a".into(),
            market_type: "crypto".into(),
            variables: vec![crate::adaptive_mechanics::AdaptiveVariableDefinition {
                key: "momentum".into(),
                label: "Momentum".into(),
                source: "provider".into(),
                prior_directional_weight: 0.5,
            }],
            schema_fingerprint: "poke-book-outcome-schema".into(),
        };
        let mut learner = crate::adaptive_mechanics::AdaptiveRelationshipState::new(&schema).unwrap();
        learner.pending_directional_outcomes.push(
            crate::adaptive_mechanics::PendingDirectionalOutcome {
                decision_id: "poke-book-outcome-decision".into(),
                edge_id: Some("poke-book-outcome-edge".into()),
                decision_action: "buy".into(),
                decision_ts_ms: 300_000,
                label_due_at_ms: 330_000,
                reference_price: 100.0,
                round_trip_cost_bps: 2.0,
                feature_values: vec![Some(0.8)],
                feature_qualities: vec![1.0],
            },
        );
        let account = session.accounts.get_mut("venue-a::BTCUSDT").unwrap();
        account.adaptive_schema = Some(schema.clone());
        account.adaptive_learner = Some(learner);
        // The last trade-price event is older than the current book quote.
        // Book-only provider events must label with their current midpoint,
        // not silently reuse the older cached trade price.
        account.last_adaptive_price = Some((570_000, 100.0));

        let mut book = event(600_000, Some(101.0), Some(101.1));
        book.price = None;
        let tick = crate::adaptive_mechanics::AdaptiveTickSnapshot {
            instrument_id: "BTCUSDT".into(),
            venue_id: "venue-a".into(),
            event_time_ms: book.ts_ms,
            variables: vec![crate::adaptive_mechanics::AdaptiveVariableObservation {
                key: "momentum".into(),
                value: Some(0.8),
                quality: 1.0,
                source: "provider".into(),
                event_time_ms: book.ts_ms,
                available_at_ms: book.ts_ms,
            }],
            spread_bps: Some(9.9),
            spread_age_ms: Some(0),
        };

        let result = session.observe_adaptive_tick(
            &book,
            &schema,
            &tick,
            &crate::adaptive_mechanics::AdaptiveMechanicsConfig::default(),
        );
        assert!(result.is_ok(), "Poke must complete the book-only adaptive tick: {result:?}");
        let learner = session.accounts["venue-a::BTCUSDT"].adaptive_learner.as_ref().unwrap();
        assert_eq!(learner.directional_outcomes_matured, 1);
        assert!(learner.pending_directional_outcomes.is_empty());
        let evidence = learner.directional_outcome_evidence.iter()
            .find(|sample| sample.decision_id == "poke-book-outcome-decision")
            .expect("book quote must mature the pending directional outcome");
        assert_eq!(evidence.available_at_ms, book.ts_ms);
        assert!(evidence.gross_directional_move_bps > 100.0);
        assert_eq!(learner.directional_weight_observations, vec![1]);

        // The matured sample and its directional-weight observation are part
        // of the owner-scoped durable account checkpoint, not transient UI data.
        let restored: PaperSession =
            serde_json::from_slice(&serde_json::to_vec(&session).unwrap()).unwrap();
        let restored_learner = restored.accounts["venue-a::BTCUSDT"]
            .adaptive_learner.as_ref().unwrap();
        assert_eq!(restored_learner.directional_outcomes_matured, 1);
        assert!(restored_learner.pending_directional_outcomes.is_empty());
        assert_eq!(restored_learner.directional_weight_observations, vec![1]);
        assert!(restored_learner.directional_outcome_evidence.iter()
            .any(|sample| sample.decision_id == "poke-book-outcome-decision"));
    }

    #[test]
    fn poke_timing_draft_uses_only_its_own_matured_edge_and_marks_spread_cost_unverified() {
        let mut session = PaperSession::start("cycle-timing".into(), &[config()]).unwrap();
        let event = event(5_000, Some(99.9), Some(100.1));
        let decision = adaptive_decision("BTCUSDT", "venue-a", "buy");
        let schema = crate::adaptive_mechanics::AdaptiveVariableSchema {
            instrument_id: "BTCUSDT".into(),
            venue_id: "venue-a".into(),
            market_type: "crypto".into(),
            variables: vec![crate::adaptive_mechanics::AdaptiveVariableDefinition {
                key: "momentum".into(), label: "Momentum".into(), source: "provider".into(),
                prior_directional_weight: 0.5,
            }],
            schema_fingerprint: "test-schema".into(),
        };
        let window = crate::adaptive_mechanics::AdaptiveWindowSnapshot {
            instrument_id: "BTCUSDT".into(),
            venue_id: "venue-a".into(),
            window_start_ms: 4_000,
            event_time_cutoff_ms: 5_000,
            variables: vec![crate::adaptive_mechanics::AdaptiveVariableObservation {
                key: "momentum".into(), value: Some(0.8), quality: 1.0,
                source: "provider".into(), event_time_ms: 5_000, available_at_ms: 5_000,
            }],
            spread_bps: Some(2.0),
            spread_age_ms: Some(0),
        };
        let mut edge = crate::edge_lifecycle::advance_edge(
            None, &window, &decision, 0.5,
        ).unwrap();
        edge.lifecycle_status = "DECISION_ELIGIBLE".into();
        edge.direction = "buy".into();
        edge.last_event_time_ms = event.ts_ms;

        let mut learner = crate::adaptive_mechanics::AdaptiveRelationshipState::new(&schema).unwrap();
        learner.directional_outcome_evidence = vec![
            crate::adaptive_mechanics::DirectionalOutcomeEvidence {
                decision_id: "mature-1".into(), edge_id: edge.edge_id.clone(),
                decision_ts_ms: 1_000, available_at_ms: 1_100, direction: 1,
                gross_directional_move_bps: 10.0, transaction_cost_bps: 2.0,
            },
            crate::adaptive_mechanics::DirectionalOutcomeEvidence {
                decision_id: "mature-2".into(), edge_id: edge.edge_id.clone(),
                decision_ts_ms: 2_000, available_at_ms: 2_100, direction: 1,
                gross_directional_move_bps: 12.0, transaction_cost_bps: 2.0,
            },
            crate::adaptive_mechanics::DirectionalOutcomeEvidence {
                decision_id: "mature-3".into(), edge_id: edge.edge_id.clone(),
                decision_ts_ms: 3_000, available_at_ms: 3_100, direction: 1,
                gross_directional_move_bps: 14.0, transaction_cost_bps: 2.0,
            },
        ];
        learner.pending_directional_outcomes.push(
            crate::adaptive_mechanics::PendingDirectionalOutcome {
                decision_id: "test-schema:5000".into(),
                edge_id: Some(edge.edge_id.clone()),
                decision_action: "buy".into(),
                decision_ts_ms: 5_000,
                label_due_at_ms: 7_000,
                reference_price: 100.0,
                round_trip_cost_bps: 2.0,
                feature_values: vec![Some(0.8)],
                feature_qualities: vec![1.0],
            },
        );
        let account = session.accounts.get_mut("venue-a::BTCUSDT").unwrap();
        account.adaptive_edge = Some(edge.clone());
        account.adaptive_learner = Some(learner);

        let draft = session.poke_timing_prediction_draft(&event, &decision, 5).unwrap();
        assert_eq!(draft.edge_id, edge.edge_id);
        assert_eq!(draft.relationship_fingerprint, edge.relationship_fingerprint);
        assert_eq!(draft.decision_bar, 5);
        assert_eq!(draft.decision_ts_ms, event.ts_ms);
        assert_eq!(draft.direction, 1);
        assert!((draft.expected_move_bps - 12.0).abs() < 1e-9);
        assert!(!draft.transaction_cost_verified);
        assert_eq!(draft.transaction_cost_bps, 2.0);
    }

    #[test]
    fn eligible_poke_decision_uses_its_own_action_and_matches_the_adaptive_engine_output() {
        let mut session = PaperSession::start("cycle-parity".into(), &[config()]).unwrap();
        let poke_decision = adaptive_decision("BTCUSDT", "venue-a", "buy");
        // The shared Live signal deliberately disagrees. Poke must use the
        // matching owner/instrument learner output, never copy Live's action.
        let (record, trade) = session.process_event_with_adaptive_decision(
            &event(1_000, Some(99.9), Some(100.1)),
            &decision("sell"), "v1", Some(&poke_decision),
        ).unwrap();
        assert_eq!(record.action, "buy");
        assert_eq!(record.adaptive_decision.as_ref().unwrap().action, "buy");
        assert_eq!(record.features.get("momentum"), Some(&0.8));
        assert_eq!(record.decision_vector, [0.9, 0.1]);
        assert_eq!(record.strategy_version, "poke-adaptive:test-schema");
        assert_eq!(record.execution, "entered_long");
        assert!(trade.is_none());
    }

    #[test]
    fn poke_owned_direction_is_not_blocked_by_live_vector_directional_rejection() {
        let mut session = PaperSession::start("cycle-own-risk".into(), &[config()]).unwrap();
        let poke_decision = adaptive_decision("BTCUSDT", "venue-a", "buy");
        let mut shared_live_signal = decision("sell");
        shared_live_signal.reject_reason = Some(RejectReason::LowMagnitude);
        shared_live_signal.diagnostics.magnitude_passed = false;
        let (record, _) = session.process_event_with_adaptive_decision(
            &event(1_000, Some(99.9), Some(100.1)),
            &shared_live_signal, "v1", Some(&poke_decision),
        ).unwrap();
        assert_eq!(record.action, "buy");
        assert_eq!(record.execution, "entered_long");
        assert!(session.snapshot().accounts[0].has_open_position);
    }

    #[test]
    fn poke_rejects_adaptive_decisions_for_another_instrument_or_venue() {
        let mut session = PaperSession::start("cycle-parity-isolation".into(), &[config()]).unwrap();
        let wrong_instrument = adaptive_decision("ETHUSDT", "venue-a", "buy");
        let (record, trade) = session.process_event_with_adaptive_decision(
            &event(1_000, Some(99.9), Some(100.1)),
            &decision("buy"), "v1", Some(&wrong_instrument),
        ).unwrap();
        assert_eq!(record.action, "neutral");
        assert_eq!(record.execution, "no_action");
        assert!(record.adaptive_decision.is_none());
        assert!(trade.is_none());
        assert!(!session.snapshot().accounts[0].has_open_position);
    }

    #[test]
    fn stale_provider_data_cannot_authorize_a_poke_entry() {
        let mut session = PaperSession::start("cycle-poke-stale-data".into(), &[config()]).unwrap();
        let mut stale = adaptive_decision("BTCUSDT", "venue-a", "buy");
        stale.evidence_readiness.data_fresh = false;
        let (record, trade) = session.process_event_with_adaptive_decision(
            &event(1, Some(99.9), Some(100.1)),
            &decision("buy"),
            "test-v1",
            Some(&stale),
        ).unwrap();
        assert_eq!(record.action, "neutral");
        assert_eq!(record.execution, "no_action");
        assert_eq!(record.reject_reason, None);
        assert!(trade.is_none());
        let account = &session.snapshot().accounts[0];
        assert_eq!(account.entries, 0);
        assert!(!account.has_open_position);
    }

    #[test]
    fn poke_rejects_adaptive_decision_from_a_different_provider_event() {
        let mut session = PaperSession::start("cycle-stale-adaptive".into(), &[config()]).unwrap();
        let account = session.accounts.get_mut("venue-a::BTCUSDT").unwrap();
        account.last_adaptive_tick_event_time_ms = Some(1_000);
        account.latest_adaptive_decision_ts_ms = Some(1_000);
        account.latest_adaptive_decision_event_id = Some("e1000".into());

        let stale = adaptive_decision("BTCUSDT", "venue-a", "buy");
        let (record, trade) = session.process_event_with_adaptive_decision(
            &event(2_000, Some(99.99), Some(100.01)),
            &decision("wait"),
            "test-v1",
            Some(&stale),
        ).unwrap();

        assert_eq!(record.action, "neutral");
        assert!(record.adaptive_decision.is_none());
        assert!(trade.is_none());
        assert_eq!(session.snapshot().accounts[0].entries, 0);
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
    fn scanner_decision_is_bound_to_owner_session_and_exact_provider_event() {
        let source_event = event(1, Some(99.9), Some(100.1));
        let mut materialized = PaperSession::start("cycle-materialized".into(), &[config()]).unwrap();
        let adaptive = adaptive_decision("BTCUSDT", "venue-a", "buy");
        let account = materialized.accounts.get_mut("venue-a::BTCUSDT").unwrap();
        account.last_adaptive_tick_event_time_ms = Some(source_event.ts_ms);
        account.latest_adaptive_decision_ts_ms = Some(source_event.ts_ms);
        account.latest_adaptive_decision_event_id = Some(source_event.event_id.clone());
        account.latest_adaptive_decision = Some(PokeAdaptiveDecisionReplay::from(&adaptive));
        let emitted = materialized.scanner_decision_for_event("owner-a", &source_event, None).unwrap();
        assert_eq!(emitted.owner_uid, "owner-a");
        assert_eq!(emitted.cycle_id, "cycle-materialized");
        assert_eq!(emitted.source_event_id, source_event.event_id);
        assert_eq!(emitted.source, "scanner_adaptive_mechanics");
        assert!(materialized.scanner_decision_for_event("", &source_event, None).is_none());
        let envelope = ScannerPokeDecision {
            decision_id: "poke-scanner:cycle-a:venue-a:BTCUSDT:1:e1".into(),
            owner_uid: "owner-a".into(), cycle_id: "cycle-a".into(),
            venue_id: "venue-a".into(), instrument_id: "BTCUSDT".into(),
            source_event_id: source_event.event_id.clone(), decision_at_ms: source_event.ts_ms,
            expires_at_ms: source_event.ts_ms + 120_000,
            source: "scanner_adaptive_mechanics".into(),
            adaptive_decision: adaptive_decision("BTCUSDT", "venue-a", "buy"),
        };
        let mut valid = PaperSession::start("cycle-a".into(), &[config()]).unwrap();
        for session in [&mut valid] {
            let account = session.accounts.get_mut("venue-a::BTCUSDT").unwrap();
            account.last_adaptive_tick_event_time_ms = Some(1);
            account.latest_adaptive_decision_ts_ms = Some(1);
            account.latest_adaptive_decision_event_id = Some("e1".into());
        }
        let (record, _) = valid.process_event_with_scanner_decision(
            "owner-a", &source_event, Some(&envelope),
        ).unwrap();
        assert_eq!(record.action, "buy");
        assert_eq!(record.decision_authority, "scanner_adaptive_mechanics");
        assert_eq!(record.scanner_decision_id.as_deref(), Some(envelope.decision_id.as_str()));
        assert_eq!(record.scanner_decision_event_id.as_deref(), Some("e1"));
        assert_eq!(record.scanner_decision_at_ms, Some(1));

        let mut wrong_owner = PaperSession::start("cycle-a".into(), &[config()]).unwrap();
        let account = wrong_owner.accounts.get_mut("venue-a::BTCUSDT").unwrap();
        account.last_adaptive_tick_event_time_ms = Some(1);
        account.latest_adaptive_decision_ts_ms = Some(1);
        account.latest_adaptive_decision_event_id = Some("e1".into());
        let (record, _) = wrong_owner.process_event_with_scanner_decision(
            "owner-b", &source_event, Some(&envelope),
        ).unwrap();
        assert_eq!(record.action, "neutral");
        assert_eq!(record.decision_authority, "none");
        assert!(record.scanner_decision_id.is_none());

        let mut wrong_session = PaperSession::start("cycle-b".into(), &[config()]).unwrap();
        let account = wrong_session.accounts.get_mut("venue-a::BTCUSDT").unwrap();
        account.last_adaptive_tick_event_time_ms = Some(1);
        account.latest_adaptive_decision_ts_ms = Some(1);
        account.latest_adaptive_decision_event_id = Some("e1".into());
        let (record, _) = wrong_session.process_event_with_scanner_decision(
            "owner-a", &source_event, Some(&envelope),
        ).unwrap();
        assert_eq!(record.action, "neutral");
        assert!(record.scanner_decision_id.is_none());

        let mut wrong_event = PaperSession::start("cycle-a".into(), &[config()]).unwrap();
        let account = wrong_event.accounts.get_mut("venue-a::BTCUSDT").unwrap();
        account.last_adaptive_tick_event_time_ms = Some(1);
        account.latest_adaptive_decision_ts_ms = Some(1);
        account.latest_adaptive_decision_event_id = Some("e1".into());
        let later_event = event(2, Some(99.9), Some(100.1));
        let (record, _) = wrong_event.process_event_with_scanner_decision(
            "owner-a", &later_event, Some(&envelope),
        ).unwrap();
        assert_eq!(record.action, "neutral");
        assert!(record.scanner_decision_id.is_none());
    }

    #[test]
    fn provider_event_is_processed_without_any_live_signal_or_scanner_entry() {
        let mut session = PaperSession::start("cycle-no-live".into(), &[config()]).unwrap();
        let provider_event = event(500, Some(99.99), Some(100.01));
        let (record, trade) = session.process_event_with_scanner_decision(
            "owner-a", &provider_event, None,
        ).unwrap();

        assert_eq!(record.event_id, provider_event.event_id);
        assert_eq!(record.action, "neutral");
        assert_eq!(record.decision_authority, "none");
        assert!(record.scanner_decision_id.is_none());
        assert!(trade.is_none());
        assert_eq!(session.snapshot().accounts[0].events, 1);
        assert_eq!(session.snapshot().accounts[0].entries, 0);
    }

    #[test]
    fn same_timestamp_sibling_event_cannot_reuse_scanner_instruction() {
        let source_event = event(700, Some(99.99), Some(100.01));
        let mut sibling_event = source_event.clone();
        sibling_event.event_id = "sibling-event-700".into();
        let envelope = ScannerPokeDecision {
            decision_id: "poke-scanner:cycle-sibling:venue-a:BTCUSDT:700:source".into(),
            owner_uid: "owner-a".into(),
            cycle_id: "cycle-sibling".into(),
            venue_id: "venue-a".into(),
            instrument_id: "BTCUSDT".into(),
            source_event_id: source_event.event_id.clone(),
            decision_at_ms: source_event.ts_ms,
            expires_at_ms: source_event.ts_ms + 120_000,
            source: "scanner_adaptive_mechanics".into(),
            adaptive_decision: adaptive_decision("BTCUSDT", "venue-a", "buy"),
        };
        let mut session = PaperSession::start("cycle-sibling".into(), &[config()]).unwrap();
        let account = session.accounts.get_mut("venue-a::BTCUSDT").unwrap();
        account.last_adaptive_tick_event_time_ms = Some(source_event.ts_ms);
        account.latest_adaptive_decision_ts_ms = Some(source_event.ts_ms);
        account.latest_adaptive_decision_event_id = Some(source_event.event_id.clone());

        let (record, trade) = session.process_event_with_scanner_decision(
            "owner-a", &sibling_event, Some(&envelope),
        ).unwrap();
        assert_eq!(record.action, "neutral");
        assert_eq!(record.decision_authority, "none");
        assert!(record.scanner_decision_id.is_none());
        assert!(trade.is_none());
        assert_eq!(session.snapshot().accounts[0].entries, 0);
    }

    #[test]
    fn pending_edge_exit_and_entry_edge_are_exposed_in_owner_snapshot() {
        let mut session = PaperSession::start("cycle-exit-snapshot".into(), &[config()]).unwrap();
        let account = session.accounts.get_mut("venue-a::BTCUSDT").unwrap();
        account.pending_exit_reason = Some("adaptive_edge_invalidated".into());
        account.config.max_drawdown_pct_limit = Some(12.5);
        account.max_drawdown_pct = 12.5;
        account.position = Some(OpenPosition {
            entry_ts_ms: 1_000,
            entry_event_id: "entry-event".into(),
            quantity: 1.0,
            entry_price: 100.0,
            adaptive_edge_id: Some("edge-entry-1".into()),
            ..OpenPosition::default()
        });

        let snapshot = session.snapshot();
        let account = &snapshot.accounts[0];
        assert_eq!(account.pending_exit_reason.as_deref(), Some("adaptive_edge_invalidated"));
        assert_eq!(account.max_drawdown_pct_limit, Some(12.5));
        assert!(account.risk_halt_active);
        assert_eq!(
            account.open_position.as_ref().and_then(|position| position.adaptive_edge_id.as_deref()),
            Some("edge-entry-1"),
        );
    }

    #[test]
    fn quote_less_provider_event_advances_poke_without_authorizing_entry() {
        let mut session = PaperSession::start("cycle-no-quote".into(), &[config()]).unwrap();
        let provider_event = event(900, None, None);
        let (record, trade) = session.process_event_with_scanner_decision(
            "owner-a", &provider_event, None,
        ).unwrap();
        assert_eq!(record.action, "neutral");
        assert_eq!(record.execution, "no_action");
        assert!(trade.is_none());
        assert_eq!(session.snapshot().accounts[0].events, 1);
        assert_eq!(session.snapshot().accounts[0].entries, 0);
    }

    #[test]
    fn scanner_decision_expiry_and_source_are_fail_closed() {
        let source_event = event(10, Some(99.9), Some(100.1));
        let adaptive = adaptive_decision("BTCUSDT", "venue-a", "buy");
        for (source, expires_at_ms) in [
            ("other", 120_010),
            ("scanner_adaptive_mechanics", 120_011),
            ("scanner_adaptive_mechanics", 9),
        ] {
            let envelope = ScannerPokeDecision {
                decision_id: "invalid-scanner-decision".into(),
                owner_uid: "owner-a".into(), cycle_id: "cycle-expiry".into(),
                venue_id: "venue-a".into(), instrument_id: "BTCUSDT".into(),
                source_event_id: source_event.event_id.clone(), decision_at_ms: source_event.ts_ms,
                expires_at_ms, source: source.into(), adaptive_decision: adaptive.clone(),
            };
            let mut session = PaperSession::start("cycle-expiry".into(), &[config()]).unwrap();
            let account = session.accounts.get_mut("venue-a::BTCUSDT").unwrap();
            account.last_adaptive_tick_event_time_ms = Some(10);
            account.latest_adaptive_decision_ts_ms = Some(10);
            account.latest_adaptive_decision_event_id = Some("e10".into());
            let (record, trade) = session.process_event_with_scanner_decision(
                "owner-a", &source_event, Some(&envelope),
            ).unwrap();
            assert_eq!(record.action, "neutral");
            assert!(record.scanner_decision_id.is_none());
            assert!(trade.is_none());
            assert_eq!(session.snapshot().accounts[0].entries, 0);
        }
    }

    #[test]
    fn entry_edge_invalidation_is_detected_and_forces_a_durable_exit() {
        assert!(!adaptive_edge_requires_position_exit(
            Some("edge-a"), "edge-a", "VALIDATED", Some(1_000), 1_001,
        ));
        assert!(adaptive_edge_requires_position_exit(
            Some("edge-a"), "edge-a", "INVALIDATED", Some(1_000), 1_001,
        ));
        assert!(adaptive_edge_requires_position_exit(
            Some("edge-a"), "edge-b", "VALIDATED", Some(1_000), 1_001,
        ));
        assert!(adaptive_edge_requires_position_exit(
            Some("edge-a"), "edge-a", "VALIDATED", Some(1_100), 1_001,
        ));
        assert!(!adaptive_edge_requires_position_exit(
            None, "edge-a", "INVALIDATED", None, 1_001,
        ));

        let mut account = PaperAccount::new(config());
        account.position = Some(OpenPosition {
            entry_ts_ms: 1_000,
            entry_event_id: "entry-event".into(),
            quantity: 2.0,
            entry_price: 100.0,
            adaptive_edge_id: Some("edge-a".into()),
            ..OpenPosition::default()
        });
        if adaptive_edge_requires_position_exit(
            account.position.as_ref().and_then(|position| position.adaptive_edge_id.as_deref()),
            "edge-b", "VALIDATED", Some(1_100), 1_200,
        ) {
            account.pending_exit_reason = Some("adaptive_edge_invalidated".into());
        }
        // The exit intent and entry-edge identity are part of the durable
        // paper-account checkpoint, not transient process-local state.
        let mut account: PaperAccount = serde_json::from_slice(
            &serde_json::to_vec(&account).unwrap(),
        ).unwrap();
        assert_eq!(account.pending_exit_reason.as_deref(), Some("adaptive_edge_invalidated"));
        assert_eq!(
            account.position.as_ref().and_then(|position| position.adaptive_edge_id.as_deref()),
            Some("edge-a"),
        );

        let illiquid_event = event(1_200, Some(99.9), Some(100.1));
        let (signal, version) = build_poke_signal(&illiquid_event, None);
        let mut illiquid_event = illiquid_event;
        illiquid_event.bid_size = Some(0.0);
        let (pending_exit, trade) = account.process(
            &illiquid_event, &signal, "cycle-edge-exit", &version, None, None,
        );
        assert_eq!(pending_exit.action, "sell");
        assert_eq!(pending_exit.execution, "pending_sell_insufficient_depth");
        assert!(trade.is_none());
        assert_eq!(account.pending.as_ref().map(|pending| pending.action.as_str()), Some("sell"));
        assert_eq!(account.pending_exit_reason.as_deref(), Some("adaptive_edge_invalidated"));

        let recovered_event = event(1_300, Some(99.9), Some(100.1));
        let (signal, version) = build_poke_signal(&recovered_event, None);
        let (exit, trade) = account.process(
            &recovered_event, &signal, "cycle-edge-exit", &version, None, None,
        );
        assert_eq!(exit.action, "sell");
        assert_eq!(exit.execution, "adaptive_edge_invalidated");
        assert_eq!(trade.as_ref().map(|trade| trade.exit_reason.as_str()), Some("adaptive_edge_invalidated"));
        assert!(account.position.is_none());
        assert!(account.pending_exit_reason.is_none());
    }

    #[test]
    fn optional_max_drawdown_limit_rejects_invalid_percentages_without_assuming_a_default() {
        let mut account_config = config();
        assert!(account_config.validate().is_ok());

        account_config.max_drawdown_pct_limit = Some(0.0);
        assert!(account_config.validate().is_err());
        account_config.max_drawdown_pct_limit = Some(100.01);
        assert!(account_config.validate().is_err());
        account_config.max_drawdown_pct_limit = Some(f64::NAN);
        assert!(account_config.validate().is_err());

        account_config.max_drawdown_pct_limit = None;
        assert!(account_config.validate().is_ok());
    }

    #[test]
    fn configured_max_drawdown_limit_blocks_new_entries_after_position_closes() {
        let mut account_config = config();
        account_config.max_drawdown_pct_limit = Some(5.0);
        let mut account = PaperAccount::new(account_config);
        account.max_drawdown_pct = 5.0;

        let provider_event = event(1_500, Some(99.9), Some(100.1));
        let buy = decision("buy");
        let (record, trade) = account.process(
            &provider_event, &buy, "cycle-risk-halt", "test-v1", None, None,
        );
        assert_eq!(record.action, "buy");
        assert_eq!(record.execution, "rejected_risk_gate");
        assert_eq!(record.reject_reason.as_deref(), Some("max_drawdown_limit"));
        assert!(trade.is_none());
        assert!(account.position.is_none());
        assert!(account.pending.is_none());
        assert_eq!(account.entries, 0);
    }

    #[test]
    fn configured_max_drawdown_limit_forces_an_exit_on_the_next_observed_quote() {
        let mut account_config = config();
        account_config.max_drawdown_pct_limit = Some(5.0);
        let mut account = PaperAccount::new(account_config);
        account.max_drawdown_pct = 5.0;
        account.position = Some(OpenPosition {
            entry_ts_ms: 1_000,
            entry_event_id: "risk-entry".into(),
            quantity: 1.0,
            entry_price: 100.0,
            ..OpenPosition::default()
        });

        let first_event = event(1_100, Some(99.9), Some(100.1));
        let (signal, version) = build_poke_signal(&first_event, None);
        let (first, trade) = account.process(
            &first_event, &signal, "cycle-risk-exit", &version, None, None,
        );
        assert_eq!(first.action, "neutral");
        assert!(trade.is_none());
        assert_eq!(account.pending_exit_reason.as_deref(), Some("max_drawdown_limit"));

        let exit_event = event(1_200, Some(99.8), Some(100.0));
        let (signal, version) = build_poke_signal(&exit_event, None);
        let (exit, trade) = account.process(
            &exit_event, &signal, "cycle-risk-exit", &version, None, None,
        );
        assert_eq!(exit.action, "sell");
        assert_eq!(exit.execution, "max_drawdown_limit");
        assert_eq!(trade.as_ref().map(|trade| trade.exit_reason.as_str()), Some("max_drawdown_limit"));
        assert!(account.position.is_none());
        assert!(account.pending_exit_reason.is_none());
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
    fn session_stop_cancels_pending_entries_and_archives_open_position_without_fake_fill() {
        let mut session = PaperSession::start("cycle-stop-open-position".into(), &[config()]).unwrap();
        let account = session.accounts.get_mut("venue-a::BTCUSDT").unwrap();
        account.position = Some(OpenPosition {
            entry_ts_ms: 1_000,
            entry_event_id: "stop-entry".into(),
            quantity: 1.0,
            entry_price: 100.0,
            adaptive_edge_id: Some("edge-stop".into()),
            ..OpenPosition::default()
        });
        account.pending = Some(PendingAction {
            action: "buy".into(),
            signal_ts_ms: 1_100,
            remaining_quantity: Some(0.5),
            order_id: "pending-entry-before-stop".into(),
            eligible_after_ms: 1_100,
        });

        session.stop();
        let snapshot = session.snapshot();
        let account = &snapshot.accounts[0];
        assert!(!snapshot.active);
        assert!(!snapshot.paused);
        assert!(account.has_open_position);
        assert_eq!(account.pending_exit_reason.as_deref(), Some("session_stopped"));
        assert_eq!(account.latest_order.as_ref().map(|order| order.status.as_str()), Some("cancelled"));
        assert_eq!(
            account.latest_order.as_ref().and_then(|order| order.reject_reason.as_deref()),
            Some("cancelled_by_session_stop"),
        );
        assert_eq!(account.open_position.as_ref().and_then(|position| position.adaptive_edge_id.as_deref()), Some("edge-stop"));
        assert_eq!(account.exits, 0);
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
        assert!(trade.is_none());
        let (exit, trade) = session.process_event(&event(2000, Some(101.0), Some(101.2)), &decision("sell"), "test-v1").unwrap();
        assert_eq!(exit.execution, "exited_long");
        assert!(trade.unwrap().net_pnl.is_finite());
        let snapshot = session.snapshot();
        assert_eq!(snapshot.accounts[0].entries, 1);
        assert_eq!(snapshot.accounts[0].exits, 1);
        assert!(!snapshot.accounts[0].has_open_position);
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
    fn paused_session_cancels_entries_but_continues_protective_exits() {
        let mut cfg = config();
        cfg.execution_latency_ms = 5_000;
        let mut session = PaperSession::start("cycle-paused-protection".into(), &[cfg]).unwrap();
        let entry = event(1_000, Some(99.9), Some(100.1));
        session.process_event(&entry, &decision("buy"), "v1").unwrap();
        assert!(session.accounts["venue-a::BTCUSDT"].pending.is_some());
        session.pause();
        let account = &session.snapshot().accounts[0];
        assert!(account.paused);
        assert!(account.pending_action.is_none(), "pause immediately cancels pending entries");
        assert_eq!(account.latest_order.as_ref().map(|order| order.reject_reason.as_deref()),
            Some(Some("cancelled_by_session_pause")));
        assert_eq!(session.instrument_worker_keys("owner-a").len(), 1,
            "paused sessions retain their leased provider worker for protective exits");
        let mut paused_quote_gap = event(1_500, None, None);
        paused_quote_gap.event_id = "pause-entry-cancel".into();
        session.process_event_with_scanner_decision("owner-a", &paused_quote_gap, None).unwrap();
        session.resume();
        let resumed_quote = event(1_600, Some(99.9), Some(100.1));
        session.process_event_with_scanner_decision("owner-a", &resumed_quote, None).unwrap();
        assert!(!session.snapshot().accounts[0].has_open_position,
            "a pending entry cancelled by pause must not reappear after resume");

        let account = session.accounts.get_mut("venue-a::BTCUSDT").unwrap();
        account.position = Some(OpenPosition {
            entry_ts_ms: 500, entry_event_id: "existing-position".into(),
            quantity: 1.0, entry_price: 100.0, stop_loss_price: Some(95.0),
            ..OpenPosition::default()
        });
        account.pending = Some(PendingAction {
            action: "sell".into(), signal_ts_ms: 1_500, remaining_quantity: Some(1.0),
            order_id: "pending-protective-sell".into(), eligible_after_ms: 1_500,
        });
        session.pause();
        assert_eq!(session.snapshot().accounts[0].pending_action.as_deref(), Some("sell"),
            "pause must preserve a reduce-only pending exit");
        let mut protective = event(2_000, Some(94.0), Some(94.1));
        protective.bid_size = Some(1.0);
        let (record, trade) = session.process_event_with_scanner_decision(
            "owner-a", &protective, None,
        ).unwrap();
        assert_eq!(record.execution, "stop_loss");
        assert_eq!(record.decision_authority, "none");
        assert!(trade.is_some());
        assert!(!session.snapshot().accounts[0].has_open_position);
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
    fn complete_simulated_order_lifecycle_survives_restart_and_closes_position() {
        let mut cfg = config();
        cfg.notional_per_trade = 2.0;
        let mut session = PaperSession::start("cycle-full-order-lifecycle".into(), &[cfg]).unwrap();

        // Entry starts with constrained ask depth and is resumed from the
        // serialized authoritative session before the remaining quantity fills.
        let mut entry_first = event(1_000, Some(99.9), Some(100.1));
        entry_first.ask_size = Some(0.01);
        let (entry_partial, _) = session.process_event(&entry_first, &decision("buy"), "test-v1").unwrap();
        let entry_order_id = entry_partial.order.as_ref().unwrap().order_id.clone();
        assert_eq!(entry_partial.order.as_ref().unwrap().status, "partially_filled");
        assert!(session.snapshot().accounts[0].has_open_position);

        let encoded = serde_json::to_vec(&session).unwrap();
        let mut restored: PaperSession = serde_json::from_slice(&encoded).unwrap();
        let mut entry_final = event(2_000, Some(99.9), Some(100.1));
        entry_final.ask_size = Some(0.02);
        let (entry_filled, _) = restored.process_event(&entry_final, &decision("wait"), "test-v1").unwrap();
        let entry_order = entry_filled.order.as_ref().unwrap();
        assert_eq!(entry_order.order_id, entry_order_id);
        assert_eq!(entry_order.status, "filled");
        assert!(entry_order.filled_quantity.unwrap() > 0.0);
        assert_eq!(entry_order.remaining_quantity, Some(0.0));

        // Exit is also depth-limited. The first partial fill is checkpointed,
        // then the same order identity is completed after another restart.
        let mut exit_first = event(3_000, Some(101.0), Some(101.1));
        exit_first.bid_size = Some(0.005);
        let (exit_partial, partial_trade) = restored.process_event(&exit_first, &decision("sell"), "test-v1").unwrap();
        let exit_order_id = exit_partial.order.as_ref().unwrap().order_id.clone();
        assert_eq!(exit_partial.order.as_ref().unwrap().status, "partially_filled");
        assert_eq!(partial_trade.unwrap().exit_reason, "partial_exit");

        let encoded = serde_json::to_vec(&restored).unwrap();
        let mut recovered: PaperSession = serde_json::from_slice(&encoded).unwrap();
        let mut exit_final = event(4_000, Some(101.0), Some(101.1));
        exit_final.bid_size = Some(1.0);
        let (exit_filled, final_trade) = recovered.process_event(&exit_final, &decision("wait"), "test-v1").unwrap();
        let exit_order = exit_filled.order.as_ref().unwrap();
        assert_eq!(exit_order.order_id, exit_order_id);
        assert_eq!(exit_order.status, "filled");
        assert_eq!(exit_order.remaining_quantity, Some(0.0));
        assert!(final_trade.is_some());

        let snapshot = recovered.snapshot();
        let account = &snapshot.accounts[0];
        assert!(!account.has_open_position);
        assert!(account.entries >= 1);
        assert!(account.exits >= 1);
        assert!(account.wins + account.losses >= 1);
        assert_eq!(account.order_history.len(), 2);
        assert!(account.order_history.iter().any(|order|
            order.order_id == entry_order_id && order.status == "filled"));
        assert!(account.order_history.iter().any(|order|
            order.order_id == exit_order_id && order.status == "filled"));
        assert!(account.fees_paid > 0.0);
        assert!(account.realized_pnl.is_finite());
        assert_eq!(snapshot.live_execution_enabled, false);
    }

    #[test]
    fn poke_execution_uses_only_its_own_adaptive_decision() {
        let mut session = PaperSession::start("cycle-adaptive-execution".into(), &[config()]).unwrap();
        let initial_event = event(1_000, Some(99.9), Some(100.1));

        // A baseline BUY is deliberately supplied while Poke's own learner
        // says SELL. The simulated ledger must follow the owner-scoped Poke
        // decision, never the shared Live/baseline signal.
        let adaptive_sell = adaptive_decision("BTCUSDT", "venue-a", "sell");
        let (sell_record, _) = session.process_event_with_adaptive_decision(
            &initial_event, &decision("buy"), "baseline-must-not-execute", Some(&adaptive_sell),
        ).unwrap();
        assert_eq!(sell_record.action, "sell");
        assert_eq!(sell_record.adaptive_decision.as_ref().unwrap().action, "sell");
        let snapshot = session.snapshot();
        let account = &snapshot.accounts[0];
        assert!(!account.has_open_position);
        assert!(account.latest_order.is_none());

        let mut next_event = event(2_000, Some(99.9), Some(100.1));
        next_event.event_id = "poke-own-buy".into();
        let adaptive_buy = adaptive_decision("BTCUSDT", "venue-a", "buy");
        let (buy_record, _) = session.process_event_with_adaptive_decision(
            &next_event, &decision("wait"), "baseline-must-not-execute", Some(&adaptive_buy),
        ).unwrap();
        assert_eq!(buy_record.action, "buy");
        assert_eq!(buy_record.adaptive_decision.as_ref().unwrap().action, "buy");
        let snapshot = session.snapshot();
        let account = &snapshot.accounts[0];
        assert!(account.has_open_position);
        assert_eq!(account.latest_order.as_ref().unwrap().status, "filled");

        // Even an otherwise executable baseline BUY is neutralized when the
        // Poke-owned decision is missing or cannot be independently replayed.
        let mut third_event = event(3_000, Some(99.9), Some(100.1));
        third_event.event_id = "poke-no-adaptive-decision".into();
        let (neutral_record, _) = session.process_event_with_adaptive_decision(
            &third_event, &decision("sell"), "baseline-must-not-execute", None,
        ).unwrap();
        assert_eq!(neutral_record.action, "neutral");
        let snapshot = session.snapshot();
        let account = &snapshot.accounts[0];
        assert!(account.has_open_position);
        assert_eq!(account.latest_order.as_ref().unwrap().side, "buy");
        assert_eq!(account.latest_order.as_ref().unwrap().status, "filled");
        assert_eq!(snapshot.live_execution_enabled, false);
    }

    #[test]
    fn rejects_duplicate_and_overallocated_accounts() {
        assert!(PaperSession::start("cycle".into(), &[config(), config()]).is_err());
        let mut invalid = config(); invalid.notional_per_trade = 20_001.0;
        assert!(PaperSession::start("cycle".into(), &[invalid]).is_err());
        let mut missing_cost_schedule = config();
        missing_cost_schedule.cost_schedule = None;
        assert!(PaperSession::start("cycle".into(), &[missing_cost_schedule]).is_err());
        let mut mismatched_cost_schedule = config();
        mismatched_cost_schedule.cost_schedule.as_mut().unwrap().provider_id = "another-provider".into();
        assert!(PaperSession::start("cycle".into(), &[mismatched_cost_schedule]).is_err());
    }
}
