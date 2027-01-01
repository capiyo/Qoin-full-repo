//! Owner/account/instrument-scoped worker actors.
//!
//! Each actor owns its scanner and learner state. The supervisor shares only
//! immutable configuration, the bounded CPU semaphore, and the Live signal bus.
//! Poke uses these actors for durable market-data timing and lease ownership.
//! They never submit broker orders; simulated fills remain in paper_session.rs.
use std::{collections::{HashMap, VecDeque}, sync::Arc, time::Duration};
use futures_util::TryStreamExt;
use crate::adaptive_timing::{
    ActivityBar, ActivityUnit, AdaptiveTimingConfig, AdaptiveTimingState, HeartbeatDisposition,
    InstrumentEngineScope, OpenTradeTiming, TimingOutcome, TimingPrediction,
    TimingPredictionDraft,
    TradeHeartbeat,
};
use serde::{Deserialize, Serialize};
use mongodb::{bson::{doc, Document}, options::{FindOneAndUpdateOptions, IndexOptions, ReturnDocument}, Database};
use tokio::{
    sync::{broadcast, mpsc, oneshot, Mutex, OwnedSemaphorePermit, Semaphore},
    task::JoinHandle,
};

const DEFAULT_MAX_ACTIVE_INSTRUMENTS: usize = 2_048;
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

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AdaptiveMechanicsWorkerCheckpoint {
    pub owner_uid: String,
    pub broker_id: String,
    pub account_id: String,
    pub worker_instrument_id: String,
    pub schema: crate::adaptive_mechanics::AdaptiveVariableSchema,
    pub relationship_state: crate::adaptive_mechanics::AdaptiveRelationshipState,
    #[serde(default)]
    pub last_decision: Option<crate::adaptive_mechanics::AdaptiveMechanicsDecision>,
    #[serde(default)]
    pub last_decision_at_ms: Option<i64>,
    #[serde(default)]
    pub edge_lifecycle: Option<crate::edge_lifecycle::EdgeLifecycleState>,
    pub hierarchy_workflow_id: String,
}

impl AdaptiveMechanicsWorkerCheckpoint {
    pub fn validate_for_worker(&self, key: &InstrumentWorkerKey) -> Result<(), String> {
        if self.owner_uid != key.owner || self.broker_id != key.broker
            || self.account_id != key.account || self.worker_instrument_id != key.instrument
            || self.schema.instrument_id != key.instrument
            || self.hierarchy_workflow_id != adaptive_mechanics_workflow_id(key)
            || self.last_decision.is_some() != self.last_decision_at_ms.is_some()
            || self.last_decision_at_ms.is_some_and(|timestamp| timestamp <= 0)
        {
            return Err("Adaptive Mechanics checkpoint worker identity mismatch".into());
        }
        self.relationship_state.validate_for_schema(&self.schema)
            .map_err(|error| format!("Adaptive Mechanics worker checkpoint invalid: {error}"))?;
        if let Some(edge) = self.edge_lifecycle.as_ref() {
            edge.validate_checkpoint(
                &self.schema.instrument_id, &self.schema.venue_id, &self.schema.schema_fingerprint,
            ).map_err(|error| format!("Adaptive Mechanics worker edge lifecycle invalid: {error}"))?;
        }
        Ok(())
    }
}

