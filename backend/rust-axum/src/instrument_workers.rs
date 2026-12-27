//! Owner/account/instrument-scoped worker actors.
//!
//! Each actor owns its scanner and learner state. The supervisor shares only
//! immutable configuration, the bounded CPU semaphore, and the Live signal bus.
//! This module is deliberately mock/demo-only: it never submits broker orders.
use std::{collections::HashMap, sync::Arc, time::Duration};
use serde::{Deserialize, Serialize};
use crate::adaptive_timing::{ActivityBar, ActivityBarBuilder, ActivityTrade, ActivityUnit, AdaptiveTimingConfig, AdaptiveTimingState, InstrumentEngineScope, TimingOutcome, TimingPrediction};
use tokio::{
    sync::{broadcast, mpsc, oneshot, Mutex, OwnedSemaphorePermit, Semaphore},
    task::JoinHandle,
};

const DEFAULT_MAX_ACTIVE_INSTRUMENTS: usize = 5;
const DEFAULT_CPU_CONCURRENCY: usize = 2;

#[derive(Debug, Clone, Hash, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstrumentWorkerKey {
    pub owner: String,
    pub broker: String,
    pub account: String,
    pub instrument: String,
}
impl InstrumentWorkerKey {
    pub fn validate(&self) -> Result<(), &'static str> {
        if [&self.owner, &self.broker, &self.account, &self.instrument]
            .iter().any(|part| part.trim().is_empty()) {
            return Err("worker key fields must be non-empty");
        }
        Ok(())
    }
}

