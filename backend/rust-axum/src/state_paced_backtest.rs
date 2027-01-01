//! Window-at-a-time state-paced backtesting.
//! Edge lifecycle transitions and calibration outcomes advance only in event order.
//! This runner shares the live Welford/Chan accumulators and never buffers a
//! second ReplayState history. Historical fixtures are synthetic until B-001
//! is resolved; LiveStream is the common event-source boundary.
use std::collections::VecDeque;

use async_trait::async_trait;
use futures_util::TryStreamExt;
use mongodb::{
    bson::{doc, Document},
    options::{FindOptions, UpdateOptions},
    Collection,
};
use qoin_vector_engine::{decide as decide_signal, EngineConfig, ForceObservation};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{
    adaptive_mechanics::{
        discover_adaptive_schema, evaluate_adaptive_snapshot, AdaptiveMechanicsConfig,
        AdaptiveRelationshipState, AdaptiveVariableObservation, AdaptiveWindowSnapshot,
        EvidenceReadiness, InstrumentFeatureMetadata, ProviderVariableCapability,
        ADAPTIVE_WINDOW_DURATION_MS,
    },
    handlers::{apply, event_follows_state},
    market_data_quality::DatasetDigest,
    state_paced::{
        weighted_entry_signal, BacktestDataMode, BacktestRun, FlowSide, MomentAccumulator,
        StatePacedConfig, WeightedEntryTrace, WindowRing,
    },
    MarketEvent, SymbolState,
};

/// Resolve the exact instrument identity and market class used by live ingestion.
/// Provider names and symbol spelling are never allowed to select a mechanics profile.
pub(crate) async fn resolve_canonical_market_instrument(
    definitions: &Collection<Document>,
    venue: &str,
    symbol: &str,
) -> Result<crate::market_instrument::InstrumentDefinition, String> {
    if venue.trim().is_empty() || symbol.trim().is_empty() {
        return Err("canonical market instrument requires a venue and native symbol".to_owned());
    }
    let document = definitions
        .find_one(doc! { "venue_id": venue, "native_symbol": symbol }, None)
        .await
        .map_err(|error| format!("canonical market instrument lookup failed: {error}"))?
        .ok_or_else(|| {
            format!("no canonical market instrument is registered for {venue}:{symbol}")
        })?;
    let definition: crate::market_instrument::InstrumentDefinition =
        mongodb::bson::from_document(document)
            .map_err(|error| format!("canonical market instrument is invalid: {error}"))?;
    definition
        .validate()
        .map_err(|error| format!("canonical market instrument failed validation: {error}"))?;
    if definition.venue_id != venue || definition.native_symbol != symbol {
        return Err(
            "canonical market instrument lookup returned a different venue or native symbol"
                .to_owned(),
        );
    }
    Ok(definition)
}

pub(crate) async fn register_or_resolve_canonical_market_instrument(
    definitions: &Collection<Document>,
    definition: crate::market_instrument::InstrumentDefinition,
) -> Result<crate::market_instrument::InstrumentDefinition, String> {
    definition
        .validate()
        .map_err(|error| format!("provider instrument definition failed validation: {error}"))?;
    let filter = doc! {
        "venue_id": &definition.venue_id,
        "native_symbol": &definition.native_symbol,
    };
    if let Some(existing) = definitions
        .find_one(filter.clone(), None)
        .await
        .map_err(|error| format!("canonical instrument lookup failed: {error}"))?
    {
        let existing: crate::market_instrument::InstrumentDefinition =
            mongodb::bson::from_document(existing)
                .map_err(|error| format!("stored canonical instrument is invalid: {error}"))?;
        existing
            .validate()
            .map_err(|error| format!("stored canonical instrument failed validation: {error}"))?;
        if existing != definition {
            return Err(
                "stored canonical instrument conflicts with the authenticated provider specification"
                    .to_owned(),
            );
        }
        return Ok(existing);
    }
    let document = mongodb::bson::to_document(&definition)
        .map_err(|error| format!("canonical instrument serialization failed: {error}"))?;
    definitions
        .replace_one(
            filter,
            document,
            Some(
                mongodb::options::ReplaceOptions::builder()
                    .upsert(true)
                    .build(),
            ),
        )
        .await
        .map_err(|error| format!("canonical instrument registration failed: {error}"))?;
    resolve_canonical_market_instrument(
        definitions,
        &definition.venue_id,
        &definition.native_symbol,
    )
    .await
}