pub fn adaptive_mechanics_workflow_id(key: &InstrumentWorkerKey) -> String {
    format!(
        "live-account:{}:{}|{}:{}|{}:{}|{}:{}",
        key.owner.len(), key.owner, key.broker.len(), key.broker,
        key.account.len(), key.account, key.instrument.len(), key.instrument,
    )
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
    /// Per-worker Adaptive Mechanics state, scoped to this exact worker identity.
    /// Never initialized by copying a shared instrument-level learner.
    #[serde(default)]
    pub adaptive_mechanics: Option<AdaptiveMechanicsWorkerCheckpoint>,
    #[serde(default)]
    pub adaptive_timing: Option<AdaptiveTimingState>,
    /// Compact provider-event watermark and bounded duplicate IDs; never raw ticks.
    #[serde(default)]
    pub provider_activity_cursor: Option<ProviderActivityCursor>,
    /// Provider-native volume threshold and compact partial-bar accumulator.
    /// The accumulator contains only summed traded volume, never raw events.
    #[serde(default)]
    pub provider_activity_threshold: Option<f64>,
    #[serde(default)]
    pub provider_activity_accumulator: f64,
    /// Provider venue/native symbol are metadata from the validated spec, not
    /// part of the owner/broker/account/instrument worker identity.
    #[serde(default)]
    pub provider_venue_id: Option<String>,
    #[serde(default)]
    pub provider_native_symbol: Option<String>,
    #[serde(default)]
    pub timing_config: AdaptiveTimingConfig,
    #[serde(default)]
    pub open_trade_timing: Option<OpenTradeTiming>,
    #[serde(default)]
    pub trade_heartbeat: Option<TradeHeartbeat>,
    pub open_trade: Option<serde_json::Value>,
    pub heartbeat_at_ms: i64,
    pub revision: u64,
}
impl Default for InstrumentWorkerState {
    fn default() -> Self {
        Self {
            schema_version: 6,
            engine: serde_json::json!({}),
            scanner: serde_json::json!({}),
            learned_weights: HashMap::new(),
            memory_half_life_ms: 0,
            patterns: HashMap::new(),
            thresholds: HashMap::new(),
            learning_state: serde_json::json!({"status":"warming_up"}),
            adaptive_mechanics: None,
            adaptive_timing: None,
            provider_activity_cursor: None,
            provider_activity_threshold: None,
            provider_activity_accumulator: 0.0,
            provider_venue_id: None,
            provider_native_symbol: None,
            timing_config: AdaptiveTimingConfig::default(),
            open_trade_timing: None,
            trade_heartbeat: None,
            open_trade: None,
            heartbeat_at_ms: 0,
            revision: 0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct ProviderActivityCursor {
    pub last_event_ts_ms: i64,
    pub recent_event_ids: VecDeque<String>,
}

const MAX_PROVIDER_EVENT_IDS: usize = 2_048;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProviderActivityResult {
    pub accepted: bool,
    pub bar_completed: bool,
    pub bar_sequence: u64,
    pub closed_at_ms: i64,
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
    MarketData { payload: serde_json::Value, at_ms: i64, reply: oneshot::Sender<bool> },
    Fill(WorkerFill),
    ConfigureTiming { unit: ActivityUnit, activity_threshold: Option<f64>, reply: oneshot::Sender<Result<(), String>> },
    ActivityBar { bar: ActivityBar, reply: oneshot::Sender<Result<(), String>> },
    ProviderActivityEvent { event: crate::MarketEvent, reply: oneshot::Sender<Result<ProviderActivityResult, String>> },
    #[cfg(test)]
    TimingPrediction { prediction: TimingPrediction, reply: oneshot::Sender<Result<(), String>> },
    MechanicsTimingDraft { draft: TimingPredictionDraft, reply: oneshot::Sender<Result<bool, String>> },
    TimingOutcome {
        prediction_id: String,
        outcome_bar: u64,
        realized_move_bps: f64,
        reply: oneshot::Sender<Result<TimingOutcome, String>>,
    },
    TimingEntryEligibility {
        pattern_key: String,
        model_version: String,
        edge_id: String,
        direction: i8,
        max_age_ms: i64,
        broker_price_stop_confirmed: bool,
        reply: oneshot::Sender<bool>,
    },
    TimingExitRequired { max_age_ms: i64, reply: oneshot::Sender<bool> },
    SetTradeHeartbeat { heartbeat: TradeHeartbeat, reply: oneshot::Sender<()> },
    SetOpenTradeTiming { trade: OpenTradeTiming, reply: oneshot::Sender<Result<(), String>> },
    ClearOpenTradeTiming { reply: oneshot::Sender<Result<(), String>> },
    TightenOpenTradeStop { proposed_stop: f64, reply: oneshot::Sender<bool> },
    SetAdaptiveMechanics {
        checkpoint: AdaptiveMechanicsWorkerCheckpoint,
        reply: oneshot::Sender<Result<(), String>>,
    },
    Snapshot(oneshot::Sender<WorkerSnapshot>),
    Stop(oneshot::Sender<()>),
}

struct WorkerHandle {
    tx: mpsc::Sender<WorkerCommand>,
    join: JoinHandle<()>,
    lease_owner: String,
    fencing_generation: i64,
}
struct AbortOnDrop(JoinHandle<()>);
impl Drop for AbortOnDrop {
    fn drop(&mut self) { self.0.abort(); }
}
#[derive(Clone)]
pub struct InstrumentWorkerSupervisor {
    workers: Arc<Mutex<HashMap<InstrumentWorkerKey, WorkerHandle>>>,
    cpu: Arc<Semaphore>,
    live_signals: broadcast::Sender<WorkerSignal>,
    max_active: usize,
    database: Option<Database>,
    outbox_indexes_ready: Arc<tokio::sync::OnceCell<()>>,
    runtime: Arc<Mutex<Option<crate::AppState>>>,
    lease_duration_ms: i64,
}
impl InstrumentWorkerSupervisor {
    pub fn new(max_active: Option<usize>, cpu_concurrency: Option<usize>) -> Self {
        let (live_signals, _) = broadcast::channel(256);
        Self {
            workers: Arc::new(Mutex::new(HashMap::new())),
            cpu: Arc::new(Semaphore::new(cpu_concurrency.unwrap_or(DEFAULT_CPU_CONCURRENCY).max(1))),
            live_signals,
            max_active: max_active.unwrap_or(DEFAULT_MAX_ACTIVE_INSTRUMENTS).max(1),
            database: None,
            outbox_indexes_ready: Arc::new(tokio::sync::OnceCell::new()),
            runtime: Arc::new(Mutex::new(None)),
            lease_duration_ms: 60_000,
        }
    }

    /// Construct a supervisor whose worker snapshots are durable in MongoDB.
    /// The collection stores compact model/scanner state only; market ticks are never written.
    pub fn new_with_database(database: Database) -> Self {
        let max_active = std::env::var("QOIN_INSTRUMENT_WORKER_MAX_ACTIVE")
            .ok().and_then(|value| value.parse::<usize>().ok())
            .unwrap_or(DEFAULT_MAX_ACTIVE_INSTRUMENTS).clamp(1, 2_048);
        let cpu_concurrency = std::env::var("QOIN_INSTRUMENT_WORKER_CPU_CONCURRENCY")
            .ok().and_then(|value| value.parse::<usize>().ok()).unwrap_or(DEFAULT_CPU_CONCURRENCY).clamp(1, 32);
        let mut supervisor = Self::new(Some(max_active), Some(cpu_concurrency));
        supervisor.database = Some(database);
        supervisor
    }

    /// Install a runtime copy with a detached empty supervisor to avoid an
    /// AppState/supervisor ownership cycle inside worker tasks.
    pub async fn set_runtime_state(&self, mut state: crate::AppState) {
        state.instrument_workers = Self::new(None, None);
        *self.runtime.lock().await = Some(state);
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
        key.validate()?;
        let mut workers = self.workers.lock().await;
        if workers.get(&key).is_some_and(|worker| !worker.join.is_finished()) {
            return Ok(false);
        }
        // A dead actor is evicted so the next scanner heartbeat can attempt
        // lease reacquisition. Its old fencing generation cannot write state.
        workers.remove(&key);
        if workers.len() >= self.max_active { return Err("active instrument worker limit reached"); }
        if restored.as_ref().is_some_and(|snapshot| snapshot.key != key) {
            return Err("snapshot identity does not match worker key");
        }
        let (lease_owner, fencing_generation) = if let Some(database) = self.database.as_ref() {
            acquire_worker_lease(database, &key, self.lease_duration_ms).await?
        } else { (format!("local:{}", std::process::id()), 0) };
        let persisted = if let Some(database) = self.database.as_ref() {
            match load_worker_state(database, &key, fencing_generation).await {
                Ok(state) => state,
                Err(error) => {
                    release_worker_lease(database, &key, &lease_owner, fencing_generation).await;
                    return Err(error);
                }
            }
        } else { None };
        let state = if self.database.is_some() {
            persisted.unwrap_or_default()
        } else {
            restored.map(|snapshot| snapshot.state).unwrap_or_default()
        };
        let (tx, rx) = mpsc::channel(64);
        let cpu = self.cpu.clone();
        let signals = self.live_signals.clone();
        let database = self.database.clone();
        let runtime = self.runtime.lock().await.clone();
        let task_key = key.clone();
        let task_lease_owner = lease_owner.clone();
        let task_fencing_generation = fencing_generation;
        let task_self_stop_tx = tx.clone();
        let join = tokio::spawn(async move {
            run_worker(task_key, state, rx, cpu, signals, database, runtime,
                task_self_stop_tx, task_lease_owner, task_fencing_generation, 60_000).await;
        });
        workers.insert(key, WorkerHandle { tx, join, lease_owner, fencing_generation });
        Ok(true)
    }

    pub async fn feed_market_data(
        &self, key: &InstrumentWorkerKey, payload: serde_json::Value, at_ms: i64,
    ) -> Result<(), &'static str> {
        let tx = {
            let workers = self.workers.lock().await;
            workers.get(key).ok_or("instrument worker is not running")?.tx.clone()
        };
        let (reply, result) = oneshot::channel();
        tx.send(WorkerCommand::MarketData { payload, at_ms, reply }).await
            .map_err(|_| "instrument worker channel is closed")?;
        match result.await {
            Ok(true) => {
                let _ = self.drain_pending_timing_drafts(key).await;
                Ok(())
            }
            Ok(false) => Err("instrument worker rejected stale, unowned, or invalid market data"),
            Err(_) => Err("instrument worker stopped before completing market data"),
        }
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

    pub async fn configure_timing(&self, key: &InstrumentWorkerKey, unit: ActivityUnit) -> Result<(), String> {
        self.configure_timing_with_threshold(key, unit, None).await
    }

    pub async fn configure_timing_with_threshold(
        &self, key: &InstrumentWorkerKey, unit: ActivityUnit, activity_threshold: Option<f64>,
    ) -> Result<(), String> {
        let workers = self.workers.lock().await;
        let worker = workers.get(key).ok_or("instrument worker is not running")?;
        let (tx, rx) = oneshot::channel();
        worker.tx.send(WorkerCommand::ConfigureTiming { unit, activity_threshold, reply: tx }).await
            .map_err(|_| "instrument worker channel is closed")?;
        rx.await.map_err(|_| "instrument worker timing configuration reply was lost")?
    }

    /// Accept only completed provider-derived activity bars. This method never
    /// creates bars from wall-clock intervals or polled quote counts.
    pub async fn feed_activity_bar(&self, key: &InstrumentWorkerKey, bar: ActivityBar) -> Result<(), String> {
        let workers = self.workers.lock().await;
        let worker = workers.get(key).ok_or("instrument worker is not running")?;
        let (tx, rx) = oneshot::channel();
        worker.tx.send(WorkerCommand::ActivityBar { bar, reply: tx }).await
            .map_err(|_| "instrument worker channel is closed")?;
        rx.await.map_err(|_| "instrument worker activity-bar reply was lost")?
    }

    /// Route one provider-native event into this exact worker. Forex price ticks
    /// become tick-count bars; non-Forex trade sizes become volume bars.
    pub async fn feed_provider_activity_event_with_result(
        &self, key: &InstrumentWorkerKey, event: crate::MarketEvent,
    ) -> Result<ProviderActivityResult, String> {
        let tx = {
            let workers = self.workers.lock().await;
            workers.get(key).ok_or("instrument worker is not running")?.tx.clone()
        };
        let (reply, rx) = oneshot::channel();
        tx.send(WorkerCommand::ProviderActivityEvent { event, reply }).await
            .map_err(|_| "instrument worker channel is closed")?;
        let outcome = rx.await.map_err(|_| "instrument worker provider-event reply was lost")??;
        if outcome.bar_completed {
            let _ = self.drain_pending_timing_drafts(key).await;
        }
        Ok(outcome)
    }

    pub async fn feed_provider_activity_event(
        &self, key: &InstrumentWorkerKey, event: crate::MarketEvent,
    ) -> Result<bool, String> {
        Ok(self.feed_provider_activity_event_with_result(key, event).await?.accepted)
    }

    /// Test-only direct injection; production timing predictions use the durable outbox.
    #[cfg(test)]
    pub async fn record_timing_prediction(
        &self, key: &InstrumentWorkerKey, prediction: TimingPrediction,
    ) -> Result<(), String> {
        let workers = self.workers.lock().await;
        let worker = workers.get(key).ok_or("instrument worker is not running")?;
        let (tx, rx) = oneshot::channel();
        worker.tx.send(WorkerCommand::TimingPrediction { prediction, reply: tx }).await
            .map_err(|_| "instrument worker channel is closed")?;
        rx.await.map_err(|_| "instrument worker prediction reply was lost")?
    }

    /// Attach an account-scoped Mechanics draft to the exact activity bar
    /// already observed by this worker. A timestamp mismatch is rejected.
    pub async fn record_mechanics_timing_draft(
        &self, key: &InstrumentWorkerKey, draft: TimingPredictionDraft,
    ) -> Result<bool, String> {
        if draft.schema_version != 4 {
            return Err("unsupported Mechanics timing draft schema".to_owned());
        }
        let workers = self.workers.lock().await;
        let Some(worker) = workers.get(key) else { return Ok(false); };
        let (tx, rx) = oneshot::channel();
        worker.tx.send(WorkerCommand::MechanicsTimingDraft { draft, reply: tx }).await
            .map_err(|_| "instrument worker channel is closed")?;
        rx.await.map_err(|_| "instrument worker Mechanics timing reply was lost")?
    }

    /// Persist a Mechanics prediction before delivery. The key includes the
    /// full worker identity plus model, edge generation, schema and decision ID.
    pub async fn persist_timing_prediction_draft(
        &self,
        key: &InstrumentWorkerKey,
        draft: crate::adaptive_timing::TimingPredictionDraft,
    ) -> Result<bool, String> {
        if draft.schema_version != 4 {
            return Err("unsupported Mechanics timing draft schema".to_owned());
        }
        let database = self.database.as_ref()
            .ok_or_else(|| "MongoDB is required for durable timing drafts".to_owned())?;
        let collection = database.collection::<Document>("adaptive_timing_prediction_outbox");
        let scope = format!(
            "{}:{}|{}:{}|{}:{}|{}:{}",
            key.owner.len(), key.owner, key.broker.len(), key.broker,
            key.account.len(), key.account, key.instrument.len(), key.instrument,
        );
        let outbox_id = format!(
            "{}:{}|{}:{}|{}:{}",
            draft.schema_version, scope,
            draft.model_version.len(), draft.model_version,
            draft.edge_id.len(), draft.edge_id,
        ) + &format!("|{}:{}", draft.prediction_id.len(), draft.prediction_id);
        self.outbox_indexes_ready.get_or_try_init(|| async {
            let owner_scope_index = mongodb::IndexModel::builder()
                .keys(doc! {
                    "owner_uid": 1_i32, "broker_id": 1_i32, "account_id": 1_i32,
                    "instrument_id": 1_i32, "status": 1_i32, "created_at_ms": 1_i32,
                })
                .options(mongodb::options::IndexOptions::builder()
                    .name(Some("adaptive_timing_outbox_owner_scope".to_owned())).build())
                .build();
            collection.create_index(owner_scope_index, None).await
                .map_err(|error| format!("timing outbox scope index unavailable: {error}"))?;
            let resolved_ttl_index = mongodb::IndexModel::builder()
                .keys(doc! { "resolved_at": 1_i32 })
                .options(mongodb::options::IndexOptions::builder()
                    .name(Some("adaptive_timing_outbox_resolved_ttl".to_owned()))
                    .expire_after(Some(std::time::Duration::from_secs(30 * 24 * 60 * 60)))
                    .build())
                .build();
            collection.create_index(resolved_ttl_index, None).await
                .map_err(|error| format!("timing outbox TTL index unavailable: {error}"))?;
            Ok::<(), String>(())
        }).await.map_err(|error| error.clone())?;
        let draft_document = mongodb::bson::to_document(&draft)
            .map_err(|error| format!("timing draft serialization failed: {error}"))?;
        collection.update_one(
            doc! {
                "_id": &outbox_id,
                "owner_uid": &key.owner,
                "broker_id": &key.broker,
                "account_id": &key.account,
                "instrument_id": &key.instrument,
            },
            doc! { "$setOnInsert": {
                "owner_uid": &key.owner,
                "broker_id": &key.broker,
                "account_id": &key.account,
                "instrument_id": &key.instrument,
                "schema_version": draft.schema_version as i64,
                "model_version": &draft.model_version,
                "edge_id": &draft.edge_id,
                "status": "pending",
                "draft": draft_document,
                "created_at_ms": draft.decision_ts_ms,
                "attempts": 0_i32,
            }},
            Some(mongodb::options::UpdateOptions::builder().upsert(true).build()),
        ).await.map_err(|error| format!("timing outbox persistence failed: {error}"))?;
        self.drain_pending_timing_drafts(key).await?;
        let delivered = collection.find_one(
            doc! { "_id": &outbox_id, "status": "delivered" }, None,
        ).await.map_err(|error| format!("timing outbox acknowledgement read failed: {error}"))?;
        Ok(delivered.is_some())
    }

    /// Deliver durable Mechanics timing drafts only when their original
    /// decision timestamp still equals the owning worker's current activity bar.
    /// Future drafts remain pending; stale drafts are rejected without retiming.
    pub async fn drain_pending_timing_drafts(
        &self, key: &InstrumentWorkerKey,
    ) -> Result<usize, String> {
        let Some(database) = self.database.as_ref() else { return Ok(0); };
        let collection = database.collection::<Document>("adaptive_timing_prediction_outbox");
        // This outbox carries predictions from the funded-account Mechanics
        // learner. Poke has a separate owner/session learner and must never
        // consume or replay a Live timing draft under its virtual account key.
        if key.account.starts_with("poke:") {
            let now_ms = chrono::Utc::now().timestamp_millis();
            collection.update_many(
                doc! { "owner_uid": &key.owner, "broker_id": &key.broker,
                    "account_id": &key.account, "instrument_id": &key.instrument,
                    "status": "pending" },
                doc! { "$set": {
                    "status": "rejected",
                    "last_error_code": "live_timing_outbox_forbidden_for_poke_scope",
                    "resolved_at": mongodb::bson::DateTime::from_millis(now_ms),
                    "resolved_at_ms": now_ms
                } },
                None,
            ).await.map_err(|error| format!("Poke timing-outbox isolation failed: {error}"))?;
            return Ok(0);
        }
        let mut cursor = collection.find(
            doc! { "owner_uid": &key.owner, "broker_id": &key.broker,
                "account_id": &key.account, "instrument_id": &key.instrument,
                "status": "pending" },
            Some(mongodb::options::FindOptions::builder()
                .sort(doc! { "created_at_ms": 1 }).limit(100).build()),
        ).await.map_err(|error| error.to_string())?;
        let mut delivered = 0_usize;
        while let Some(document) = cursor.try_next().await.map_err(|error| error.to_string())? {
            let outbox_id = document.get_str("_id").unwrap_or_default().to_owned();
            let draft_document = match document.get_document("draft") {
                Ok(value) => value.clone(),
                Err(_) => {
                    let _ = collection.update_one(
                        doc! { "_id": &outbox_id, "status": "pending" },
                        doc! { "$set": { "status": "rejected", "last_error_code": "missing_draft_document",
                            "resolved_at": mongodb::bson::DateTime::from_millis(chrono::Utc::now().timestamp_millis()),
                            "resolved_at_ms": chrono::Utc::now().timestamp_millis() } },
                        None,
                    ).await;
                    continue;
                }
            };
            let draft: TimingPredictionDraft = match mongodb::bson::from_document(draft_document) {
                Ok(value) => value,
                Err(_) => {
                    let _ = collection.update_one(
                        doc! { "_id": &outbox_id, "status": "pending" },
                        doc! { "$set": { "status": "rejected", "last_error_code": "invalid_draft_document",
                            "resolved_at": mongodb::bson::DateTime::from_millis(chrono::Utc::now().timestamp_millis()),
                            "resolved_at_ms": chrono::Utc::now().timestamp_millis() } },
                        None,
                    ).await;
                    continue;
                }
            };
            if document.get_i64("schema_version").ok()
                != Some(i64::from(draft.schema_version))
            {
                let _ = collection.update_one(
                    doc! { "_id": &outbox_id, "status": "pending" },
                    doc! { "$set": { "status": "rejected",
                        "last_error_code": "outbox_schema_version_mismatch",
                        "resolved_at": mongodb::bson::DateTime::from_millis(chrono::Utc::now().timestamp_millis()),
                        "resolved_at_ms": chrono::Utc::now().timestamp_millis() } },
                    None,
                ).await;
                continue;
            }
            let snapshot = match self.snapshot(key).await {
                Ok(value) => value,
                Err(_) => break,
            };
            let Some(timing) = snapshot.state.adaptive_timing.as_ref() else { break; };
            if timing.pending_predictions.iter().any(|item| item.prediction_id == draft.prediction_id)
                || timing.outcomes.iter().any(|item| item.prediction_id == draft.prediction_id)
            {
                let _ = collection.update_one(
                    doc! { "_id": &outbox_id, "status": "pending" },
                    doc! { "$set": { "status": "delivered",
                        "resolved_at": mongodb::bson::DateTime::from_millis(chrono::Utc::now().timestamp_millis()),
                            "resolved_at_ms": chrono::Utc::now().timestamp_millis(),
                        "delivery_recovered_idempotently": true } },
                    None,
                ).await;
                delivered = delivered.saturating_add(1);
                continue;
            }
            if timing.last_bar_closed_at_ms < draft.decision_ts_ms {
                break;
            }
            if timing.last_bar_closed_at_ms > draft.decision_ts_ms {
                let _ = collection.update_one(
                    doc! { "_id": &outbox_id, "status": "pending" },
                    doc! { "$set": { "status": "rejected_stale",
                        "last_error_code": "decision_bar_timestamp_mismatch",
                        "resolved_at": mongodb::bson::DateTime::from_millis(chrono::Utc::now().timestamp_millis()),
                            "resolved_at_ms": chrono::Utc::now().timestamp_millis() } },
                    None,
                ).await;
                continue;
            }
            match self.record_mechanics_timing_draft(key, draft).await {
                Ok(true) => {
                    let result = collection.update_one(
                        doc! { "_id": &outbox_id, "status": "pending" },
                        doc! { "$set": { "status": "delivered",
                            "resolved_at": mongodb::bson::DateTime::from_millis(chrono::Utc::now().timestamp_millis()),
                            "resolved_at_ms": chrono::Utc::now().timestamp_millis() } },
                        None,
                    ).await.map_err(|error| error.to_string())?;
                    if result.modified_count == 1 { delivered = delivered.saturating_add(1); }
                }
                Ok(false) => break,
                Err(error) if error.contains("timestamp") || error.contains("current activity bar") => {
                    let _ = collection.update_one(
                        doc! { "_id": &outbox_id, "status": "pending" },
                        doc! { "$set": { "status": "rejected_stale",
                            "last_error_code": "worker_rejected_decision_bar",
                            "resolved_at": mongodb::bson::DateTime::from_millis(chrono::Utc::now().timestamp_millis()),
                            "resolved_at_ms": chrono::Utc::now().timestamp_millis() } },
                        None,
                    ).await;
                }
                Err(error) if !error.contains("channel") && !error.contains("reply")
                    && !error.contains("not initialized") => {
                    let _ = collection.update_one(
                        doc! { "_id": &outbox_id, "status": "pending" },
                        doc! { "$set": { "status": "rejected",
                            "last_error_code": "worker_rejected_invalid_prediction",
                            "resolved_at": mongodb::bson::DateTime::from_millis(chrono::Utc::now().timestamp_millis()),
                            "resolved_at_ms": chrono::Utc::now().timestamp_millis() } },
                        None,
                    ).await;
                }
                Err(_) => break,
            }
        }
        Ok(delivered)
    }

    pub async fn score_timing_outcome(
        &self, key: &InstrumentWorkerKey, prediction_id: String,
        outcome_bar: u64, realized_move_bps: f64,
    ) -> Result<TimingOutcome, String> {
        let workers = self.workers.lock().await;
        let worker = workers.get(key).ok_or("instrument worker is not running")?;
        let (tx, rx) = oneshot::channel();
        worker.tx.send(WorkerCommand::TimingOutcome {
            prediction_id, outcome_bar, realized_move_bps, reply: tx,
        }).await.map_err(|_| "instrument worker channel is closed")?;
        rx.await.map_err(|_| "instrument worker outcome reply was lost")?
    }

    pub async fn timing_entry_eligible(
        &self, key: &InstrumentWorkerKey, pattern_key: String, model_version: String,
        edge_id: String, direction: i8, max_age_ms: i64,
        broker_price_stop_confirmed: bool,
    ) -> Result<bool, String> {
        let workers = self.workers.lock().await;
        let worker = workers.get(key).ok_or("instrument worker is not running")?;
        let (tx, rx) = oneshot::channel();
        worker.tx.send(WorkerCommand::TimingEntryEligibility {
            pattern_key, model_version, edge_id, direction, max_age_ms,
            broker_price_stop_confirmed, reply: tx,
        }).await.map_err(|_| "instrument worker channel is closed")?;
        rx.await.map_err(|_| "instrument worker eligibility reply was lost".to_owned())
    }

    /// Evaluate the persisted opening edge using only this worker's matured
    /// outcomes. Callers cannot inject scores, edge IDs or invalidation flags.
    /// A missing worker remains an error so the coordinator can use its durable
    /// position-close recovery path instead of trusting stale in-memory state.
    pub async fn timing_exit_required(
        &self, key: &InstrumentWorkerKey, max_age_ms: i64,
    ) -> Result<bool, String> {
        let workers = self.workers.lock().await;
        let worker = workers.get(key).ok_or("instrument worker is not running")?;
        let (tx, rx) = oneshot::channel();
        worker.tx.send(WorkerCommand::TimingExitRequired { max_age_ms, reply: tx }).await
            .map_err(|_| "instrument worker channel is closed")?;
        rx.await.map_err(|_| "instrument worker exit reply was lost".to_owned())
    }

    /// Evaluate an open position from its durable worker checkpoint without
    /// acquiring or depending on the instrument-worker lease. This is the
    /// risk-reduction fallback used when an actor is unavailable or fenced.
    /// Missing/corrupt timing state fails closed for an already-associated trade.
    pub async fn timing_exit_required_from_checkpoint(
        &self,
        key: &InstrumentWorkerKey,
        max_age_ms: i64,
    ) -> Result<bool, String> {
        if max_age_ms <= 0 {
            return Err("durable timing exit maximum age must be positive".into());
        }
        let database = self.database.as_ref()
            .ok_or_else(|| "durable timing exit checkpoint database is unavailable".to_owned())?;
        let document = database.collection::<Document>("instrument_worker_checkpoints")
            .find_one(worker_checkpoint_filter(key), None).await
            .map_err(|error| format!("durable timing checkpoint lookup failed: {error}"))?;
        let Some(document) = document else {
            return Ok(true);
        };
        let state_document = document.get_document("state")
            .map_err(|_| "durable timing checkpoint state is missing".to_owned())?.clone();
        let state: InstrumentWorkerState = mongodb::bson::from_document(state_document)
            .map_err(|_| "durable timing checkpoint state is corrupt".to_owned())?;
        if state.open_trade.is_none() {
            return Ok(true);
        }
        let Some(trade) = state.open_trade_timing.as_ref() else {
            return Ok(true);
        };
        let Some(timing) = state.adaptive_timing.as_ref() else {
            return Ok(true);
        };
        let now_ms = chrono::Utc::now().timestamp_millis();
        if state.heartbeat_at_ms <= 0
            || state.heartbeat_at_ms > now_ms
            || now_ms.saturating_sub(state.heartbeat_at_ms) > max_age_ms
        {
            return Ok(true);
        }
        Ok(timing.should_exit_for_pattern(
            &trade.opening_pattern_key,
            &trade.opening_model_version,
            &trade.opening_edge_id,
            trade.direction,
            now_ms,
            max_age_ms,
            &state.timing_config,
        ))
    }

    pub async fn update_trade_heartbeat(
        &self, key: &InstrumentWorkerKey, heartbeat: TradeHeartbeat,
    ) -> Result<(), String> {
        let workers = self.workers.lock().await;
        let worker = workers.get(key).ok_or("instrument worker is not running")?;
        let (tx, rx) = oneshot::channel();
        worker.tx.send(WorkerCommand::SetTradeHeartbeat { heartbeat, reply: tx }).await
            .map_err(|_| "instrument worker channel is closed")?;
        rx.await.map_err(|_| "instrument worker heartbeat reply was lost".to_owned())
    }

    /// Install the model and protective-stop snapshot only after a confirmed
    /// broker fill has been reconciled by the Live coordinator.
    pub async fn set_open_trade_timing(
        &self, key: &InstrumentWorkerKey, trade: OpenTradeTiming,
    ) -> Result<(), String> {
        let workers = self.workers.lock().await;
        let worker = workers.get(key).ok_or("instrument worker is not running")?;
        let (tx, rx) = oneshot::channel();
        worker.tx.send(WorkerCommand::SetOpenTradeTiming { trade, reply: tx }).await
            .map_err(|_| "instrument worker channel is closed")?;
        rx.await.map_err(|_| "instrument worker trade update reply was lost")?
    }

    /// Clear an opening timing association only after a fresh provider
    /// inventory confirms that the exact position no longer exists.
    pub async fn clear_open_trade_timing(
        &self, key: &InstrumentWorkerKey,
    ) -> Result<(), String> {
        let workers = self.workers.lock().await;
        let worker = workers.get(key).ok_or("instrument worker is not running")?;
        let (tx, rx) = oneshot::channel();
        worker.tx.send(WorkerCommand::ClearOpenTradeTiming { reply: tx }).await
            .map_err(|_| "instrument worker channel is closed")?;
        rx.await.map_err(|_| "instrument worker timing clear reply was lost")?
    }

    pub async fn tighten_open_trade_stop(
        &self, key: &InstrumentWorkerKey, proposed_stop: f64,
    ) -> Result<bool, String> {
        let workers = self.workers.lock().await;
        let worker = workers.get(key).ok_or("instrument worker is not running")?;
        let (tx, rx) = oneshot::channel();
        worker.tx.send(WorkerCommand::TightenOpenTradeStop { proposed_stop, reply: tx }).await
            .map_err(|_| "instrument worker channel is closed")?;
        rx.await.map_err(|_| "instrument worker stop update reply was lost".to_owned())
    }

    /// Persist a validated Adaptive Mechanics checkpoint inside this exact
    /// owner/broker/account/instrument worker. No shared learner fallback exists.
    pub async fn set_adaptive_mechanics_checkpoint(
        &self,
        key: &InstrumentWorkerKey,
        checkpoint: AdaptiveMechanicsWorkerCheckpoint,
    ) -> Result<(), String> {
        checkpoint.validate_for_worker(key)?;
        if !self.owns_worker_lease(key).await {
            return Err("Adaptive Mechanics worker lease is not owned".into());
        }
        let tx = {
            let workers = self.workers.lock().await;
            workers.get(key).ok_or_else(|| "instrument worker is not running".to_owned())?.tx.clone()
        };
        let (reply, rx) = oneshot::channel();
        tx.send(WorkerCommand::SetAdaptiveMechanics { checkpoint, reply }).await
            .map_err(|_| "instrument worker channel is closed".to_owned())?;
        rx.await.map_err(|_| "Adaptive Mechanics checkpoint reply was lost".to_owned())?
    }

    pub async fn snapshot(&self, key: &InstrumentWorkerKey) -> Result<WorkerSnapshot, &'static str> {
        let workers = self.workers.lock().await;
        let worker = workers.get(key).ok_or("instrument worker is not running")?;
        let (tx, rx) = oneshot::channel();
        worker.tx.send(WorkerCommand::Snapshot(tx)).await.map_err(|_| "worker stopped")?;
        rx.await.map_err(|_| "worker snapshot unavailable")
    }

    /// Evaluate the current account worker's own validated timing evidence.
    /// The caller cannot inject a score, expected move or cost estimate.
    pub async fn timing_entry_eligible_for_pattern(
        &self,
        key: &InstrumentWorkerKey,
        pattern_key: &str,
        model_version: &str,
        edge_id: &str,
        direction: i8,
        max_age_ms: i64,
        broker_price_stop_confirmed: bool,
    ) -> Result<bool, String> {
        // A local actor snapshot is not sufficient authority on a multi-replica
        // deployment: verify its current MongoDB fencing lease before allowing
        // any new exposure. The freshness clock is generated by this server.
        if !self.owns_worker_lease(key).await {
            return Ok(false);
        }
        let snapshot = self.snapshot(key).await.map_err(str::to_owned)?;
        let timing = snapshot.state.adaptive_timing
            .ok_or_else(|| "instrument worker timing state is not initialized".to_owned())?;
        let now_ms = chrono::Utc::now().timestamp_millis();
        Ok(timing.entry_eligible_for_pattern(
            pattern_key, model_version, edge_id, direction, now_ms, max_age_ms, broker_price_stop_confirmed,
            &snapshot.state.timing_config,
        ))
    }

    /// Start a durable owner/session/instrument-scoped Poke actor. The account
    /// namespace is virtual and cannot alias a funded broker account.
    async fn poke_session_is_active(&self, key: &InstrumentWorkerKey) -> Result<bool, String> {
        let Some(database) = self.database.as_ref() else { return Ok(true); };
        poke_session_authority_is_active(database, key).await
    }

    pub async fn ensure_poke_worker(
        &self, key: InstrumentWorkerKey, unit: ActivityUnit, activity_threshold: Option<f64>,
    ) -> Result<bool, String> {
        if !key.account.starts_with("poke:") {
            return Err("Poke worker requires a namespaced virtual account identity".to_owned());
        }
        if !self.poke_session_is_active(&key).await? { return Ok(false); }
        let started = match self.start_worker(key.clone(), None).await {
            Ok(false) if !self.owns_worker_lease(&key).await => {
                let _ = self.stop_worker(&key).await;
                self.start_worker(key.clone(), None).await.map_err(str::to_owned)?
            }
            Ok(value) => value,
            Err("another process currently owns this instrument worker lease") => {
                let Some(database) = self.database.as_ref() else {
                    return Err("worker lease is unexpectedly contended without MongoDB".to_owned());
                };
                let now_ms = chrono::Utc::now().timestamp_millis();
                let lease = database.collection::<Document>("instrument_worker_leases")
                    .find_one(worker_checkpoint_filter(&key), None).await
                    .map_err(|error| format!("Poke worker lease lookup failed: {error}"))?;
                if let Some(lease) = lease {
                    let expires = lease.get_i64("lease_expires_at_ms").unwrap_or_default();
                    let heartbeat = lease.get_i64("heartbeat_at_ms").unwrap_or_default();
                    if expires > now_ms && heartbeat >= now_ms.saturating_sub(self.lease_duration_ms / 2) {
                        return Ok(false);
                    }
                    if expires > now_ms {
                        // Do not block Poke start/recovery on another replica's
                        // lease expiry. The owner-scoped reconciler retries after
                        // expiry and starts this worker without delaying the API.
                        return Ok(false);
                    }
                }
                if !self.poke_session_is_active(&key).await? { return Ok(false); }
                self.start_worker(key.clone(), None).await.map_err(str::to_owned)?
            }
            Err(error) => return Err(error.to_owned()),
        };
        if let Err(error) = self.configure_timing_with_threshold(&key, unit, activity_threshold).await {
            let _ = self.stop_worker(&key).await;
            return Err(error);
        }
        Ok(started)
    }

    pub async fn feed_poke_provider_event(
        &self, key: &InstrumentWorkerKey, event: crate::MarketEvent,
    ) -> Result<ProviderActivityResult, String> {
        if !key.account.starts_with("poke:") {
            return Err("Poke provider event requires a virtual account identity".to_owned());
        }
        if !self.owns_worker_lease(key).await {
            return Err("Poke provider event rejected because this replica does not own the current worker lease".to_owned());
        }
        self.feed_provider_activity_event_with_result(key, event).await
    }

    pub async fn stop_poke_session_workers(
        &self, owner: &str, cycle_id: &str,
    ) -> Result<usize, String> {
        let account = format!("poke:{cycle_id}");
        if let Some(database) = self.database.as_ref() {
            let now_ms = chrono::Utc::now().timestamp_millis();
            database.collection::<Document>("instrument_worker_leases").update_many(
                doc! {"owner_uid": owner, "account_id": &account},
                doc! {"$set": {"session_active": false, "lease_owner": mongodb::bson::Bson::Null,
                    "lease_expires_at_ms": 0_i64, "heartbeat_at_ms": now_ms,
                    "stop_requested_at_ms": now_ms}}, None,
            ).await.map_err(|error| format!("Poke worker stop fencing failed: {error}"))?;
        }
        let keys = self.active_keys().await.into_iter()
            .filter(|key| key.owner == owner && key.account == account)
            .collect::<Vec<_>>();
        let mut stopped = 0usize;
        for key in keys {
            if self.stop_worker(&key).await.map_err(str::to_owned)? {
                stopped = stopped.saturating_add(1);
            }
        }
        Ok(stopped)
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

    pub async fn owns_worker_lease(&self, key: &InstrumentWorkerKey) -> bool {
        if key.account.starts_with("poke:")
            && !self.poke_session_is_active(key).await.unwrap_or(false)
        {
            return false;
        }
        let identity = {
            let workers = self.workers.lock().await;
            let Some(worker) = workers.get(key) else { return false; };
            if worker.join.is_finished() { return false; }
            (worker.lease_owner.clone(), worker.fencing_generation)
        };
        let Some(database) = self.database.as_ref() else { return true; };
        let now_ms = chrono::Utc::now().timestamp_millis();
        database.collection::<Document>("instrument_worker_leases").find_one(
            doc! { "owner_uid": &key.owner, "broker_id": &key.broker,
                "account_id": &key.account, "instrument_id": &key.instrument,
                "lease_owner": &identity.0, "fencing_generation": identity.1,
                "lease_expires_at_ms": {"$gt": now_ms},
                "session_active": {"$ne": false},
                "session_paused": {"$ne": true} }, None,
        ).await.ok().flatten().is_some()
    }
}


/// Exact identity filter: a worker for one owner/account/instrument can never
/// restore or overwrite another worker's learned state.
fn worker_checkpoint_filter(key: &InstrumentWorkerKey) -> Document {
    doc! {
        "owner_uid": &key.owner,
        "broker_id": &key.broker,
        "account_id": &key.account,
        "instrument_id": &key.instrument
    }
}

async fn acquire_worker_lease(
    database: &Database,
    key: &InstrumentWorkerKey,
    lease_duration_ms: i64,
) -> Result<(String, i64), &'static str> {
    use rand::RngCore;
    let mut nonce = [0_u8; 16];
    rand::rngs::OsRng.fill_bytes(&mut nonce);
    let lease_owner = format!("{}:{}", std::process::id(), hex::encode(nonce));
    let now_ms = chrono::Utc::now().timestamp_millis();
    let collection = database.collection::<Document>("instrument_worker_leases");
    collection.create_index(mongodb::IndexModel::builder()
        .keys(doc! {"owner_uid":1,"broker_id":1,"account_id":1,"instrument_id":1})
        .options(IndexOptions::builder().unique(true)
            .name(Some("uq_instrument_worker_lease".to_owned())).build()).build(), None)
        .await.map_err(|_| "worker lease index initialization failed")?;
    let mut filter = worker_checkpoint_filter(key);
    filter.insert("$or", vec![
        doc! {"lease_expires_at_ms": {"$lte": now_ms}},
        doc! {"lease_expires_at_ms": {"$exists": false}},
    ]);
    let update = doc! {"$set": {"lease_owner": &lease_owner,
        "heartbeat_at_ms": now_ms,
        "lease_expires_at_ms": now_ms.saturating_add(lease_duration_ms),
        "session_active": true, "session_paused": false},
        "$inc": {"fencing_generation": 1_i64},
        "$setOnInsert": {"owner_uid": &key.owner,"broker_id": &key.broker,
            "account_id": &key.account,"instrument_id": &key.instrument}};
    let result = collection.find_one_and_update(filter, update,
        FindOneAndUpdateOptions::builder().upsert(true)
            .return_document(ReturnDocument::After).build()).await;
    let document = match result {
        Ok(Some(document)) => document,
        Ok(None) => return Err("worker lease acquisition returned no lease"),
        Err(error) if error.to_string().contains("E11000") || error.to_string().contains("duplicate key") =>
            return Err("another process currently owns this instrument worker lease"),
        Err(_) => return Err("worker lease acquisition failed"),
    };
    let generation = document.get_i64("fencing_generation")
        .map_err(|_| "worker lease fencing generation is missing")?;
    if generation <= 0 { return Err("worker lease fencing generation is invalid"); }
    Ok((lease_owner, generation))
}

fn migrate_worker_state_schema(mut state: InstrumentWorkerState) -> Result<InstrumentWorkerState, &'static str> {
    match state.schema_version {
        1 | 2 | 3 | 4 => {
            // Versions 1-4 predate verified-cost gating for timing edge validation.
            // Reset timing evidence so provisional spread-only samples cannot authorize entries.
            if let Some(timing) = state.adaptive_timing.as_mut() {
                timing.reset_learning_state();
            }
            state.provider_activity_threshold = None;
            state.provider_activity_accumulator = 0.0;
            state.adaptive_mechanics = None;
            state.schema_version = 6;
        }
        5 => {
            // The worker-local Adaptive Mechanics slot is new in v6. It starts
            // empty and is never seeded from another worker's shared learner.
            state.adaptive_mechanics = None;
            state.schema_version = 6;
        }
        6 => {}
        _ => return Err("worker checkpoint schema version is unsupported"),
    }
    Ok(state)
}

async fn load_worker_state(
    database: &Database,
    key: &InstrumentWorkerKey,
    current_fencing_generation: i64,
) -> Result<Option<InstrumentWorkerState>, &'static str> {
    let collection = database.collection::<Document>("instrument_worker_checkpoints");
    collection.create_index(
        mongodb::IndexModel::builder()
            .keys(doc! {"owner_uid": 1, "broker_id": 1, "account_id": 1, "instrument_id": 1})
            .options(IndexOptions::builder().unique(true)
                .name(Some("uq_instrument_worker_checkpoint".to_owned())).build())
            .build(),
        None,
    ).await.map_err(|_| "worker checkpoint index initialization failed")?;
    let Some(document) = collection.find_one(worker_checkpoint_filter(key), None).await
        .map_err(|_| "worker checkpoint read failed")? else {
        return Ok(None);
    };
    let state_document = document.get_document("state")
        .map_err(|_| "worker checkpoint state is missing")?.clone();
    let state: InstrumentWorkerState = mongodb::bson::from_document(state_document)
        .map_err(|_| "worker checkpoint state is invalid")?;
    let top_schema_version = document.get_i64("schema_version")
        .map_err(|_| "worker checkpoint schema version is missing")?;
    if top_schema_version != i64::from(state.schema_version) {
        return Err("worker checkpoint schema versions do not match");
    }
    let top_revision = document.get_i64("revision")
        .map_err(|_| "worker checkpoint revision is missing")?;
    if top_revision < 0 || i64::try_from(state.revision).unwrap_or(i64::MAX) != top_revision {
        return Err("worker checkpoint revision is corrupt or mismatched");
    }
    let stored_fencing_generation = match document.get_i64("fencing_generation") {
        Ok(value) => value,
        Err(_) if state.schema_version == 1 && !document.contains_key("fencing_generation") => 0,
        Err(_) => return Err("worker checkpoint fencing generation is missing or invalid"),
    };
    if stored_fencing_generation < 0
        || stored_fencing_generation > current_fencing_generation
        || (state.schema_version >= 2 && stored_fencing_generation == 0)
    {
        return Err("worker checkpoint fencing generation is stale or invalid");
    }
    Ok(Some(migrate_worker_state_schema(state)?))
}