/// All mutable learning and scanner data is nested in this worker-local value.
/// No instance is cloned from another instrument or stored in a global learner.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct InstrumentWorkerState {
    pub schema_version: u32,
    pub engine: serde_json::Value,
    pub scanner: serde_json::Value,
    pub learned_weights: HashMap<String, f64>,
    pub memory_half_life_ms: u64,
    pub patterns: HashMap<String, serde_json::Value>,
    pub thresholds: HashMap<String, f64>,
    pub learning_state: serde_json::Value,
    pub open_trade: Option<serde_json::Value>,
    pub heartbeat_at_ms: i64,
    pub revision: u64,
    /// Typed timing checkpoint owned by this exact worker identity.
    #[serde(default)]
    pub adaptive_timing: Option<AdaptiveTimingState>,
    /// Provider trade aggregator; it retains bounded IDs and a partial bar only.
    #[serde(default)]
    pub activity_bar_builder: Option<ActivityBarBuilder>,
}
impl Default for InstrumentWorkerState {
    fn default() -> Self {
        Self {
            schema_version: 1,
            engine: serde_json::json!({}),
            scanner: serde_json::json!({}),
            learned_weights: HashMap::new(),
            memory_half_life_ms: 0,
            patterns: HashMap::new(),
            thresholds: HashMap::new(),
            learning_state: serde_json::json!({"status":"warming_up"}),
            open_trade: None,
            heartbeat_at_ms: 0,
            revision: 0,
            adaptive_timing: None,
            activity_bar_builder: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WorkerSnapshot {
    pub key: InstrumentWorkerKey,
    pub state: InstrumentWorkerState,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WorkerSignal {
    pub key: InstrumentWorkerKey,
    pub signal_id: String,
    pub payload: serde_json::Value,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WorkerFill {
    pub fill_id: String,
    pub payload: serde_json::Value,
}

#[derive(Debug)]
enum WorkerCommand {
    MarketData { payload: serde_json::Value, at_ms: i64 },
    ActivityBar(ActivityBar),
    ProviderTrade { trade: ActivityTrade, reply: oneshot::Sender<Result<bool, &'static str>> },
    RecordTimingPrediction { prediction: TimingPrediction, reply: oneshot::Sender<Result<(), &'static str>> },
    ScoreTimingOutcome { prediction_id: String, outcome_bar: u64, realized_move_bps: f64, config: AdaptiveTimingConfig, reply: oneshot::Sender<Result<TimingOutcome, &'static str>> },
    Fill(WorkerFill),
    Snapshot(oneshot::Sender<WorkerSnapshot>),
    Stop(oneshot::Sender<()>),
}

struct WorkerHandle {
    tx: mpsc::Sender<WorkerCommand>,
    join: JoinHandle<()>,
}
#[derive(Clone)]
pub struct InstrumentWorkerSupervisor {
    workers: Arc<Mutex<HashMap<InstrumentWorkerKey, WorkerHandle>>>,
    cpu: Arc<Semaphore>,
    live_signals: broadcast::Sender<WorkerSignal>,
    max_active: usize,
}
impl InstrumentWorkerSupervisor {
    pub fn new(max_active: Option<usize>, cpu_concurrency: Option<usize>) -> Self {
        let (live_signals, _) = broadcast::channel(256);
        Self {
            workers: Arc::new(Mutex::new(HashMap::new())),
            cpu: Arc::new(Semaphore::new(cpu_concurrency.unwrap_or(DEFAULT_CPU_CONCURRENCY).max(1))),
            live_signals,
            max_active: max_active.unwrap_or(DEFAULT_MAX_ACTIVE_INSTRUMENTS).max(1),
        }
    }

    pub fn subscribe_live(&self) -> broadcast::Receiver<WorkerSignal> {
        self.live_signals.subscribe()
    }

    /// Starts exactly one actor per full owner/broker/account/instrument key.
    /// Existing actors are returned as already-running; no duplicate task is spawned.
    pub async fn start_worker(
        &self,
        key: InstrumentWorkerKey,
        restored: Option<WorkerSnapshot>,
    ) -> Result<bool, &'static str> {
        self.start_worker_inner(key, restored, None, None).await
    }

    /// Starts a worker with an explicit market activity unit derived by the
    /// canonical instrument/provider definition. Never infer Forex from a symbol.
    pub async fn start_worker_with_activity_unit(
        &self,
        key: InstrumentWorkerKey,
        restored: Option<WorkerSnapshot>,
        activity_unit: ActivityUnit,
    ) -> Result<bool, &'static str> {
        self.start_worker_inner(key, restored, Some(activity_unit), None).await
    }

    /// Starts an actor with explicit activity semantics and a provider-trade
    /// threshold supplied by canonical instrument/provider metadata.
    pub async fn start_worker_with_activity_bars(
        &self,
        key: InstrumentWorkerKey,
        restored: Option<WorkerSnapshot>,
        activity_unit: ActivityUnit,
        activity_threshold: f64,
    ) -> Result<bool, &'static str> {
        self.start_worker_inner(key, restored, Some(activity_unit), Some(activity_threshold)).await
    }

    async fn start_worker_inner(
        &self,
        key: InstrumentWorkerKey,
        restored: Option<WorkerSnapshot>,
        activity_unit: Option<ActivityUnit>,
        activity_threshold: Option<f64>,
    ) -> Result<bool, &'static str> {
        key.validate()?;
        let mut workers = self.workers.lock().await;
        if workers.contains_key(&key) { return Ok(false); }
        if workers.len() >= self.max_active { return Err("active instrument worker limit reached"); }
        if restored.as_ref().is_some_and(|snapshot| snapshot.key != key) {
            return Err("snapshot identity does not match worker key");
        }
        let mut state = restored.map(|snapshot| snapshot.state).unwrap_or_default();
        let expected_scope = InstrumentEngineScope {
            broker_id: key.broker.clone(),
            account_id: key.account.clone(),
            instrument_id: key.instrument.clone(),
        };
        if let Some(timing) = state.adaptive_timing.as_ref() {
            if timing.scope != expected_scope
                || activity_unit.is_some_and(|unit| timing.activity_unit != unit)
            {
                return Err("restored adaptive timing identity or activity unit does not match worker");
            }
        }
        if let Some(builder) = state.activity_bar_builder.as_ref() {
            builder.validate_checkpoint()?;
            if activity_unit.is_some_and(|unit| builder.unit != unit)
                || state.adaptive_timing.as_ref().is_some_and(|timing| timing.activity_unit != builder.unit)
            {
                return Err("restored activity builder unit does not match worker configuration");
            }
        }
        if let Some(unit) = activity_unit {
            if state.adaptive_timing.is_none() {
                state.adaptive_timing = Some(AdaptiveTimingState::new(expected_scope, unit)?);
            }
            if let Some(threshold) = activity_threshold {
                if let Some(builder) = state.activity_bar_builder.as_ref() {
                    if (builder.threshold - threshold).abs() > f64::EPSILON {
                        return Err("restored activity builder threshold does not match worker configuration");
                    }
                } else {
                    let mut builder = ActivityBarBuilder::new(unit, threshold)?;
                    // A legacy checkpoint may contain timing but no partial-bar state.
                    // Resume the next monotonic sequence; never replay old bars.
                    builder.next_sequence = state.adaptive_timing.as_ref()
                        .map(|timing| timing.last_bar_sequence.saturating_add(1).max(1))
                        .unwrap_or(1);
                    state.activity_bar_builder = Some(builder);
                }
            }
        } else if state.activity_bar_builder.is_some() && state.adaptive_timing.is_none() {
            return Err("restored activity builder has no matching adaptive timing state");
        }
        let (tx, rx) = mpsc::channel(64);
        let cpu = self.cpu.clone();
        let signals = self.live_signals.clone();
        let task_key = key.clone();
        let join = tokio::spawn(async move {
            run_worker(task_key, state, rx, cpu, signals).await;
        });
        workers.insert(key, WorkerHandle { tx, join });
        Ok(true)
    }

    pub async fn feed_market_data(
        &self, key: &InstrumentWorkerKey, payload: serde_json::Value, at_ms: i64,
    ) -> Result<(), &'static str> {
        let workers = self.workers.lock().await;
        let worker = workers.get(key).ok_or("instrument worker is not running")?;
        worker.tx.send(WorkerCommand::MarketData { payload, at_ms }).await
            .map_err(|_| "instrument worker channel is closed")
    }

    /// Ingests one provider-confirmed trade into this worker's activity builder.
    /// Returns true only when that trade completes an activity bar.
    pub async fn feed_provider_trade(
        &self, key: &InstrumentWorkerKey, trade: ActivityTrade,
    ) -> Result<bool, &'static str> {
        let workers = self.workers.lock().await;
        let worker = workers.get(key).ok_or("instrument worker is not running")?;
        let (tx, rx) = oneshot::channel();
        worker.tx.send(WorkerCommand::ProviderTrade { trade, reply: tx }).await
            .map_err(|_| "instrument worker channel is closed")?;
        rx.await.map_err(|_| "instrument worker did not acknowledge provider trade")?
    }

    /// Records the existing Mechanics model's prediction before its outcome exists.
    pub async fn record_timing_prediction(
        &self, key: &InstrumentWorkerKey, prediction: TimingPrediction,
    ) -> Result<(), &'static str> {
        let workers = self.workers.lock().await;
        let worker = workers.get(key).ok_or("instrument worker is not running")?;
        let (tx, rx) = oneshot::channel();
        worker.tx.send(WorkerCommand::RecordTimingPrediction { prediction, reply: tx }).await
            .map_err(|_| "instrument worker channel is closed")?;
        rx.await.map_err(|_| "instrument worker did not acknowledge prediction")?
    }

    /// Scores only a prediction whose later activity bar has already been observed.
    pub async fn score_timing_outcome(
        &self, key: &InstrumentWorkerKey, prediction_id: String, outcome_bar: u64,
        realized_move_bps: f64, config: AdaptiveTimingConfig,
    ) -> Result<TimingOutcome, &'static str> {
        let workers = self.workers.lock().await;
        let worker = workers.get(key).ok_or("instrument worker is not running")?;
        let (tx, rx) = oneshot::channel();
        worker.tx.send(WorkerCommand::ScoreTimingOutcome {
            prediction_id, outcome_bar, realized_move_bps, config, reply: tx,
        }).await.map_err(|_| "instrument worker channel is closed")?;
        rx.await.map_err(|_| "instrument worker did not acknowledge outcome")?
    }

