//! Shared cross-asset weight state. Each instrument owns an independent seven-factor
//! weight vector; concurrent feed workers may update different instruments without
//! mixing Forex, derivative, or equity state.
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, sync::{Arc, RwLock}};

pub const FACTOR_COUNT: usize = 7;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AssetClass { Forex, Derivative, Stock, Commodity, Index, FixedIncome, Crypto }

impl AssetClass {
    /// Only canonical instrument metadata may select an asset class. Unmapped
    /// markets are deliberately excluded rather than guessed from symbol text.
    pub fn from_market_class(class: crate::market_instrument::MarketClass) -> Option<Self> {
        match class {
            crate::market_instrument::MarketClass::Forex => Some(Self::Forex),
            crate::market_instrument::MarketClass::Equity
            | crate::market_instrument::MarketClass::Etf => Some(Self::Stock),
            crate::market_instrument::MarketClass::Commodity => Some(Self::Commodity),
            crate::market_instrument::MarketClass::Index => Some(Self::Index),
            crate::market_instrument::MarketClass::FixedIncome => Some(Self::FixedIncome),
            crate::market_instrument::MarketClass::CryptoSpot => Some(Self::Crypto),
            value if value.is_derivative() => Some(Self::Derivative),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct InstrumentKey {
    pub asset_class: AssetClass,
    pub venue: String,
    pub symbol: String,
}

impl InstrumentKey {
    pub fn new(asset_class: AssetClass, venue: &str, symbol: &str) -> Result<Self, String> {
        let venue = venue.trim().to_ascii_lowercase();
        let symbol = symbol.trim().to_ascii_uppercase();
        if venue.is_empty() || venue.len() > 64 { return Err("venue must contain 1 to 64 characters".into()); }
        if symbol.is_empty() || symbol.len() > 64 { return Err("symbol must contain 1 to 64 characters".into()); }
        Ok(Self { asset_class, venue, symbol })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstrumentWeightState {
    pub key: InstrumentKey,
    /// Signed, bounded per-factor weights. These are not probabilities.
    pub weights: [f64; FACTOR_COUNT],
    pub direction: i8,
    pub magnitude: f64,
    pub observations: u64,
    pub updated_at_ms: i64,
    pub evidence_quality: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WeightUpdate {
    pub key: InstrumentKey,
    /// Seven normalized factor activations in [-1, 1].
    pub activations: [f64; FACTOR_COUNT],
    /// Independent shared-engine factor contributions, also bounded to [-1, 1].
    pub engine_contributions: [f64; FACTOR_COUNT],
    /// Evidence quality after instrument-specific data-quality and cost checks.
    pub evidence_quality: f64,
    pub updated_at_ms: i64,
}

impl WeightUpdate {
    pub fn validate(&self) -> Result<(), String> {
        if self.activations.iter().chain(self.engine_contributions.iter()).any(|v| !v.is_finite() || !(-1.0..=1.0).contains(v)) {
            return Err("factor activations and engine contributions must be finite and within [-1, 1]".into());
        }
        if !self.evidence_quality.is_finite() || !(0.0..=1.0).contains(&self.evidence_quality) {
            return Err("evidence_quality must be within [0, 1]".into());
        }
        if self.updated_at_ms <= 0 { return Err("updated_at_ms must be positive".into()); }
        Ok(())
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UniverseWeightSnapshot {
    pub instruments: Vec<InstrumentWeightState>,
    pub counts_by_asset: BTreeMap<String, usize>,
    pub active_weighted_instruments: usize,
}

#[derive(Clone, Default)]
pub struct ConcurrentWeightBook {
    states: Arc<RwLock<BTreeMap<InstrumentKey, InstrumentWeightState>>>,
}

impl ConcurrentWeightBook {
    /// Safe for independent provider tasks to call concurrently. Updates are isolated
    /// by (asset class, venue, symbol), so one instrument can never overwrite another.
    pub fn update(&self, update: WeightUpdate) -> Result<InstrumentWeightState, String> {
        self.update_with_prior(update).map(|(_, updated)| updated)
    }

    /// Atomically capture the strictly earlier state and apply this event.
    /// Out-of-order/duplicate events return no prior snapshot because the current
    /// state may already contain observations later than the candidate timestamp.
    pub fn update_with_prior(
        &self,
        update: WeightUpdate,
    ) -> Result<(Option<InstrumentWeightState>, InstrumentWeightState), String> {
        update.validate()?;
        let mut states = self.states.write().map_err(|_| "weight book lock poisoned".to_owned())?;
        let state = states.entry(update.key.clone()).or_insert_with(|| InstrumentWeightState {
            key: update.key.clone(), weights: [0.0; FACTOR_COUNT], direction: 0,
            magnitude: 0.0, observations: 0, updated_at_ms: 0, evidence_quality: 0.0,
        });
        if update.updated_at_ms <= state.updated_at_ms {
            return Ok((None, state.clone()));
        }
        let prior = Some(state.clone());
        // Quality-weighted exponential accumulation. Low-quality or costly observations
        // have less influence; this is a state weight, not a trade authorization.
        let alpha = (0.05 + 0.25 * update.evidence_quality).clamp(0.05, 0.30);
        for i in 0..FACTOR_COUNT {
            let sample = update.activations[i] * update.engine_contributions[i];
            state.weights[i] = ((1.0 - alpha) * state.weights[i] + alpha * sample).clamp(-1.0, 1.0);
        }
        let score: f64 = state.weights.iter().sum::<f64>() / FACTOR_COUNT as f64;
        state.direction = if score > 0.02 { 1 } else if score < -0.02 { -1 } else { 0 };
        state.magnitude = (state.weights.iter().map(|v| v * v).sum::<f64>() / FACTOR_COUNT as f64).sqrt();
        state.observations = state.observations.saturating_add(1);
        state.updated_at_ms = update.updated_at_ms;
        state.evidence_quality = update.evidence_quality;
        Ok((prior, state.clone()))
    }

    /// Restore a previously persisted state after validating every numeric field.
    pub fn restore_state(&self, state: InstrumentWeightState) -> Result<(), String> {
        if state.key.venue.trim().is_empty() || state.key.symbol.trim().is_empty()
            || state.updated_at_ms <= 0 || !(-1..=1).contains(&state.direction)
            || state.weights.iter().any(|value| !value.is_finite() || !(-1.0..=1.0).contains(value))
            || !state.magnitude.is_finite() || !(0.0..=1.0).contains(&state.magnitude)
            || !state.evidence_quality.is_finite() || !(0.0..=1.0).contains(&state.evidence_quality) {
            return Err("persisted instrument weight state failed validation".into());
        }
        let mut states = self.states.write().map_err(|_| "weight book lock poisoned".to_owned())?;
        let key = state.key.clone();
        match states.get(&key) {
            Some(existing) if existing.updated_at_ms >= state.updated_at_ms => Ok(()),
            _ => { states.insert(key, state); Ok(()) }
        }
    }

    pub fn snapshot(&self) -> Result<UniverseWeightSnapshot, String> {
        let states = self.states.read().map_err(|_| "weight book lock poisoned".to_owned())?;
        let instruments: Vec<_> = states.values().cloned().collect();
        let mut counts_by_asset = BTreeMap::new();
        for state in &instruments {
            let name = match state.key.asset_class {
                AssetClass::Forex => "forex",
                AssetClass::Derivative => "derivative",
                AssetClass::Stock => "stock",
                AssetClass::Commodity => "commodity",
                AssetClass::Index => "index",
                AssetClass::FixedIncome => "fixed_income",
                AssetClass::Crypto => "crypto",
            };
            *counts_by_asset.entry(name.to_owned()).or_insert(0) += 1;
        }
        let active_weighted_instruments = instruments.iter().filter(|state| state.direction != 0 && state.evidence_quality > 0.0).count();
        Ok(UniverseWeightSnapshot { instruments, counts_by_asset, active_weighted_instruments })
    }
}



/// Rehydrate the in-memory weight book from durable MongoDB state before
/// provider workers begin. Invalid rows are reported and excluded.
pub async fn restore_weight_book(
    collection: &mongodb::Collection<mongodb::bson::Document>,
    book: &ConcurrentWeightBook,
) -> Result<(usize, usize), String> {
    use futures_util::TryStreamExt;
    let mut cursor = collection.find(None, None).await
        .map_err(|error| format!("weight state query failed: {error}"))?;
    let mut restored = 0usize;
    let mut rejected = 0usize;
    while let Some(document) = cursor.try_next().await
        .map_err(|error| format!("weight state cursor failed: {error}"))? {
        match mongodb::bson::from_document::<InstrumentWeightState>(document)
            .map_err(|error| error.to_string())
            .and_then(|state| book.restore_state(state)) {
            Ok(()) => restored += 1,
            Err(error) => {
                rejected += 1;
                tracing::warn!(error=%error, "persisted instrument weight state rejected during restore");
            }
        }
    }
    Ok((restored, rejected))
}

/// Persist the latest instrument weight state. The compound key is stable across
/// process restarts and isolates identical symbols listed on different venues/classes.
pub async fn persist_weight_state(
    collection: &mongodb::Collection<mongodb::bson::Document>,
    state: &InstrumentWeightState,
) -> Result<(), String> {
    let identity = mongodb::bson::doc! {
        "asset_class": mongodb::bson::to_bson(&state.key.asset_class)
            .map_err(|error| format!("asset class serialization failed: {error}"))?,
        "venue": &state.key.venue,
        "symbol": &state.key.symbol,
    };
    let mut document = mongodb::bson::to_document(state)
        .map_err(|error| format!("weight state serialization failed: {error}"))?;
    document.remove("_id");
    let mut filter = identity.clone();
    filter.insert("$or", mongodb::bson::to_bson(&vec![
        mongodb::bson::doc!{"updated_at_ms":{"$lt":state.updated_at_ms}},
        mongodb::bson::doc!{"updated_at_ms":{"$exists":false}},
    ]).map_err(|error| format!("weight timestamp filter serialization failed: {error}"))?);
    let update = mongodb::bson::doc!{"$set":document};
    let options = mongodb::options::UpdateOptions::builder().upsert(true).build();
    match collection.update_one(filter, update.clone(), Some(options)).await {
        Ok(_) => Ok(()),
        Err(error) if error.to_string().contains("E11000") => {
            // A concurrent first writer may win the unique-key upsert. Retry
            // without upsert; the timestamp predicate still blocks stale writes.
            collection.update_one(identity_with_freshness(identity, state.updated_at_ms), update, None).await
                .map(|_| ())
                .map_err(|retry| format!("weight state persistence retry failed: {retry}"))
        }
        Err(error) => Err(format!("weight state persistence failed: {error}")),
    }
}

fn identity_with_freshness(
    mut identity: mongodb::bson::Document,
    updated_at_ms: i64,
) -> mongodb::bson::Document {
    identity.insert("$or", mongodb::bson::to_bson(&vec![
        mongodb::bson::doc!{"updated_at_ms":{"$lt":updated_at_ms}},
        mongodb::bson::doc!{"updated_at_ms":{"$exists":false}},
    ]).unwrap_or(mongodb::bson::Bson::Null));
    identity
}

#[cfg(test)]
mod tests {
    use super::*;

    fn update(class: AssetClass, symbol: &str, ts: i64, activation: f64) -> WeightUpdate {
        WeightUpdate {
            key: InstrumentKey::new(class, "test-venue", symbol).unwrap(),
            activations: [1.0; FACTOR_COUNT],
            engine_contributions: [activation; FACTOR_COUNT],
            evidence_quality: 1.0,
            updated_at_ms: ts,
        }
    }

    #[test]
    fn only_explicit_forex_equity_and_derivative_metadata_is_classified() {
        use crate::market_instrument::MarketClass;
        assert_eq!(AssetClass::from_market_class(MarketClass::Forex), Some(AssetClass::Forex));
        assert_eq!(AssetClass::from_market_class(MarketClass::Equity), Some(AssetClass::Stock));
        assert_eq!(AssetClass::from_market_class(MarketClass::Future), Some(AssetClass::Derivative));
        assert_eq!(AssetClass::from_market_class(MarketClass::Option), Some(AssetClass::Derivative));
        assert_eq!(AssetClass::from_market_class(MarketClass::CryptoSpot), Some(AssetClass::Crypto));
        assert_eq!(AssetClass::from_market_class(MarketClass::Commodity), Some(AssetClass::Commodity));
        assert_eq!(AssetClass::from_market_class(MarketClass::Index), Some(AssetClass::Index));
        assert_eq!(AssetClass::from_market_class(MarketClass::FixedIncome), Some(AssetClass::FixedIncome));
        assert_eq!(AssetClass::from_market_class(MarketClass::Etf), Some(AssetClass::Stock));
    }

    #[test]
    fn asset_classes_and_symbols_keep_independent_weight_vectors() {
        let book = ConcurrentWeightBook::default();
        let fx = book.update(update(AssetClass::Forex, "EURUSD", 1, 1.0)).unwrap();
        let stock = book.update(update(AssetClass::Stock, "EURUSD", 1, -1.0)).unwrap();
        assert!(fx.weights[0] > 0.0);
        assert!(stock.weights[0] < 0.0);
        let snapshot = book.snapshot().unwrap();
        assert_eq!(snapshot.instruments.len(), 2);
        assert_eq!(snapshot.counts_by_asset.get("forex"), Some(&1));
        assert_eq!(snapshot.counts_by_asset.get("stock"), Some(&1));
    }

    #[test]
    fn stale_updates_do_not_rewind_weights() {
        let book = ConcurrentWeightBook::default();
        let fresh = book.update(update(AssetClass::Forex, "GBPUSD", 20, 1.0)).unwrap();
        let stale = book.update(update(AssetClass::Forex, "GBPUSD", 10, -1.0)).unwrap();
        assert_eq!(fresh.weights, stale.weights);
        assert_eq!(stale.updated_at_ms, 20);
        assert_eq!(stale.observations, 1);
    }

    #[test]
    fn update_with_prior_excludes_current_and_out_of_order_events_from_evidence() {
        let book = ConcurrentWeightBook::default();
        let (prior_first, first) = book.update_with_prior(update(AssetClass::Forex,"EURUSD",10,0.8)).unwrap();
        assert_eq!(prior_first.as_ref().map(|state|state.observations),Some(0));
        assert_eq!(first.observations,1);
        let (prior_second, second) = book.update_with_prior(update(AssetClass::Forex,"EURUSD",20,0.6)).unwrap();
        assert_eq!(prior_second.as_ref().map(|state|state.observations),Some(1));
        assert_eq!(prior_second.as_ref().map(|state|state.updated_at_ms),Some(10));
        assert_eq!(second.observations,2);
        let (prior_stale, unchanged) = book.update_with_prior(update(AssetClass::Forex,"EURUSD",15,-0.9)).unwrap();
        assert!(prior_stale.is_none());
        assert_eq!(unchanged.observations,2);
        assert_eq!(unchanged.updated_at_ms,20);
    }

    #[test]
    fn restored_states_survive_restart_and_reject_older_snapshots() {
        let source = ConcurrentWeightBook::default();
        let persisted = source.update(update(AssetClass::Forex, "USDJPY", 50, 0.8)).unwrap();
        let recovered = ConcurrentWeightBook::default();
        recovered.restore_state(persisted.clone()).unwrap();
        let older = InstrumentWeightState { updated_at_ms: 40, observations: 1, ..persisted.clone() };
        recovered.restore_state(older).unwrap();
        let snapshot = recovered.snapshot().unwrap();
        assert_eq!(snapshot.instruments.len(), 1);
        assert_eq!(snapshot.instruments[0].updated_at_ms, 50);
        assert_eq!(snapshot.instruments[0].weights, persisted.weights);
    }

    #[test]
    fn duplicate_timestamps_do_not_double_count_observations() {
        let book = ConcurrentWeightBook::default();
        let first = book.update(update(AssetClass::Stock, "MSFT", 100, 0.7)).unwrap();
        let duplicate = book.update(update(AssetClass::Stock, "MSFT", 100, -0.7)).unwrap();
        assert_eq!(duplicate.observations, first.observations);
        assert_eq!(duplicate.weights, first.weights);
    }

    #[test]
    fn invalid_non_finite_or_unbounded_inputs_are_rejected() {
        let book = ConcurrentWeightBook::default();
        let mut invalid = update(AssetClass::Derivative, "ES", 1, 1.0);
        invalid.activations[3] = f64::NAN;
        assert!(book.update(invalid).is_err());
        assert!(book.snapshot().unwrap().instruments.is_empty());
    }

    #[test]
    fn updates_are_safe_under_concurrent_instrument_workers() {
        let book = ConcurrentWeightBook::default();
        let mut workers = Vec::new();
        for n in 0..24 {
            let shared = book.clone();
            workers.push(std::thread::spawn(move || {
                let class = match n % 3 { 0 => AssetClass::Forex, 1 => AssetClass::Derivative, _ => AssetClass::Stock };
                let symbol = format!("ASSET{n}");
                shared.update(update(class, &symbol, 100, if n % 2 == 0 { 1.0 } else { -1.0 })).unwrap();
            }));
        }
        for worker in workers { worker.join().unwrap(); }
        let snapshot = book.snapshot().unwrap();
        assert_eq!(snapshot.instruments.len(), 24);
        assert_eq!(snapshot.counts_by_asset.get("forex"), Some(&8));
        assert_eq!(snapshot.counts_by_asset.get("derivative"), Some(&8));
        assert_eq!(snapshot.counts_by_asset.get("stock"), Some(&8));
    }
}