async fn release_worker_lease(
    database: &Database,
    key: &InstrumentWorkerKey,
    lease_owner: &str,
    fencing_generation: i64,
) {
    let now_ms = chrono::Utc::now().timestamp_millis();
    let _ = database.collection::<Document>("instrument_worker_leases").update_one(
        doc! {"owner_uid": &key.owner, "broker_id": &key.broker,
            "account_id": &key.account, "instrument_id": &key.instrument,
            "lease_owner": lease_owner, "fencing_generation": fencing_generation},
        doc! {"$set": {"lease_owner": mongodb::bson::Bson::Null,
            "lease_expires_at_ms": 0_i64, "heartbeat_at_ms": now_ms,
            "session_active": false}},
        None,
    ).await;
}

async fn persist_worker_state(
    database: &Database,
    key: &InstrumentWorkerKey,
    state: &InstrumentWorkerState,
    lease_owner: &str,
    fencing_generation: i64,
    lease_duration_ms: i64,
) -> Result<(), String> {
    if state.schema_version != 6 {
        return Err("unsupported worker checkpoint schema".to_owned());
    }
    // The actor may have passed its command-boundary check just before a
    // concurrent pause/stop. Re-read the owner-scoped durable authority at the
    // persistence boundary as well; stale Poke state must never be checkpointed.
    if key.account.starts_with("poke:")
        && !poke_session_authority_is_active(database, key).await? {
        return Err("Poke session authority was revoked before worker checkpoint".to_owned());
    }
    if state.learned_weights.values().any(|weight| !weight.is_finite())
        || state.thresholds.values().any(|threshold| !threshold.is_finite()) {
        return Err("worker checkpoint contains non-finite learned values".to_owned());
    }
    let state_document = mongodb::bson::to_document(state).map_err(|error| error.to_string())?;
    let now_ms = chrono::Utc::now().timestamp_millis();
    let lease_filter = doc! {"owner_uid": &key.owner, "broker_id": &key.broker,
        "account_id": &key.account, "instrument_id": &key.instrument,
        "lease_owner": lease_owner, "fencing_generation": fencing_generation,
        "lease_expires_at_ms": {"$gt": now_ms},
        "session_active": {"$ne": false}, "session_paused": {"$ne": true}};
    let renewed = database.collection::<Document>("instrument_worker_leases").update_one(
        lease_filter, doc! {"$set": {"heartbeat_at_ms": now_ms,
            "lease_expires_at_ms": now_ms.saturating_add(lease_duration_ms)}}, None,
    ).await.map_err(|error| format!("worker lease renewal failed: {error}"))?;
    if renewed.matched_count != 1 {
        return Err("worker lease was lost or fenced by a newer generation".to_owned());
    }
    let checkpoint_filter = doc! {"owner_uid": &key.owner, "broker_id": &key.broker,
        "account_id": &key.account, "instrument_id": &key.instrument,
        "$or": [{"revision": {"$lt": i64::try_from(state.revision).unwrap_or(i64::MAX)}},
                 {"revision": {"$exists": false}}],
        "$and": [{"$or": [{"fencing_generation": {"$lte": fencing_generation}},
                            {"fencing_generation": {"$exists": false}}]}]};
    let write = database.collection::<Document>("instrument_worker_checkpoints").update_one(
        checkpoint_filter,
        doc! {"$set": {
            "owner_uid": &key.owner, "broker_id": &key.broker,
            "account_id": &key.account, "instrument_id": &key.instrument,
            "schema_version": state.schema_version as i64,
            "revision": i64::try_from(state.revision).unwrap_or(i64::MAX),
            "fencing_generation": fencing_generation,
            "lease_owner": lease_owner, "state": state_document,
            "updated_at_ms": now_ms
        }},
        Some(mongodb::options::UpdateOptions::builder().upsert(true).build()),
    ).await;
    match write {
        Ok(result) if result.matched_count == 1 || result.upserted_id.is_some() => Ok(()),
        Ok(_) => Err("worker checkpoint revision was superseded".to_owned()),
        Err(error) if error.to_string().contains("E11000") || error.to_string().contains("duplicate key") =>
            Err("stale worker checkpoint rejected by revision/fencing guard".to_owned()),
        Err(error) => Err(format!("MongoDB worker checkpoint write failed: {error}")),
    }
}