    /// Delivers only a provider-completed activity bar to its exact worker.
    /// The caller must aggregate and validate provider events before this boundary.
    pub async fn feed_activity_bar(
        &self, key: &InstrumentWorkerKey, bar: ActivityBar,
    ) -> Result<(), &'static str> {
        let workers = self.workers.lock().await;
        let worker = workers.get(key).ok_or("instrument worker is not running")?;
        worker.tx.send(WorkerCommand::ActivityBar(bar)).await
            .map_err(|_| "instrument worker channel is closed")
    }

    /// Live routes each fill with the exact originating worker key.
    pub async fn route_fill(
        &self, key: &InstrumentWorkerKey, fill: WorkerFill,
    ) -> Result<(), &'static str> {
        let workers = self.workers.lock().await;
        let worker = workers.get(key).ok_or("owning instrument worker is not running")?;
        worker.tx.send(WorkerCommand::Fill(fill)).await
            .map_err(|_| "owning instrument worker channel is closed")
    }

    pub async fn snapshot(&self, key: &InstrumentWorkerKey) -> Result<WorkerSnapshot, &'static str> {
        let workers = self.workers.lock().await;
        let worker = workers.get(key).ok_or("instrument worker is not running")?;
        let (tx, rx) = oneshot::channel();
        worker.tx.send(WorkerCommand::Snapshot(tx)).await.map_err(|_| "worker stopped")?;
        rx.await.map_err(|_| "worker snapshot unavailable")
    }

    pub async fn stop_worker(&self, key: &InstrumentWorkerKey) -> Result<bool, &'static str> {
        let worker = self.workers.lock().await.remove(key);
        let Some(worker) = worker else { return Ok(false); };
        let (tx, rx) = oneshot::channel();
        let _ = worker.tx.send(WorkerCommand::Stop(tx)).await;
        let _ = tokio::time::timeout(Duration::from_secs(2), rx).await;
        worker.join.abort();
        Ok(true)
    }

    pub async fn active_keys(&self) -> Vec<InstrumentWorkerKey> {
        self.workers.lock().await.keys().cloned().collect()
    }
}