pub(crate) fn market_profile_for_definition(
    definition: &crate::market_instrument::InstrumentDefinition,
) -> Result<qoin_vector_engine::MarketProfile, String> {
    use crate::market_instrument::MarketClass;
    match definition.market_class {
        MarketClass::Forex => Ok(qoin_vector_engine::MarketProfile::Forex),
        MarketClass::Equity | MarketClass::Etf => Ok(qoin_vector_engine::MarketProfile::Stocks),
        MarketClass::CryptoSpot => Ok(qoin_vector_engine::MarketProfile::CryptoSpot),
        class if class.is_derivative() => Ok(qoin_vector_engine::MarketProfile::Derivatives),
        _ => Err(
            "canonical instrument class has no registered live adaptive mechanics profile"
                .to_owned(),
        ),
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct WindowSourceMetadata {
    /// Provider identity is provenance, not an engine or venue selector.
    pub provider: String,
    /// Optional immutable provider dataset/manifest identity.
    pub dataset_id: Option<String>,
    pub symbol: String,
    pub venue: String,
    #[serde(default)]
    pub instrument_id: Option<String>,
    #[serde(default)]
    pub market_profile: Option<qoin_vector_engine::MarketProfile>,
    pub data_mode: BacktestDataMode,
    pub range_start_ms: Option<i64>,
    pub range_end_ms: Option<i64>,
}

#[async_trait]
pub(crate) trait WindowSource: Send {
    fn metadata(&self) -> &WindowSourceMetadata;
    async fn next_event(&mut self) -> Result<Option<MarketEvent>, String>;
}

#[allow(dead_code)] // Optional live-source adapter; production wiring is provider-specific.
#[async_trait]
pub(crate) trait LiveStream: Send {
    async fn next_event(&mut self) -> Result<Option<MarketEvent>, String>;
}

/// Adapts a live event stream to the same source interface used by history.
#[allow(dead_code)]
pub(crate) struct LiveWindowSource<S: LiveStream> {
    metadata: WindowSourceMetadata,
    stream: S,
    last_order_key: Option<(i64, String)>,
}

#[allow(dead_code)]
impl<S: LiveStream> LiveWindowSource<S> {
    pub(crate) fn new(metadata: WindowSourceMetadata, stream: S) -> Result<Self, String> {
        if metadata.provider.trim().is_empty()
            || metadata.symbol.trim().is_empty()
            || metadata.venue.trim().is_empty()
        {
            return Err("live window source requires a provider, symbol and venue".to_owned());
        }
        Ok(Self {
            metadata,
            stream,
            last_order_key: None,
        })
    }
}

#[async_trait]
impl<S: LiveStream> WindowSource for LiveWindowSource<S> {
    fn metadata(&self) -> &WindowSourceMetadata {
        &self.metadata
    }

    async fn next_event(&mut self) -> Result<Option<MarketEvent>, String> {
        let Some(event) = self.stream.next_event().await? else {
            return Ok(None);
        };
        validate_source_event(&event, &self.metadata)?;
        let key = (event.ts_ms, event.event_id.clone());
        if self
            .last_order_key
            .as_ref()
            .is_some_and(|previous| key <= *previous)
        {
            return Err(
                "live stream events must be strictly ordered by timestamp and event ID".to_owned(),
            );
        }
        self.last_order_key = Some(key);
        Ok(Some(event))
    }
}

/// Provider-neutral contract for bounded historical data streams.
/// Implementations fetch pages from a licensed/provider API and yield canonical
/// MarketEvent values in strict event-time order. They must not persist raw
/// events in MongoDB or buffer an entire requested date range in memory.
#[async_trait]
pub(crate) trait HistoricalStream: Send {
    async fn next_event(&mut self) -> Result<Option<MarketEvent>, String>;
}

/// A bounded in-memory tape captured during the same provider pass that
/// produces state-paced decisions. The tape is consumed by simulated execution;
/// it is never persisted as raw market history.
pub(crate) type CapturedEventBuffer = std::sync::Arc<std::sync::Mutex<Vec<MarketEvent>>>;

pub(crate) fn new_captured_event_buffer() -> CapturedEventBuffer {
    std::sync::Arc::new(std::sync::Mutex::new(Vec::new()))
}

pub(crate) fn take_captured_events(
    buffer: CapturedEventBuffer,
) -> Result<Vec<MarketEvent>, String> {
    let mutex = std::sync::Arc::try_unwrap(buffer)
        .map_err(|_| "historical event capture is still in use".to_owned())?;
    mutex
        .into_inner()
        .map_err(|_| "historical event capture lock was poisoned".to_owned())
}

pub(crate) struct CapturingHistoricalStream<S: HistoricalStream> {
    inner: S,
    captured: CapturedEventBuffer,
}

impl<S: HistoricalStream> CapturingHistoricalStream<S> {
    pub(crate) fn new(inner: S, captured: CapturedEventBuffer) -> Self {
        Self { inner, captured }
    }
}

#[async_trait]
impl<S: HistoricalStream> HistoricalStream for CapturingHistoricalStream<S> {
    async fn next_event(&mut self) -> Result<Option<MarketEvent>, String> {
        let event = self.inner.next_event().await?;
        if let Some(event) = event.as_ref() {
            self.captured
                .lock()
                .map_err(|_| "historical event capture lock was poisoned".to_owned())?
                .push(event.clone());
        }
        Ok(event)
    }
}

/// Adapts any provider's historical stream to the exact WindowSource consumed
/// by the authoritative state-paced runner. Provider-specific authentication,
/// pagination and rate limiting stay outside the engine.
pub(crate) struct StreamingHistoricalWindowSource<S: HistoricalStream> {
    metadata: WindowSourceMetadata,
    stream: S,
    last_order_key: Option<(i64, String)>,
    max_events: i64,
    events_returned: i64,
    usable_events_seen: bool,
    trade_events_seen: bool,
}

impl<S: HistoricalStream> StreamingHistoricalWindowSource<S> {
    pub(crate) fn new(
        metadata: WindowSourceMetadata,
        stream: S,
        max_events: i64,
    ) -> Result<Self, String> {
        let (Some(from_ms), Some(to_ms)) = (metadata.range_start_ms, metadata.range_end_ms) else {
            return Err("streaming historical source requires a bounded time range".to_owned());
        };
        if metadata.provider.trim().is_empty()
            || metadata.symbol.trim().is_empty()
            || metadata.venue.trim().is_empty()
            || from_ms <= 0
            || to_ms <= from_ms
            || !(1..=1_000_000).contains(&max_events)
        {
            return Err(
                "streaming historical source metadata or event limit is invalid".to_owned(),
            );
        }
        Ok(Self {
            metadata,
            stream,
            last_order_key: None,
            max_events,
            events_returned: 0,
            usable_events_seen: false,
            trade_events_seen: false,
        })
    }
}

#[async_trait]
impl<S: HistoricalStream> WindowSource for StreamingHistoricalWindowSource<S> {
    fn metadata(&self) -> &WindowSourceMetadata {
        &self.metadata
    }

    async fn next_event(&mut self) -> Result<Option<MarketEvent>, String> {
        let Some(event) = self.stream.next_event().await? else {
            if self.metadata.data_mode == BacktestDataMode::TradeLevel && !self.trade_events_seen {
                return Err(
                    "provider stream contains no verified trade-level observations".to_owned(),
                );
            }
            if !self.usable_events_seen {
                return Err(
                    "provider stream contains no usable price or quote observations".to_owned(),
                );
            }
            return Ok(None);
        };
        if self.events_returned >= self.max_events {
            return Err("historical provider stream exceeds max_events; narrow the range or raise the bounded limit".to_owned());
        }
        validate_source_event(&event, &self.metadata)?;
        if self
            .metadata
            .range_start_ms
            .is_some_and(|start| event.ts_ms < start)
            || self
                .metadata
                .range_end_ms
                .is_some_and(|end| event.ts_ms > end)
        {
            return Err("provider stream event is outside the requested time range".to_owned());
        }
        let (usable, trade) = validate_event_mode(&event, self.metadata.data_mode)?;
        self.usable_events_seen |= usable;
        self.trade_events_seen |= trade;
        let key = (event.ts_ms, event.event_id.clone());
        if self
            .last_order_key
            .as_ref()
            .is_some_and(|previous| key <= *previous)
        {
            return Err(
                "historical provider stream must be strictly ordered by timestamp and event ID"
                    .to_owned(),
            );
        }
        self.last_order_key = Some(key);
        self.events_returned += 1;
        Ok(Some(event))
    }
}

/// In-memory historical source used by deterministic synthetic fixtures.
/// It is also the adapter boundary for a future licensed trade-level source.
#[allow(dead_code)]
pub(crate) struct HistoricalWindowSource {
    metadata: WindowSourceMetadata,
    events: VecDeque<MarketEvent>,
}

#[allow(dead_code)]
impl HistoricalWindowSource {
    pub(crate) fn new(
        mut events: Vec<MarketEvent>,
        data_mode: BacktestDataMode,
    ) -> Result<Self, String> {
        if events.is_empty() {
            return Err("historical window source requires at least one event".to_owned());
        }
        events.sort_by(|left, right| {
            left.ts_ms
                .cmp(&right.ts_ms)
                .then_with(|| left.event_id.cmp(&right.event_id))
        });
        let symbol = events[0].symbol.clone();
        let venue = events[0].venue.clone();
        let mut previous_key: Option<(i64, String)> = None;
        for event in &events {
            let metadata = WindowSourceMetadata {
                provider: if data_mode == BacktestDataMode::Synthetic {
                    "synthetic_fixture".to_owned()
                } else {
                    "in_memory".to_owned()
                },
                dataset_id: None,
                symbol: symbol.clone(),
                venue: venue.clone(),
                instrument_id: None,
                market_profile: None,
                data_mode,
                range_start_ms: None,
                range_end_ms: None,
            };
            validate_source_event(event, &metadata)?;
            let key = (event.ts_ms, event.event_id.clone());
            if previous_key
                .as_ref()
                .is_some_and(|previous| key <= *previous)
            {
                return Err("historical source contains duplicate event ordering keys".to_owned());
            }
            previous_key = Some(key);
        }
        let range_start_ms = events.first().map(|event| event.ts_ms);
        let range_end_ms = events.last().map(|event| event.ts_ms);
        Ok(Self {
            metadata: WindowSourceMetadata {
                provider: if data_mode == BacktestDataMode::Synthetic {
                    "synthetic_fixture".to_owned()
                } else {
                    "in_memory".to_owned()
                },
                dataset_id: None,
                symbol,
                venue,
                instrument_id: None,
                market_profile: None,
                data_mode,
                range_start_ms,
                range_end_ms,
            },
            events: events.into(),
        })
    }
}

/// Read-only, provider-neutral MongoDB source for immutable historical events.
/// The caller chooses the provider/dataset; this adapter only enforces the
/// common event contract and never calls a provider API or writes to MongoDB.
#[allow(dead_code)]
pub(crate) struct MongoHistoricalWindowSource {
    metadata: WindowSourceMetadata,
    cursor: mongodb::Cursor<Document>,
    last_order_key: Option<(i64, String)>,
    max_events: i64,
    events_returned: i64,
    usable_events_seen: bool,
    trade_events_seen: bool,
}

fn validate_event_mode(
    event: &MarketEvent,
    mode: BacktestDataMode,
) -> Result<(bool, bool), String> {
    match mode {
        BacktestDataMode::TradeLevel if event.event_type == "trade" => {
            if !event
                .size
                .is_some_and(|size| size.is_finite() && size > 0.0)
                || !matches!(event.side.as_deref(), Some("buy" | "sell"))
            {
                return Err("trade-level dataset contains a trade without positive observed size and explicit buy/sell aggressor side".to_owned());
            }
            Ok((true, true))
        }
        BacktestDataMode::TradeLevel | BacktestDataMode::Proxy => Ok((
            event.price.is_some() || (event.bid.is_some() && event.ask.is_some()),
            false,
        )),
        BacktestDataMode::Synthetic => {
            Err("historical provider source cannot be used for synthetic data".to_owned())
        }
    }
}

#[allow(dead_code)]
impl MongoHistoricalWindowSource {
    pub(crate) async fn new(
        events: Collection<Document>,
        metadata: WindowSourceMetadata,
        max_events: i64,
    ) -> Result<Self, String> {
        let (Some(from_ms), Some(to_ms)) = (metadata.range_start_ms, metadata.range_end_ms) else {
            return Err("Mongo historical source requires a bounded time range".to_owned());
        };
        if metadata.provider.trim().is_empty()
            || metadata.symbol.trim().is_empty()
            || metadata.venue.trim().is_empty()
            || from_ms <= 0
            || to_ms < from_ms
            || !(1..=1_000_000).contains(&max_events)
        {
            return Err("Mongo historical source metadata or event limit is invalid".to_owned());
        }
        let mut filter = doc! {
            "provider": &metadata.provider,
            "venue": &metadata.venue,
            "symbol": &metadata.symbol,
            "historical_only": true,
            "ts_ms": { "$gte": from_ms, "$lte": to_ms },
        };
        if let Some(dataset_id) = metadata.dataset_id.as_deref() {
            // The retired Exness importer recorded its immutable file identity
            // as source_file_sha256; newer canonical rows may use dataset_id.
            filter.extend(doc! {"$or":[
                {"dataset_id":dataset_id},
                {"source_file_sha256":dataset_id}
            ]});
        }
        // Fetch one extra row so hitting the configured ceiling is never
        // mistaken for a complete replay.
        let options = FindOptions::builder()
            .sort(doc! { "ts_ms": 1, "event_id": 1 })
            .limit(max_events.saturating_add(1))
            .build();
        let cursor = events
            .find(filter, Some(options))
            .await
            .map_err(|error| format!("historical event query failed: {error}"))?;
        Ok(Self {
            metadata,
            cursor,
            last_order_key: None,
            max_events,
            events_returned: 0,
            usable_events_seen: false,
            trade_events_seen: false,
        })
    }
}

#[async_trait]
impl WindowSource for MongoHistoricalWindowSource {
    fn metadata(&self) -> &WindowSourceMetadata {
        &self.metadata
    }

    async fn next_event(&mut self) -> Result<Option<MarketEvent>, String> {
        let Some(mut document) = self
            .cursor
            .try_next()
            .await
            .map_err(|error| format!("historical event cursor failed: {error}"))?
        else {
            if self.metadata.data_mode == BacktestDataMode::TradeLevel && !self.trade_events_seen {
                return Err(
                    "selected dataset contains no verified trade-level observations".to_owned(),
                );
            }
            if !self.usable_events_seen {
                return Err(
                    "selected dataset contains no usable price or quote observations".to_owned(),
                );
            }
            return Ok(None);
        };
        if self.events_returned >= self.max_events {
            return Err("historical dataset exceeds max_events; narrow the range or raise the bounded limit".to_owned());
        }
        if document.get_bool("historical_only").ok() != Some(true)
            || document.get_str("provider").ok() != Some(self.metadata.provider.as_str())
        {
            return Err(
                "Mongo historical source returned a non-historical or mismatched-provider event"
                    .to_owned(),
            );
        }
        document.remove("_id");
        let event: MarketEvent = mongodb::bson::from_document(document)
            .map_err(|error| format!("historical event document is invalid: {error}"))?;
        validate_source_event(&event, &self.metadata)?;
        let (usable, trade) = validate_event_mode(&event, self.metadata.data_mode)?;
        self.usable_events_seen |= usable;
        self.trade_events_seen |= trade;
        if self
            .metadata
            .range_start_ms
            .is_some_and(|start| event.ts_ms < start)
            || self
                .metadata
                .range_end_ms
                .is_some_and(|end| event.ts_ms > end)
        {
            return Err("historical source event is outside the requested time range".to_owned());
        }
        let key = (event.ts_ms, event.event_id.clone());
        if self
            .last_order_key
            .as_ref()
            .is_some_and(|previous| key <= *previous)
        {
            return Err(
                "Mongo historical events are duplicated or not strictly ordered".to_owned(),
            );
        }
        self.last_order_key = Some(key);
        self.events_returned += 1;
        Ok(Some(event))
    }
}

#[async_trait]
#[allow(dead_code)]
impl WindowSource for HistoricalWindowSource {
    fn metadata(&self) -> &WindowSourceMetadata {
        &self.metadata
    }

    async fn next_event(&mut self) -> Result<Option<MarketEvent>, String> {
        Ok(self.events.pop_front())
    }
}

fn validate_source_event(
    event: &MarketEvent,
    metadata: &WindowSourceMetadata,
) -> Result<(), String> {
    if event.symbol != metadata.symbol || event.venue != metadata.venue {
        return Err("window source cannot mix symbols or venues".to_owned());
    }
    if event.event_id.trim().is_empty() || event.ts_ms <= 0 {
        return Err(
            "window source event requires a non-empty ID and positive timestamp".to_owned(),
        );
    }
    let numeric = [
        event.price,
        event.size,
        event.bid,
        event.ask,
        event.bid_size,
        event.ask_size,
        event.funding_rate,
        event.open_interest,
    ];
    if numeric
        .into_iter()
        .flatten()
        .any(|value| !value.is_finite())
    {
        return Err("window source contains a non-finite market value".to_owned());
    }
    if event.price.is_some_and(|value| value <= 0.0)
        || [
            event.size,
            event.bid_size,
            event.ask_size,
            event.open_interest,
        ]
        .into_iter()
        .flatten()
        .any(|value| value < 0.0)
        || matches!((event.bid, event.ask), (Some(bid), Some(ask)) if bid <= 0.0 || ask < bid)
    {
        return Err("window source contains invalid price, size, or book values".to_owned());
    }
    Ok(())
}

fn evidence_readiness_from_adaptive(
    adaptive_mechanics: Option<&serde_json::Value>,
) -> EvidenceReadiness {
    adaptive_mechanics
        .and_then(|value| value.get("evidence_readiness"))
        .and_then(|value| serde_json::from_value::<EvidenceReadiness>(value.clone()).ok())
        .unwrap_or_default()
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub(crate) struct StatePacedBacktestDecision {
    pub decision_at_ms: i64,
    pub decision_event_id: String,
    pub window_start_ms: i64,
    pub window_end_ms: i64,
    pub valid_windows: usize,
    pub action: String,
    pub score: Option<f64>,
    pub reason: Option<String>,
    pub entry_trace: Option<WeightedEntryTrace>,
    /// Exact deterministic vector-engine signal for historical 3D replay.
    #[serde(default)]
    pub vector_trace: Option<serde_json::Value>,
    /// Canonical market-specific seven-variable gate, identical to live ingestion.
    #[serde(default)]
    pub market_mechanics: Option<serde_json::Value>,
    /// Adaptive market-sized Mechanics/Vector output used as the authoritative provider-backed signal.
    #[serde(default)]
    pub adaptive_mechanics: Option<serde_json::Value>,
    /// Evidence quality and typed readiness reason available at this decision time.
    #[serde(default)]
    pub evidence_readiness: EvidenceReadiness,
    /// Complete engine-emitted adaptive vector state (up to the discovered 20 dimensions).
    #[serde(default)]
    pub vector_state: Option<serde_json::Value>,
    /// Engine-emitted attention/relationship/interaction state; never rebuilt by replay.
    #[serde(default)]
    pub interaction_state: Option<serde_json::Value>,
    /// Legacy engine weighted learned/live trace when that engine path is active.
    #[serde(default)]
    pub learned_live_contribution: Option<serde_json::Value>,
    #[serde(default)]
    pub warmup_complete: Option<bool>,
    /// Raw engine window-ring directional observation counts.
    #[serde(default)]
    pub buy_pressure: Option<u64>,
    #[serde(default)]
    pub sell_pressure: Option<u64>,
    /// Uncalibrated pressure-share scores; these are not probabilities.
    #[serde(default)]
    pub buy_probability: Option<f64>,
    #[serde(default)]
    pub sell_probability: Option<f64>,
    /// Position sizing is deliberately not inferred from a directional signal.
    #[serde(default)]
    pub decision_size: Option<f64>,
    /// Filled only after a causally later window has completed.
    #[serde(default)]
    pub realized_next_window_direction: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub(crate) struct StatePacedBacktestResult {
    pub run: BacktestRun,
    pub events_processed: usize,
    pub windows_processed: usize,
    pub valid_windows: usize,
    pub decisions: Vec<StatePacedBacktestDecision>,
    /// Complete immutable learner state at the end of this historical replay.
    /// The autonomous session stores one copy per phase/checkpoint in MongoDB.
    #[serde(default)]
    pub adaptive_learning_snapshot: Option<serde_json::Value>,
}

fn observation_from_state(state: &SymbolState) -> ForceObservation {
    ForceObservation::from_rolling_market_state(
        state.order_flow_imbalance,
        state.liquidity_imbalance,
        state.ewma_abs_return,
        state.funding_rate,
        state.open_interest_change,
        state.liquidation_pressure,
        state.basis_bps,
        state.spread_bps,
        state
            .last_book_ts_ms
            .zip(state.last_event_ts_ms)
            .map(|(book_ts, latest_ts)| latest_ts.saturating_sub(book_ts)),
    )
}

fn event_flow_side(event: &MarketEvent) -> FlowSide {
    if event.event_type != "trade" {
        return FlowSide::Neutral;
    }
    match event.side.as_deref() {
        Some("buy") => FlowSide::Buy,
        Some("sell") => FlowSide::Sell,
        _ => FlowSide::Neutral,
    }
}

/// Build the market-profile snapshot from the exact rolling state used by
/// live ingestion. Both live and historical replay call this function so feature
/// availability, normalization, provenance and spread freshness cannot drift.
pub(crate) fn build_market_profile_snapshot(
    event: &MarketEvent,
    state: &SymbolState,
    profile: qoin_vector_engine::MarketProfile,
    instrument_id: &str,
    venue_id: &str,
) -> Result<qoin_vector_engine::MarketMechanicsSnapshot, qoin_vector_engine::MarketMechanicsError> {
    let definitions = adaptive_profile_definitions(profile, venue_id)
        .map_err(|_| qoin_vector_engine::MarketMechanicsError::InvalidConfig)?;
    let variables = definitions
        .iter()
        .map(|variable| {
            // Every feature carries its own source timestamp. A later unrelated
            // trade must never make an old funding/OI/liquidation value look fresh.
            let mut feature_quality = state.state_quality.clamp(0.0, 1.0);
            let observed: Option<(f64, i64, i64)> = match variable.key {
                "order_flow_imbalance" | "equity_order_flow" | "derivative_order_flow" => state
                    .last_signed_trade_ts_ms
                    .filter(|timestamp| {
                        *timestamp > 0
                            && *timestamp <= event.ts_ms
                            && event.ts_ms.saturating_sub(*timestamp) <= 60_000
                    })
                    .filter(|_| state.classified_trade_size > 0.0)
                    .map(|timestamp| (state.order_flow_imbalance, timestamp, timestamp)),
                "liquidity_spread" => state
                    .last_book_ts_ms
                    .filter(|timestamp| {
                        *timestamp > 0
                            && *timestamp <= event.ts_ms
                            && event.ts_ms.saturating_sub(*timestamp) <= 30_000
                    })
                    .zip(state.spread_bps)
                    .map(|(timestamp, spread)| (-(spread / 25.0), timestamp, timestamp)),
                "market_depth_liquidity" => state
                    .last_book_ts_ms
                    .filter(|timestamp| {
                        *timestamp > 0
                            && *timestamp <= event.ts_ms
                            && event.ts_ms.saturating_sub(*timestamp) <= 30_000
                    })
                    .filter(|_| state.liquidity_available)
                    .map(|timestamp| (state.liquidity_imbalance, timestamp, timestamp)),
                "realized_volatility" => state
                    .last_price_ts_ms
                    .filter(|timestamp| {
                        *timestamp > 0
                            && *timestamp <= event.ts_ms
                            && event.ts_ms.saturating_sub(*timestamp) <= 60_000
                    })
                    .filter(|_| state.recent_return_observations.len() > 1)
                    .map(|timestamp| (state.ewma_abs_return, timestamp, timestamp)),
                "session_momentum" => {
                    // Rolling one-hour cumulative log return. Quality reflects
                    // how much of that session window is actually represented.
                    let window_start_ms = event.ts_ms.saturating_sub(60 * 60 * 1_000);
                    let mut cumulative_return = 0.0;
                    let mut observations = 0usize;
                    let mut first_timestamp = None;
                    let mut latest_timestamp = None;
                    for (timestamp, log_return) in &state.recent_return_observations {
                        if *timestamp >= window_start_ms
                            && *timestamp <= event.ts_ms
                            && log_return.is_finite()
                        {
                            first_timestamp.get_or_insert(*timestamp);
                            latest_timestamp = Some(*timestamp);
                            cumulative_return += *log_return;
                            observations += 1;
                        }
                    }
                    match (observations, first_timestamp, latest_timestamp) {
                        (count, Some(first), Some(latest)) if count >= 2 => {
                            let coverage = latest.saturating_sub(first) as f64 / 3_600_000.0;
                            if coverage >= 0.25 {
                                feature_quality *= coverage.min(1.0);
                                Some((cumulative_return / 0.02, latest, latest))
                            } else {
                                None
                            }
                        }
                        _ => None,
                    }
                }
                "open_interest_change" => state
                    .last_open_interest_change_ts_ms
                    .filter(|timestamp| {
                        *timestamp > 0
                            && *timestamp <= event.ts_ms
                            && event.ts_ms.saturating_sub(*timestamp) <= 60 * 60 * 1_000
                    })
                    .zip(state.open_interest)
                    .map(|(timestamp, _)| (state.open_interest_change, timestamp, timestamp)),
                "funding_pressure" => state
                    .last_funding_ts_ms
                    .filter(|timestamp| {
                        *timestamp > 0
                            && *timestamp <= event.ts_ms
                            && event.ts_ms.saturating_sub(*timestamp)
                                <= 8 * 60 * 60 * 1_000 + 60_000
                    })
                    .zip(state.funding_rate)
                    .map(|(timestamp, value)| (value, timestamp, timestamp)),
                "liquidation_pressure" => state
                    .last_liquidation_ts_ms
                    .filter(|timestamp| {
                        *timestamp > 0
                            && *timestamp <= event.ts_ms
                            && event.ts_ms.saturating_sub(*timestamp) <= 5 * 60 * 1_000
                    })
                    .map(|timestamp| (state.liquidation_pressure, timestamp, timestamp)),
                // state.basis_bps is mark-price versus last-trade premium, not
                // spot-versus-futures basis. Never mislabel it as basis carry.
                "futures_basis_carry" => None,
                _ => None,
            };
            let observation = observed.filter(|(value, _, _)| value.is_finite());
            let value = observation.map(|(raw, _, _)| raw.tanh());
            let available = value.is_some();
            let observed_at_ms = observation.map(|(_, event_time, _)| event_time);
            let available_at_ms = observation.map(|(_, _, available_at)| available_at);
            qoin_vector_engine::VariableObservation {
                key: variable.key.to_owned(),
                value,
                quality: if available { feature_quality } else { 0.0 },
                // Provenance is feature-specific: a trade-derived flow value
                // cannot be mistaken for a book, funding, or open-interest feed.
                source: available.then(|| match variable.key {
                    "liquidity_spread" => format!(
                        "provider_adapter:{}:{}:spread_bps",
                        event.venue, event.symbol,
                    ),
                    "session_momentum" => format!(
                        "state_paced_rolling:{}:{}:session_momentum_60m",
                        event.venue, event.symbol,
                    ),
                    _ => format!(
                        "state_paced_rolling:{}:{}:{}",
                        event.venue, event.symbol, variable.key,
                    ),
                }),
                event_time_ms: observed_at_ms,
                available_at_ms,
            }
        })
        .collect::<Vec<_>>();
    let snapshot = qoin_vector_engine::MarketMechanicsSnapshot {
        profile,
        instrument_id: instrument_id.to_owned(),
        venue_id: venue_id.to_owned(),
        event_time_cutoff_ms: event.ts_ms,
        variables,
        spread_bps: state.spread_bps,
        spread_age_ms: state
            .last_book_ts_ms
            .zip(state.last_event_ts_ms)
            .map(|(book_ts, latest_ts)| latest_ts.saturating_sub(book_ts)),
    };
    Ok(snapshot)
}

pub(crate) fn evaluate_market_profile_state(
    event: &MarketEvent,
    state: &SymbolState,
    profile: qoin_vector_engine::MarketProfile,
    instrument_id: &str,
    venue_id: &str,
) -> Result<qoin_vector_engine::MarketMechanicsDecision, qoin_vector_engine::MarketMechanicsError> {
    let snapshot = build_market_profile_snapshot(event, state, profile, instrument_id, venue_id)?;
    let definitions = adaptive_profile_definitions(profile, venue_id)
        .map_err(|_| qoin_vector_engine::MarketMechanicsError::InvalidConfig)?;
    qoin_vector_engine::evaluate_market_snapshot_with_variables(
        &snapshot,
        &definitions,
        &qoin_vector_engine::MarketMechanicsConfig::default(),
    )
}

/// Resolve every factor currently declared by this provider for the selected
/// market. The profile is an asset-class constraint, not a seven-feature cap.
/// Adapters remain authoritative: undeclared factors are never added and
/// declared-but-unavailable observations remain explicitly missing.
fn adaptive_profile_definitions(
    profile: qoin_vector_engine::MarketProfile,
    venue_id: &str,
) -> Result<Vec<qoin_vector_engine::VariableDefinition>, String> {
    let market_type = match profile {
        qoin_vector_engine::MarketProfile::Forex => "forex",
        qoin_vector_engine::MarketProfile::Stocks => "stocks",
        qoin_vector_engine::MarketProfile::Derivatives => "derivatives",
        qoin_vector_engine::MarketProfile::CryptoSpot => "crypto_spot",
    };
    let provider_keys = crate::providers::adaptive_feature_keys(venue_id, market_type);
    // Start with the full cross-market catalogue, then prefer the selected
    // market profile's metadata for shared keys so priors are never borrowed
    // from another asset class merely because it sorted first in the union.
    let mut catalogue_by_key = qoin_vector_engine::all_market_variables()
        .into_iter()
        .map(|definition| (definition.key, definition))
        .collect::<std::collections::BTreeMap<_, _>>();
    for definition in qoin_vector_engine::profile_variables(profile) {
        catalogue_by_key.insert(definition.key, *definition);
    }
    let catalogue = catalogue_by_key.into_values().collect::<Vec<_>>();
    let unknown_keys = provider_keys
        .iter()
        .filter(|key| {
            !catalogue
                .iter()
                .any(|definition| definition.key == key.as_str())
        })
        .cloned()
        .collect::<Vec<_>>();
    if !unknown_keys.is_empty() {
        return Err(format!(
            "provider {venue_id} declares adaptive variables without engine definitions: {}",
            unknown_keys.join(", "),
        ));
    }
    let definitions = catalogue
        .into_iter()
        .filter(|definition| provider_keys.iter().any(|key| key == definition.key))
        .collect::<Vec<_>>();
    if definitions.len() > crate::adaptive_mechanics::MAX_ADAPTIVE_VARIABLES {
        return Err("provider adaptive variable contract exceeds the engine limit".to_owned());
    }
    Ok(definitions)
}

pub(crate) fn adaptive_schema_for_profile(
    profile: qoin_vector_engine::MarketProfile,
    instrument_id: &str,
    venue_id: &str,
    symbol: &str,
) -> Result<crate::adaptive_mechanics::AdaptiveVariableSchema, String> {
    let market_type = match profile {
        qoin_vector_engine::MarketProfile::Forex => "forex",
        qoin_vector_engine::MarketProfile::Stocks => "stocks",
        qoin_vector_engine::MarketProfile::Derivatives => "derivatives",
        qoin_vector_engine::MarketProfile::CryptoSpot => "crypto_spot",
    };
    // Query the complete factor catalogue against the adapter's live
    // capability contract. This is intentionally not profile_variables(),
    // whose legacy V1 profiles contain exactly seven coordinates.
    let selected = adaptive_profile_definitions(profile, venue_id)?;
    if selected.is_empty() {
        return Err(format!(
            "provider {venue_id} has no registered adaptive features for market type {market_type}"
        ));
    }
    let selected_refs = selected.iter().collect::<Vec<_>>();
    let metadata = InstrumentFeatureMetadata {
        instrument_id: instrument_id.to_owned(),
        venue_id: venue_id.to_owned(),
        market_type: market_type.to_owned(),
        supported_variable_keys: selected_refs
            .iter()
            .map(|item| item.key.to_owned())
            .collect(),
    };
    // The exact provider, instrument and feature identify the source. The same
    // identity is attached to every observation and checked by the learner.
    let capabilities = selected_refs
        .iter()
        .map(|item| ProviderVariableCapability {
            key: item.key.to_owned(),
            label: item.label.to_owned(),
            source: match item.key {
                "liquidity_spread" => {
                    format!("provider_adapter:{venue_id}:{symbol}:spread_bps")
                }
                "session_momentum" => {
                    format!("state_paced_rolling:{venue_id}:{symbol}:session_momentum_60m")
                }
                _ => format!("state_paced_rolling:{venue_id}:{symbol}:{}", item.key),
            },
            prior_directional_weight: item.directional_weight,
            enabled: true,
        })
        .collect::<Vec<_>>();
    let discovered = discover_adaptive_schema(&metadata, &capabilities)
        .map_err(|error| format!("adaptive backtest schema discovery failed: {error}"))?;
    // A variable is registered only when the canonical provider feeder adapter
    // exposes at least one real source. Unsupported placeholder feeders never
    // become registered coordinates or silently enter the decision vector.
    let feeder_schema = crate::provider_feeder_adapter::schema_for_adaptive_variables(&discovered);
    let supported_keys = feeder_schema
        .mainstreams
        .iter()
        .filter(|mainstream| {
            mainstream
                .feeders
                .iter()
                .any(|feeder| !feeder.source.starts_with("unavailable:"))
        })
        .map(|mainstream| mainstream.key.clone())
        .collect::<Vec<_>>();
    if supported_keys.is_empty() {
        return Err(format!(
            "provider {venue_id} has no adaptive variables with verified feeder sources for market type {market_type}"
        ));
    }
    if supported_keys.len() == discovered.variables.len() {
        return Ok(discovered);
    }
    let filtered_metadata = InstrumentFeatureMetadata {
        instrument_id: metadata.instrument_id,
        venue_id: metadata.venue_id,
        market_type: metadata.market_type,
        supported_variable_keys: supported_keys.clone(),
    };
    let filtered_capabilities = capabilities
        .into_iter()
        .filter(|capability| supported_keys.iter().any(|key| key == &capability.key))
        .collect::<Vec<_>>();
    discover_adaptive_schema(&filtered_metadata, &filtered_capabilities)
        .map_err(|error| format!("adaptive provider-feeder schema discovery failed: {error}"))
}

fn adaptive_snapshot_from_market_snapshot(
    snapshot: qoin_vector_engine::MarketMechanicsSnapshot,
) -> Result<AdaptiveWindowSnapshot, String> {
    let window_start_ms = snapshot
        .event_time_cutoff_ms
        .checked_sub(ADAPTIVE_WINDOW_DURATION_MS)
        .filter(|start| *start > 0)
        .ok_or_else(|| {
            "adaptive backtest requires epoch timestamps spanning a complete five-minute window"
                .to_owned()
        })?;
    let variables = snapshot
        .variables
        .into_iter()
        .filter(|item| item.value.is_some() && item.quality > 0.0)
        .map(|item| AdaptiveVariableObservation {
            key: item.key,
            value: item.value,
            quality: item.quality,
            source: item.source.unwrap_or_default(),
            event_time_ms: item.event_time_ms.unwrap_or_default(),
            available_at_ms: item.available_at_ms.unwrap_or_default(),
        })
        .collect();
    Ok(AdaptiveWindowSnapshot {
        instrument_id: snapshot.instrument_id,
        venue_id: snapshot.venue_id,
        window_start_ms,
        event_time_cutoff_ms: snapshot.event_time_cutoff_ms,
        variables,
        spread_bps: snapshot.spread_bps,
        spread_age_ms: snapshot.spread_age_ms,
    })
}

/// Build the same provider-capability schema and causal adaptive snapshot used
/// by historical replay. Live ingestion calls this boundary after extracting
/// its canonical rolling-state MarketMechanicsSnapshot.
pub(crate) fn adaptive_profile_window(
    event: &MarketEvent,
    snapshot: &qoin_vector_engine::MarketMechanicsSnapshot,
    profile: qoin_vector_engine::MarketProfile,
    instrument_id: &str,
    venue_id: &str,
) -> Result<
    (
        crate::adaptive_mechanics::AdaptiveVariableSchema,
        AdaptiveWindowSnapshot,
    ),
    String,
> {
    if instrument_id.trim().is_empty()
        || venue_id.trim().is_empty()
        || event.symbol.trim().is_empty()
        || event.venue != venue_id
        || snapshot.instrument_id != instrument_id
        || snapshot.venue_id != venue_id
        || snapshot.event_time_cutoff_ms != event.ts_ms
    {
        return Err(
            "adaptive live window identity or event-time boundary is inconsistent".to_owned(),
        );
    }

    let schema = adaptive_schema_for_profile(profile, instrument_id, venue_id, &event.symbol)?;
    let mut adaptive_snapshot = adaptive_snapshot_from_market_snapshot(snapshot.clone())?;
    // The canonical rolling state can contain fields beyond the active
    // provider contract. Ignore undeclared observations rather than widening
    // the schema from incidental payload data.
    adaptive_snapshot.variables.retain(|observation| {
        schema
            .variables
            .iter()
            .any(|definition| definition.key == observation.key)
    });
    if adaptive_snapshot.instrument_id != schema.instrument_id
        || adaptive_snapshot.venue_id != schema.venue_id
        || adaptive_snapshot.variables.iter().any(|observation| {
            !schema
                .variables
                .iter()
                .any(|definition| definition.key == observation.key)
        })
    {
        return Err(
            "adaptive live snapshot does not match its discovered provider schema".to_owned(),
        );
    }
    Ok((schema, adaptive_snapshot))
}

fn market_profile_decision(
    event: &MarketEvent,
    state: &SymbolState,
    profile: qoin_vector_engine::MarketProfile,
    instrument_id: &str,
) -> Option<serde_json::Value> {
    evaluate_market_profile_state(event, state, profile, instrument_id, &event.venue)
        .ok()
        .and_then(|decision| serde_json::to_value(decision).ok())
}

// This boundary deliberately receives each causal input separately; bundling them
// would obscure the event/availability-time distinction used for replay parity.
#[allow(clippy::too_many_arguments)]
fn decision_from_boundary(
    event: &MarketEvent,
    observation: ForceObservation,
    ring: &WindowRing<7>,
    started_at_ms: i64,
    window_start_ms: i64,
    window_end_ms: i64,
    config: &StatePacedConfig,
    engine: &EngineConfig,
    rolling_state: &SymbolState,
    market_profile: Option<qoin_vector_engine::MarketProfile>,
    instrument_id: Option<&str>,
    adaptive_schema: Option<&crate::adaptive_mechanics::AdaptiveVariableSchema>,
    adaptive_hierarchy_schema: Option<&crate::adaptive_vector_hierarchy::HierarchicalVectorSchema>,
    mut adaptive_hierarchy_learner: Option<
        &mut crate::adaptive_vector_hierarchy::HierarchicalVectorLearner,
    >,
    mut adaptive_relationships: Option<&mut AdaptiveRelationshipState>,
    adaptive_config: &AdaptiveMechanicsConfig,
    edge_lifecycle: Option<&mut crate::edge_lifecycle::EdgeLifecycleState>,
) -> Result<StatePacedBacktestDecision, String> {
    let (buy_pressure, sell_pressure) = ring_directional_pressure(ring);
    let (buy_probability, sell_probability) =
        uncalibrated_pressure_share(buy_pressure, sell_pressure);
    let profile_required = adaptive_schema.is_some();
    let market_mechanics = match (market_profile, instrument_id) {
        (Some(profile), Some(instrument_id)) => {
            market_profile_decision(event, rolling_state, profile, instrument_id)
        }
        _ => None,
    };
    let adaptive_mechanics = match (
        market_profile,
        instrument_id,
        adaptive_schema,
        adaptive_relationships.as_deref_mut(),
    ) {
        (Some(profile), Some(instrument_id), Some(schema), Some(relationships)) => {
            if let Some(hierarchy_schema) = adaptive_hierarchy_schema {
                relationships.register_provider_feeders(schema, hierarchy_schema)?;
            }
            let market_snapshot = build_market_profile_snapshot(
                event,
                rolling_state,
                profile,
                instrument_id,
                &event.venue,
            )
            .map_err(|error| format!("adaptive backtest feature extraction failed: {error}"))?;
            let mut snapshot = adaptive_snapshot_from_market_snapshot(market_snapshot)?;
            snapshot.variables.retain(|observation| {
                schema
                    .variables
                    .iter()
                    .any(|definition| definition.key == observation.key)
            });
            let hierarchy_snapshot = match (
                adaptive_hierarchy_schema,
                adaptive_hierarchy_learner.as_deref_mut(),
            ) {
                (Some(hierarchy_schema), Some(hierarchy_learner)) => {
                    let measurements =
                        crate::provider_feeder_adapter::measurements_from_provider_state(
                            hierarchy_schema,
                            event,
                            rolling_state,
                        )?;
                    let hierarchy =
                        hierarchy_learner.observe(hierarchy_schema, event.ts_ms, &measurements)?;
                    relationships.observe_provider_feeder_snapshot(
                        schema,
                        hierarchy_schema,
                        &hierarchy,
                    )?;
                    snapshot.variables = hierarchy
                        .mainstreams
                        .iter()
                        .map(|mainstream| {
                            let source_time = hierarchy
                                .feeders
                                .iter()
                                .filter(|feeder| {
                                    feeder.mainstream_key == mainstream.key
                                        && feeder.normalized_value.is_some()
                                })
                                .map(|feeder| feeder.event_time_ms)
                                .max()
                                .unwrap_or(hierarchy.event_time_ms);
                            AdaptiveVariableObservation {
                                key: mainstream.key.clone(),
                                value: mainstream.directional_value,
                                quality: if mainstream.directional_value.is_some() {
                                    mainstream.coverage.clamp(0.0, 1.0)
                                } else {
                                    0.0
                                },
                                source: schema
                                    .variables
                                    .iter()
                                    .find(|definition| definition.key == mainstream.key)
                                    .map(|definition| definition.source.clone())
                                    .unwrap_or_default(),
                                event_time_ms: source_time,
                                available_at_ms: hierarchy.event_time_ms,
                            }
                        })
                        .collect();
                    Some(hierarchy)
                }
                (None, None) => None,
                _ => return Err("adaptive backtest hierarchy schema/learner mismatch".to_owned()),
            };
            // Backtest owns an isolated learner. Mature only after the historical
            // stream has advanced beyond the sample horizon and an actual price exists.
            let label_observation = crate::adaptive_mechanics::causal_forward_price_observation(
                event.price,
                event.ts_ms,
                rolling_state.last_price,
                rolling_state.last_price_ts_ms,
                30_000,
            );
            if let Some((label_price, label_available_at_ms)) = label_observation {
                relationships
                    .mature_directional_outcomes(schema, label_available_at_ms, label_price)
                    .map_err(|error| {
                        format!("adaptive backtest directional label failed: {error}")
                    })?;
                if let (Some(hierarchy_schema), Some(hierarchy_learner)) = (
                    adaptive_hierarchy_schema,
                    adaptive_hierarchy_learner.as_deref_mut(),
                ) {
                    for evidence in relationships
                        .directional_outcome_evidence
                        .iter()
                        .filter(|evidence| evidence.available_at_ms == label_available_at_ms)
                    {
                        let net_directional_bps =
                            evidence.gross_directional_move_bps - evidence.transaction_cost_bps;
                        hierarchy_learner.mature_edge_outcome(
                            hierarchy_schema,
                            &evidence.edge_id,
                            evidence.decision_ts_ms,
                            evidence.available_at_ms,
                            (net_directional_bps / 20.0).tanh(),
                        )?;
                    }
                }
            }
            if let (Some(hierarchy_schema), Some(hierarchy_learner)) = (
                adaptive_hierarchy_schema,
                adaptive_hierarchy_learner.as_deref_mut(),
            ) {
                relationships.sync_provider_feeder_learning_state(
                    schema,
                    hierarchy_schema,
                    hierarchy_learner,
                )?;
            }
            if relationships.first_window_start_ms.is_none() {
                relationships.first_window_start_ms = Some(started_at_ms);
            }
            let decision =
                evaluate_adaptive_snapshot(schema, relationships, &snapshot, adaptive_config)
                    .map_err(|error| {
                        format!("adaptive backtest vector evaluation failed: {error}")
                    })?;
            let previous_edge = edge_lifecycle.as_deref().cloned();
            let mut next_edge = crate::edge_lifecycle::advance_edge_with_calibration(
                previous_edge.clone(),
                &snapshot,
                &decision,
                adaptive_config.minimum_coverage,
                &relationships.temporal_calibration,
            )
            .map_err(|error| format!("adaptive backtest edge lifecycle failed: {error}"))?;
            if let Some(previous) = previous_edge.as_ref().filter(|previous| {
                next_edge.superseded_transition.is_some()
                    || (matches!(
                        next_edge.lifecycle_status.as_str(),
                        "EXPIRED" | "INVALIDATED"
                    ) && !matches!(
                        previous.lifecycle_status.as_str(),
                        "EXPIRED" | "INVALIDATED"
                    ))
            }) {
                let timely = previous.decision_eligible_at_ms.is_some_and(|eligible| {
                    previous
                        .first_deterioration_at_ms
                        .is_none_or(|deteriorated| eligible <= deteriorated)
                });
                let scale_outcomes = previous
                    .scales
                    .iter()
                    .map(|scale| {
                        (
                            scale.name.clone(),
                            timely && scale.maturity >= 0.5 && scale.confidence >= 0.35,
                        )
                    })
                    .collect::<Vec<_>>();
                relationships
                    .record_completed_edge(
                        previous.first_detectable_at_ms,
                        previous.first_mature_at_ms,
                        previous.peak_strength_at_ms,
                        event.ts_ms,
                        previous.maximum_strength,
                        if next_edge.superseded_transition.is_some() {
                            1.0
                        } else {
                            next_edge.decay_progression
                        },
                        previous.decision_eligible_at_ms,
                        previous.first_deterioration_at_ms,
                        &scale_outcomes,
                    )
                    .map_err(|error| {
                        format!(
                            "causal backtest temporal calibration rejected edge outcome: {error}"
                        )
                    })?;
                for scale in &mut next_edge.scales {
                    scale.completed_outcomes = relationships
                        .temporal_calibration
                        .scale_completed_outcomes
                        .get(&scale.name)
                        .copied()
                        .unwrap_or(0);
                    scale.successful_outcomes = relationships
                        .temporal_calibration
                        .scale_timely_outcomes
                        .get(&scale.name)
                        .copied()
                        .unwrap_or(0);
                }
            }
            let edge_eligible = next_edge.execution_eligible(event.ts_ms);
            if let Some(slot) = edge_lifecycle {
                *slot = next_edge.clone();
            }
            // Queue the exact decision vector for a later forward-return label.
            // The label is not applied until a future historical event reaches its horizon.
            let reference_price = event.price.or_else(|| {
                rolling_state.last_price.filter(|price| {
                    price.is_finite()
                        && *price > 0.0
                        && rolling_state.last_price_ts_ms.is_some_and(|timestamp| {
                            timestamp <= event.ts_ms
                                && event.ts_ms.saturating_sub(timestamp) <= 30_000
                        })
                })
            });
            if decision.evidence_readiness.ready
                && snapshot.spread_bps.is_some()
                && snapshot
                    .spread_age_ms
                    .is_some_and(|age| (0..=30_000).contains(&age))
            {
                if let Some(reference_price) = reference_price {
                    let label_horizon_ms = ADAPTIVE_WINDOW_DURATION_MS.saturating_mul(
                        decision.temporal.decision_horizon_windows.clamp(1, 288) as i64,
                    );
                    relationships
                        .record_directional_decision(
                            schema,
                            &snapshot,
                            &decision,
                            &next_edge.edge_id,
                            reference_price,
                            label_horizon_ms,
                        )
                        .map_err(|error| {
                            format!("adaptive backtest decision sample failed: {error}")
                        })?;
                    if let (Some(_hierarchy_schema), Some(hierarchy_learner), Some(hierarchy)) = (
                        adaptive_hierarchy_schema,
                        adaptive_hierarchy_learner.as_deref_mut(),
                        hierarchy_snapshot.as_ref(),
                    ) {
                        let feeder_values = hierarchy
                            .feeders
                            .iter()
                            .filter(|feeder| {
                                feeder.quality > 0.0
                                    && feeder.status
                                        == crate::adaptive_vector_hierarchy::FeederStatus::Available
                            })
                            .filter_map(|feeder| {
                                feeder
                                    .normalized_value
                                    .map(|value| (feeder.key.clone(), value))
                            })
                            .collect::<std::collections::BTreeMap<_, _>>();
                        let mainstream_values = hierarchy
                            .mainstreams
                            .iter()
                            .filter_map(|mainstream| {
                                mainstream
                                    .base_directional_value
                                    .or(mainstream.directional_value)
                                    .map(|value| (mainstream.key.clone(), value))
                            })
                            .collect::<std::collections::BTreeMap<_, _>>();
                        let market_value = hierarchy.market_directional_value;
                        if feeder_values.is_empty()
                            && mainstream_values.is_empty()
                            && market_value.is_none()
                        {
                            return Err("eligible adaptive backtest edge has no available hierarchy coordinates".to_owned());
                        }
                        hierarchy_learner.queue_edge_outcome_with_source_snapshot(
                            &next_edge.edge_id,
                            event.ts_ms,
                            feeder_values,
                            mainstream_values,
                            market_value,
                            hierarchy.source_layer_values.clone(),
                            hierarchy.source_event_time_ms,
                        )?;
                    }
                }
            }
            // Decision first, observation second: every completed bar advances
            // chronology. Missing coordinates remain None and do not train pairs.
            relationships
                .observe_window(schema, &snapshot)
                .map_err(|error| format!("adaptive backtest learning update failed: {error}"))?;
            let mut decision_value = serde_json::to_value(decision)
                .map_err(|error| format!("adaptive decision serialization failed: {error}"))?;
            decision_value["edge_lifecycle"] = serde_json::to_value(&next_edge)
                .map_err(|error| format!("edge lifecycle serialization failed: {error}"))?;
            decision_value["edge_execution_eligible"] = serde_json::Value::Bool(edge_eligible);
            if let Some(hierarchy) = hierarchy_snapshot.as_ref() {
                decision_value["hierarchy"] = serde_json::json!({
                    "normalized_snapshot": hierarchy,
                    "source": "provider_reduced_market_state",
                    "persisted": false,
                    "replay": true
                });
            }
            if !edge_eligible {
                decision_value["action"] = serde_json::Value::String("neutral".into());
                decision_value["reason"] = serde_json::Value::String(
                    "edge lifecycle has not independently established decision eligibility".into(),
                );
            }
            Some(decision_value)
        }
        _ => None,
    };
    if profile_required {
        let adaptive = adaptive_mechanics
            .as_ref()
            .ok_or_else(|| "adaptive provider-backed decision was not produced".to_owned())?;
        let action = match adaptive.get("action").and_then(serde_json::Value::as_str) {
            Some("buy") => "buy",
            Some("sell") => "sell",
            _ => "wait",
        }
        .to_owned();
        let score = adaptive.get("score").and_then(serde_json::Value::as_f64);
        let reason = adaptive
            .get("reason")
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned);
        let valid_windows = adaptive_relationships
            .as_ref()
            .map(|relationships| relationships.observations as usize)
            .unwrap_or_else(|| ring.valid_window_count());
        return Ok(StatePacedBacktestDecision {
            decision_at_ms: event.ts_ms,
            decision_event_id: event.event_id.clone(),
            window_start_ms,
            window_end_ms,
            valid_windows,
            action,
            score,
            reason,
            entry_trace: None,
            vector_trace: Some(adaptive.clone()),
            market_mechanics,
            evidence_readiness: evidence_readiness_from_adaptive(adaptive_mechanics.as_ref()),
            vector_state: persisted_engine_vector(
                adaptive_mechanics.as_ref().or(Some(adaptive)),
                if adaptive_mechanics.is_some() {
                    "feature_values"
                } else {
                    "features"
                },
            ),
            interaction_state: adaptive_mechanics.as_ref().map(|value| {
                serde_json::json!({
                    "attention": value.get("attention"),
                    "learned_relationships": value.get("learned_relationships"),
                    "attended_features": value.get("attended_features"),
                    "directional_contributions": value.get("directional_contributions"),
                })
            }),
            learned_live_contribution: adaptive_mechanics.as_ref().map(|value| {
                serde_json::json!({
                    "learned_weighted_features": value.get("learned_weighted_features"),
                    "live_weighted_features": value.get("live_weighted_features"),
                    "directional_contributions": value.get("directional_contributions"),
                })
            }),
            warmup_complete: adaptive_mechanics.as_ref().and_then(|value| {
                value
                    .get("warmup_complete")
                    .and_then(serde_json::Value::as_bool)
            }),
            buy_pressure,
            sell_pressure,
            buy_probability,
            sell_probability,
            decision_size: None,
            realized_next_window_direction: None,
            adaptive_mechanics,
        });
    }
    // Synthetic fixtures are useful for deterministic windowing and replay
    // regression tests, but they are not provider observations. Never turn
    // synthetic seven-force compatibility data into an executable backtest
    // entry or use it to claim market-feature coverage.
    // Synthetic compatibility fixtures have no warm-up delay and are never executable.
    let warmup_complete = true;
    if !profile_required {
        return Ok(StatePacedBacktestDecision {
            decision_at_ms: event.ts_ms,
            decision_event_id: event.event_id.clone(),
            window_start_ms,
            window_end_ms,
            valid_windows: ring.valid_window_count(),
            action: "wait".to_owned(),
            score: None,
            reason: Some("synthetic_fixture_non_executable".to_owned()),
            entry_trace: None,
            vector_trace: None,
            market_mechanics,
            evidence_readiness: evidence_readiness_from_adaptive(adaptive_mechanics.as_ref()),
            vector_state: None,
            interaction_state: None,
            learned_live_contribution: None,
            warmup_complete: Some(warmup_complete),
            buy_pressure,
            sell_pressure,
            buy_probability,
            sell_probability,
            decision_size: None,
            realized_next_window_direction: None,
            adaptive_mechanics,
        });
    }
    let valid_windows = ring.valid_window_count();

    let combined_state = ring
        .combined_mean(config.decay_half_life_windows)
        .unwrap_or_default();
    let hold_reason = if valid_windows < config.min_valid_windows || combined_state.len() != 7 {
        Some("insufficient_state")
    } else {
        None
    };
    if let Some(reason) = hold_reason {
        return Ok(StatePacedBacktestDecision {
            decision_at_ms: event.ts_ms,
            decision_event_id: event.event_id.clone(),
            window_start_ms,
            window_end_ms,
            valid_windows,
            action: "wait".to_owned(),
            score: None,
            reason: Some(reason.to_owned()),
            entry_trace: None,
            vector_trace: None,
            market_mechanics,
            evidence_readiness: evidence_readiness_from_adaptive(adaptive_mechanics.as_ref()),
            vector_state: None,
            interaction_state: None,
            learned_live_contribution: None,
            warmup_complete: Some(warmup_complete),
            buy_pressure,
            sell_pressure,
            buy_probability,
            sell_probability,
            decision_size: None,
            realized_next_window_direction: None,
            adaptive_mechanics,
        });
    }

    let learned_observation = ForceObservation {
        ofi: combined_state[0],
        liquidity: combined_state[1],
        volatility: combined_state[2],
        funding: combined_state[3],
        open_interest_change: combined_state[4],
        liquidation_pressure: combined_state[5],
        basis: combined_state[6],
        spread_bps: observation.spread_bps,
        spread_age_ms: observation.spread_age_ms,
    };
    let learned_signal = decide_signal(learned_observation, engine, false)
        .map_err(|error| format!("learned-state vector evaluation failed: {error}"))?;
    let live_signal = decide_signal(observation, engine, false)
        .map_err(|error| format!("live-state vector evaluation failed: {error}"))?;
    let (weighted, trace) = weighted_entry_signal(&learned_signal, &live_signal, engine, config)
        .map_err(|error| format!("weighted state-paced evaluation failed: {error}"))?;
    let mut vector_trace = serde_json::to_value(&weighted)
        .map_err(|error| format!("backtest vector trace serialization failed: {error}"))?;
    crate::state_paced::normalize_bson_json_numbers(&mut vector_trace)
        .map_err(|error| format!("backtest vector trace is not BSON-compatible: {error}"))?;
    let adaptive_action = adaptive_mechanics
        .as_ref()
        .and_then(|value| value.get("action").and_then(serde_json::Value::as_str));
    let action = if profile_required {
        match adaptive_action {
            Some("buy") => "buy".to_owned(),
            Some("sell") => "sell".to_owned(),
            _ => "wait".to_owned(),
        }
    } else {
        weighted.action.clone()
    };
    let reason = if profile_required {
        adaptive_mechanics
            .as_ref()
            .and_then(|value| value.get("reason").and_then(serde_json::Value::as_str))
            .map(str::to_owned)
    } else {
        weighted.reject_reason.map(|reason| format!("{reason:?}"))
    };
    let score = adaptive_mechanics
        .as_ref()
        .and_then(|value| value.get("score").and_then(serde_json::Value::as_f64))
        .unwrap_or(weighted.score);
    Ok(StatePacedBacktestDecision {
        decision_at_ms: event.ts_ms,
        decision_event_id: event.event_id.clone(),
        window_start_ms,
        window_end_ms,
        valid_windows,
        action,
        score: Some(score),
        reason,
        entry_trace: Some(trace.clone()),
        vector_trace: Some(vector_trace.clone()),
        market_mechanics,
        evidence_readiness: evidence_readiness_from_adaptive(adaptive_mechanics.as_ref()),
        vector_state: persisted_engine_vector(Some(&vector_trace), "features"),
        interaction_state: Some(serde_json::json!({
            "attention": vector_trace.get("attention"),
            "attend": vector_trace.get("attend"),
            "pulse": vector_trace.get("pulse"),
            "interaction_contribution": vector_trace.get("interaction_contribution"),
        })),
        learned_live_contribution: Some(
            serde_json::to_value(&trace).map_err(|error| error.to_string())?,
        ),
        warmup_complete: Some(warmup_complete),
        buy_pressure,
        sell_pressure,
        buy_probability,
        sell_probability,
        decision_size: None,
        realized_next_window_direction: None,
        adaptive_mechanics,
    })
}

/// Convert engine-emitted unsigned directional pressure into a bounded
/// pressure-share score. This is deliberately not a calibrated probability.
fn uncalibrated_pressure_share(buy: Option<u64>, sell: Option<u64>) -> (Option<f64>, Option<f64>) {
    let (Some(buy), Some(sell)) = (buy, sell) else {
        return (None, None);
    };
    let total = u128::from(buy) + u128::from(sell);
    if total == 0 {
        return (Some(0.5), Some(0.5));
    }
    let buy_share = buy as f64 / total as f64;
    (Some(buy_share), Some(1.0 - buy_share))
}

fn ring_directional_pressure(ring: &WindowRing<7>) -> (Option<u64>, Option<u64>) {
    if ring.windows.is_empty() {
        return (None, None);
    }
    let (buy, sell) = ring.windows.iter().filter(|window| window.valid).fold(
        (0u64, 0u64),
        |(buy, sell), window| {
            (
                buy.saturating_add(window.buy_pressure),
                sell.saturating_add(window.sell_pressure),
            )
        },
    );
    (Some(buy), Some(sell))
}

/// Persist the exact variable set emitted by the engine. No padding or
/// synthetic dimensions are added when a provider schema has fewer variables.
fn persisted_engine_vector(
    engine_output: Option<&serde_json::Value>,
    values_key: &str,
) -> Option<serde_json::Value> {
    let output = engine_output?;
    let names = output.get("feature_names")?.as_array()?;
    let values = output
        .get(values_key)
        .or_else(|| output.get("feature_values"))
        .or_else(|| output.get("features"))
        .and_then(serde_json::Value::as_array);
    let availability = output
        .get("availability")
        .and_then(serde_json::Value::as_array);
    let attended = output
        .get("attended_features")
        .and_then(serde_json::Value::as_array);
    let contributions = output
        .get("directional_contributions")
        .and_then(serde_json::Value::as_array);
    let variables = names.iter().enumerate().map(|(index, name)| {
        serde_json::json!({
            "index": index,
            "name": name,
            "value": values.and_then(|items| items.get(index)).cloned().unwrap_or(serde_json::Value::Null),
            "available": availability.and_then(|items| items.get(index)).cloned(),
            "attended_value": attended.and_then(|items| items.get(index)).cloned(),
            "directional_contribution": contributions.and_then(|items| items.get(index)).cloned()
        })
    }).collect::<Vec<_>>();
    let mut record = output.clone();
    if let Some(object) = record.as_object_mut() {
        object.insert("variable_count".into(), serde_json::json!(variables.len()));
        object.insert("variables".into(), serde_json::Value::Array(variables));
    }
    Some(record)
}

#[cfg(test)]
mod engine_output_record_tests {
    use super::{persisted_engine_vector, ring_directional_pressure, uncalibrated_pressure_share};
    use crate::state_paced::{WindowRing, WindowSummary};
    use std::collections::VecDeque;

    #[test]
    fn pressure_share_uses_engine_unsigned_counts_and_zero_fallback() {
        let (buy, sell) = uncalibrated_pressure_share(Some(3), Some(1));
        assert_eq!(buy, Some(0.75));
        assert_eq!(sell, Some(0.25));

        assert_eq!(
            uncalibrated_pressure_share(Some(0), Some(0)),
            (Some(0.5), Some(0.5))
        );
    }

    #[test]
    fn pressure_share_is_absent_when_engine_does_not_emit_both_counts() {
        assert_eq!(uncalibrated_pressure_share(Some(3), None), (None, None));
    }

    #[test]
    fn pressure_counts_are_aggregated_from_valid_retained_windows_only() {
        let summary = |buy_pressure, sell_pressure, valid| WindowSummary::<7> {
            schema_version: 1,
            dimension_count: 7,
            n: buy_pressure + sell_pressure,
            mean: vec![0.0; 7],
            co_moment: vec![0.0; 49],
            buy_pressure,
            sell_pressure,
            window_start_ms: 1,
            window_end_ms: 2,
            first_observation_ms: Some(1),
            last_observation_ms: Some(1),
            max_feed_gap_ms: 0,
            valid,
        };
        let ring = WindowRing {
            capacity: 12,
            windows: VecDeque::from([
                summary(3, 1, true),
                summary(2, 2, true),
                summary(100, 0, false),
            ]),
        };
        let counts = ring_directional_pressure(&ring);
        assert_eq!(counts, (Some(5), Some(3)));
        assert_eq!(
            uncalibrated_pressure_share(counts.0, counts.1),
            (Some(0.625), Some(0.375))
        );
    }

    #[test]
    fn vector_record_preserves_only_the_engine_emitted_variables() {
        let output = serde_json::json!({
            "feature_names": ["flow", "spread", "volatility"],
            "feature_values": [0.2, null, 0.8],
            "availability": [true, false, true]
        });
        let record = persisted_engine_vector(Some(&output), "feature_values").unwrap();
        assert_eq!(record["variable_count"], 3);
        assert_eq!(record["variables"][0]["name"], "flow");
        assert_eq!(record["variables"][1]["name"], "spread");
        assert_eq!(record["variables"][1]["available"], false);
        assert_eq!(record["variables"][2]["value"], 0.8);
    }
}

/// Processes the source strictly in event-time order. At a boundary, the
/// current boundary event is the decision-time live observation; it is not
/// added to the completed window's accumulator. It is added to the new window
/// only after the prior window decision has been committed to the result.
pub(crate) fn dataset_digest_scope(
    metadata: &WindowSourceMetadata,
    config: &StatePacedConfig,
    engine: &EngineConfig,
    model_version: &str,
) -> serde_json::Value {
    serde_json::json!({
        "schema_version": 1,
        "provider": &metadata.provider,
        "dataset_id": &metadata.dataset_id,
        "symbol": &metadata.symbol,
        "venue": &metadata.venue,
        "data_mode": metadata.data_mode,
        "market_profile": metadata.market_profile,
        "instrument_id": &metadata.instrument_id,
        "window_ms": config.window_ms,
        "ring_capacity": config.ring_capacity,
        "min_observations": config.min_observations,
        "min_valid_windows": config.min_valid_windows,
        "max_feed_gap_ms": config.max_feed_gap_ms,
        "decay_half_life_windows": config.decay_half_life_windows,
        "learned_weight": config.learned_weight,
        "live_weight": config.live_weight,
        "model_version": model_version,
        "engine_config": engine,
    })
}

pub(crate) async fn run_state_paced_backtest<S: WindowSource>(
    source: &mut S,
    config: &StatePacedConfig,
    engine: &EngineConfig,
    model_version: &str,
) -> Result<StatePacedBacktestResult, String> {
    if !config.validate() {
        return Err("invalid state-paced backtest configuration".to_owned());
    }
    let metadata = source.metadata().clone();
    if metadata.provider.trim().is_empty()
        || metadata.symbol.trim().is_empty()
        || metadata.venue.trim().is_empty()
    {
        return Err("backtest source requires a provider, symbol and venue".to_owned());
    }
    if metadata.data_mode != BacktestDataMode::Synthetic
        && (metadata.market_profile.is_none()
            || metadata
                .instrument_id
                .as_deref()
                .map(str::trim)
                .unwrap_or_default()
                .is_empty())
    {
        return Err(
            "provider-backed backtests require the canonical live market profile and instrument identity"
                .to_owned(),
        );
    }

    if metadata.data_mode != BacktestDataMode::Synthetic
        && config.window_ms != ADAPTIVE_WINDOW_DURATION_MS
    {
        return Err(
            "adaptive provider-backed backtests require exact five-minute windows".to_owned(),
        );
    }
    let adaptive_schema = match (metadata.market_profile, metadata.instrument_id.as_deref()) {
        (Some(profile), Some(instrument_id))
            if metadata.data_mode != BacktestDataMode::Synthetic =>
        {
            Some(adaptive_schema_for_profile(
                profile,
                instrument_id,
                &metadata.venue,
                &metadata.symbol,
            )?)
        }
        _ => None,
    };
    let adaptive_hierarchy_schema = adaptive_schema
        .as_ref()
        .map(crate::provider_feeder_adapter::schema_for_adaptive_variables);
    let mut adaptive_hierarchy_learner = adaptive_hierarchy_schema
        .as_ref()
        .map(crate::adaptive_vector_hierarchy::HierarchicalVectorLearner::new)
        .transpose()
        .map_err(|error| format!("adaptive hierarchy learner initialization failed: {error}"))?;
    let mut adaptive_relationships = adaptive_schema
        .as_ref()
        .map(AdaptiveRelationshipState::new)
        .transpose()
        .map_err(|error| format!("adaptive learner initialization failed: {error}"))?;
    let mut adaptive_edge_lifecycle: Option<crate::edge_lifecycle::EdgeLifecycleState> = None;
    let adaptive_config = AdaptiveMechanicsConfig {
        learned_weight: config.learned_weight,
        live_weight: config.live_weight,
        ..AdaptiveMechanicsConfig::default()
    };
    let scope = dataset_digest_scope(&metadata, config, engine, model_version);
    let mut dataset_digest = DatasetDigest::new(&scope);
    let mut state = SymbolState {
        venue: metadata.venue.clone(),
        symbol: metadata.symbol.clone(),
        ..SymbolState::default()
    };
    let mut ring = WindowRing::<7> {
        capacity: config.ring_capacity,
        windows: VecDeque::with_capacity(config.ring_capacity),
    };
    let adaptive_mode = adaptive_schema.is_some();
    // Provider-backed Mechanics does not allocate or update the legacy seven-force
    // accumulator. Synthetic compatibility fixtures retain it for old regression cases.
    let mut current_window_start_ms: Option<i64> = None;
    let mut accumulator: Option<MomentAccumulator<7>> = None;
    let mut started_at_ms: Option<i64> = None;
    let mut last_order_key: Option<(i64, String)> = None;
    let mut last_event_ts_ms = None;
    let mut events_processed = 0usize;
    let mut windows_processed = 0usize;
    let mut event_type_counts = std::collections::BTreeMap::<String, usize>::new();
    let mut executable_observations = 0usize;
    let mut decisions = Vec::new();

    while let Some(event) = source.next_event().await? {
        validate_source_event(&event, &metadata)?;
        *event_type_counts
            .entry(event.event_type.clone())
            .or_default() += 1;
        if is_executable_observation(&event) {
            executable_observations += 1;
        }
        let order_key = (event.ts_ms, event.event_id.clone());
        if last_order_key
            .as_ref()
            .is_some_and(|previous| order_key <= *previous)
        {
            return Err("window source emitted an event out of chronological order".to_owned());
        }
        if !event_follows_state(&event, &state) {
            return Err("window source emitted a duplicate or late event".to_owned());
        }

        if started_at_ms.is_none() {
            started_at_ms = Some(event.ts_ms);
        }
        let encoded = serde_json::to_vec(&event)
            .map_err(|error| format!("dataset event serialization failed: {error}"))?;
        let mut identity = Vec::with_capacity(encoded.len() + 1);
        identity.push(1);
        identity.extend_from_slice(&encoded);
        dataset_digest.update(&identity);

        let mut snapshot = state.clone();
        apply(&mut snapshot, &event);
        state = snapshot;
        let observation = observation_from_state(&state);
        let target_window_start_ms = event.ts_ms.div_euclid(config.window_ms) * config.window_ms;
        let mut boundary_closed = false;

        if current_window_start_ms.is_none() {
            current_window_start_ms = Some(target_window_start_ms);
            if !adaptive_mode {
                accumulator = Some(
                    MomentAccumulator::<7>::new(
                        target_window_start_ms,
                        target_window_start_ms.saturating_add(config.window_ms),
                    )
                    .map_err(|error| error.to_owned())?,
                );
            }
        } else if target_window_start_ms > current_window_start_ms.unwrap_or(target_window_start_ms)
        {
            let current_start = current_window_start_ms.unwrap_or(target_window_start_ms);
            let windows_to_close =
                target_window_start_ms.saturating_sub(current_start) / config.window_ms;
            if windows_to_close > config.ring_capacity as i64 {
                ring.windows.clear();
                current_window_start_ms = Some(target_window_start_ms);
                accumulator = if adaptive_mode {
                    None
                } else {
                    Some(
                        MomentAccumulator::<7>::new(
                            target_window_start_ms,
                            target_window_start_ms.saturating_add(config.window_ms),
                        )
                        .map_err(|error| error.to_owned())?,
                    )
                };
                boundary_closed = true;
            } else {
                while current_window_start_ms.is_some_and(|start| start < target_window_start_ms) {
                    let window_start = current_window_start_ms.unwrap_or(target_window_start_ms);
                    let window_end_ms = window_start.saturating_add(config.window_ms);
                    if let Some(current) = accumulator.take() {
                        if current.window_end_ms != window_end_ms {
                            return Err(
                                "legacy accumulator boundary differs from event-time window"
                                    .to_owned(),
                            );
                        }
                        ring.push(current.summary(config.min_observations, config.max_feed_gap_ms));
                    }
                    windows_processed += 1;
                    current_window_start_ms = Some(window_end_ms);
                    accumulator = if adaptive_mode {
                        None
                    } else {
                        Some(
                            MomentAccumulator::<7>::new(
                                window_end_ms,
                                window_end_ms.saturating_add(config.window_ms),
                            )
                            .map_err(|error| error.to_owned())?,
                        )
                    };
                    boundary_closed = true;
                    if window_end_ms >= target_window_start_ms {
                        break;
                    }
                }
            }
        }

        if boundary_closed {
            let window_end_ms = current_window_start_ms.unwrap_or(target_window_start_ms);
            let window_start_ms = window_end_ms.saturating_sub(config.window_ms);
            let decision = decision_from_boundary(
                &event,
                observation,
                &ring,
                started_at_ms.unwrap_or(event.ts_ms),
                window_start_ms,
                window_end_ms,
                config,
                engine,
                &state,
                metadata.market_profile,
                metadata.instrument_id.as_deref(),
                adaptive_schema.as_ref(),
                adaptive_hierarchy_schema.as_ref(),
                adaptive_hierarchy_learner.as_mut(),
                adaptive_relationships.as_mut(),
                &adaptive_config,
                adaptive_edge_lifecycle.as_mut(),
            )?;
            decisions.push(decision);
        }

        if let Some(current) = accumulator.as_mut() {
            current
                .update(event.ts_ms, &observation.values(), event_flow_side(&event))
                .map_err(|error| error.to_owned())?;
        } else if !adaptive_mode {
            return Err("legacy window accumulator was not initialized".to_owned());
        }
        last_order_key = Some(order_key);
        last_event_ts_ms = Some(event.ts_ms);
        events_processed += 1;
    }

    if events_processed == 0 {
        return Err("window source contained no events".to_owned());
    }
    let first_event_ts_ms = started_at_ms.unwrap_or_default();
    let final_event_ts_ms = last_event_ts_ms.unwrap_or(first_event_ts_ms);
    let valid_windows = adaptive_relationships
        .as_ref()
        .map(|relationships| relationships.observations as usize)
        .unwrap_or_else(|| ring.valid_window_count());
    let dataset_hash = dataset_digest.finish();
    let run_config = serde_json::json!({
        "state_paced": config,
        "engine": engine,
        "adaptive_engine": adaptive_schema.as_ref().map(|schema| serde_json::json!({
            "engine": "qoin-adaptive-mechanics-v1",
            "schema_version": 2,
            "schema_fingerprint": schema.schema_fingerprint,
            "variable_keys": schema.variables.iter().map(|item| item.key.clone()).collect::<Vec<_>>(),
            "config": adaptive_config,
            "feeder_hierarchy": adaptive_hierarchy_schema.as_ref().map(|hierarchy| serde_json::json!({
                "schema_fingerprint": hierarchy.fingerprint,
                "mainstream_keys": hierarchy.mainstreams.iter().map(|item| item.key.clone()).collect::<Vec<_>>(),
                "feeder_keys": hierarchy.mainstreams.iter().flat_map(|item| item.feeders.iter().map(|feeder| feeder.key.clone())).collect::<Vec<_>>(),
            })),
        })),
        "source": &metadata,
    });
    let run_id = deterministic_backtest_run_id(&dataset_hash, model_version, &run_config);
    let buy_count = decisions
        .iter()
        .filter(|decision| decision.action == "buy")
        .count();
    let sell_count = decisions
        .iter()
        .filter(|decision| decision.action == "sell")
        .count();
    let close_count = decisions
        .iter()
        .filter(|decision| decision.action == "close")
        .count();
    let wait_count = decisions
        .iter()
        .filter(|decision| decision.action == "wait")
        .count();
    let mut data_quality_warnings = Vec::new();
    if event_type_counts.get("trade").copied().unwrap_or(0) == 0 {
        data_quality_warnings.push("Dataset contains no trade events; trade-flow features and trade-based fills are unavailable.");
    }
    if event_type_counts.get("book").copied().unwrap_or(0) == 0 {
        data_quality_warnings.push("Dataset contains no order-book events; spread, depth and book-based fills are unavailable.");
    }
    if event_type_counts.get("funding").copied().unwrap_or(0) == 0
        && metadata.market_profile == Some(qoin_vector_engine::MarketProfile::Derivatives)
    {
        data_quality_warnings.push(
            "Dataset contains no funding events; perpetual funding cashflows are not represented.",
        );
    }
    if executable_observations == 0 {
        data_quality_warnings.push(
            "Dataset contains no executable trade or top-of-book observations; no order can fill.",
        );
    }
    let aggregate_metrics = serde_json::json!({
        "events_processed": events_processed,
        "event_type_counts": event_type_counts,
        "executable_observations": executable_observations,
        "data_quality_warnings": data_quality_warnings,
        "windows_processed": windows_processed,
        "warmup_restarts": 0,
        "valid_windows": valid_windows,
        "decision_count": decisions.len(),
        "buy_count": buy_count,
        "sell_count": sell_count,
        "close_count": close_count,
        "wait_count": wait_count,
        "no_lookahead": true,
        "execution_mode": "decisions_only",
        "adaptive_engine": adaptive_schema.as_ref().map(|schema| serde_json::json!({
            "engine": "qoin-adaptive-mechanics-v1",
            "schema_version": 2,
            "schema_fingerprint": schema.schema_fingerprint,
            "variable_count": schema.variables.len(),
            "variable_keys": schema.variables.iter().map(|item| item.key.clone()).collect::<Vec<_>>(),
            "learning_observations": adaptive_relationships.as_ref().map(|state| state.observations).unwrap_or_default(),
            "directional_outcomes_matured": adaptive_relationships.as_ref().map(|state| state.directional_outcomes_matured).unwrap_or_default(),
            "pending_directional_outcomes": adaptive_relationships.as_ref().map(|state| state.pending_directional_outcomes.len()).unwrap_or_default(),
            "directional_weights": adaptive_relationships.as_ref().map(|state| state.directional_weights.clone()).unwrap_or_default(),
            "directional_weight_observations": adaptive_relationships.as_ref().map(|state| state.directional_weight_observations.clone()).unwrap_or_default(),
            "learned_weight": adaptive_config.learned_weight,
            "live_weight": adaptive_config.live_weight,
        })),
    });
    let run = BacktestRun {
        run_id,
        config: run_config,
        model_version: model_version.to_owned(),
        symbol: metadata.symbol,
        range_start_ms: first_event_ts_ms,
        range_end_ms: final_event_ts_ms,
        dataset_hash,
        data_mode: metadata.data_mode,
        aggregate_metrics,
        created_at_ms: chrono::Utc::now().timestamp_millis(),
    };
    let adaptive_learning_snapshot = adaptive_schema
        .as_ref()
        .zip(adaptive_relationships.as_ref())
        .map(|(schema, learner)| {
            serde_json::json!({
                "snapshot_version": 2,
                "instrument_id": schema.instrument_id,
                "venue_id": schema.venue_id,
                "market_type": schema.market_type,
                "schema_fingerprint": schema.schema_fingerprint,
                // Persist both learners: the Adaptive Mechanics variable learner
                // and the exact feeder/mainstream/market hierarchy that produced
                // the values consumed by those decisions.
                "hierarchy_checkpoint_version": 1,
                "hierarchy_schema": adaptive_hierarchy_schema.as_ref(),
                "hierarchy_learner": adaptive_hierarchy_learner.as_ref(),
                "variable_keys": learner.variable_keys,
                "prior_directional_weights": schema.variables.iter()
                    .map(|item| item.prior_directional_weight).collect::<Vec<_>>(),
                "directional_weights": learner.directional_weights,
                "directional_weight_observations": learner.directional_weight_observations,
                "directional_outcomes_matured": learner.directional_outcomes_matured,
                "pending_directional_outcomes": learner.pending_directional_outcomes,
                "observations": learner.observations,
                "first_window_start_ms": learner.first_window_start_ms,
                "last_window_end_ms": learner.last_window_end_ms,
                "pair_means_left": learner.pair_means_left,
                "pair_means_right": learner.pair_means_right,
                "co_moment": learner.co_moment,
                "pair_counts": learner.pair_counts,
                "learned_relationship_weights": learner.correlation_matrix(),
                "latest_attention_weights": decisions.iter().rev().find_map(|decision| {
                    decision.adaptive_mechanics.as_ref()
                        .and_then(|mechanics| mechanics.get("attention"))
                        .cloned()
                }),
                // Persist the terminal edge checkpoint beside relationship sufficient
                // statistics so a recovered session can verify both learners.
                "edge_lifecycle": adaptive_edge_lifecycle,
            })
        });
    Ok(StatePacedBacktestResult {
        run,
        events_processed,
        windows_processed,
        valid_windows,
        decisions,
        adaptive_learning_snapshot,
    })
}

fn is_executable_observation(event: &MarketEvent) -> bool {
    match event.event_type.as_str() {
        "trade" => {
            event
                .price
                .is_some_and(|price| price.is_finite() && price > 0.0)
                && event
                    .size
                    .is_some_and(|size| size.is_finite() && size > 0.0)
        }
        "book" => {
            let bid = event.bid.filter(|price| price.is_finite() && *price > 0.0);
            let ask = event.ask.filter(|price| price.is_finite() && *price > 0.0);
            bid.zip(ask).is_some_and(|(bid, ask)| ask >= bid)
                && event
                    .bid_size
                    .is_some_and(|size| size.is_finite() && size > 0.0)
                && event
                    .ask_size
                    .is_some_and(|size| size.is_finite() && size > 0.0)
        }
        _ => false,
    }
}

pub(crate) fn deterministic_backtest_run_id(
    dataset_hash: &str,
    model_version: &str,
    config: &serde_json::Value,
) -> String {
    let mut digest = Sha256::new();
    digest.update(b"qoin-state-paced-backtest-v1\0");
    digest.update(dataset_hash.as_bytes());
    digest.update(model_version.as_bytes());
    if let Ok(encoded) = serde_json::to_vec(config) {
        digest.update(encoded);
    }
    format!("qoin-backtest-{}", hex::encode(digest.finalize()))
}

/// Keep only the newest configured number of compact run metadata records.
/// Financial decisions, positions, and execution records are never pruned here.
pub(crate) async fn prune_backtest_runs(
    collection: &Collection<Document>,
    retention: usize,
) -> Result<u64, String> {
    if retention == 0 || retention > 10_000 {
        return Err("backtest retention must be between 1 and 10000".to_owned());
    }
    let options = FindOptions::builder()
        .sort(doc! { "created_at_ms": -1, "run_id": 1 })
        .skip(retention as u64)
        .limit(1)
        .projection(doc! { "created_at_ms": 1, "run_id": 1 })
        .build();
    let mut cursor = collection
        .find(None, options)
        .await
        .map_err(|error| format!("backtest retention boundary query failed: {error}"))?;
    let Some(boundary) = cursor
        .try_next()
        .await
        .map_err(|error| format!("backtest retention cursor failed: {error}"))?
    else {
        return Ok(0);
    };
    let cutoff_created_at_ms = boundary
        .get_i64("created_at_ms")
        .map_err(|error| format!("backtest retention timestamp invalid: {error}"))?;
    let cutoff_run_id = boundary
        .get_str("run_id")
        .map_err(|error| format!("backtest retention run ID invalid: {error}"))?;
    let result = collection
        .delete_many(
            doc! {
                "$or": [
                    { "created_at_ms": { "$lt": cutoff_created_at_ms } },
                    {
                        "created_at_ms": cutoff_created_at_ms,
                        "run_id": { "$gte": cutoff_run_id }
                    }
                ]
            },
            None,
        )
        .await
        .map_err(|error| format!("backtest retention cleanup failed: {error}"))?;
    Ok(result.deleted_count)
}

/// Persist immutable simulated fills in bounded, owner-scoped chunks.
/// Each chunk is insert-once; a retry must match the original payload exactly.
pub(crate) async fn persist_backtest_fills_once(
    collection: &Collection<Document>,
    owner_uid: &str,
    run_id: &str,
    fills: &[crate::backtest::ReplayFill],
) -> Result<usize, String> {
    if owner_uid.trim().is_empty() || run_id.trim().is_empty() {
        return Err("backtest fill persistence requires an owner and run ID".to_owned());
    }
    const CHUNK_SIZE: usize = 1_000;
    let mut persisted = 0usize;
    for (chunk_index, chunk) in fills.chunks(CHUNK_SIZE).enumerate() {
        let fill_values = mongodb::bson::to_bson(chunk)
            .map_err(|error| format!("backtest fill chunk serialization failed: {error}"))?;
        let chunk_index = i64::try_from(chunk_index)
            .map_err(|_| "backtest fill chunk index overflow".to_owned())?;
        let filter = doc! { "owner_uid": owner_uid, "run_id": run_id, "chunk_index": chunk_index };
        let insert = doc! { "owner_uid": owner_uid, "run_id": run_id, "chunk_index": chunk_index, "fills": fill_values.clone() };
        collection
            .update_one(
                filter.clone(),
                doc! { "$setOnInsert": insert },
                Some(UpdateOptions::builder().upsert(true).build()),
            )
            .await
            .map_err(|error| format!("backtest fill chunk persistence failed: {error}"))?;
        let stored = collection
            .find_one(filter, None)
            .await
            .map_err(|error| format!("backtest fill chunk verification failed: {error}"))?
            .ok_or_else(|| "backtest fill chunk disappeared after persistence".to_owned())?;
        if stored.get("fills") != Some(&fill_values) {
            return Err(format!(
                "backtest fill chunk {chunk_index} conflicts with an earlier persisted result"
            ));
        }
        persisted = persisted.saturating_add(chunk.len());
    }
    Ok(persisted)
}

/// Insert-once run metadata. The unique run_id index makes retries idempotent.
pub(crate) async fn persist_backtest_run_once(
    collection: &Collection<Document>,
    run: &BacktestRun,
) -> Result<(), String> {
    let document = mongodb::bson::to_document(run)
        .map_err(|error| format!("backtest run serialization failed: {error}"))?;
    collection
        .update_one(
            doc! { "run_id": &run.run_id },
            doc! { "$setOnInsert": document },
            Some(UpdateOptions::builder().upsert(true).build()),
        )
        .await
        .map_err(|error| format!("backtest run persistence failed: {error}"))?;
    Ok(())
}

#[cfg(test)]
pub(crate) fn synthetic_fixture_events(
    symbol: &str,
    venue: &str,
    window_ms: i64,
    window_count: usize,
    observations_per_window: usize,
) -> Vec<MarketEvent> {
    if window_ms <= 0 || window_count == 0 || observations_per_window == 0 {
        return Vec::new();
    }
    let spacing_ms = (window_ms / observations_per_window as i64).max(1);
    let mut events = Vec::with_capacity(window_count.saturating_mul(observations_per_window));
    for window in 0..window_count {
        let window_start = window as i64 * window_ms;
        for index in 0..observations_per_window {
            let ts_ms = window_start + 1_000 + index as i64 * spacing_ms;
            if index % 2 == 0 {
                let mid = 100.0
                    + window as f64 * 0.01
                    + index as f64 * 0.001 * (1.0 + window as f64 * 0.02);
                let spread = 0.01 + window as f64 * 0.0002 + (index % 6) as f64 * 0.0001;
                events.push(MarketEvent {
                    event_id: format!("synthetic-book-{window}-{index}"),
                    venue: venue.to_owned(),
                    symbol: symbol.to_owned(),
                    event_type: "book".to_owned(),
                    ts_ms,
                    price: None,
                    size: None,
                    side: None,
                    bid: Some(mid - spread),
                    ask: Some(mid + spread),
                    bid_size: Some(3.0),
                    ask_size: Some(1.0),
                    funding_rate: None,
                    open_interest: None,
                    liquidation_side: None,
                });
            } else {
                events.push(MarketEvent {
                    event_id: format!("synthetic-trade-{window}-{index}"),
                    venue: venue.to_owned(),
                    symbol: symbol.to_owned(),
                    event_type: "trade".to_owned(),
                    ts_ms,
                    price: Some(
                        100.0
                            + window as f64 * 0.01
                            + index as f64 * 0.001 * (1.0 + window as f64 * 0.02),
                    ),
                    size: Some(1.0),
                    side: Some("buy".to_owned()),
                    bid: None,
                    ask: None,
                    bid_size: None,
                    ask_size: None,
                    funding_rate: None,
                    open_interest: None,
                    liquidation_side: None,
                });
            }
        }
    }
    events
}

#[cfg(test)]
pub(crate) fn slice_events_for_fold(
    events: &[MarketEvent],
    from_ms: i64,
    to_ms: i64,
) -> Result<Vec<MarketEvent>, String> {
    if from_ms <= 0 || to_ms <= from_ms {
        return Err("fold event range must be positive and non-empty".into());
    }
    if events.windows(2).any(|pair| {
        (pair[1].ts_ms, pair[1].event_id.as_str()) <= (pair[0].ts_ms, pair[0].event_id.as_str())
    }) {
        return Err("fold source events must be strictly ordered by timestamp and event ID".into());
    }
    Ok(events
        .iter()
        .filter(|event| event.ts_ms >= from_ms && event.ts_ms < to_ms)
        .cloned()
        .collect())
}
#[cfg(test)]
mod fold_event_slice_tests {
    use super::*;
    fn make_event(id: &str, ts: i64) -> MarketEvent {
        MarketEvent {
            event_id: id.into(),
            venue: "test".into(),
            symbol: "EURUSD".into(),
            event_type: "trade".into(),
            ts_ms: ts,
            price: Some(1.0),
            size: Some(1.0),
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
    #[test]
    fn fold_slice_is_half_open_and_excludes_future_events() {
        let source_events = vec![
            make_event("a", 100),
            make_event("b", 200),
            make_event("c", 300),
            make_event("d", 400),
        ];
        let slice = slice_events_for_fold(&source_events, 200, 400).unwrap();
        assert_eq!(
            slice
                .iter()
                .map(|e| e.event_id.as_str())
                .collect::<Vec<_>>(),
            vec!["b", "c"]
        );
        assert!(slice.iter().all(|e| e.ts_ms < 400));
    }
    #[test]
    fn fold_slice_rejects_invalid_ranges_and_unordered_input() {
        assert!(
            slice_events_for_fold(&[make_event("a", 200), make_event("b", 100)], 100, 300).is_err()
        );
        assert!(slice_events_for_fold(&[], 300, 300).is_err());
    }
}

/// Attach the position size already selected by the execution engine to its
/// originating decision. No sizing calculation is performed here.
pub(crate) fn annotate_execution_decision_sizes(
    decisions: &mut [StatePacedBacktestDecision],
    fills: &[crate::backtest::ReplayFill],
) {
    for decision in decisions {
        decision.decision_size = fills
            .iter()
            .filter(|fill| fill.decision_event_id == decision.decision_event_id)
            .map(|fill| fill.target_quantity)
            .filter(|quantity| quantity.is_finite() && *quantity > 0.0)
            .max_by(f64::total_cmp);
    }
}

#[cfg(test)]
mod decision_size_annotation_tests {
    use super::{annotate_execution_decision_sizes, StatePacedBacktestDecision};
    use crate::backtest::{ReplayFill, ReplayOrderStatus};
    #[test]
    fn decision_size_comes_from_matching_execution_target_not_signal_score() {
        let mut decision:StatePacedBacktestDecision=serde_json::from_value(serde_json::json!({
   "decision_at_ms":1000,"decision_event_id":"decision-event","window_start_ms":1,"window_end_ms":2,
   "valid_windows":20,"action":"buy","score":0.97,"reason":null,"entry_trace":null,"vector_trace":null,
   "market_mechanics":null,"adaptive_mechanics":null,"vector_state":null,"interaction_state":null,
   "learned_live_contribution":null,"warmup_complete":true,"buy_probability":null,"sell_probability":null,
   "decision_size":null,"realized_next_window_direction":null
  })).unwrap();
        let fill = ReplayFill {
            order_id: "order-1".into(),
            status: ReplayOrderStatus::PartiallyFilled,
            ts_ms: 2000,
            event_id: "fill-event".into(),
            action: "BUY".into(),
            price: 100.0,
            quantity: 0.4,
            fee: 0.1,
            slippage_cost: 0.0,
            realized_pnl: 0.0,
            equity_after: 999.9,
            reason: "partial".into(),
            decision_ts_ms: 1000,
            decision_event_id: "decision-event".into(),
            submitted_ts_ms: 1100,
            submitted_event_id: "submit-event".into(),
            target_quantity: 2.5,
            filled_quantity: 0.4,
            remaining_quantity: 2.1,
            market_impact_bps: 0.0,
            market_impact_cost: 0.0,
        };
        annotate_execution_decision_sizes(std::slice::from_mut(&mut decision), &[fill]);
        assert_eq!(decision.decision_size, Some(2.5));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state_paced::DEFAULT_MODEL_VERSION;

    #[test]
    fn event_coverage_counts_only_executable_trade_and_book_observations() {
        let base = MarketEvent {
            event_id: "coverage".into(),
            venue: "binance_usdm".into(),
            symbol: "BTCUSDT".into(),
            event_type: "trade".into(),
            ts_ms: 1_000,
            price: Some(100.0),
            size: Some(1.0),
            side: Some("buy".into()),
            bid: None,
            ask: None,
            bid_size: None,
            ask_size: None,
            funding_rate: None,
            open_interest: None,
            liquidation_side: None,
        };
        assert!(is_executable_observation(&base));
        let mut price_only = base.clone();
        price_only.size = None;
        assert!(!is_executable_observation(&price_only));
        let mut book = base.clone();
        book.event_type = "book".into();
        book.price = None;
        book.size = None;
        book.side = None;
        book.bid = Some(99.0);
        book.ask = Some(101.0);
        book.bid_size = Some(2.0);
        book.ask_size = Some(3.0);
        assert!(is_executable_observation(&book));
        book.ask_size = Some(0.0);
        assert!(!is_executable_observation(&book));
        book.ask_size = Some(3.0);
        book.ask = Some(98.0);
        assert!(!is_executable_observation(&book));
    }

    #[test]
    fn stale_funding_is_unavailable_even_when_newer_unrelated_trades_arrive() {
        let event = MarketEvent {
            event_id: "current-trade".into(),
            venue: "binance_usdm".into(),
            symbol: "BTCUSDT".into(),
            event_type: "trade".into(),
            ts_ms: 40_000_000,
            price: Some(50_000.0),
            size: Some(0.1),
            side: Some("buy".into()),
            bid: None,
            ask: None,
            bid_size: None,
            ask_size: None,
            funding_rate: None,
            open_interest: None,
            liquidation_side: None,
        };
        let state = SymbolState {
            symbol: "BTCUSDT".into(),
            last_event_ts_ms: Some(event.ts_ms),
            last_trade_ts_ms: Some(event.ts_ms),
            trade_count: 1,
            order_flow_imbalance: 0.2,
            funding_rate: Some(0.001),
            last_funding_ts_ms: Some(event.ts_ms - 8 * 60 * 60 * 1_000 - 60_001),
            state_quality: 1.0,
            ..SymbolState::default()
        };

        let result = evaluate_market_profile_state(
            &event,
            &state,
            qoin_vector_engine::MarketProfile::Derivatives,
            "canonical:BTCUSDT",
            "binance_usdm",
        )
        .unwrap();

        assert!(result
            .unavailable_features
            .iter()
            .any(|key| key == "funding_pressure"));
        let funding_index = result
            .feature_names
            .iter()
            .position(|key| key == "funding_pressure")
            .unwrap();
        assert_eq!(result.availability_statuses[funding_index], "unavailable");
    }

    #[test]
    fn shared_live_and_backtest_profile_builder_preserves_only_observed_derivative_inputs() {
        let event = MarketEvent {
            event_id: "event-1000".into(),
            venue: "binance_usdm".into(),
            symbol: "BTCUSDT".into(),
            event_type: "trade".into(),
            ts_ms: 1_000,
            price: Some(50_000.0),
            size: Some(0.25),
            side: Some("buy".into()),
            bid: None,
            ask: None,
            bid_size: None,
            ask_size: None,
            funding_rate: None,
            open_interest: None,
            liquidation_side: None,
        };
        let state = SymbolState {
            symbol: "BTCUSDT".into(),
            last_event_ts_ms: Some(950),
            last_trade_ts_ms: Some(950),
            last_signed_trade_ts_ms: Some(950),
            classified_trade_size: 0.25,
            last_book_ts_ms: Some(900),
            spread_bps: Some(2.0),
            liquidity_available: true,
            liquidity_imbalance: 0.3,
            trade_count: 2,
            order_flow_imbalance: 0.4,
            ewma_abs_return: 0.02,
            funding_rate: Some(0.0001),
            last_funding_ts_ms: Some(900),
            open_interest: Some(10_000.0),
            last_open_interest_change_ts_ms: Some(940),
            open_interest_change: 0.05,
            liquidation_events: 1,
            last_liquidation_ts_ms: Some(970),
            liquidation_pressure: -0.2,
            basis_bps: Some(1.5),
            state_quality: 0.95,
            ..SymbolState::default()
        };

        let result = evaluate_market_profile_state(
            &event,
            &state,
            qoin_vector_engine::MarketProfile::Derivatives,
            "canonical:BTCUSDT",
            "binance_usdm",
        )
        .unwrap();

        assert_eq!(result.instrument_id, "canonical:BTCUSDT");
        assert_eq!(
            result.profile,
            qoin_vector_engine::MarketProfile::Derivatives
        );
        assert!((result.coverage - 4.0 / 8.0).abs() < 1e-12);
        assert_eq!(result.decision, "WAIT");
        assert_eq!(
            result
                .unavailable_features
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>(),
            vec![
                "options_implied_volatility",
                "put_call_pressure",
                "futures_basis_carry"
            ]
        );
        assert!(result.attention.iter().all(|row| row.len() == 8));
        assert!(result
            .attention
            .iter()
            .flatten()
            .all(|weight| weight.is_finite()));
        assert_eq!(result.feature_names.len(), 8);
        assert_eq!(result.directional_contributions.len(), 8);
    }

    fn synthetic_events(window_count: usize) -> Vec<MarketEvent> {
        synthetic_fixture_events("BTCUSDT", "synthetic_fixture", 300_000, window_count, 30)
    }

    fn historical_source(events: Vec<MarketEvent>) -> HistoricalWindowSource {
        HistoricalWindowSource::new(events, BacktestDataMode::Synthetic).unwrap()
    }

    fn test_instrument_definition(
        market_class: crate::market_instrument::MarketClass,
    ) -> crate::market_instrument::InstrumentDefinition {
        crate::market_instrument::InstrumentDefinition {
            instrument_id: "canonical-test-instrument".to_owned(),
            market_class,
            venue_id: "test-venue".to_owned(),
            native_symbol: "TEST".to_owned(),
            underlying_instrument_id: if market_class.is_derivative() {
                Some("underlying:TEST".to_owned())
            } else {
                None
            },
            base_currency: Some("USD".to_owned()),
            quote_currency: "USD".to_owned(),
            settlement_currency: "USD".to_owned(),
            contract_multiplier: rust_decimal::Decimal::new(1, 0),
            tick_size: rust_decimal::Decimal::new(1, 0),
            quantity_step: rust_decimal::Decimal::new(1, 0),
            activity_threshold: None,
            expiry_ts_ms: if matches!(
                market_class,
                crate::market_instrument::MarketClass::Future
                    | crate::market_instrument::MarketClass::Forward
                    | crate::market_instrument::MarketClass::Option
            ) {
                Some(1_900_000_000_000)
            } else {
                None
            },
            strike_price: if market_class == crate::market_instrument::MarketClass::Option {
                Some(rust_decimal::Decimal::ONE)
            } else {
                None
            },
            option_right: if market_class == crate::market_instrument::MarketClass::Option {
                Some(crate::market_instrument::OptionRight::Call)
            } else {
                None
            },
            settlement_type: if market_class.is_derivative() {
                Some(crate::market_instrument::SettlementType::Cash)
            } else {
                None
            },
            exercise_style: if market_class == crate::market_instrument::MarketClass::Option {
                Some(crate::market_instrument::OptionExerciseStyle::European)
            } else {
                None
            },
            margin_currency: if market_class.is_derivative() {
                Some("USD".to_owned())
            } else {
                None
            },
            inverse: false,
            contract_value: None,
            funding_interval_ms: if market_class
                == crate::market_instrument::MarketClass::PerpetualSwap
            {
                Some(28_800_000)
            } else {
                None
            },
            last_trade_ts_ms: None,
            delivery_ts_ms: None,
        }
    }

    #[test]
    fn backtest_profiles_match_live_canonical_market_class_mapping() {
        use crate::market_instrument::MarketClass;
        assert_eq!(
            market_profile_for_definition(&test_instrument_definition(MarketClass::Forex)).unwrap(),
            qoin_vector_engine::MarketProfile::Forex,
        );
        for market_class in [MarketClass::Equity, MarketClass::Etf] {
            assert_eq!(
                market_profile_for_definition(&test_instrument_definition(market_class)).unwrap(),
                qoin_vector_engine::MarketProfile::Stocks,
            );
        }
        for market_class in [
            MarketClass::Future,
            MarketClass::Option,
            MarketClass::Forward,
            MarketClass::PerpetualSwap,
        ] {
            assert_eq!(
                market_profile_for_definition(&test_instrument_definition(market_class)).unwrap(),
                qoin_vector_engine::MarketProfile::Derivatives,
            );
        }
        assert_eq!(
            market_profile_for_definition(&test_instrument_definition(MarketClass::CryptoSpot))
                .unwrap(),
            qoin_vector_engine::MarketProfile::CryptoSpot,
        );
        assert!(
            market_profile_for_definition(&test_instrument_definition(MarketClass::Index)).is_err()
        );
    }

    #[test]
    fn mongo_trade_level_requires_real_size_and_aggressor_side() {
        let events = synthetic_fixture_events("BTCUSDT", "fixture", 300_000, 1, 2);
        let trade = events
            .into_iter()
            .find(|event| event.event_type == "trade")
            .unwrap();
        assert_eq!(
            validate_event_mode(&trade, BacktestDataMode::TradeLevel),
            Ok((true, true))
        );

        let mut missing_side = trade.clone();
        missing_side.side = None;
        assert!(validate_event_mode(&missing_side, BacktestDataMode::TradeLevel).is_err());

        let mut zero_size = trade;
        zero_size.size = Some(0.0);
        assert!(validate_event_mode(&zero_size, BacktestDataMode::TradeLevel).is_err());
    }

    #[test]
    fn mongo_proxy_mode_accepts_observed_quotes_without_fabricating_trade_fields() {
        let quote = synthetic_fixture_events("EURUSD", "exness", 300_000, 1, 2)
            .into_iter()
            .find(|event| event.event_type == "book")
            .unwrap();
        assert_eq!(
            validate_event_mode(&quote, BacktestDataMode::Proxy),
            Ok((true, false))
        );
        assert!(validate_event_mode(&quote, BacktestDataMode::Synthetic).is_err());
    }

    struct FixtureHistoricalStream {
        events: VecDeque<MarketEvent>,
    }

    #[async_trait]
    impl HistoricalStream for FixtureHistoricalStream {
        async fn next_event(&mut self) -> Result<Option<MarketEvent>, String> {
            Ok(self.events.pop_front())
        }
    }

    #[tokio::test]
    async fn capturing_stream_reuses_the_exact_events_consumed_by_the_engine() {
        let events = synthetic_fixture_events("BTCUSDT", "binance_spot", 300_000, 2, 2);
        let buffer = new_captured_event_buffer();
        let mut stream = CapturingHistoricalStream::new(
            FixtureHistoricalStream {
                events: events.clone().into(),
            },
            buffer.clone(),
        );
        let mut returned_ids = Vec::new();
        while let Some(event) = stream.next_event().await.unwrap() {
            returned_ids.push((event.ts_ms, event.event_id));
        }
        drop(stream);
        let captured = take_captured_events(buffer).unwrap();
        let captured_ids = captured
            .into_iter()
            .map(|event| (event.ts_ms, event.event_id))
            .collect::<Vec<_>>();
        assert_eq!(captured_ids, returned_ids);
    }

    #[tokio::test]
    async fn provider_historical_stream_adapter_is_bounded_and_ordered() {
        let events = synthetic_fixture_events("EURUSD", "exness", 300_000, 2, 2);
        let from_ms = events.first().unwrap().ts_ms;
        let to_ms = events.last().unwrap().ts_ms;
        let metadata = WindowSourceMetadata {
            provider: "exness_public_tick_history".to_owned(),
            dataset_id: None,
            symbol: "EURUSD".to_owned(),
            venue: "exness".to_owned(),
            instrument_id: Some("exness:EURUSD".to_owned()),
            market_profile: Some(qoin_vector_engine::MarketProfile::Forex),
            data_mode: BacktestDataMode::Proxy,
            range_start_ms: Some(from_ms),
            range_end_ms: Some(to_ms),
        };
        let stream = FixtureHistoricalStream {
            events: events.clone().into(),
        };
        let mut source =
            StreamingHistoricalWindowSource::new(metadata, stream, events.len() as i64).unwrap();
        let mut returned = 0usize;
        while source.next_event().await.unwrap().is_some() {
            returned += 1;
        }
        assert_eq!(returned, events.len());

        let metadata = WindowSourceMetadata {
            provider: "exness_public_tick_history".to_owned(),
            dataset_id: None,
            symbol: "EURUSD".to_owned(),
            venue: "exness".to_owned(),
            instrument_id: Some("exness:EURUSD".to_owned()),
            market_profile: Some(qoin_vector_engine::MarketProfile::Forex),
            data_mode: BacktestDataMode::Proxy,
            range_start_ms: Some(from_ms),
            range_end_ms: Some(to_ms),
        };
        let stream = FixtureHistoricalStream {
            events: events.into(),
        };
        let mut bounded = StreamingHistoricalWindowSource::new(metadata, stream, 1).unwrap();
        assert!(bounded.next_event().await.unwrap().is_some());
        assert!(bounded.next_event().await.is_err());
    }

    struct FixtureLiveStream {
        events: VecDeque<MarketEvent>,
    }

    #[async_trait]
    impl LiveStream for FixtureLiveStream {
        async fn next_event(&mut self) -> Result<Option<MarketEvent>, String> {
            Ok(self.events.pop_front())
        }
    }

    #[tokio::test]
    async fn live_stream_adapter_preserves_event_time_order() {
        let events = synthetic_fixture_events("BTCUSDT", "live_fixture", 300_000, 1, 2);
        let expected_ids = events
            .iter()
            .map(|event| event.event_id.clone())
            .collect::<Vec<_>>();
        let metadata = WindowSourceMetadata {
            provider: "synthetic_fixture".to_owned(),
            dataset_id: None,
            symbol: "BTCUSDT".to_owned(),
            venue: "live_fixture".to_owned(),
            instrument_id: None,
            market_profile: None,
            data_mode: BacktestDataMode::Synthetic,
            range_start_ms: None,
            range_end_ms: None,
        };
        let stream = FixtureLiveStream {
            events: events.into(),
        };
        let mut source = LiveWindowSource::new(metadata, stream).unwrap();
        assert_eq!(
            source.next_event().await.unwrap().unwrap().event_id,
            expected_ids[0]
        );
        assert_eq!(
            source.next_event().await.unwrap().unwrap().event_id,
            expected_ids[1]
        );
        assert!(source.next_event().await.unwrap().is_none());
    }

    #[test]
    fn runtime_provider_registration_drives_an_eight_factor_live_schema() {
        let provider = "dynamic-schema-test-provider";
        let features = [
            "order_flow_imbalance",
            "liquidity_spread",
            "realized_volatility",
            "rate_differential",
            "macro_divergence",
            "session_momentum",
            "currency_risk_pressure",
            "equity_order_flow",
        ];
        crate::providers::register_adaptive_capabilities(provider, &["forex"], &features).unwrap();
        let schema = adaptive_schema_for_profile(
            qoin_vector_engine::MarketProfile::Forex,
            "fixture:EURUSD",
            provider,
            "EURUSD",
        )
        .unwrap();
        assert_eq!(schema.variables.len(), 8);

        let event = synthetic_fixture_events("EURUSD", provider, ADAPTIVE_WINDOW_DURATION_MS, 1, 2)
            .into_iter()
            .next()
            .unwrap();
        let snapshot = build_market_profile_snapshot(
            &event,
            &SymbolState::default(),
            qoin_vector_engine::MarketProfile::Forex,
            "fixture:EURUSD",
            provider,
        )
        .unwrap();
        assert_eq!(snapshot.variables.len(), 8);
        let decision = evaluate_market_profile_state(
            &event,
            &SymbolState::default(),
            qoin_vector_engine::MarketProfile::Forex,
            "fixture:EURUSD",
            provider,
        )
        .unwrap();
        assert_eq!(decision.feature_names.len(), 8);
        assert_eq!(decision.attention.len(), 8);
        assert!(decision.attention.iter().all(|row| row.len() == 8));
        assert_eq!(decision.decision, "WAIT");
    }

    #[test]
    fn provider_cannot_advertise_an_unimplemented_engine_variable() {
        crate::providers::register_adaptive_capabilities(
            "unknown-feature-test-provider",
            &["forex"],
            &["provider_private_factor_not_in_engine_catalogue"],
        )
        .unwrap();
        let error = adaptive_schema_for_profile(
            qoin_vector_engine::MarketProfile::Forex,
            "fx:EURUSD",
            "unknown-feature-test-provider",
            "EURUSD",
        )
        .unwrap_err();
        assert!(error.contains("without engine definitions"));
        assert!(error.contains("provider_private_factor_not_in_engine_catalogue"));
    }

    #[test]
    fn adaptive_schema_dimensions_follow_the_market_and_available_adapter_features() {
        let forex = adaptive_schema_for_profile(
            qoin_vector_engine::MarketProfile::Forex,
            "fx:EURUSD",
            "exness",
            "EURUSD",
        )
        .unwrap();
        let stocks = adaptive_schema_for_profile(
            qoin_vector_engine::MarketProfile::Stocks,
            "equity:AAPL",
            "alpaca",
            "AAPL",
        )
        .unwrap();
        let derivatives = adaptive_schema_for_profile(
            qoin_vector_engine::MarketProfile::Derivatives,
            "future:BTCUSDT",
            "binance_usdm",
            "BTCUSDT",
        )
        .unwrap();
        assert_eq!(forex.variables.len(), 3);
        assert_eq!(stocks.variables.len(), 1);
        let stock_volatility_prior =
            qoin_vector_engine::profile_variables(qoin_vector_engine::MarketProfile::Stocks)
                .iter()
                .find(|item| item.key == "realized_volatility")
                .unwrap()
                .directional_weight;
        assert_eq!(
            stocks
                .variables
                .iter()
                .find(|item| item.key == "realized_volatility")
                .unwrap()
                .prior_directional_weight,
            stock_volatility_prior,
        );
        assert_eq!(derivatives.variables.len(), 3);
        // The test adapter advertises the entire cross-market factor catalogue;
        // discovery must preserve that provider-defined 20-dimensional contract
        // instead of truncating it to the legacy seven-variable profile.
        let expanded = adaptive_schema_for_profile(
            qoin_vector_engine::MarketProfile::Forex,
            "fixture:EURUSD",
            "synthetic_fixture",
            "EURUSD",
        )
        .unwrap();
        assert_eq!(expanded.variables.len(), 20);
        let fixture_event = synthetic_fixture_events(
            "EURUSD",
            "synthetic_fixture",
            ADAPTIVE_WINDOW_DURATION_MS,
            1,
            2,
        )
        .into_iter()
        .next()
        .unwrap();
        let fixture_snapshot = build_market_profile_snapshot(
            &fixture_event,
            &SymbolState::default(),
            qoin_vector_engine::MarketProfile::Forex,
            "fixture:EURUSD",
            "synthetic_fixture",
        )
        .unwrap();
        assert_eq!(fixture_snapshot.variables.len(), 20);
        assert_eq!(
            fixture_snapshot
                .variables
                .iter()
                .map(|item| item.key.as_str())
                .collect::<std::collections::BTreeSet<_>>()
                .len(),
            20,
        );
        let expanded_decision = evaluate_market_profile_state(
            &fixture_event,
            &SymbolState::default(),
            qoin_vector_engine::MarketProfile::Forex,
            "fixture:EURUSD",
            "synthetic_fixture",
        )
        .unwrap();
        assert_eq!(expanded_decision.feature_names.len(), 20);
        assert_eq!(expanded_decision.attention.len(), 20);
        assert!(expanded_decision
            .attention
            .iter()
            .all(|row| row.len() == 20));
        assert_eq!(expanded_decision.decision, "WAIT");
        assert!(!derivatives.variables.iter().any(|item| matches!(
            item.key.as_str(),
            "liquidation_pressure"
                | "options_implied_volatility"
                | "put_call_pressure"
                | "futures_basis_carry"
        )));
        let unimplemented_provider = adaptive_schema_for_profile(
            qoin_vector_engine::MarketProfile::Derivatives,
            "future:ES",
            "cme",
            "ES",
        )
        .unwrap();
        assert!(unimplemented_provider.variables.is_empty());
        assert_ne!(
            forex
                .variables
                .iter()
                .map(|item| &item.key)
                .collect::<Vec<_>>(),
            derivatives
                .variables
                .iter()
                .map(|item| &item.key)
                .collect::<Vec<_>>(),
        );
        for schema in [&forex, &stocks, &derivatives] {
            for variable in &schema.variables {
                assert_eq!(
                    variable.source,
                    match variable.key.as_str() {
                        "liquidity_spread" => format!(
                            "provider_adapter:{}:{}:spread_bps",
                            schema.venue_id,
                            schema.instrument_id.rsplit(':').next().unwrap_or_default(),
                        ),
                        "session_momentum" => format!(
                            "state_paced_rolling:{}:{}:session_momentum_60m",
                            schema.venue_id,
                            schema.instrument_id.rsplit(':').next().unwrap_or_default(),
                        ),
                        _ => format!(
                            "state_paced_rolling:{}:{}:{}",
                            schema.venue_id,
                            schema.instrument_id.rsplit(':').next().unwrap_or_default(),
                            variable.key,
                        ),
                    },
                );
            }
        }
    }

    #[tokio::test]
    async fn provider_backtest_uses_adaptive_vector_and_learns_only_after_each_decision() {
        const BASE_TS_MS: i64 = 1_700_000_000_000;
        let mut events = synthetic_fixture_events("EURUSD", "exness", 300_000, 30, 30);
        for event in &mut events {
            event.ts_ms += BASE_TS_MS;
        }
        let mut source = HistoricalWindowSource::new(events, BacktestDataMode::Proxy).unwrap();
        source.metadata.instrument_id = Some("fx:EURUSD".to_owned());
        source.metadata.market_profile = Some(qoin_vector_engine::MarketProfile::Forex);

        let result = run_state_paced_backtest(
            &mut source,
            &StatePacedConfig::default(),
            &EngineConfig::default(),
            DEFAULT_MODEL_VERSION,
        )
        .await
        .unwrap();

        assert_eq!(result.decisions.len(), 30);
        assert_eq!(result.valid_windows, 30);
        let learning = result
            .adaptive_learning_snapshot
            .as_ref()
            .expect("provider-backed replay persists both adaptive learners");
        assert_eq!(
            learning
                .get("hierarchy_checkpoint_version")
                .and_then(serde_json::Value::as_i64),
            Some(1)
        );
        assert!(learning
            .get("hierarchy_schema")
            .is_some_and(|value| value.is_object()));
        assert!(learning
            .get("hierarchy_learner")
            .is_some_and(|value| value.is_object()));
        assert!(result.decisions.iter().all(|decision| {
            decision.adaptive_mechanics.is_some()
                && decision.vector_trace == decision.adaptive_mechanics
                && decision.vector_trace.as_ref()
                    .and_then(|trace| trace.get("hierarchy"))
                    .and_then(|hierarchy| hierarchy.get("normalized_snapshot"))
                    .and_then(|snapshot| snapshot.get("mainstreams"))
                    .and_then(serde_json::Value::as_array)
                    .is_some_and(|mainstreams| !mainstreams.is_empty())
        }), "provider-backed replay must persist its exact feeder hierarchy with every adaptive decision");
        assert_eq!(
            result.decisions[0].adaptive_mechanics.as_ref().unwrap()["reason"],
            "edge lifecycle has not independently established decision eligibility"
        );
        assert_eq!(
            result.decisions[0].adaptive_mechanics.as_ref().unwrap()["edge_lifecycle"]
                ["lifecycle_status"],
            "DETECTED"
        );
        assert_eq!(
            result.decisions[0].adaptive_mechanics.as_ref().unwrap()["edge_execution_eligible"],
            false
        );
        assert_ne!(
            result.decisions[25].adaptive_mechanics.as_ref().unwrap()["reason"],
            "learning-only warm-up interval has not completed"
        );
        assert_eq!(
            result.run.aggregate_metrics["adaptive_engine"]["variable_count"],
            3
        );
        assert!(
            result.run.aggregate_metrics["adaptive_engine"]["directional_outcomes_matured"]
                .as_u64()
                .unwrap_or_default()
                > 0,
            "provider-backed backtest should mature forward-return labels after readiness",
        );
        assert_eq!(
            result.run.aggregate_metrics["adaptive_engine"]["learned_weight"],
            0.2
        );
        assert_eq!(
            result.run.aggregate_metrics["adaptive_engine"]["live_weight"],
            0.8
        );

        // Constrain the legacy ring to one retained window. Adaptive replay
        // must report its own accumulated learner observations, not the
        // truncated count from the compatibility ring.
        let mut constrained_events = synthetic_fixture_events("EURUSD", "exness", 300_000, 30, 30);
        for event in &mut constrained_events {
            event.ts_ms += BASE_TS_MS;
        }
        let mut constrained_source =
            HistoricalWindowSource::new(constrained_events, BacktestDataMode::Proxy).unwrap();
        constrained_source.metadata.instrument_id = Some("fx:EURUSD".to_owned());
        constrained_source.metadata.market_profile = Some(qoin_vector_engine::MarketProfile::Forex);
        let constrained_config = StatePacedConfig {
            ring_capacity: 1,
            min_valid_windows: 1,
            ..StatePacedConfig::default()
        };
        let constrained = run_state_paced_backtest(
            &mut constrained_source,
            &constrained_config,
            &EngineConfig::default(),
            DEFAULT_MODEL_VERSION,
        )
        .await
        .unwrap();
        assert!(constrained.decisions.iter().all(|decision| {
            decision.adaptive_mechanics.is_some()
                && decision.reason.as_deref() != Some("insufficient_state")
        }));
        // The first adaptive decision is allowed to report a single observation;
        // later decisions must retain their cumulative count even with ring_capacity=1.
        assert!(constrained
            .decisions
            .iter()
            .any(|decision| decision.valid_windows > 1));
    }

    #[tokio::test]
    async fn synthetic_runner_uses_shared_windows_without_a_fixed_learning_delay() {
        let mut source = historical_source(synthetic_events(13));
        let result = run_state_paced_backtest(
            &mut source,
            &StatePacedConfig::default(),
            &EngineConfig::default(),
            DEFAULT_MODEL_VERSION,
        )
        .await
        .unwrap();

        assert_eq!(result.events_processed, 390);
        assert_eq!(result.windows_processed, 12);
        assert_eq!(result.valid_windows, 12);
        assert_eq!(result.decisions.len(), 12);
        assert!(result.decisions.iter().all(|decision| {
            decision.reason.as_deref() == Some("synthetic_fixture_non_executable")
                && decision.entry_trace.is_none()
        }));
        assert_eq!(result.decisions[11].decision_at_ms, 3_601_000);
        assert_eq!(result.run.data_mode, BacktestDataMode::Synthetic);
        assert!(result.run.dataset_hash.starts_with("sha256:"));
        assert!(result.run.aggregate_metrics["no_lookahead"]
            .as_bool()
            .unwrap_or(false));
        assert_eq!(
            result.decisions[11].reason.as_deref(),
            Some("synthetic_fixture_non_executable")
        );
        assert!(result
            .decisions
            .iter()
            .all(|decision| { decision.action == "wait" && decision.entry_trace.is_none() }));
    }

    #[tokio::test]
    async fn future_events_change_dataset_hash_not_prior_committed_decision() {
        let base = synthetic_events(13);
        let mut extended = base.clone();
        let mut future = synthetic_events(14)
            .into_iter()
            .skip(base.len())
            .collect::<Vec<_>>();
        for event in &mut future {
            if event.ts_ms > 3_601_000 {
                if let Some(price) = event.price.as_mut() {
                    *price *= 1.25;
                }
            }
        }
        extended.extend(future);

        let mut base_source = historical_source(base);
        let mut extended_source = historical_source(extended);
        let base_result = run_state_paced_backtest(
            &mut base_source,
            &StatePacedConfig::default(),
            &EngineConfig::default(),
            DEFAULT_MODEL_VERSION,
        )
        .await
        .unwrap();
        let extended_result = run_state_paced_backtest(
            &mut extended_source,
            &StatePacedConfig::default(),
            &EngineConfig::default(),
            DEFAULT_MODEL_VERSION,
        )
        .await
        .unwrap();

        assert_ne!(
            base_result.run.dataset_hash,
            extended_result.run.dataset_hash
        );
        assert_eq!(base_result.decisions[11], extended_result.decisions[11]);
    }

    #[test]
    fn forex_market_profile_backtest_keeps_unfed_variables_unavailable() {
        let event = MarketEvent {
            event_id: "forex-profile-test".to_owned(),
            venue: "exness".to_owned(),
            symbol: "EURUSD".to_owned(),
            event_type: "trade".to_owned(),
            ts_ms: 10_000,
            price: Some(1.08),
            size: Some(1.0),
            side: Some("buy".to_owned()),
            bid: None,
            ask: None,
            bid_size: None,
            ask_size: None,
            funding_rate: None,
            open_interest: None,
            liquidation_side: None,
        };
        let state = SymbolState {
            venue: "exness".to_owned(),
            symbol: "EURUSD".to_owned(),
            trade_count: 2,
            last_trade_ts_ms: Some(10_000),
            last_signed_trade_ts_ms: Some(10_000),
            classified_trade_size: 1.0,
            last_price_ts_ms: Some(10_000),
            recent_return_observations: VecDeque::from([(9_000, 0.01), (9_500, -0.01)]),
            order_flow_imbalance: 0.7,
            ewma_abs_return: 0.0,
            state_quality: 0.9,
            last_event_ts_ms: Some(10_000),
            ..SymbolState::default()
        };
        let decision = market_profile_decision(
            &event,
            &state,
            qoin_vector_engine::MarketProfile::Forex,
            "exness:EURUSD",
        )
        .expect("profile evaluation should return a fail-closed decision");
        assert_eq!(decision["decision"], "WAIT");
        assert!((decision["coverage"].as_f64().unwrap() - (2.0 / 8.0)).abs() < 1e-12);
        assert_eq!(
            decision["unavailable_features"].as_array().unwrap().len(),
            5
        );
    }

    #[tokio::test]
    async fn identical_synthetic_inputs_produce_identical_dataset_hash_and_run_id() {
        let events = synthetic_events(13);
        let mut first_source = historical_source(events.clone());
        let mut second_source = historical_source(events);
        let first = run_state_paced_backtest(
            &mut first_source,
            &StatePacedConfig::default(),
            &EngineConfig::default(),
            DEFAULT_MODEL_VERSION,
        )
        .await
        .unwrap();
        let second = run_state_paced_backtest(
            &mut second_source,
            &StatePacedConfig::default(),
            &EngineConfig::default(),
            DEFAULT_MODEL_VERSION,
        )
        .await
        .unwrap();
        assert_eq!(first.run.dataset_hash, second.run.dataset_hash);
        assert_eq!(first.run.run_id, second.run.run_id);
    }
}

/// Persist replay decisions in bounded chunks alongside fills. Negative chunk
/// indexes keep the existing fill-chunk keyspace disjoint.
pub(crate) async fn persist_backtest_decisions_once(
    collection: &Collection<Document>,
    owner_uid: &str,
    run_id: &str,
    decisions: &[StatePacedBacktestDecision],
) -> Result<usize, String> {
    if owner_uid.trim().is_empty() || run_id.trim().is_empty() {
        return Err("backtest decision persistence requires owner and run ID".into());
    }
    const CHUNK_SIZE: usize = 250;
    for (index, chunk) in decisions.chunks(CHUNK_SIZE).enumerate() {
        let chunk_index =
            -i64::try_from(index).map_err(|_| "decision chunk index overflow".to_owned())? - 1;
        let values = mongodb::bson::to_bson(chunk)
            .map_err(|e| format!("decision chunk serialization failed: {e}"))?;
        let first = chunk.first().map(|d| d.decision_at_ms).unwrap_or_default();
        let last = chunk.last().map(|d| d.decision_at_ms).unwrap_or_default();
        let filter = doc! {"owner_uid":owner_uid,"run_id":run_id,"record_type":"decision_chunk","chunk_index":chunk_index};
        let insert = doc! {"owner_uid":owner_uid,"run_id":run_id,"record_type":"decision_chunk","chunk_index":chunk_index,
        "decision_count":chunk.len() as i64,"from_ts_ms":first,"to_ts_ms":last,"decisions":values.clone()};
        collection
            .update_one(
                filter.clone(),
                doc! {"$setOnInsert":insert},
                Some(UpdateOptions::builder().upsert(true).build()),
            )
            .await
            .map_err(|e| format!("backtest decision chunk persistence failed: {e}"))?;
        let stored = collection
            .find_one(filter, None)
            .await
            .map_err(|e| format!("backtest decision verification failed: {e}"))?
            .ok_or_else(|| "backtest decision chunk disappeared after persistence".to_owned())?;
        if stored.get("decisions") != Some(&values) {
            return Err(format!(
                "decision chunk {chunk_index} conflicts with a prior replay"
            ));
        }
    }
    Ok(decisions.len())
}

/// Attach the realized direction of the immediately following completed window.
/// This is a post-decision label and is never fed back into the engine.
pub(crate) fn annotate_realized_next_window_direction(
    decisions: &mut [StatePacedBacktestDecision],
    events: &[MarketEvent],
    window_ms: i64,
) -> Result<(), String> {
    if window_ms <= 0 {
        return Err("next-window label duration must be positive".into());
    }
    for decision in decisions {
        let start = decision.window_end_ms;
        let end = start
            .checked_add(window_ms)
            .ok_or("next-window label boundary overflow")?;
        let mut first: Option<(i64, f64)> = None;
        let mut last: Option<(i64, f64)> = None;
        for event in events.iter().filter(|event| {
            event.event_type == "trade"
                && event.ts_ms >= start
                && event.ts_ms < end
                && event.price.is_some_and(|p| p.is_finite() && p > 0.0)
                && event.size.is_some_and(|q| q.is_finite() && q > 0.0)
        }) {
            let price = event.price.unwrap_or_default();
            if first.is_none_or(|(ts, _)| event.ts_ms < ts) {
                first = Some((event.ts_ms, price));
            }
            if last.is_none_or(|(ts, _)| event.ts_ms > ts) {
                last = Some((event.ts_ms, price));
            }
        }
        decision.realized_next_window_direction = match (first, last) {
            (Some((first_ts, first_price)), Some((last_ts, last_price))) if last_ts > first_ts => {
                Some(
                    (if last_price > first_price {
                        "up"
                    } else if last_price < first_price {
                        "down"
                    } else {
                        "flat"
                    })
                    .to_owned(),
                )
            }
            _ => None,
        };
    }
    Ok(())
}

#[cfg(test)]
mod next_window_label_tests {
    use super::*;

    fn event(id: &str, ts: i64, price: f64) -> MarketEvent {
        MarketEvent {
            event_id: id.into(),
            venue: "test".into(),
            symbol: "EURUSD".into(),
            event_type: "trade".into(),
            ts_ms: ts,
            price: Some(price),
            size: Some(1.0),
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
    fn decision() -> StatePacedBacktestDecision {
        serde_json::from_value(serde_json::json!({
            "decision_at_ms":1000,"decision_event_id":"decision-event",
            "window_start_ms":0,"window_end_ms":300000,"valid_windows":20,"action":"buy",            "score":0.5,"reason":null,"entry_trace":null,"vector_trace":null,
            "market_mechanics":null,"adaptive_mechanics":null,"vector_state":null,
            "interaction_state":null,"learned_live_contribution":null,"warmup_complete":true,
            "buy_probability":null,"sell_probability":null,"decision_size":null,
            "realized_next_window_direction":null
        }))
        .unwrap()
    }
    #[test]
    fn persisted_backtest_decisions_round_trip_evidence_readiness() {
        let mut value = decision();
        value.evidence_readiness = EvidenceReadiness {
            independent_observations: 24,
            pairwise_relationships: Vec::new(),
            maximum_pairwise_uncertainty: 0.42,
            relationship_stability: 0.91,
            stability_observations: 8,
            feature_coverage: 1.0,
            univariate_mode: false,
            data_fresh: true,
            ready: true,
            reasons: Vec::new(),
        };
        let encoded = serde_json::to_value(&value).unwrap();
        assert_eq!(
            encoded["evidence_readiness"]["independent_observations"],
            24
        );
        assert_eq!(encoded["evidence_readiness"]["ready"], true);
        let restored: StatePacedBacktestDecision = serde_json::from_value(encoded).unwrap();
        assert_eq!(restored.evidence_readiness, value.evidence_readiness);
    }

    #[test]
    fn labels_only_the_immediately_following_completed_window() {
        let mut decisions = vec![decision()];
        let events = vec![
            event("current", 299_999, 100.0),
            event("next-open", 300_001, 101.0),
            event("next-close", 599_999, 102.0),
            event("later", 600_001, 90.0),
        ];
        annotate_realized_next_window_direction(&mut decisions, &events, 300_000).unwrap();
        assert_eq!(
            decisions[0].realized_next_window_direction.as_deref(),
            Some("up")
        );
    }
    #[test]
    fn does_not_invent_direction_when_next_window_has_one_trade_or_no_trades() {
        let mut decisions = vec![decision()];
        annotate_realized_next_window_direction(
            &mut decisions,
            &[event("only", 300_001, 101.0)],
            300_000,
        )
        .unwrap();
        assert_eq!(decisions[0].realized_next_window_direction, None);
        annotate_realized_next_window_direction(&mut decisions, &[], 300_000).unwrap();
        assert_eq!(decisions[0].realized_next_window_direction, None);
    }
}

#[cfg(test)]
mod adaptive_provider_schema_tests {
    use super::adaptive_schema_for_profile;
    use qoin_vector_engine::MarketProfile;

    #[test]
    fn adaptive_schema_is_built_from_runtime_provider_capability_contract() {
        crate::providers::register_adaptive_capabilities(
            "adaptive_schema_test_provider",
            &["forex"],
            &["session_momentum", "rate_differential"],
        )
        .unwrap();

        let schema = adaptive_schema_for_profile(
            MarketProfile::Forex,
            "canonical:EURUSD",
            "adaptive_schema_test_provider",
            "EURUSD",
        )
        .unwrap();
        let keys = schema
            .variables
            .iter()
            .map(|item| item.key.as_str())
            .collect::<Vec<_>>();
        assert_eq!(keys, vec!["rate_differential", "session_momentum"]);
        assert!(schema.variables.iter().all(|item| {
            item.source.contains("adaptive_schema_test_provider")
                || item.source.starts_with("state_paced_rolling:")
        }));
    }

    #[test]
    fn adaptive_schema_does_not_fall_back_to_another_provider_or_market() {
        assert!(adaptive_schema_for_profile(
            MarketProfile::Forex,
            "canonical:EURUSD",
            "unregistered_adaptive_provider",
            "EURUSD",
        )
        .unwrap_err()
        .contains("no provider-supported variables"));
    }
}

#[cfg(test)]
mod provider_adaptive_schema_tests {
    use super::{adaptive_profile_window, adaptive_schema_for_profile};
    use crate::{adaptive_mechanics::AdaptiveRelationshipState, MarketEvent};
    use qoin_vector_engine::{MarketMechanicsSnapshot, MarketProfile, VariableObservation};

    #[test]
    fn binance_options_live_window_uses_only_its_declared_causal_features() {
        let timestamp = 1_000_000_i64;
        let symbol = "BTC-260626-100000-C";
        let instrument_id = format!("binance_options:{symbol}");
        let venue = "binance_options";
        let observation = |key: &str, source: String| VariableObservation {
            key: key.to_owned(),
            value: Some(0.25),
            quality: 1.0,
            source: Some(source),
            event_time_ms: Some(timestamp - 10),
            available_at_ms: Some(timestamp - 5),
        };
        let snapshot = MarketMechanicsSnapshot {
            profile: MarketProfile::Derivatives,
            instrument_id: instrument_id.clone(),
            venue_id: venue.to_owned(),
            event_time_cutoff_ms: timestamp,
            variables: vec![
                observation(
                    "derivative_order_flow",
                    format!("state_paced_rolling:{venue}:{symbol}:derivative_order_flow"),
                ),
                observation(
                    "liquidity_spread",
                    format!("provider_adapter:{venue}:{symbol}:spread_bps"),
                ),
                observation(
                    "realized_volatility",
                    format!("state_paced_rolling:{venue}:{symbol}:realized_volatility"),
                ),
                observation(
                    "funding_pressure",
                    format!("state_paced_rolling:{venue}:{symbol}:funding_pressure"),
                ),
            ],
            spread_bps: Some(12.0),
            spread_age_ms: Some(5),
        };
        let event = MarketEvent {
            event_id: "options-adaptive-window-test".to_owned(),
            venue: venue.to_owned(),
            symbol: symbol.to_owned(),
            event_type: "book".to_owned(),
            ts_ms: timestamp,
            price: Some(100.0),
            size: None,
            side: None,
            bid: Some(99.0),
            ask: Some(101.0),
            bid_size: Some(2.0),
            ask_size: Some(3.0),
            funding_rate: None,
            open_interest: None,
            liquidation_side: None,
        };
        let (schema, window) = adaptive_profile_window(
            &event,
            &snapshot,
            MarketProfile::Derivatives,
            &instrument_id,
            venue,
        )
        .expect("canonical Binance Options snapshot must enter its adaptive window");
        assert_eq!(schema.variables.len(), 3);
        assert_eq!(window.variables.len(), 3);
        assert!(window.variables.iter().all(|item| schema
            .variables
            .iter()
            .any(|definition| definition.key == item.key)));
        assert!(window
            .variables
            .iter()
            .all(|item| item.event_time_ms <= timestamp && item.available_at_ms <= timestamp));

        // Exercise the same learner-side validation used by live evaluation,
        // including exact per-feature source provenance and the causal cutoff.
        let mut learner = AdaptiveRelationshipState::new(&schema)
            .expect("provider schema must initialize its adaptive learner");
        learner
            .observe_window(&schema, &window)
            .expect("native option observations must pass learner validation");

        let mut future_window = window.clone();
        future_window.variables[0].event_time_ms = timestamp + 1;
        let mut isolated_learner = AdaptiveRelationshipState::new(&schema)
            .expect("provider schema must initialize an isolated learner");
        assert!(isolated_learner
            .observe_window(&schema, &future_window)
            .is_err());
    }

    #[test]
    fn public_provider_live_schemas_match_their_declared_feature_feeders() {
        let forex =
            adaptive_schema_for_profile(MarketProfile::Forex, "oanda:EUR_USD", "oanda", "EUR_USD")
                .expect("OANDA exposes its validated quote-derived Forex features");
        assert_eq!(
            forex
                .variables
                .iter()
                .map(|item| item.key.as_str())
                .collect::<Vec<_>>(),
            vec!["liquidity_spread", "realized_volatility"]
        );

        let stocks =
            adaptive_schema_for_profile(MarketProfile::Stocks, "alpaca:AAPL", "alpaca", "AAPL")
                .expect("Alpaca exposes its completed-bar volatility feature");
        assert_eq!(
            stocks
                .variables
                .iter()
                .map(|item| item.key.as_str())
                .collect::<Vec<_>>(),
            vec!["realized_volatility"]
        );

        let derivatives = adaptive_schema_for_profile(
            MarketProfile::Derivatives,
            "binance_usdm:BTCUSDT",
            "binance_usdm",
            "BTCUSDT",
        )
        .expect("Binance USD-M exposes trade, funding and open-interest features");
        assert_eq!(
            derivatives
                .variables
                .iter()
                .map(|item| item.key.as_str())
                .collect::<Vec<_>>(),
            vec![
                "derivative_order_flow",
                "funding_pressure",
                "open_interest_change"
            ]
        );

        let crypto = adaptive_schema_for_profile(
            MarketProfile::CryptoSpot,
            "binance_spot:BTCUSDT",
            "binance_spot",
            "BTCUSDT",
        )
        .expect("Binance Spot exposes signed trade flow and realized volatility");

        let options = adaptive_schema_for_profile(
            MarketProfile::Derivatives,
            "binance_options:BTC-260626-100000-C",
            "binance_options",
            "BTC-260626-100000-C",
        )
        .expect("Binance Options exposes its native trade and order-book features");
        assert_eq!(
            options
                .variables
                .iter()
                .map(|item| item.key.as_str())
                .collect::<Vec<_>>(),
            vec![
                "derivative_order_flow",
                "liquidity_spread",
                "realized_volatility"
            ]
        );
        assert_eq!(
            crypto
                .variables
                .iter()
                .map(|item| item.key.as_str())
                .collect::<Vec<_>>(),
            vec!["order_flow_imbalance", "realized_volatility"]
        );
        for schema in [&forex, &stocks, &derivatives, &crypto, &options] {
            let feeder_schema =
                crate::provider_feeder_adapter::schema_for_adaptive_variables(schema);
            assert_eq!(feeder_schema.mainstreams.len(), schema.variables.len());
            assert!(feeder_schema.mainstreams.iter().all(|mainstream| !mainstream.feeders.is_empty()
                && mainstream.feeders.iter().all(|feeder| !feeder.source.starts_with("unavailable:"))),
                "authoritative Adaptive Mechanics schemas must contain only variables with real provider feeders");
        }
    }
}