/// Copy the canonical engine's learned directional weights into this exact
/// worker checkpoint. The engine remains authoritative; missing or malformed
/// evidence never becomes a zero-filled model.
async fn refresh_worker_model_weights(
    runtime: &crate::AppState,
    key: &InstrumentWorkerKey,
    spec: &crate::broker_contract::InstrumentSpec,
    state: &mut InstrumentWorkerState,
) {
    // Read only the canonical adaptive Mechanics session for this exact
    // owner/provider/account/instrument. Never fall back to a shared instrument
    // learner or to a different account's legacy checkpoint.
    let collection = runtime.database.collection::<Document>("adaptive_mechanics_account_sessions");
    let stored = match collection.find_one(
        doc! {
            "owner_uid": &key.owner,
            "broker_id": &key.broker,
            "account_id": &key.account,
            "instrument_id": &spec.instrument_id,
            "venue_id": &spec.venue_id,
        },
        Some(mongodb::options::FindOneOptions::builder()
            .sort(doc! {"updated_at_ms": -1_i32}).build()),
    ).await {
        Ok(Some(document)) => document,
        Ok(None) => return,
        Err(error) => {
            tracing::warn!(owner=%key.owner, broker=%key.broker, account=%key.account,
                instrument=%spec.instrument_id, error=%error,
                "worker could not read its account-scoped canonical adaptive learner; retaining last checkpoint");
            return;
        }
    };
    let learner_document = match stored.get_document("relationship_state") {
        Ok(document) => document.clone(),
        Err(_) => return,
    };
    let learner = match mongodb::bson::from_document::<crate::adaptive_mechanics::AdaptiveRelationshipState>(
        learner_document,
    ) {
        Ok(learner) => learner,
        Err(error) => {
            tracing::warn!(instrument=%spec.instrument_id, error=%error,
                "worker rejected malformed adaptive learner checkpoint");
            return;
        }
    };
    if learner.variable_keys.len() != learner.directional_weights.len()
        || learner.directional_weights.iter().any(|weight| !weight.is_finite()) {
        tracing::warn!(instrument=%spec.instrument_id,
            "worker rejected adaptive weights with mismatched dimensions or non-finite values");
        return;
    }
    state.learned_weights = learner.variable_keys.iter()
        .cloned()
        .zip(learner.directional_weights.iter().copied())
        .collect();
    state.engine = serde_json::json!({
        "status":"accepted",
        "model_version":crate::state_paced::DEFAULT_MODEL_VERSION,
        "schema_fingerprint":learner.schema_fingerprint,
        "observations":learner.observations,
        "directional_outcomes_matured":learner.directional_outcomes_matured
    });
}


/// Initialize or validate the timing state from the provider-validated canonical
/// instrument specification. Forex uses provider tick-count bars; all other
/// supported market classes use provider volume bars. This does not synthesize bars.
fn ensure_worker_timing_state(
    key: &InstrumentWorkerKey,
    spec: &crate::broker_contract::InstrumentSpec,
    state: &mut InstrumentWorkerState,
) -> Result<(), &'static str> {
    if spec.instrument_id.trim().is_empty()
        || !spec.instrument_id.eq_ignore_ascii_case(&key.instrument)
        || spec.venue_id.trim().is_empty()
        || spec.broker_symbol.trim().is_empty()
        || !spec.broker_id.eq_ignore_ascii_case(&key.broker)
    {
        return Err("provider instrument specification does not match worker identity");
    }
    let activity_unit = match spec.asset_class {
        crate::broker_contract::AssetClass::Forex => ActivityUnit::Ticks,
        _ => ActivityUnit::Volume,
    };
    let activity_threshold = match activity_unit {
        ActivityUnit::Ticks => 1.0,
        ActivityUnit::Volume => spec.minimum_quantity.to_string().parse::<f64>()
            .ok().filter(|value| value.is_finite() && *value > 0.0)
            .ok_or("provider minimum quantity cannot define a valid volume-bar threshold")?,
    };
    if !state.provider_activity_accumulator.is_finite()
        || state.provider_activity_accumulator < 0.0
        || state.provider_activity_threshold.is_some_and(|existing| !existing.is_finite() || existing <= 0.0)
    {
        return Err("restored provider activity threshold or accumulator is corrupt");
    }
    let activity_threshold_changed = state.provider_activity_threshold
        .is_some_and(|existing| (existing - activity_threshold).abs() > 1e-12);
    let scope = InstrumentEngineScope {
        broker_id: key.broker.clone(),
        account_id: key.account.clone(),
        instrument_id: spec.instrument_id.clone(),
    };
    if state.provider_venue_id.as_ref().is_some_and(|venue| venue != &spec.venue_id)
        || state.provider_native_symbol.as_ref().is_some_and(|symbol| symbol != &spec.broker_symbol)
    {
        return Err("restored provider venue or native symbol does not match the validated instrument spec");
    }
    let scope_mismatch = state.adaptive_timing.as_ref()
        .is_some_and(|existing| existing.scope != scope);
    let activity_unit_changed = state.adaptive_timing.as_ref()
        .is_some_and(|existing| existing.activity_unit != activity_unit);
    if scope_mismatch {
        return Err("restored adaptive timing scope does not match provider instrument");
    }
    if activity_unit_changed || state.adaptive_timing.is_none() {
        state.adaptive_timing = Some(
            AdaptiveTimingState::new(scope, activity_unit)
                .map_err(|_| "adaptive timing scope is invalid")?
        );
        state.provider_activity_accumulator = 0.0;
        if activity_unit_changed {
            tracing::warn!(owner=%key.owner, broker=%key.broker, account=%key.account,
                instrument=%key.instrument, "provider activity unit changed; timing learner reset to learning");
        }
    }
    if activity_threshold_changed {
        if let Some(timing) = state.adaptive_timing.as_mut() {
            timing.reset_learning_state();
        }
        state.provider_activity_accumulator = 0.0;
        tracing::warn!(owner=%key.owner, broker=%key.broker, account=%key.account,
            instrument=%key.instrument, "provider minimum quantity changed; timing learner reset to learning");
    }
    state.provider_activity_threshold = Some(activity_threshold);
    state.provider_venue_id = Some(spec.venue_id.clone());
    state.provider_native_symbol = Some(spec.broker_symbol.clone());
    Ok(())
}

/// Convert only provider-native, price-bearing events into compact activity bars.
/// Duplicate IDs and timestamps older than the worker watermark are ignored. The
/// bounded cursor retains identifiers only; no raw provider event/tick is stored.
fn apply_provider_activity_event(
    key: &InstrumentWorkerKey,
    state: &mut InstrumentWorkerState,
    event: &crate::MarketEvent,
) -> Result<bool, String> {
    if event.event_id.trim().is_empty()
        || event.event_id.len() > 256
        || event.event_id.chars().any(char::is_control)
        || event.ts_ms <= 0
    {
        return Err("provider event id or timestamp is invalid".to_owned());
    }
    let expected_venue = state.provider_venue_id.as_deref().unwrap_or(&key.broker);
    let expected_symbol = state.provider_native_symbol.as_deref().unwrap_or(&key.instrument);
    if !event.venue.eq_ignore_ascii_case(expected_venue)
        || !event.symbol.eq_ignore_ascii_case(expected_symbol)
    {
        return Ok(false);
    }
    let Some(timing) = state.adaptive_timing.as_ref() else { return Ok(false); };
    let unit = timing.activity_unit;
    let price = event.price.filter(|value| value.is_finite() && *value > 0.0)
        .or_else(|| match (event.bid, event.ask) {
            (Some(bid), Some(ask)) if bid.is_finite() && ask.is_finite() && bid > 0.0 && ask >= bid =>
                Some((bid + ask) / 2.0),
            _ => None,
        });
    let Some(price) = price else { return Ok(false); };
    let activity = match unit {
        // Only provider executions/ticks create tick-count bars. A two-sided
        // book quote advances the worker watermark and heartbeat, never a bar.
        ActivityUnit::Ticks if matches!(event.event_type.as_str(), "trade" | "tick") => 1.0,
        ActivityUnit::Ticks if matches!(event.event_type.as_str(), "book" | "quote" | "book_ticker") => 0.0,
        ActivityUnit::Volume if matches!(event.event_type.as_str(), "book" | "quote" | "book_ticker") => 0.0,
        ActivityUnit::Volume if event.event_type == "trade" => {
            let Some(volume) = event.size.filter(|value| value.is_finite() && *value > 0.0) else {
                return Ok(false);
            };
            volume
        },
        ActivityUnit::Ticks => return Ok(false),
        ActivityUnit::Volume => return Ok(false),
    };
    if state.provider_activity_cursor.as_ref().is_some_and(|cursor|
        cursor.recent_event_ids.iter().any(|id| id == &event.event_id)
            || event.ts_ms < cursor.last_event_ts_ms
    ) {
        return Ok(false);
    }

    let mut next_accumulator = state.provider_activity_accumulator;
    let threshold = match unit {
        ActivityUnit::Ticks => 1.0,
        ActivityUnit::Volume => state.provider_activity_threshold
            .filter(|value| value.is_finite() && *value > 0.0)
            .ok_or_else(|| "canonical provider activity threshold is unavailable".to_owned())?,
    };
    let completed_activity = match unit {
        ActivityUnit::Ticks if activity > 0.0 => Some(1.0),
        ActivityUnit::Ticks => None,
        ActivityUnit::Volume => {
            next_accumulator += activity;
            if !next_accumulator.is_finite() {
                return Err("provider volume accumulator overflowed".to_owned());
            }
            if next_accumulator >= threshold {
                let completed = next_accumulator;
                next_accumulator = 0.0;
                Some(completed)
            } else {
                None
            }
        }
    };

    if let Some(completed_activity) = completed_activity {
        let timing = state.adaptive_timing.as_mut()
            .ok_or_else(|| "worker timing state is not initialized".to_owned())?;
        let sequence = timing.last_bar_sequence.checked_add(1)
            .ok_or_else(|| "provider activity bar sequence exhausted".to_owned())?;
        let bar = ActivityBar {
            sequence,
            closed_at_ms: event.ts_ms,
            unit,
            activity: completed_activity,
            close_price: price,
        };
        timing.observe_activity_bar(&bar).map_err(str::to_owned)?;
    }
    state.provider_activity_accumulator = next_accumulator;
    let cursor = state.provider_activity_cursor.get_or_insert_with(ProviderActivityCursor::default);
    cursor.last_event_ts_ms = event.ts_ms;
    cursor.recent_event_ids.push_back(event.event_id.clone());
    while cursor.recent_event_ids.len() > MAX_PROVIDER_EVENT_IDS {
        cursor.recent_event_ids.pop_front();
    }
    // True means a unique, correctly scoped provider event was accepted.
    // Book quotes refresh the compact watermark/heartbeat only; only actual
    // trades/ticks advance tick bars and can mature timing predictions.
    Ok(true)
}

async fn acquire_cpu(cpu: Arc<Semaphore>) -> Option<OwnedSemaphorePermit> {
    cpu.acquire_owned().await.ok()
}

fn poke_session_key_is_authorized(session_key: &str) -> bool {
    session_key == "active" || session_key.starts_with("card:")
}

async fn poke_session_authority_is_active(
    database: &Database,
    key: &InstrumentWorkerKey,
) -> Result<bool, String> {
    let Some(cycle_id) = key.account.strip_prefix("poke:") else { return Ok(false); };
    let session = database.collection::<Document>("paper_sessions").find_one(
        doc! {"owner_uid": &key.owner, "cycle_id": cycle_id, "active": true,
            "$or":[
                {"session_key":"active"},
                {"session_key":{"$regex":"^card:"}}
            ]},
        None,
    ).await.map_err(|error| format!("Poke session authority lookup failed: {error}"))?;
    let Some(session) = session else { return Ok(false); };
    let session_paused = session.get_bool("paused").unwrap_or(false);
    let session_key = session.get_str("session_key").unwrap_or_default();
    // Only the owner-started global workflow has a coupled operating-cycle
    // authority. Instrument-card sessions have their own paper_sessions
    // lifecycle. Legacy scanner-born sessions are retired and never authorize workers.
    if session_key != "active" {
        return Ok(poke_session_key_is_authorized(session_key));
    }
    // Check the independently persisted operating cycle at the actor boundary,
    // not only at the HTTP/provider-event boundary. This closes the pause race
    // where a pause is durable but lease cleanup has not reached this replica.
    let cycle = database.collection::<Document>("operating_cycles").find_one(
        doc! {"owner_uid": &key.owner, "cycle_id": "active"},
        None,
    ).await.map_err(|error| format!("Poke operating-cycle authority lookup failed: {error}"))?;
    let Some(cycle) = cycle else { return Ok(false); };
    let cycle_active = cycle.get_bool("active").unwrap_or(false);
    let cycle_paused = cycle.get_bool("paused").unwrap_or(false);
    // During a cross-document pause/resume transition, do not deliver events
    // until both durable authorities agree. Once both say paused, workers stay
    // authorized for protective exits only; PaperSession blocks new entries.
    Ok(if session_paused {
        cycle_paused
    } else {
        cycle_active && !cycle_paused
    })
}