async fn acquire_cpu(cpu: Arc<Semaphore>) -> Option<OwnedSemaphorePermit> {
    cpu.acquire_owned().await.ok()
}

async fn run_worker(
    key: InstrumentWorkerKey,
    mut state: InstrumentWorkerState,
    mut rx: mpsc::Receiver<WorkerCommand>,
    cpu: Arc<Semaphore>,
    signals: broadcast::Sender<WorkerSignal>,
) {
    while let Some(command) = rx.recv().await {
        match command {
            WorkerCommand::MarketData { payload, at_ms } => {
                // Tokio Semaphore is FIFO-fair. Only the CPU-bound state transition
                // holds a permit; each worker remains an independent lightweight actor.
                let Some(_permit) = acquire_cpu(cpu.clone()).await else { break; };
                state.scanner = payload.clone();
                state.heartbeat_at_ms = at_ms;
                state.revision = state.revision.saturating_add(1);
                // This event is a research signal for the shared Live coordinator.
                // It carries the full owner/account/instrument key and cannot dispatch.
                let signal = WorkerSignal {
                    key: key.clone(),
                    signal_id: format!("{}:{}:{}", key.instrument, at_ms, state.revision),
                    payload: serde_json::json!({
                        "market_data": payload,
                        "worker_revision": state.revision,
                        "execution_authorized": false
                    }),
                };
                let _ = signals.send(signal);
            }
            WorkerCommand::ActivityBar(bar) => {
                let Some(_permit) = acquire_cpu(cpu.clone()).await else { break; };
                let Some(timing) = state.adaptive_timing.as_mut() else { continue; };
                if timing.observe_activity_bar(&bar).is_ok() {
                    state.heartbeat_at_ms = bar.closed_at_ms;
                    state.revision = state.revision.saturating_add(1);
                }
            }
            WorkerCommand::ProviderTrade { trade, reply } => {
                let Some(_permit) = acquire_cpu(cpu.clone()).await else {
                    let _ = reply.send(Err("worker CPU permit unavailable"));
                    break;
                };
                let Some(builder) = state.activity_bar_builder.as_mut() else {
                    let _ = reply.send(Err("provider trade aggregator is not configured"));
                    continue;
                };
                match builder.push_trade(&trade) {
                    Ok(Some(bar)) => {
                        let timing_result = state.adaptive_timing.as_mut()
                            .ok_or("adaptive timing state is not configured")
                            .and_then(|timing| timing.observe_activity_bar(&bar));
                        match timing_result {
                            Ok(()) => {
                                state.heartbeat_at_ms = bar.closed_at_ms;
                                state.revision = state.revision.saturating_add(1);
                                let _ = reply.send(Ok(true));
                            }
                            Err(error) => { let _ = reply.send(Err(error)); }
                        }
                    }
                    Ok(None) => { let _ = reply.send(Ok(false)); }
                    Err(error) => { let _ = reply.send(Err(error)); }
                }
            }
            WorkerCommand::RecordTimingPrediction { prediction, reply } => {
                let result = state.adaptive_timing.as_mut()
                    .ok_or("adaptive timing state is not configured")
                    .and_then(|timing| timing.record_prediction(prediction));
                if result.is_ok() { state.revision = state.revision.saturating_add(1); }
                let _ = reply.send(result);
            }
            WorkerCommand::ScoreTimingOutcome {
                prediction_id, outcome_bar, realized_move_bps, config, reply,
            } => {
                let result = state.adaptive_timing.as_mut()
                    .ok_or("adaptive timing state is not configured")
                    .and_then(|timing| timing.score_outcome(
                        &prediction_id, outcome_bar, realized_move_bps, &config,
                    ));
                if result.is_ok() { state.revision = state.revision.saturating_add(1); }
                let _ = reply.send(result);
            }
            WorkerCommand::Fill(fill) => {
                // Fill feedback is recorded only in this worker's own engine state.
                if let Some(object) = state.engine.as_object_mut() {
                    object.insert("last_fill".into(), serde_json::to_value(fill).unwrap_or_default());
                }
                state.revision = state.revision.saturating_add(1);
            }
            WorkerCommand::Snapshot(reply) => {
                let _ = reply.send(WorkerSnapshot { key: key.clone(), state: state.clone() });
            }
            WorkerCommand::Stop(reply) => {
                let _ = reply.send(());
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn key(instrument: &str) -> InstrumentWorkerKey {
        InstrumentWorkerKey { owner:"owner".into(), broker:"broker".into(),
            account:"account".into(), instrument:instrument.into() }
    }

    #[tokio::test]
    async fn feeding_a_does_not_mutate_b_and_results_are_isolated() {
        let supervisor = InstrumentWorkerSupervisor::new(Some(5), Some(1));
        let a = key("A"); let b = key("B");
        supervisor.start_worker(a.clone(), None).await.unwrap();
        supervisor.start_worker(b.clone(), None).await.unwrap();
        supervisor.feed_market_data(&a, serde_json::json!({"price":101}), 10).await.unwrap();
        let sa = supervisor.snapshot(&a).await.unwrap();
        let sb = supervisor.snapshot(&b).await.unwrap();
        assert_eq!(sa.state.scanner, serde_json::json!({"price":101}));
        assert_eq!(sb.state.scanner, serde_json::json!({}));
        assert_eq!(sb.state.revision, 0);
        supervisor.stop_worker(&a).await.unwrap();
        supervisor.stop_worker(&b).await.unwrap();
    }

    #[tokio::test]
    async fn duplicate_start_is_idempotent_and_worker_cap_is_enforced() {
        let supervisor = InstrumentWorkerSupervisor::new(Some(1), Some(1));
        let a = key("A"); let b = key("B");
        assert!(supervisor.start_worker(a.clone(), None).await.unwrap());
        assert!(!supervisor.start_worker(a.clone(), None).await.unwrap());
        assert!(supervisor.start_worker(b, None).await.is_err());
        supervisor.stop_worker(&a).await.unwrap();
    }

    #[tokio::test]
    async fn restart_restores_only_the_matching_worker_snapshot() {
        let supervisor = InstrumentWorkerSupervisor::new(Some(2), Some(1));
        let a = key("A");
        let mut state = InstrumentWorkerState::default();
        state.learned_weights.insert("momentum".into(), 0.7);
        let snapshot = WorkerSnapshot { key:a.clone(), state:state.clone() };
        supervisor.start_worker(a.clone(), Some(snapshot)).await.unwrap();
        assert_eq!(supervisor.snapshot(&a).await.unwrap().state, state);
        assert!(supervisor.start_worker(key("B"), Some(WorkerSnapshot { key:a, state })).await.is_err());
    }

    #[tokio::test]
    async fn activity_bars_advance_only_the_exact_worker_timing_state() {
        let supervisor = InstrumentWorkerSupervisor::new(Some(2), Some(1));
        let a = key("EURUSD");
        let b = key("BTCUSDT");
        supervisor.start_worker_with_activity_unit(a.clone(), None, ActivityUnit::Ticks).await.unwrap();
        supervisor.start_worker_with_activity_unit(b.clone(), None, ActivityUnit::Volume).await.unwrap();
        supervisor.feed_activity_bar(&a, ActivityBar {
            sequence: 1, closed_at_ms: 1_000, unit: ActivityUnit::Ticks,
            activity: 25.0, close_price: 1.08,
        }).await.unwrap();
        let sa = supervisor.snapshot(&a).await.unwrap();
        let sb = supervisor.snapshot(&b).await.unwrap();
        assert_eq!(sa.state.adaptive_timing.as_ref().unwrap().last_bar_sequence, 1);
        assert_eq!(sb.state.adaptive_timing.as_ref().unwrap().last_bar_sequence, 0);
        assert_eq!(sa.state.adaptive_timing.as_ref().unwrap().activity_unit, ActivityUnit::Ticks);
        assert_eq!(sb.state.adaptive_timing.as_ref().unwrap().activity_unit, ActivityUnit::Volume);
        supervisor.stop_worker(&a).await.unwrap();
        supervisor.stop_worker(&b).await.unwrap();
    }

    #[tokio::test]
    async fn provider_trades_form_activity_bars_inside_the_exact_worker() {
        let supervisor = InstrumentWorkerSupervisor::new(Some(2), Some(1));
        let a = key("EURUSD");
        let b = key("BTCUSDT");
        supervisor.start_worker_with_activity_bars(a.clone(), None, ActivityUnit::Ticks, 2.0).await.unwrap();
        supervisor.start_worker_with_activity_bars(b.clone(), None, ActivityUnit::Volume, 5.0).await.unwrap();
        assert!(!supervisor.feed_provider_trade(&a, ActivityTrade {
            event_id: "eur-1".into(), observed_at_ms: 1_000, price: 1.08, size: None,
        }).await.unwrap());
        assert!(supervisor.feed_provider_trade(&a, ActivityTrade {
            event_id: "eur-2".into(), observed_at_ms: 1_001, price: 1.081, size: None,
        }).await.unwrap());
        assert!(!supervisor.feed_provider_trade(&b, ActivityTrade {
            event_id: "btc-1".into(), observed_at_ms: 1_000, price: 50_000.0, size: Some(2.0),
        }).await.unwrap());
        assert!(supervisor.feed_provider_trade(&b, ActivityTrade {
            event_id: "btc-2".into(), observed_at_ms: 1_001, price: 50_001.0, size: Some(3.0),
        }).await.unwrap());
        assert_eq!(supervisor.snapshot(&a).await.unwrap().state.adaptive_timing.as_ref().unwrap().last_bar_sequence, 1);
        assert_eq!(supervisor.snapshot(&b).await.unwrap().state.adaptive_timing.as_ref().unwrap().last_bar_sequence, 1);
        supervisor.stop_worker(&a).await.unwrap();
        supervisor.stop_worker(&b).await.unwrap();
    }

    #[tokio::test]
    async fn worker_timing_prediction_is_scored_only_after_a_later_observed_bar() {
        let supervisor = InstrumentWorkerSupervisor::new(Some(1), Some(1));
        let a = key("EURUSD");
        supervisor.start_worker_with_activity_unit(a.clone(), None, ActivityUnit::Ticks).await.unwrap();
        supervisor.feed_activity_bar(&a, ActivityBar {
            sequence: 1, closed_at_ms: 1_000, unit: ActivityUnit::Ticks,
            activity: 10.0, close_price: 1.08,
        }).await.unwrap();
        supervisor.record_timing_prediction(&a, TimingPrediction {
            prediction_id: "causal-prediction".into(),
            pattern_key: "pattern-a".into(),
            model_version: "mechanics-model-42".into(),
            decision_bar: 1,
            pass_id: 0,
            independence_key: "sample-a".into(),
            direction: 1,
            baseline_direction: 0,
            expected_move_bps: 8.0,
            transaction_cost_bps: 1.0,
        }).await.unwrap();
        assert!(supervisor.score_timing_outcome(
            &a, "causal-prediction".into(), 1, 4.0, AdaptiveTimingConfig::default(),
        ).await.is_err());
        assert_eq!(supervisor.snapshot(&a).await.unwrap().state.adaptive_timing.as_ref().unwrap().pending_predictions.len(), 1);
        supervisor.feed_activity_bar(&a, ActivityBar {
            sequence: 2, closed_at_ms: 2_000, unit: ActivityUnit::Ticks,
            activity: 10.0, close_price: 1.081,
        }).await.unwrap();
        let outcome = supervisor.score_timing_outcome(
            &a, "causal-prediction".into(), 2, 4.0, AdaptiveTimingConfig::default(),
        ).await.unwrap();
        assert_eq!(outcome.model_version, "mechanics-model-42");
        assert_eq!(outcome.decision_bar, 1);
        assert_eq!(outcome.outcome_bar, 2);
        supervisor.stop_worker(&a).await.unwrap();
    }

    #[tokio::test]
    async fn worker_restart_restores_partial_activity_bar_and_sequence() {
        let a = key("EURUSD");
        let first = InstrumentWorkerSupervisor::new(Some(1), Some(1));
        first.start_worker_with_activity_bars(a.clone(), None, ActivityUnit::Ticks, 2.0).await.unwrap();
        assert!(!first.feed_provider_trade(&a, ActivityTrade {
            event_id: "restart-1".into(), observed_at_ms: 1_000, price: 1.08, size: None,
        }).await.unwrap());
        let snapshot = first.snapshot(&a).await.unwrap();
        first.stop_worker(&a).await.unwrap();

        let restarted = InstrumentWorkerSupervisor::new(Some(1), Some(1));
        restarted.start_worker_with_activity_bars(a.clone(), Some(snapshot), ActivityUnit::Ticks, 2.0).await.unwrap();
        assert!(restarted.feed_provider_trade(&a, ActivityTrade {
            event_id: "restart-2".into(), observed_at_ms: 1_001, price: 1.081, size: None,
        }).await.unwrap());
        assert_eq!(restarted.snapshot(&a).await.unwrap().state.adaptive_timing.as_ref().unwrap().last_bar_sequence, 1);
        restarted.stop_worker(&a).await.unwrap();
    }

    #[tokio::test]
    async fn activity_bar_unit_mismatch_does_not_advance_timing_state() {
        let supervisor = InstrumentWorkerSupervisor::new(Some(1), Some(1));
        let a = key("EURUSD");
        supervisor.start_worker_with_activity_unit(a.clone(), None, ActivityUnit::Ticks).await.unwrap();
        supervisor.feed_activity_bar(&a, ActivityBar {
            sequence: 1, closed_at_ms: 1_000, unit: ActivityUnit::Volume,
            activity: 25.0, close_price: 1.08,
        }).await.unwrap();
        let snapshot = supervisor.snapshot(&a).await.unwrap();
        assert_eq!(snapshot.state.adaptive_timing.as_ref().unwrap().last_bar_sequence, 0);
        supervisor.stop_worker(&a).await.unwrap();
    }

    #[tokio::test]
    async fn restored_timing_scope_must_match_full_worker_key_even_without_unit_override() {
        let supervisor = InstrumentWorkerSupervisor::new(Some(1), Some(1));
        let a = key("EURUSD");
        let state = InstrumentWorkerState {
            adaptive_timing: Some(
                AdaptiveTimingState::new(
                    InstrumentEngineScope {
                        broker_id: "other-broker".into(),
                        account_id: a.account.clone(),
                        instrument_id: a.instrument.clone(),
                    },
                    ActivityUnit::Ticks,
                )
                .unwrap(),
            ),
            ..InstrumentWorkerState::default()
        };
        let snapshot = WorkerSnapshot { key: a.clone(), state };
        assert!(supervisor.start_worker(a, Some(snapshot)).await.is_err());
    }

    #[tokio::test]
    async fn fill_is_delivered_to_the_exact_owning_worker() {
        let supervisor = InstrumentWorkerSupervisor::new(Some(2), Some(1));
        let a = key("A"); let b = key("B");
        supervisor.start_worker(a.clone(), None).await.unwrap();
        supervisor.start_worker(b.clone(), None).await.unwrap();
        supervisor.route_fill(&a, WorkerFill { fill_id:"fill-a".into(), payload:serde_json::json!({"qty":1}) }).await.unwrap();
        let sa = supervisor.snapshot(&a).await.unwrap();
        let sb = supervisor.snapshot(&b).await.unwrap();
        assert_eq!(sa.state.engine["last_fill"]["fill_id"], "fill-a");
        assert!(sb.state.engine.get("last_fill").is_none());
        supervisor.stop_worker(&a).await.unwrap();
        supervisor.stop_worker(&b).await.unwrap();
    }
}