async fn worker_lease_is_current(
    database: &Database,
    key: &InstrumentWorkerKey,
    lease_owner: &str,
    fencing_generation: i64,
) -> bool {
    if key.account.starts_with("poke:")
        && !poke_session_authority_is_active(database, key).await.unwrap_or(false)
    {
        return false;
    }
    let now_ms = chrono::Utc::now().timestamp_millis();
    database.collection::<Document>("instrument_worker_leases").find_one(
        doc! {"owner_uid": &key.owner, "broker_id": &key.broker,
            "account_id": &key.account, "instrument_id": &key.instrument,
            "lease_owner": lease_owner, "fencing_generation": fencing_generation,
            "lease_expires_at_ms": {"$gt": now_ms},
            "session_active": {"$ne": false}},
        None,
    ).await.ok().flatten().is_some()
}

async fn run_worker(
    key: InstrumentWorkerKey,
    mut state: InstrumentWorkerState,
    mut rx: mpsc::Receiver<WorkerCommand>,
    cpu: Arc<Semaphore>,
    signals: broadcast::Sender<WorkerSignal>,
    database: Option<Database>,
    runtime: Option<crate::AppState>,
    self_stop_tx: mpsc::Sender<WorkerCommand>,
    lease_owner: String,
    fencing_generation: i64,
    lease_duration_ms: i64,
) {
    let lease_owner_for_checkpoint = lease_owner.clone();
    let heartbeat_key = key.clone();
    let heartbeat_owner = lease_owner.clone();
    let heartbeat_stop_tx = self_stop_tx.clone();
    // Keep the renewal loop in the task wrapped by AbortOnDrop. A nested
    // detached spawn would outlive the worker and could renew a stale lease.
    let lease_heartbeat = database.clone().map(|database| AbortOnDrop(tokio::spawn(async move {
        let interval_ms = (lease_duration_ms / 3).max(1_000);
        loop {
            tokio::time::sleep(Duration::from_millis(interval_ms as u64)).await;
            if heartbeat_key.account.starts_with("poke:")
                && !poke_session_authority_is_active(&database, &heartbeat_key).await.unwrap_or(false) {
                tracing::info!(owner=%heartbeat_key.owner, broker=%heartbeat_key.broker,
                    account=%heartbeat_key.account, instrument=%heartbeat_key.instrument,
                    fencing_generation, "Poke worker heartbeat stopped after durable session authority was revoked");
                let (reply, acknowledged) = oneshot::channel();
                if heartbeat_stop_tx.send(WorkerCommand::Stop(reply)).await.is_ok() {
                    let _ = tokio::time::timeout(Duration::from_secs(2), acknowledged).await;
                }
                break;
            }
            let now_ms = chrono::Utc::now().timestamp_millis();
            let renewed = database.collection::<Document>("instrument_worker_leases").update_one(
                doc! { "owner_uid": &heartbeat_key.owner, "broker_id": &heartbeat_key.broker,
                    "account_id": &heartbeat_key.account, "instrument_id": &heartbeat_key.instrument,
                    "lease_owner": &heartbeat_owner, "fencing_generation": fencing_generation,
                    "lease_expires_at_ms": { "$gt": now_ms },
                    "session_active": { "$ne": false }, "session_paused": { "$ne": true } },
                doc! { "$set": { "heartbeat_at_ms": now_ms,
                    "lease_expires_at_ms": now_ms.saturating_add(lease_duration_ms) } },
                None,
            ).await;
            if !matches!(renewed, Ok(result) if result.matched_count == 1) {
                tracing::warn!(owner=%heartbeat_key.owner, broker=%heartbeat_key.broker,
                    account=%heartbeat_key.account, instrument=%heartbeat_key.instrument,
                    fencing_generation, "instrument worker heartbeat lost its fencing lease");
                let (reply, acknowledged) = oneshot::channel();
                if heartbeat_stop_tx.send(WorkerCommand::Stop(reply)).await.is_ok() {
                    let _ = tokio::time::timeout(Duration::from_secs(2), acknowledged).await;
                }
                break;
            }
        }
    })));
    while let Some(command) = rx.recv().await {
        match command {
            WorkerCommand::MarketData { payload, at_ms, reply } => {
                // This actor owns the exact account/instrument scanner lease and
                // invokes the canonical state-paced ingestion path. The quote and
                // specification exist only in this message; only compact state is saved.
                let Some(_permit) = acquire_cpu(cpu.clone()).await else {
                    let _ = reply.send(false);
                    break;
                };
                let engine_accepted = if let Some(runtime) = runtime.as_ref() {
                    let parsed = (|| -> Result<(crate::broker_contract::InstrumentSpec, crate::broker_contract::BrokerQuote, String), ()> {
                        let spec = serde_json::from_value(payload.get("instrument_spec").cloned().ok_or(())?).map_err(|_| ())?;
                        let quote = serde_json::from_value(payload.get("quote").cloned().ok_or(())?).map_err(|_| ())?;
                        let lease_owner = payload.get("scanner_worker_id").and_then(serde_json::Value::as_str)
                            .filter(|value| !value.trim().is_empty()).ok_or(())?.to_owned();
                        Ok((spec, quote, lease_owner))
                    })();
                    if let Ok((spec, quote, scanner_lease_owner)) = parsed {
                        let worker_lease_owned = worker_lease_is_current(
                            &runtime.database, &key, &lease_owner_for_checkpoint, fencing_generation,
                        ).await;
                        let lease_owned = worker_lease_owned && crate::scanner_hierarchy::account_instrument_child_lease_is_owned(
                            &runtime.database, &key.owner, &key.broker, &key.account, &key.instrument, &scanner_lease_owner,
                        ).await.unwrap_or(false);
                        if lease_owned && ensure_worker_timing_state(&key, &spec, &mut state).is_ok() {
                            let accepted = crate::routes::ingest_broker_account_quote_into_engine(
                                runtime, &key.broker, &spec, &quote,
                            ).await;
                            let lease_still_owned = crate::scanner_hierarchy::account_instrument_child_lease_is_owned(
                                &runtime.database, &key.owner, &key.broker, &key.account,
                                &key.instrument, &scanner_lease_owner,
                            ).await.unwrap_or(false);
                            let accepted = accepted && lease_still_owned;
                            if accepted {
                                refresh_worker_model_weights(runtime, &key, &spec, &mut state).await;
                            }
                            accepted
                        } else { false }
                    } else { false }
                } else { true };
                if !engine_accepted {
                    let _ = reply.send(false);
                    continue;
                }
                // Never retain the raw quote in the worker checkpoint.
                if !state.engine.is_object() {
                    state.engine = serde_json::json!({});
                }
                if let Some(engine) = state.engine.as_object_mut() {
                    engine.insert("status".into(), serde_json::json!("accepted"));
                    engine.insert("model_version".into(), serde_json::json!(crate::state_paced::DEFAULT_MODEL_VERSION));
                    engine.insert("last_market_data_at_ms".into(), serde_json::json!(at_ms));
                }
                state.scanner = if runtime.is_some() {
                    serde_json::json!({
                        "status":"fresh",
                        "last_scan_at_ms":at_ms,
                        "execution_authorized":false
                    })
                } else {
                    payload.clone()
                };
                state.heartbeat_at_ms = at_ms;
                state.revision = state.revision.saturating_add(1);
                // This event is a research signal for the shared Live coordinator.
                // It carries the full owner/account/instrument key and cannot dispatch.
                if let Some(database) = database.as_ref() {
                    if let Err(error) = persist_worker_state(database, &key, &state, &lease_owner, fencing_generation, lease_duration_ms).await {
                        tracing::error!(owner=%key.owner, broker=%key.broker, account=%key.account,
                            instrument=%key.instrument, error=%error,
                            "instrument worker checkpoint failed; worker stopped to avoid losing learned state");
                        let _ = reply.send(false);
                        break;
                    }
                }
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
                let _ = reply.send(true);
            }
            WorkerCommand::Fill(fill) => {
                // Fill feedback is recorded only in this worker's own engine state.
                if let Some(object) = state.engine.as_object_mut() {
                    object.insert("last_fill".into(), serde_json::to_value(fill).unwrap_or_default());
                }
                state.revision = state.revision.saturating_add(1);
                if let Some(database) = database.as_ref() {
                    if let Err(error) = persist_worker_state(database, &key, &state, &lease_owner, fencing_generation, lease_duration_ms).await {
                        tracing::error!(owner=%key.owner, broker=%key.broker, account=%key.account,
                            instrument=%key.instrument, error=%error,
                            "instrument worker fill checkpoint failed; worker stopped to avoid losing feedback");
                        break;
                    }
                }
            }
            WorkerCommand::ConfigureTiming { unit, activity_threshold, reply } => {
                let authorized = if let Some(database) = database.as_ref() {
                    worker_lease_is_current(database, &key, &lease_owner_for_checkpoint, fencing_generation).await
                } else {
                    !key.account.starts_with("poke:")
                };
                if !authorized {
                    let _ = reply.send(Err("instrument worker lease or Poke session authority is no longer active".to_owned()));
                    break;
                }
                let scope = InstrumentEngineScope {
                    broker_id: key.broker.clone(),
                    account_id: key.account.clone(),
                    instrument_id: key.instrument.clone(),
                };
                let threshold_valid = activity_threshold.is_none_or(|value| value.is_finite() && value > 0.0);
                let volume_threshold = activity_threshold.or(state.provider_activity_threshold);
                let result = if !threshold_valid {
                    Err("worker provider activity threshold must be finite and positive".to_owned())
                } else if unit == ActivityUnit::Volume && !volume_threshold.is_some_and(|value| value.is_finite() && value > 0.0) {
                    Err("volume timing requires a canonical positive provider activity threshold".to_owned())
                } else {
                    match state.adaptive_timing.as_ref() {
                        Some(existing) if existing.scope != scope || existing.activity_unit != unit =>
                            Err("worker timing scope or activity unit does not match".to_owned()),
                        Some(_) => Ok(()),
                        None => AdaptiveTimingState::new(scope, unit).map(|timing| {
                            state.adaptive_timing = Some(timing);
                        }).map_err(|error| error.to_owned()),
                    }
                };
                if result.is_ok() {
                    if let Some(threshold) = volume_threshold {
                        state.provider_activity_threshold = Some(threshold);
                    }
                }
                if result.is_ok() {
                    state.revision = state.revision.saturating_add(1);
                    if let Some(database) = database.as_ref() {
                        if let Err(error) = persist_worker_state(database, &key, &state, &lease_owner, fencing_generation, lease_duration_ms).await {
                            let _ = reply.send(Err(error));
                            break;
                        }
                    }
                }
                let _ = reply.send(result);
            }
            WorkerCommand::ActivityBar { bar, reply } => {
                // Direct activity-bar injection is also a Poke processing
                // boundary. Revalidate both durable session authority and the
                // current fencing generation immediately before mutating timing.
                let authorized = if let Some(database) = database.as_ref() {
                    worker_lease_is_current(database, &key, &lease_owner_for_checkpoint, fencing_generation).await
                } else {
                    !key.account.starts_with("poke:")
                };
                if !authorized {
                    let _ = reply.send(Err("instrument worker lease or Poke session authority is no longer active".to_owned()));
                    break;
                }
                let result = match state.adaptive_timing.as_mut() {
                    Some(timing) => timing.observe_activity_bar(&bar).map_err(str::to_owned),
                    None => Err("worker timing state is not initialized".to_owned()),
                };
                if result.is_ok() {
                    state.heartbeat_at_ms = bar.closed_at_ms;
                    state.revision = state.revision.saturating_add(1);
                    if let Some(database) = database.as_ref() {
                        if let Err(error) = persist_worker_state(database, &key, &state, &lease_owner, fencing_generation, lease_duration_ms).await {
                            let _ = reply.send(Err(error));
                            break;
                        }
                    }
                }
                let _ = reply.send(result);
            }
            WorkerCommand::ProviderActivityEvent { event, reply } => {
                let authorized = if let Some(database) = database.as_ref() {
                    worker_lease_is_current(database, &key, &lease_owner_for_checkpoint, fencing_generation).await
                } else {
                    !key.account.starts_with("poke:")
                };
                if !authorized {
                    let _ = reply.send(Err("instrument worker lease or Poke session authority is no longer active".to_owned()));
                    break;
                }
                let previous_bar_sequence = state.adaptive_timing.as_ref()
                    .map(|timing| timing.last_bar_sequence).unwrap_or_default();
                let mut result = apply_provider_activity_event(&key, &mut state, &event);
                if matches!(&result, Ok(true)) {
                    let current_bar_sequence = state.adaptive_timing.as_ref()
                        .map(|timing| timing.last_bar_sequence).unwrap_or_default();
                    let outcomes = if current_bar_sequence > previous_bar_sequence {
                        match (state.adaptive_timing.as_mut(), event.price) {
                            (Some(timing), Some(price)) => timing.score_due_predictions(
                                event.ts_ms, price, &state.timing_config,
                            ).map_err(str::to_owned),
                            _ => Err("completed provider activity bar omitted its timing price".to_owned()),
                        }
                    } else {
                        Ok(Vec::new())
                    };
                    match outcomes {
                        Ok(matured) => {
                            if let Some(last) = matured.last() {
                                state.learning_state = serde_json::json!({
                                    "status": format!("{:?}", state.adaptive_timing.as_ref().map(|timing| timing.lifecycle)),
                                    "matured_timing_outcomes": matured.len(),
                                    "last_prediction_id": last.prediction_id,
                                    "last_net_edge_bps": last.net_edge_bps
                                });
                            }
                            state.heartbeat_at_ms = event.ts_ms;
                            state.revision = state.revision.saturating_add(1);
                            if let Some(database) = database.as_ref() {
                                if let Err(error) = persist_worker_state(database, &key, &state, &lease_owner, fencing_generation, lease_duration_ms).await {
                                    let _ = reply.send(Err(error));
                                    break;
                                }
                            }
                        }
                        Err(error) => result = Err(error),
                    }
                }
                let current_bar_sequence = state.adaptive_timing.as_ref()
                    .map(|timing| timing.last_bar_sequence).unwrap_or_default();
                let bar_completed = matches!(&result, Ok(true))
                    && current_bar_sequence > previous_bar_sequence;
                let closed_at_ms = state.adaptive_timing.as_ref()
                    .map(|timing| timing.last_bar_closed_at_ms).unwrap_or_default();
                let result = result.map(|accepted| ProviderActivityResult {
                    accepted, bar_completed, bar_sequence: current_bar_sequence, closed_at_ms,
                });
                let _ = reply.send(result);
            }
            #[cfg(test)]
            WorkerCommand::TimingPrediction { prediction, reply } => {
                let result = match state.adaptive_timing.as_mut() {
                    Some(timing) => timing.record_prediction(prediction).map_err(str::to_owned),
                    None => Err("worker timing state is not initialized".to_owned()),
                };
                if result.is_ok() {
                    state.revision = state.revision.saturating_add(1);
                    if let Some(database) = database.as_ref() {
                        if let Err(error) = persist_worker_state(database, &key, &state, &lease_owner, fencing_generation, lease_duration_ms).await {
                            let _ = reply.send(Err(error));
                            break;
                        }
                    }
                }
                let _ = reply.send(result);
            }
            WorkerCommand::MechanicsTimingDraft { draft, reply } => {
                let authorized = if let Some(database) = database.as_ref() {
                    worker_lease_is_current(database, &key, &lease_owner_for_checkpoint, fencing_generation).await
                } else {
                    !key.account.starts_with("poke:")
                };
                if !authorized {
                    let _ = reply.send(Err("instrument worker lease or Poke session authority is no longer active".to_owned()));
                    break;
                }
                let result = match state.adaptive_timing.as_mut() {
                    Some(timing) if timing.last_bar_sequence == draft.decision_bar
                        && timing.last_bar_closed_at_ms == draft.decision_ts_ms => {
                        let prediction = TimingPrediction {
                            prediction_id: draft.prediction_id,
                            edge_id: draft.edge_id,
                            pattern_key: draft.pattern_key,
                            relationship_fingerprint: draft.relationship_fingerprint,
                            model_version: draft.model_version,
                            mechanics_score: draft.mechanics_score,
                            decision_bar: draft.decision_bar,
                            decision_ts_ms: draft.decision_ts_ms,
                            label_due_at_ms: draft.label_due_at_ms,
                            reference_price: draft.reference_price,
                            pass_id: draft.pass_id,
                            independence_key: draft.independence_key,
                            direction: draft.direction,
                            baseline_direction: draft.baseline_direction,
                            expected_move_bps: draft.expected_move_bps,
                            transaction_cost_bps: draft.transaction_cost_bps,
                            transaction_cost_verified: draft.transaction_cost_verified,
                        };
                        timing.record_prediction(prediction).map(|_| true).map_err(str::to_owned)
                    }
                    Some(_) => Err("Mechanics decision watermark does not match the worker's current activity bar".to_owned()),
                    None => Err("worker timing state is not initialized".to_owned()),
                };
                if result.is_ok() {
                    state.revision = state.revision.saturating_add(1);
                    if let Some(database) = database.as_ref() {
                        if let Err(error) = persist_worker_state(database, &key, &state, &lease_owner, fencing_generation, lease_duration_ms).await {
                            let _ = reply.send(Err(error));
                            break;
                        }
                    }
                }
                let _ = reply.send(result);
            }
            WorkerCommand::TimingOutcome { prediction_id, outcome_bar, realized_move_bps, reply } => {
                let result = match state.adaptive_timing.as_mut() {
                    Some(timing) => timing.score_outcome(
                        &prediction_id, outcome_bar, realized_move_bps, &state.timing_config,
                    ).map_err(str::to_owned),
                    None => Err("worker timing state is not initialized".to_owned()),
                };
                if let Ok(outcome) = result.as_ref() {
                    state.learning_state = serde_json::json!({
                        "status": format!("{:?}", state.adaptive_timing.as_ref().map(|timing| timing.lifecycle)),
                        "selected_half_life_bars": state.adaptive_timing.as_ref().map(|timing| timing.selected_half_life_bars).unwrap_or_default(),
                        "prediction_id": outcome.prediction_id,
                        "net_edge_bps": outcome.net_edge_bps
                    });
                    state.revision = state.revision.saturating_add(1);
                    if let Some(database) = database.as_ref() {
                        if let Err(error) = persist_worker_state(database, &key, &state, &lease_owner, fencing_generation, lease_duration_ms).await {
                            let _ = reply.send(Err(error));
                            break;
                        }
                    }
                }
                let _ = reply.send(result);
            }
            WorkerCommand::TimingEntryEligibility {
                pattern_key, model_version, edge_id, direction, max_age_ms,
                broker_price_stop_confirmed, reply,
            } => {
                // Eligibility is derived from this exact worker's matured,
                // direction-specific edge evidence. Never accept caller-supplied
                // scores/costs as a substitute for verified outcome records.
                let lease_ok = if let Some(database) = database.as_ref() {
                    worker_lease_is_current(database, &key, &lease_owner_for_checkpoint, fencing_generation).await
                } else {
                    true
                };
                let now_ms = chrono::Utc::now().timestamp_millis();
                let heartbeat_ok = if state.open_trade.is_some() {
                    state.open_trade_timing.as_ref().zip(state.trade_heartbeat.as_ref()).is_some_and(|(trade, heartbeat)|
                        trade.trade_id == heartbeat.trade_id
                            && heartbeat.disposition(now_ms) == HeartbeatDisposition::Healthy)
                } else { true };
                let eligible = lease_ok && heartbeat_ok && state.adaptive_timing.as_ref().is_some_and(|timing|
                    timing.entry_eligible_for_pattern(
                        &pattern_key, &model_version, &edge_id, direction, now_ms, max_age_ms,
                        broker_price_stop_confirmed, &state.timing_config,
                    ));
                let _ = reply.send(eligible);
            }
            WorkerCommand::TimingExitRequired { max_age_ms, reply } => {
                // Exits do not depend on a healthy heartbeat or scanner lease:
                // those failures must never veto reducing existing exposure.
                let now_ms = chrono::Utc::now().timestamp_millis();
                let required = if state.open_trade.is_some() {
                    match (state.open_trade_timing.as_ref(), state.adaptive_timing.as_ref()) {
                        (Some(trade), Some(timing)) => timing.should_exit_for_pattern(
                            &trade.opening_pattern_key, &trade.opening_model_version,
                            &trade.opening_edge_id, trade.direction, now_ms, max_age_ms,
                            &state.timing_config,
                        ),
                        // Any open position without a complete timing link is not
                        // allowed to remain open on an untraceable model decision.
                        _ => true,
                    }
                } else {
                    false
                };
                let _ = reply.send(required);
            }
            WorkerCommand::SetTradeHeartbeat { heartbeat, reply } => {
                if !state.open_trade_timing.as_ref().is_some_and(|trade| trade.trade_id == heartbeat.trade_id)
                    || heartbeat.maximum_age_ms <= 0
                    || heartbeat.last_heartbeat_at_ms.is_some_and(|timestamp| timestamp <= 0) {
                    let _ = reply.send(());
                    continue;
                }
                state.trade_heartbeat = Some(heartbeat);
                state.revision = state.revision.saturating_add(1);
                if let Some(database) = database.as_ref() {
                    if let Err(error) = persist_worker_state(database, &key, &state, &lease_owner, fencing_generation, lease_duration_ms).await {
                        tracing::error!(owner=%key.owner, broker=%key.broker, account=%key.account,
                            instrument=%key.instrument, error=%error,
                            "instrument worker heartbeat checkpoint failed; worker stopped");
                        break;
                    }
                }
                let _ = reply.send(());
            }
            WorkerCommand::SetOpenTradeTiming { trade, reply } => {
                let valid = !trade.trade_id.trim().is_empty()
                    && !trade.opening_pattern_key.trim().is_empty()
                    && !trade.opening_edge_id.trim().is_empty()
                    && !trade.opening_model_version.trim().is_empty()
                    && matches!(trade.direction, -1 | 1)
                    && trade.protective_stop_price.is_finite()
                    && trade.protective_stop_price > 0.0;
                if !valid {
                    let _ = reply.send(Err("confirmed open-trade timing snapshot is invalid".to_owned()));
                    continue;
                }
                state.open_trade = Some(serde_json::to_value(&trade).unwrap_or_default());
                state.open_trade_timing = Some(trade);
                state.trade_heartbeat = None;
                state.revision = state.revision.saturating_add(1);
                if let Some(database) = database.as_ref() {
                    if let Err(error) = persist_worker_state(database, &key, &state, &lease_owner, fencing_generation, lease_duration_ms).await {
                        let _ = reply.send(Err(error));
                        break;
                    }
                }
                let _ = reply.send(Ok(()));
            }
            WorkerCommand::ClearOpenTradeTiming { reply } => {
                state.open_trade = None;
                state.open_trade_timing = None;
                state.trade_heartbeat = None;
                state.revision = state.revision.saturating_add(1);
                if let Some(database) = database.as_ref() {
                    if let Err(error) = persist_worker_state(
                        database, &key, &state, &lease_owner, fencing_generation, lease_duration_ms,
                    ).await {
                        let _ = reply.send(Err(error));
                        break;
                    }
                }
                let _ = reply.send(Ok(()));
            }
            WorkerCommand::TightenOpenTradeStop { proposed_stop, reply } => {
                let tightened = state.open_trade_timing.as_mut()
                    .is_some_and(|trade| trade.tighten_stop(proposed_stop));
                if tightened {
                    state.open_trade = state.open_trade_timing.as_ref()
                        .and_then(|trade| serde_json::to_value(trade).ok());
                    state.revision = state.revision.saturating_add(1);
                    if let Some(database) = database.as_ref() {
                        if persist_worker_state(database, &key, &state, &lease_owner, fencing_generation, lease_duration_ms).await.is_err() {
                            let _ = reply.send(false);
                            break;
                        }
                    }
                }
                let _ = reply.send(tightened);
            }
            WorkerCommand::SetAdaptiveMechanics { checkpoint, reply } => {
                let result = checkpoint.validate_for_worker(&key);
                if let Err(error) = result {
                    let _ = reply.send(Err(error));
                    continue;
                }
                if let Some(current) = state.adaptive_mechanics.as_ref() {
                    let current_at = current.last_decision_at_ms.unwrap_or(0);
                    let incoming_at = checkpoint.last_decision_at_ms.unwrap_or(0);
                    if incoming_at < current_at {
                        let _ = reply.send(Err("stale Adaptive Mechanics checkpoint rejected".into()));
                        continue;
                    }
                    if incoming_at == current_at {
                        if current == &checkpoint {
                            let _ = reply.send(Ok(()));
                        } else {
                            let _ = reply.send(Err("conflicting Adaptive Mechanics checkpoint for an already processed event".into()));
                        }
                        continue;
                    }
                }
                state.adaptive_mechanics = Some(checkpoint);
                state.revision = state.revision.saturating_add(1);
                if let Some(database) = database.as_ref() {
                    if let Err(error) = persist_worker_state(
                        database, &key, &state, &lease_owner, fencing_generation, lease_duration_ms,
                    ).await {
                        let _ = reply.send(Err(error.to_owned()));
                        break;
                    }
                }
                if let Some(decision) = state.adaptive_mechanics.as_ref()
                    .and_then(|checkpoint| checkpoint.last_decision.as_ref())
                {
                    let checkpoint = state.adaptive_mechanics.as_ref().expect("checkpoint checked above");
                    let signal = WorkerSignal {
                        key: key.clone(),
                        signal_id: format!(
                            "adaptive-mechanics:{}:{}:{}",
                            key.instrument,
                            checkpoint.last_decision_at_ms.unwrap_or_default(),
                            state.revision,
                        ),
                        payload: serde_json::json!({
                            "adaptive_mechanics_decision": decision,
                            "workflow_id": adaptive_mechanics_workflow_id(&key),
                            "schema_fingerprint": checkpoint.schema.schema_fingerprint,
                            "decision_at_ms": checkpoint.last_decision_at_ms,
                            "worker_revision": state.revision,
                            "execution_authorized": false,
                            "source": "account_scoped_adaptive_mechanics"
                        }),
                    };
                    let _ = signals.send(signal);
                }
                let _ = reply.send(Ok(()));
            }
            WorkerCommand::Snapshot(reply) => {
                let _ = reply.send(WorkerSnapshot { key: key.clone(), state: state.clone() });
            }
            WorkerCommand::Stop(reply) => {
                if let Some(database) = database.as_ref() {
                    release_worker_lease(database, &key, &lease_owner, fencing_generation).await;
                }
                let _ = reply.send(());
                break;
            }
        }
    }
    drop(lease_heartbeat);
    if let Some(database) = database.as_ref() {
        // Keep the monotonically increasing generation. Deleting the lease row
        // would allow a restarted worker to reuse an old fencing token.
        release_worker_lease(database, &key, &lease_owner, fencing_generation).await;
    }
}

#[cfg(test)]
mod poke_worker_lease_tests {
    use super::{ActivityUnit, InstrumentWorkerKey, InstrumentWorkerSupervisor};

    #[test]
    fn only_owner_global_and_card_poke_sessions_authorize_workers() {
        assert!(super::poke_session_key_is_authorized("active"));
        assert!(super::poke_session_key_is_authorized("card:binance_spot:BTCUSDT"));
        assert!(!super::poke_session_key_is_authorized("scanner:binance_spot:BTCUSDT"));
        assert!(!super::poke_session_key_is_authorized("qoin-scanner-synthetic-owner"));
    }

    #[tokio::test]
    async fn poke_worker_start_is_idempotent_and_stop_releases_the_actor() {
        let supervisor = InstrumentWorkerSupervisor::new(Some(8), Some(1));
        let key = InstrumentWorkerKey {
            owner: "owner-a".into(),
            broker: "venue-a".into(),
            account: "poke:cycle-a".into(),
            instrument: "BTCUSDT".into(),
        };
        assert!(supervisor.ensure_poke_worker(key.clone(), ActivityUnit::Ticks, None).await.unwrap());
        assert!(!supervisor.ensure_poke_worker(key.clone(), ActivityUnit::Ticks, None).await.unwrap());
        assert!(supervisor.owns_worker_lease(&key).await);
        assert_eq!(supervisor.active_keys().await, vec![key.clone()]);
        assert!(supervisor.stop_worker(&key).await.unwrap());
        assert!(!supervisor.owns_worker_lease(&key).await);
        assert!(supervisor.active_keys().await.is_empty());
    }

    #[tokio::test]
    async fn poke_volume_worker_requires_and_accepts_explicit_activity_threshold() {
        let supervisor = InstrumentWorkerSupervisor::new(Some(8), Some(1));
        let key = InstrumentWorkerKey {
            owner: "owner-volume".into(), broker: "venue-a".into(),
            account: "poke:cycle-volume".into(), instrument: "BTCUSDT".into(),
        };
        assert!(supervisor.ensure_poke_worker(key.clone(), ActivityUnit::Volume, None).await.is_err());
        assert!(supervisor.active_keys().await.is_empty());
        assert!(supervisor.ensure_poke_worker(key.clone(), ActivityUnit::Volume, Some(25.0)).await.unwrap());
        assert!(supervisor.owns_worker_lease(&key).await);
        assert!(supervisor.stop_worker(&key).await.unwrap());
    }

    #[tokio::test]
    async fn poke_worker_rejects_real_account_identity() {
        let supervisor = InstrumentWorkerSupervisor::new(Some(8), Some(1));
        let key = InstrumentWorkerKey {
            owner: "owner-a".into(),
            broker: "venue-a".into(),
            account: "funded-account-1".into(),
            instrument: "BTCUSDT".into(),
        };
        assert!(supervisor.ensure_poke_worker(key, ActivityUnit::Ticks, None).await.is_err());
        assert!(supervisor.active_keys().await.is_empty());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adaptive_timing::LearningLifecycle;
    fn key(instrument: &str) -> InstrumentWorkerKey {
        InstrumentWorkerKey { owner:"owner".into(), broker:"broker".into(),
            account:"account".into(), instrument:instrument.into() }
    }

    #[tokio::test]
    async fn adaptive_mechanics_tick_checkpoint_is_bound_to_exact_account_worker() {
        let worker = key("EURUSD");
        let metadata = crate::adaptive_mechanics::InstrumentFeatureMetadata {
            instrument_id: worker.instrument.clone(),
            venue_id: "venue".into(),
            market_type: "fx".into(),
            supported_variable_keys: vec!["a".into(), "b".into()],
        };
        let capabilities = vec!["a", "b"].into_iter().map(|key| {
            crate::adaptive_mechanics::ProviderVariableCapability {
                key: key.into(),
                label: key.to_ascii_uppercase(),
                source: "provider".into(),
                prior_directional_weight: 0.1,
                enabled: true,
            }
        }).collect::<Vec<_>>();
        let schema = crate::adaptive_mechanics::discover_adaptive_schema(
            &metadata, &capabilities,
        ).unwrap();
        let timestamp = 1_800_000_000_000_i64;
        let tick = crate::adaptive_mechanics::AdaptiveTickSnapshot {
            instrument_id: worker.instrument.clone(),
            venue_id: schema.venue_id.clone(),
            event_time_ms: timestamp,
            variables: schema.variables.iter().map(|definition| {
                crate::adaptive_mechanics::AdaptiveVariableObservation {
                    key: definition.key.clone(),
                    value: Some(0.25),
                    quality: 1.0,
                    source: definition.source.clone(),
                    event_time_ms: timestamp,
                    available_at_ms: timestamp,
                }
            }).collect(),
            spread_bps: Some(1.0),
            spread_age_ms: Some(0),
        };
        let mut relationship_state =
            crate::adaptive_mechanics::AdaptiveRelationshipState::new(&schema).unwrap();
        let decision = crate::adaptive_mechanics::evaluate_adaptive_tick_snapshot(
            &schema,
            &relationship_state,
            &tick,
            &crate::adaptive_mechanics::AdaptiveMechanicsConfig::default(),
        ).unwrap();
        relationship_state.observe_tick(&schema, &tick).unwrap();
        let checkpoint = AdaptiveMechanicsWorkerCheckpoint {
            owner_uid: worker.owner.clone(),
            broker_id: worker.broker.clone(),
            account_id: worker.account.clone(),
            worker_instrument_id: worker.instrument.clone(),
            schema,
            relationship_state,
            last_decision: Some(decision),
            last_decision_at_ms: Some(timestamp),
            edge_lifecycle: None,
            hierarchy_workflow_id: adaptive_mechanics_workflow_id(&worker),
        };
        assert!(checkpoint.validate_for_worker(&worker).is_ok());
        let mut missing_tick = tick.clone();
        for observation in &mut missing_tick.variables {
            observation.value = None;
            observation.quality = 0.0;
        }
        let empty_relationship_state =
            crate::adaptive_mechanics::AdaptiveRelationshipState::new(&checkpoint.schema).unwrap();
        let missing_decision = crate::adaptive_mechanics::evaluate_adaptive_tick_snapshot(
            &checkpoint.schema,
            &empty_relationship_state,
            &missing_tick,
            &crate::adaptive_mechanics::AdaptiveMechanicsConfig::default(),
        ).unwrap();
        let missing_checkpoint = AdaptiveMechanicsWorkerCheckpoint {
            relationship_state: empty_relationship_state,
            last_decision: Some(missing_decision),
            last_decision_at_ms: Some(timestamp),
            ..checkpoint.clone()
        };
        assert!(missing_checkpoint.validate_for_worker(&worker).is_ok());
        for mismatched in [
            InstrumentWorkerKey { owner: "other-owner".into(), ..worker.clone() },
            InstrumentWorkerKey { broker: "other-broker".into(), ..worker.clone() },
            InstrumentWorkerKey { account: "other-account".into(), ..worker.clone() },
            InstrumentWorkerKey { instrument: "other-instrument".into(), ..worker.clone() },
        ] {
            assert!(checkpoint.validate_for_worker(&mismatched).is_err());
        }
        let mut mismatched_schema = checkpoint.clone();
        mismatched_schema.schema.instrument_id = "different-instrument".into();
        assert!(mismatched_schema.validate_for_worker(&worker).is_err());

        let supervisor = InstrumentWorkerSupervisor::new(Some(1), Some(1));
        supervisor.start_worker(worker.clone(), None).await.unwrap();
        let mut signals = supervisor.subscribe_live();
        supervisor.set_adaptive_mechanics_checkpoint(&worker, checkpoint.clone()).await.unwrap();
        // An exact retry is idempotent; a conflicting rewrite for the same
        // event timestamp is rejected instead of overwriting the first result.
        supervisor.set_adaptive_mechanics_checkpoint(&worker, checkpoint.clone()).await.unwrap();
        let mut conflicting = checkpoint.clone();
        conflicting.last_decision.as_mut().unwrap().reason.push_str("_conflict");
        assert!(supervisor.set_adaptive_mechanics_checkpoint(&worker, conflicting).await.is_err());
        let signal = tokio::time::timeout(Duration::from_secs(1), signals.recv())
            .await.unwrap().unwrap();
        assert_eq!(signal.key, worker);
        assert_eq!(signal.payload["execution_authorized"], serde_json::Value::Bool(false));
        assert_eq!(signal.payload["workflow_id"], adaptive_mechanics_workflow_id(&signal.key));
        assert_eq!(signal.payload["decision_at_ms"], serde_json::json!(timestamp));
        supervisor.stop_worker(&signal.key).await.unwrap();
    }

    #[test]
    fn legacy_worker_checkpoint_schemas_migrate_with_empty_activity_accumulator() {
        for legacy_version in [1, 2, 3, 4] {
            let mut legacy = InstrumentWorkerState {
                schema_version: legacy_version,
                ..InstrumentWorkerState::default()
            };
            let worker = key("EURUSD");
            let mut timing = AdaptiveTimingState::new(InstrumentEngineScope {
                broker_id: worker.broker.clone(),
                account_id: worker.account.clone(),
                instrument_id: worker.instrument.clone(),
            }, ActivityUnit::Ticks).unwrap();
            timing.last_bar_sequence = 5;
            timing.last_bar_closed_at_ms = 5_000;
            timing.lifecycle = LearningLifecycle::Validated;
            timing.patterns.insert("legacy-pattern".into(), Default::default());
            legacy.adaptive_timing = Some(timing);
            let mut document = mongodb::bson::to_document(&legacy).unwrap();
            document.remove("provider_activity_threshold");
            document.remove("provider_activity_accumulator");
            let decoded: InstrumentWorkerState = mongodb::bson::from_document(document).unwrap();
            let migrated = migrate_worker_state_schema(decoded).unwrap();
            assert_eq!(migrated.schema_version, 6);
            assert_eq!(migrated.provider_activity_threshold, None);
            assert_eq!(migrated.provider_activity_accumulator, 0.0);
            let migrated_timing = migrated.adaptive_timing.unwrap();
            assert_eq!(migrated_timing.lifecycle, LearningLifecycle::Learning);
            assert_eq!(migrated_timing.last_bar_sequence, 0);
            assert_eq!(migrated_timing.last_bar_close_price, None);
            assert!(migrated_timing.patterns.is_empty());
            assert!(migrated_timing.pending_predictions.is_empty());
        }
        assert!(migrate_worker_state_schema(InstrumentWorkerState {
            schema_version: 99, ..InstrumentWorkerState::default()
        }).is_err());
    }

    #[tokio::test]
    async fn confirmed_position_close_clears_the_worker_timing_link() {
        let supervisor = InstrumentWorkerSupervisor::new(Some(1), Some(1));
        let worker = key("EURUSD");
        supervisor.start_worker(worker.clone(), None).await.unwrap();
        supervisor.set_open_trade_timing(&worker, OpenTradeTiming {
            trade_id: "provider-position-1".into(),
            opening_pattern_key: "pattern-1".into(),
            opening_edge_id: "edge-1".into(),
            opening_model_version: "qoin-adaptive-temporal-v1".into(),
            direction: 1,
            protective_stop_price: 1.05,
        }).await.unwrap();
        supervisor.clear_open_trade_timing(&worker).await.unwrap();
        let snapshot = supervisor.snapshot(&worker).await.unwrap();
        assert!(snapshot.state.open_trade.is_none());
        assert!(snapshot.state.open_trade_timing.is_none());
        assert!(snapshot.state.trade_heartbeat.is_none());
        supervisor.stop_worker(&worker).await.unwrap();
    }

    #[tokio::test]
    async fn open_trade_without_timing_link_requires_exit_instead_of_silently_holding() {
        let supervisor = InstrumentWorkerSupervisor::new(Some(1), Some(1));
        let worker = key("EURUSD");
        let state = InstrumentWorkerState {
            open_trade: Some(serde_json::json!({"trade_id":"provider-position-1"})),
            open_trade_timing: None,
            adaptive_timing: None,
            ..InstrumentWorkerState::default()
        };
        supervisor.start_worker(
            worker.clone(),
            Some(WorkerSnapshot { key: worker.clone(), state }),
        ).await.unwrap();
        assert!(supervisor.timing_exit_required(&worker, 60_000).await.unwrap());
        supervisor.stop_worker(&worker).await.unwrap();
    }

    #[test]
    fn timing_state_is_scoped_and_uses_provider_asset_class_activity_units() {
        let a = key("EURUSD");
        let forex = crate::broker_contract::InstrumentSpec {
            instrument_id: "EURUSD".into(), broker_id: "broker".into(),
            venue_id: "paper".into(), broker_symbol: "EURUSD".into(),
            asset_class: crate::broker_contract::AssetClass::Forex,
            base_currency: Some("EUR".into()), quote_currency: "USD".into(),
            settlement_currency: "USD".into(),
            quantity_unit: crate::broker_contract::QuantityUnit::Lots,
            contract_multiplier: rust_decimal::Decimal::ONE,
            tick_size: rust_decimal::Decimal::new(1, 5),
            quantity_step: rust_decimal::Decimal::new(1, 2),
            minimum_quantity: rust_decimal::Decimal::new(1, 2),
            minimum_notional: None,
            price_currency_to_account_rate: rust_decimal::Decimal::ONE,
            conversion_rate_observed_at_ms: 1,
            derivative_definition: None,
        };
        let mut state = InstrumentWorkerState::default();
        ensure_worker_timing_state(&a, &forex, &mut state).unwrap();
        let timing = state.adaptive_timing.as_ref().unwrap();
        assert_eq!(timing.activity_unit, ActivityUnit::Ticks);
        assert_eq!(timing.scope.broker_id, "broker");
        assert_eq!(timing.scope.account_id, "account");
        assert_eq!(timing.scope.instrument_id, "EURUSD");

        state.provider_activity_accumulator = 0.25;
        state.adaptive_timing.as_mut().unwrap().last_bar_sequence = 4;
        state.adaptive_timing.as_mut().unwrap().patterns.insert("legacy::1".into(), Default::default());
        let mut volume = forex.clone();
        volume.asset_class = crate::broker_contract::AssetClass::Crypto;
        ensure_worker_timing_state(&a, &volume, &mut state).unwrap();
        let volume_timing = state.adaptive_timing.as_ref().unwrap();
        assert_eq!(volume_timing.activity_unit, ActivityUnit::Volume);
        assert_eq!(volume_timing.lifecycle, LearningLifecycle::Learning);
        assert_eq!(volume_timing.last_bar_sequence, 0);
        assert!(volume_timing.patterns.is_empty());
        assert_eq!(state.provider_activity_accumulator, 0.0);
        assert_eq!(state.provider_activity_threshold, Some(0.01));

        state.provider_activity_accumulator = 0.005;
        state.adaptive_timing.as_mut().unwrap().last_bar_sequence = 2;
        volume.minimum_quantity = rust_decimal::Decimal::new(2, 2);
        ensure_worker_timing_state(&a, &volume, &mut state).unwrap();
        assert_eq!(state.provider_activity_threshold, Some(0.02));
        assert_eq!(state.provider_activity_accumulator, 0.0);
        assert_eq!(state.adaptive_timing.as_ref().unwrap().last_bar_sequence, 0);

        let mut other = key("GBPUSD");
        other.account = "other-account".into();
        assert!(ensure_worker_timing_state(&other, &forex, &mut state).is_err());
        assert!(ensure_worker_timing_state(&other, &forex, &mut InstrumentWorkerState::default()).is_err());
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

    #[test]
    fn default_supervisor_capacity_supports_thousands_of_instrument_workers() {
        let supervisor = InstrumentWorkerSupervisor::new(None, None);
        assert!(supervisor.max_active >= 2_000);
        assert_eq!(supervisor.max_active, DEFAULT_MAX_ACTIVE_INSTRUMENTS);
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
    async fn activity_timing_is_worker_local_and_rejects_unobserved_outcomes() {
        let supervisor = InstrumentWorkerSupervisor::new(Some(5), Some(1));
        let a = key("EURUSD");
        let b = key("GBPUSD");
        supervisor.start_worker(a.clone(), None).await.unwrap();
        supervisor.start_worker(b.clone(), None).await.unwrap();
        supervisor.configure_timing(&a, ActivityUnit::Ticks).await.unwrap();
        supervisor.configure_timing(&b, ActivityUnit::Ticks).await.unwrap();

        supervisor.feed_activity_bar(&a, ActivityBar {
            sequence: 1, closed_at_ms: 1_000, unit: ActivityUnit::Ticks,
            activity: 100.0, close_price: 1.10,
        }).await.unwrap();
        supervisor.record_timing_prediction(&a, TimingPrediction {
            prediction_id: "prediction-a1".into(),
            edge_id: "edge-a".into(),
            pattern_key: "pattern-a".into(),
            relationship_fingerprint: "relationship-a".into(),
            model_version: "adaptive-mechanics-v1".into(),
            mechanics_score: 0.5,
            decision_bar: 1,
            decision_ts_ms: 1_000,
            label_due_at_ms: 1_500,
            reference_price: 1.10,
            pass_id: 0,
            independence_key: "sample-a1".into(),
            direction: 1,
            baseline_direction: 1,
            expected_move_bps: 5.0,
            transaction_cost_bps: 1.0,
            transaction_cost_verified: true,
        }).await.unwrap();

        // An outcome cannot be scored merely because its timestamp is later;
        // the later provider-derived activity bar must first be observed.
        assert!(supervisor.score_timing_outcome(&a, "prediction-a1".into(), 2, 10.0).await.is_err());
        supervisor.feed_activity_bar(&a, ActivityBar {
            sequence: 2, closed_at_ms: 2_000, unit: ActivityUnit::Ticks,
            activity: 120.0, close_price: 1.101,
        }).await.unwrap();
        let outcome = supervisor.score_timing_outcome(&a, "prediction-a1".into(), 2, 10.0).await.unwrap();
        assert_eq!(outcome.net_edge_bps, 9.0);

        let state_a = supervisor.snapshot(&a).await.unwrap().state;
        let state_b = supervisor.snapshot(&b).await.unwrap().state;
        assert_eq!(state_a.adaptive_timing.as_ref().unwrap().last_bar_sequence, 2);
        assert_eq!(state_b.adaptive_timing.as_ref().unwrap().last_bar_sequence, 0);
        assert!(state_b.adaptive_timing.as_ref().unwrap().pending_predictions.is_empty());
        supervisor.stop_worker(&a).await.unwrap();
        supervisor.stop_worker(&b).await.unwrap();
    }

    #[tokio::test]
    async fn open_trade_stop_can_only_tighten_and_heartbeat_does_not_gate_exits() {
        let supervisor = InstrumentWorkerSupervisor::new(Some(1), Some(1));
        let a = key("EURUSD");
        supervisor.start_worker(a.clone(), None).await.unwrap();
        supervisor.configure_timing(&a, ActivityUnit::Ticks).await.unwrap();
        supervisor.set_open_trade_timing(&a, OpenTradeTiming {
            trade_id: "trade-a".into(),
            opening_pattern_key: "pattern-a".into(),
            opening_edge_id: "edge-a".into(),
            opening_model_version: "adaptive-mechanics-v1".into(),
            direction: 1,
            protective_stop_price: 1.0900,
        }).await.unwrap();
        assert!(supervisor.tighten_open_trade_stop(&a, 1.0950).await.unwrap());
        assert!(!supervisor.tighten_open_trade_stop(&a, 1.0920).await.unwrap());
        assert!(supervisor.timing_exit_required(&a, 30_000).await.unwrap());
        let state = supervisor.snapshot(&a).await.unwrap().state;
        assert_eq!(state.open_trade_timing.unwrap().protective_stop_price, 1.0950);
        supervisor.stop_worker(&a).await.unwrap();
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


    fn provider_event(
        venue: &str, symbol: &str, event_id: &str, ts_ms: i64,
        event_type: &str, price: f64, size: Option<f64>,
    ) -> crate::MarketEvent {
        crate::MarketEvent {
            event_id: event_id.into(), venue: venue.into(), symbol: symbol.into(),
            event_type: event_type.into(), ts_ms, price: Some(price), size,
            side: None, bid: None, ask: None, bid_size: None, ask_size: None,
            funding_rate: None, open_interest: None, liquidation_side: None,
        }
    }

    #[test]
    fn provider_event_routing_uses_validated_venue_and_native_symbol_metadata() {
        let worker = InstrumentWorkerKey {
            owner: "owner".into(), broker: "exness".into(),
            account: "account".into(), instrument: "qoin:EURUSD".into(),
        };
        let spec = crate::broker_contract::InstrumentSpec {
            instrument_id: "qoin:EURUSD".into(), broker_id: "exness".into(),
            venue_id: "exness-feed".into(), broker_symbol: "EUR/USD".into(),
            asset_class: crate::broker_contract::AssetClass::Forex,
            base_currency: Some("EUR".into()), quote_currency: "USD".into(),
            settlement_currency: "USD".into(),
            quantity_unit: crate::broker_contract::QuantityUnit::Lots,
            contract_multiplier: rust_decimal::Decimal::ONE,
            tick_size: rust_decimal::Decimal::new(1, 5),
            quantity_step: rust_decimal::Decimal::new(1, 2),
            minimum_quantity: rust_decimal::Decimal::new(1, 2),
            minimum_notional: None,
            price_currency_to_account_rate: rust_decimal::Decimal::ONE,
            conversion_rate_observed_at_ms: 1,
            derivative_definition: None,
        };
        let mut state = InstrumentWorkerState::default();
        ensure_worker_timing_state(&worker, &spec, &mut state).unwrap();
        assert_eq!(state.adaptive_timing.as_ref().unwrap().scope.instrument_id, "qoin:EURUSD");
        let native = provider_event("exness-feed", "EUR/USD", "native-tick", 1_000, "trade", 1.1, Some(1.0));
        assert!(apply_provider_activity_event(&worker, &mut state, &native).unwrap());
        let broker_alias = provider_event("exness", "catalogue-symbol", "wrong-alias", 1_001, "book", 1.1, None);
        assert!(!apply_provider_activity_event(&worker, &mut state, &broker_alias).unwrap());
    }

    #[test]
    fn provider_forex_trade_ticks_ignore_quotes_duplicates_and_out_of_order_events() {
        let worker = key("EURUSD");
        let mut state = InstrumentWorkerState {
            adaptive_timing: Some(AdaptiveTimingState::new(
                InstrumentEngineScope { broker_id: worker.broker.clone(), account_id: worker.account.clone(),
                    instrument_id: worker.instrument.clone() }, ActivityUnit::Ticks,
            ).unwrap()),
            provider_activity_threshold: Some(1.0),
            provider_venue_id: Some(worker.broker.clone()),
            provider_native_symbol: Some(worker.instrument.clone()),
            ..InstrumentWorkerState::default()
        };
        let quote = provider_event("broker", "EURUSD", "quote-1", 999, "book", 1.08, None);
        assert!(!apply_provider_activity_event(&worker, &mut state, &quote).unwrap());
        let mark = provider_event("broker", "EURUSD", "mark-1", 999, "mark_price", 1.08, None);
        assert!(!apply_provider_activity_event(&worker, &mut state, &mark).unwrap());
        assert_eq!(state.adaptive_timing.as_ref().unwrap().last_bar_sequence, 0);

        let first = provider_event("broker", "EURUSD", "tick-1", 1_000, "trade", 1.08, Some(1.0));
        assert!(apply_provider_activity_event(&worker, &mut state, &first).unwrap());
        assert!(!apply_provider_activity_event(&worker, &mut state, &first).unwrap());
        let late = provider_event("broker", "EURUSD", "tick-late", 999, "trade", 1.07, Some(1.0));
        assert!(!apply_provider_activity_event(&worker, &mut state, &late).unwrap());
        let next = provider_event("broker", "EURUSD", "tick-2", 1_001, "tick", 1.09, None);
        assert!(apply_provider_activity_event(&worker, &mut state, &next).unwrap());
        let timing = state.adaptive_timing.as_ref().unwrap();
        assert_eq!(timing.last_bar_sequence, 2);
        assert_eq!(state.provider_activity_cursor.as_ref().unwrap().recent_event_ids.len(), 2);
        assert_eq!(timing.outcomes.len(), 0);
        assert_eq!(timing.pending_predictions.len(), 0);
    }

    #[tokio::test]
    async fn poke_owned_mechanics_draft_is_attached_to_its_exact_bar_and_never_promotes_unverified_costs() {
        let supervisor = InstrumentWorkerSupervisor::new(Some(1), Some(1));
        let mut worker = key("EURUSD");
        worker.account = "poke:cycle-a".into();
        let initial_state = InstrumentWorkerState {
            adaptive_timing: Some(AdaptiveTimingState::new(
                InstrumentEngineScope { broker_id: worker.broker.clone(), account_id: worker.account.clone(),
                    instrument_id: worker.instrument.clone() }, ActivityUnit::Ticks,
            ).unwrap()),
            provider_activity_threshold: Some(1.0),
            provider_venue_id: Some(worker.broker.clone()),
            provider_native_symbol: Some(worker.instrument.clone()),
            ..InstrumentWorkerState::default()
        };
        supervisor.start_worker(worker.clone(), Some(WorkerSnapshot {
            key: worker.clone(), state: initial_state,
        })).await.unwrap();
        supervisor.configure_timing(&worker, ActivityUnit::Ticks).await.unwrap();

        let first_bar = supervisor.feed_provider_activity_event_with_result(&worker,
            provider_event("broker", "EURUSD", "trade-1", 1_000, "trade", 1.0, Some(1.0))
        ).await.unwrap();
        assert!(first_bar.accepted && first_bar.bar_completed);
        assert_eq!(first_bar.bar_sequence, 1);
        assert_eq!(first_bar.closed_at_ms, 1_000);

        let draft = TimingPredictionDraft {
            schema_version: 4,
            prediction_id: "mechanics-decision-1".into(),
            edge_id: "edge-1".into(),
            pattern_key: "relationship-fingerprint-1".into(),
            relationship_fingerprint: "relationship-fingerprint-1".into(),
            model_version: "qoin-adaptive-temporal-v1".into(),
            mechanics_score: 0.72,
            decision_bar: 1,
            decision_ts_ms: 1_000,
            label_due_at_ms: 2_000,
            reference_price: 1.0,
            pass_id: 0,
            independence_key: "mechanics-decision-1".into(),
            direction: 1,
            baseline_direction: 0,
            expected_move_bps: 12.0,
            transaction_cost_bps: 1.0,
            transaction_cost_verified: false,
        };
        assert!(supervisor.record_mechanics_timing_draft(&worker, draft).await.unwrap());

        // A genuinely later bar before the Mechanics label horizon is not enough.
        assert!(supervisor.feed_provider_activity_event(&worker,
            provider_event("broker", "EURUSD", "trade-2", 1_999, "trade", 1.0005, Some(1.0))
        ).await.unwrap());
        assert!(supervisor.snapshot(&worker).await.unwrap().state.adaptive_timing
            .as_ref().unwrap().outcomes.is_empty());

        // The label is scored only when a later provider trade reaches its due time.
        assert!(supervisor.feed_provider_activity_event(&worker,
            provider_event("broker", "EURUSD", "trade-3", 2_000, "trade", 1.001, Some(1.0))
        ).await.unwrap());
        let timing = supervisor.snapshot(&worker).await.unwrap().state.adaptive_timing.unwrap();
        assert_eq!(timing.outcomes.len(), 1);
        assert_eq!(timing.outcomes[0].outcome_bar, 3);
        assert!((timing.outcomes[0].realized_move_bps - 10.0).abs() < 1e-9);
        assert!((timing.outcomes[0].net_edge_bps - 9.0).abs() < 1e-9);
        assert!(!timing.outcomes[0].transaction_cost_verified);
        assert!(!timing.entry_eligible_for_pattern(
            "relationship-fingerprint-1", "qoin-adaptive-temporal-v1", "edge-1",
            1, 2_000, 60_000, true, &AdaptiveTimingConfig::default(),
        ), "unverified spread-only cost evidence must never promote a timing entry");
        assert!(timing.pending_predictions.is_empty());
        supervisor.stop_worker(&worker).await.unwrap();
    }

    #[test]
    fn provider_volume_bars_aggregate_actual_trade_size_and_preserve_mechanics_version() {
        let worker = key("BTCUSDT");
        let mut state = InstrumentWorkerState {
            provider_activity_threshold: Some(0.5),
            adaptive_timing: Some(AdaptiveTimingState::new(
                InstrumentEngineScope { broker_id: worker.broker.clone(), account_id: worker.account.clone(),
                    instrument_id: worker.instrument.clone() }, ActivityUnit::Volume,
            ).unwrap()),
            ..InstrumentWorkerState::default()
        };

        // Partial traded volume is checkpointable but is not a completed bar.
        let first = provider_event("broker", "BTCUSDT", "trade-1", 2_000, "trade", 50_000.0, Some(0.25));
        assert!(apply_provider_activity_event(&worker, &mut state, &first).unwrap());
        assert_eq!(state.adaptive_timing.as_ref().unwrap().last_bar_sequence, 0);
        assert_eq!(state.provider_activity_accumulator, 0.25);

        let book = provider_event("broker", "BTCUSDT", "book-2", 2_000, "book", 50_001.0, None);
        assert!(!apply_provider_activity_event(&worker, &mut state, &book).unwrap());
        let second = provider_event("broker", "BTCUSDT", "trade-2", 2_001, "trade", 50_100.0, Some(0.5));
        assert!(apply_provider_activity_event(&worker, &mut state, &second).unwrap());
        let timing = state.adaptive_timing.as_mut().unwrap();
        assert_eq!(timing.last_bar_sequence, 1);
        assert_eq!(timing.activity_unit, ActivityUnit::Volume);
        assert_eq!(timing.outcomes.len(), 0);
        assert_eq!(state.provider_activity_accumulator, 0.0);
        timing.record_prediction(TimingPrediction {
            prediction_id: "mechanics-p1".into(), edge_id: "edge-a".into(),
            pattern_key: "edge-a".into(), relationship_fingerprint: "relationship-a".into(),
            model_version: "mechanics-existing-v17".into(), mechanics_score: 0.5, decision_bar: 1,
            decision_ts_ms: 2_001, label_due_at_ms: 2_002, reference_price: 50_100.0,
            pass_id: 0, independence_key: "sample-1".into(), direction: 1,
            baseline_direction: 0, expected_move_bps: 10.0, transaction_cost_bps: 1.0,
            transaction_cost_verified: true,
        }).unwrap();

        let third = provider_event("broker", "BTCUSDT", "trade-3", 2_002, "trade", 50_150.0, Some(0.5));
        assert!(apply_provider_activity_event(&worker, &mut state, &third).unwrap());
        let outcomes = state.adaptive_timing.as_mut().unwrap()
            .score_due_predictions(2_002, 50_150.0, &AdaptiveTimingConfig::default()).unwrap();
        assert_eq!(outcomes.len(), 1);
        assert_eq!(outcomes[0].model_version, "mechanics-existing-v17");
        assert_eq!(outcomes[0].outcome_bar, 2);
        assert_eq!(state.adaptive_timing.as_ref().unwrap().outcomes.len(), 1);
        assert_eq!(state.adaptive_timing.as_ref().unwrap().last_bar_close_price, Some(50_150.0));
    }
}


#[cfg(test)]
mod poke_provider_event_tests {
    use super::*;
    use crate::adaptive_timing::{ActivityUnit, AdaptiveTimingState, InstrumentEngineScope};

    fn event(id: &str, ts_ms: i64, event_type: &str) -> crate::MarketEvent {
        crate::MarketEvent {
            event_id: id.to_owned(), venue: "venue-a".into(), symbol: "BTCUSDT".into(),
            event_type: event_type.to_owned(), ts_ms, price: None, size: None, side: None,
            bid: Some(99.9), ask: Some(100.1), bid_size: Some(1.0), ask_size: Some(1.0),
            funding_rate: None, open_interest: None, liquidation_side: None,
        }
    }

    #[tokio::test]
    async fn poke_worker_accepts_events_only_for_its_leased_instrument() {
        let supervisor = InstrumentWorkerSupervisor::new(Some(4), Some(1));
        let key = InstrumentWorkerKey {
            owner: "owner-a".into(), broker: "venue-a".into(),
            account: "poke:cycle-a".into(), instrument: "BTCUSDT".into(),
        };
        assert!(supervisor.ensure_poke_worker(key.clone(), ActivityUnit::Ticks, None).await.unwrap());
        assert!(supervisor.owns_worker_lease(&key).await);

        let accepted = supervisor.feed_poke_provider_event(&key, event("quote-1", 1_000, "book")).await.unwrap();
        assert!(accepted.accepted);

        let mut foreign = event("foreign-quote", 2_000, "book");
        foreign.symbol = "ETHUSDT".into();
        let rejected = supervisor.feed_poke_provider_event(&key, foreign).await.unwrap();
        assert!(!rejected.accepted);

        assert!(supervisor.stop_worker(&key).await.unwrap());
        assert!(!supervisor.owns_worker_lease(&key).await);
    }

    #[test]
    fn volume_worker_accepts_book_quotes_for_poke_execution_without_volume_bars() {
        let key = InstrumentWorkerKey {
            owner: "owner-volume".into(), broker: "venue-a".into(),
            account: "poke:cycle-volume".into(), instrument: "BTCUSDT".into(),
        };
        let scope = InstrumentEngineScope {
            broker_id: key.broker.clone(), account_id: key.account.clone(),
            instrument_id: key.instrument.clone(),
        };
        let mut state = InstrumentWorkerState::default();
        state.provider_activity_threshold = Some(25.0);
        state.adaptive_timing = Some(AdaptiveTimingState::new(scope, ActivityUnit::Volume).unwrap());
        let quote = event("volume-quote", 1_000, "book");
        assert!(apply_provider_activity_event(&key, &mut state, &quote).unwrap());
        assert_eq!(state.adaptive_timing.as_ref().unwrap().last_bar_sequence, 0);
    }

    #[test]
    fn book_quote_refreshes_poke_worker_heartbeat_without_creating_a_trade_bar() {
        let key = InstrumentWorkerKey {
            owner: "owner-a".into(), broker: "venue-a".into(),
            account: "poke:cycle-a".into(), instrument: "BTCUSDT".into(),
        };
        let scope = InstrumentEngineScope {
            broker_id: key.broker.clone(), account_id: key.account.clone(),
            instrument_id: key.instrument.clone(),
        };
        let mut state = InstrumentWorkerState::default();
        state.adaptive_timing = Some(AdaptiveTimingState::new(scope, ActivityUnit::Ticks).unwrap());
        let quote = event("quote-1", 1_000, "book");
        assert!(apply_provider_activity_event(&key, &mut state, &quote).unwrap());
        assert_eq!(state.provider_activity_cursor.as_ref().unwrap().last_event_ts_ms, 1_000);
        assert_eq!(state.adaptive_timing.as_ref().unwrap().last_bar_sequence, 0);
        assert!(!apply_provider_activity_event(&key, &mut state, &quote).unwrap());

        let trade = event("trade-1", 2_000, "trade");
        assert!(apply_provider_activity_event(&key, &mut state, &trade).unwrap());
        assert_eq!(state.adaptive_timing.as_ref().unwrap().last_bar_sequence, 1);
    }
}


#[cfg(test)]
mod adaptive_mechanics_worker_scope_tests {
    use super::*;

    #[test]
    fn adaptive_checkpoint_is_bound_to_exact_worker_identity() {
        let key = InstrumentWorkerKey {
            owner: "owner-a".into(), broker: "binance".into(),
            account: "account-a".into(), instrument: "BTCUSDT".into(),
        };
        let metadata = crate::adaptive_mechanics::InstrumentFeatureMetadata {
            instrument_id: "canonical-btc-usdt".into(), venue_id: "binance_usdm".into(),
            market_type: "derivatives".into(), supported_variable_keys: vec!["order_flow_imbalance".into()],
        };
        let capability = crate::adaptive_mechanics::ProviderVariableCapability {
            key: "order_flow_imbalance".into(), label: "Order flow".into(),
            source: "provider:order-flow".into(), prior_directional_weight: 0.5, enabled: true,
        };
        let schema = crate::adaptive_mechanics::discover_adaptive_schema(&metadata, &[capability]).unwrap();
        let relationship_state = crate::adaptive_mechanics::AdaptiveRelationshipState::new(&schema).unwrap();
        let checkpoint = AdaptiveMechanicsWorkerCheckpoint {
            owner_uid: key.owner.clone(), broker_id: key.broker.clone(),
            account_id: key.account.clone(), worker_instrument_id: key.instrument.clone(),
            schema, relationship_state, last_decision: None, last_decision_at_ms: None,
            edge_lifecycle: None,
            hierarchy_workflow_id: adaptive_mechanics_workflow_id(&key),
        };
        assert!(checkpoint.validate_for_worker(&key).is_ok());
        let mut other = key.clone();
        other.owner = "owner-b".into();
        assert!(checkpoint.validate_for_worker(&other).is_err());
        other = key.clone();
        other.broker = "alpaca".into();
        assert!(checkpoint.validate_for_worker(&other).is_err());
        other = key.clone();
        other.account = "account-b".into();
        assert!(checkpoint.validate_for_worker(&other).is_err());
        other = key.clone();
        other.instrument = "ETHUSDT".into();
        assert!(checkpoint.validate_for_worker(&other).is_err());
    }

    #[test]
    fn worker_schema_v6_migration_does_not_seed_shared_adaptive_state() {
        let mut legacy = InstrumentWorkerState::default();
        legacy.schema_version = 5;
        legacy.adaptive_mechanics = None;
        let migrated = migrate_worker_state_schema(legacy).unwrap();
        assert_eq!(migrated.schema_version, 6);
        assert!(migrated.adaptive_mechanics.is_none());
    }
}
