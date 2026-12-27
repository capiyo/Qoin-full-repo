//! Instrument-scoped durable handoff primitives.
//!
//! Market intelligence is shared per canonical instrument. Account validation and
//! execution authorization remain owner-scoped and are deliberately not represented
//! by this event contract. The outbox is persisted in MongoDB before delivery so a
//! worker restart cannot silently lose an engine decision.
use mongodb::{
    bson::{doc, Document},
    options::{FindOneAndUpdateOptions, IndexOptions, ReturnDocument},
    Database,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const ENGINE_EVENT_COLLECTION: &str = "instrument_engine_outbox";
pub const ARCHIVE_COLLECTION: &str = "archive_opportunities";
pub const ARCHIVE_EVENT_COLLECTION: &str = "archive_event_outbox";
pub const LIVE_INSTRUCTION_COLLECTION: &str = "live_position_instructions";
pub const TIMING_OUTCOME_COLLECTION: &str = "instrument_timing_outcomes";
pub const PIPELINE_SCHEMA_VERSION: u32 = 1;
const MAX_LEASE_MS: i64 = 300_000;
const MAX_EVENT_ID_LEN: usize = 192;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum OpportunityDirection { Long, Short, Neutral }

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AdaptiveEntryWindow {
    pub earliest_entry_at_ms: i64,
    pub latest_entry_at_ms: i64,
    pub signal_fresh_until_ms: i64,
    pub opportunity_expires_at_ms: i64,
    pub max_entry_slippage_bps: f64,
    pub trigger_conditions: Vec<String>,
    pub invalidation_conditions: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AdaptiveExitPolicy {
    pub expected_holding_ms: u64,
    pub expected_edge_expires_at_ms: i64,
    pub reassess_every_ms: u64,
    pub protective_stop_required: bool,
    pub exit_conditions: Vec<String>,
    pub invalidation_conditions: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TimingEvidence {
    pub model_version: String,
    pub calculated_at_ms: i64,
    pub market_state_at_ms: i64,
    pub confidence: f64,
    pub uncertainty: f64,
    pub entry: AdaptiveEntryWindow,
    pub exit: AdaptiveExitPolicy,
}

impl TimingEvidence {
    /// Fail closed on malformed, stale, contradictory or unbounded timing evidence.
    pub fn validate(&self, now_ms: i64) -> Result<(), &'static str> {
        if self.model_version.trim().is_empty() || self.model_version.len() > 96 {
            return Err("timing model version is missing or invalid");
        }
        if self.calculated_at_ms <= 0 || self.market_state_at_ms <= 0
            || self.calculated_at_ms > now_ms.saturating_add(5_000)
            || self.market_state_at_ms > self.calculated_at_ms
        { return Err("timing timestamps are invalid"); }
        if !self.confidence.is_finite() || !(0.0..=1.0).contains(&self.confidence)
            || !self.uncertainty.is_finite() || !(0.0..=1.0).contains(&self.uncertainty)
            || self.confidence < 0.5
        { return Err("timing confidence is insufficient"); }
        let e = &self.entry;
        if e.earliest_entry_at_ms < self.calculated_at_ms
            || e.latest_entry_at_ms < e.earliest_entry_at_ms
            || e.signal_fresh_until_ms < e.latest_entry_at_ms
            || e.opportunity_expires_at_ms < e.latest_entry_at_ms
            || !e.max_entry_slippage_bps.is_finite()
            || e.max_entry_slippage_bps < 0.0
            || e.trigger_conditions.is_empty()
            || e.invalidation_conditions.is_empty()
        { return Err("entry timing contract is invalid"); }
        let x = &self.exit;
        if x.expected_holding_ms == 0 || x.expected_edge_expires_at_ms <= e.latest_entry_at_ms
            || x.reassess_every_ms == 0 || x.reassess_every_ms > x.expected_holding_ms
            || !x.protective_stop_required || x.exit_conditions.is_empty()
            || x.invalidation_conditions.is_empty()
        { return Err("exit policy is incomplete or unsafe"); }
        Ok(())
    }

    pub fn entry_state(&self, now_ms: i64) -> EntryState {
        if now_ms > self.entry.opportunity_expires_at_ms
            || now_ms > self.entry.signal_fresh_until_ms
            || now_ms > self.entry.latest_entry_at_ms
        { EntryState::Expired }
        else if now_ms < self.entry.earliest_entry_at_ms { EntryState::Developing }
        else { EntryState::WindowOpen }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryState { Developing, WindowOpen, Expired }

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstrumentEngineEvent {
    pub schema_version: u32,
    pub event_id: String,
    pub instrument_id: String,
    pub provider_id: String,
    pub provider_instrument_id: String,
    pub engine_instance_id: String,
    pub engine_version: String,
    pub model_version: String,
    pub occurred_at_ms: i64,
    pub market_data_at_ms: i64,
    pub direction: OpportunityDirection,
    pub signal_strength: f64,
    pub signal_quality: f64,
    pub vector_evidence: Document,
    pub edge_evidence: Document,
    pub timing: TimingEvidence,
}

impl InstrumentEngineEvent {
    pub fn validate(&self, now_ms: i64) -> Result<(), &'static str> {
        if self.schema_version != PIPELINE_SCHEMA_VERSION { return Err("unsupported event schema"); }
        if self.event_id.trim().is_empty() || self.event_id.len() > MAX_EVENT_ID_LEN
            || self.instrument_id.trim().is_empty() || self.provider_id.trim().is_empty()
            || self.provider_instrument_id.trim().is_empty()
            || self.engine_instance_id.trim().is_empty()
            || self.engine_version.trim().is_empty() || self.model_version.trim().is_empty()
        { return Err("event identity is incomplete"); }
        if self.occurred_at_ms <= 0 || self.market_data_at_ms <= 0
            || self.market_data_at_ms > self.occurred_at_ms
            || self.occurred_at_ms > now_ms.saturating_add(5_000)
            || now_ms.saturating_sub(self.market_data_at_ms) > 30_000
        { return Err("market event is stale or has invalid timestamps"); }
        if !self.signal_strength.is_finite() || !self.signal_quality.is_finite()
            || !(0.0..=1.0).contains(&self.signal_quality)
        { return Err("signal evidence is invalid"); }
        self.timing.validate(now_ms)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArchiveOpportunity {
    pub owner_uid: String,
    pub opportunity_id: String,
    pub event_id: String,
    pub instrument_id: String,
    pub provider_id: String,
    pub provider_instrument_id: String,
    pub direction: OpportunityDirection,
    pub engine_version: String,
    pub model_version: String,
    pub vector_evidence: Document,
    pub edge_evidence: Document,
    pub expected_gross_edge: Option<f64>,
    pub spread_cost: Option<f64>,
    pub commission_cost: Option<f64>,
    pub slippage_cost: Option<f64>,
    pub expected_net_edge: Option<f64>,
    pub timing: TimingEvidence,
    pub validation_status: String,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
}

impl ArchiveOpportunity {
    /// Economic evidence is all-or-nothing. A missing cost must never become zero.
    pub fn validate_economics(&self) -> Result<f64, &'static str> {
        let values = [self.expected_gross_edge, self.spread_cost,
            self.commission_cost, self.slippage_cost];
        if values.iter().any(Option::is_none) { return Err("mandatory cost evidence is missing"); }
        let [Some(gross), Some(spread), Some(commission), Some(slippage)] = values
            else { return Err("mandatory cost evidence is missing"); };
        if [gross, spread, commission, slippage].iter().any(|v| !v.is_finite() || *v < 0.0) {
            return Err("economic evidence is invalid");
        }
        let net = gross - spread - commission - slippage;
        if !net.is_finite() || self.expected_net_edge.is_none_or(|stored| (stored-net).abs() > 1e-9) {
            return Err("net edge does not reconcile with validated costs");
        }
        Ok(net)
    }
}

pub async fn ensure_indexes(db: &Database) -> mongodb::error::Result<()> {
    let outbox = db.collection::<Document>(ENGINE_EVENT_COLLECTION);
    outbox.create_index(mongodb::IndexModel::builder().keys(doc!{"event_id":1})
        .options(IndexOptions::builder().unique(true).name(Some("uq_instrument_engine_event".to_owned())).build()).build(), None).await?;
    outbox.create_index(mongodb::IndexModel::builder().keys(doc!{"delivery_state":1,"next_attempt_at_ms":1,"lease_expires_at_ms":1})
        .options(IndexOptions::builder().name(Some("instrument_engine_outbox_claim".to_owned())).build()).build(), None).await?;
    outbox.create_index(mongodb::IndexModel::builder().keys(doc!{"instrument_id":1,"occurred_at_ms":1})
        .options(IndexOptions::builder().name(Some("instrument_engine_event_order".to_owned())).build()).build(), None).await?;
    let archive = db.collection::<Document>(ARCHIVE_COLLECTION);
    archive.create_index(mongodb::IndexModel::builder().keys(doc!{"opportunity_id":1})
        .options(IndexOptions::builder().unique(true).name(Some("uq_archive_opportunity".to_owned())).build()).build(), None).await?;
    archive.create_index(mongodb::IndexModel::builder().keys(doc!{"instrument_id":1,"created_at_ms":-1})
        .options(IndexOptions::builder().name(Some("archive_instrument_history".to_owned())).build()).build(), None).await?;
    db.collection::<Document>(ARCHIVE_EVENT_COLLECTION)
        .create_index(mongodb::IndexModel::builder().keys(doc!{"event_id":1})
            .options(IndexOptions::builder().unique(true).name(Some("uq_archive_event".to_owned())).build()).build(),None).await?;
    db.collection::<Document>(ARCHIVE_EVENT_COLLECTION)
        .create_index(mongodb::IndexModel::builder().keys(doc!{"owner_uid":1,"created_at_ms":-1})
            .options(IndexOptions::builder().name(Some("archive_owner_event_feed".to_owned())).build()).build(),None).await?;
    db.collection::<Document>(LIVE_INSTRUCTION_COLLECTION)
        .create_index(mongodb::IndexModel::builder().keys(doc!{"instruction_id":1})
            .options(IndexOptions::builder().unique(true).name(Some("uq_live_position_instruction".to_owned())).build()).build(),None).await?;
    db.collection::<Document>(LIVE_INSTRUCTION_COLLECTION)
        .create_index(mongodb::IndexModel::builder().keys(doc!{"owner_uid":1,"account_id":1,"position_id":1,"status":1})
            .options(IndexOptions::builder().name(Some("live_position_instruction_queue".to_owned())).build()).build(),None).await?;
    db.collection::<Document>(TIMING_OUTCOME_COLLECTION)
        .create_index(mongodb::IndexModel::builder().keys(doc!{"outcome_id":1})
            .options(IndexOptions::builder().unique(true).name(Some("uq_instrument_timing_outcome".to_owned())).build()).build(),None).await?;
    db.collection::<Document>(TIMING_OUTCOME_COLLECTION)
        .create_index(mongodb::IndexModel::builder().keys(doc!{"instrument_id":1,"available_at_ms":1})
            .options(IndexOptions::builder().name(Some("instrument_timing_outcome_history".to_owned())).build()).build(),None).await?;
    Ok(())
}

/// Persist before notifying any in-process subscribers. Duplicate event IDs are
/// idempotent; the caller can safely retry after an uncertain network response.
pub async fn publish_engine_event(db: &Database, event: &InstrumentEngineEvent, now_ms: i64)
    -> Result<bool, String>
{
    event.validate(now_ms).map_err(str::to_owned)?;
    let mut document = mongodb::bson::to_document(event).map_err(|e| e.to_string())?;
    document.insert("delivery_state", "pending");
    document.insert("attempt_count", 0_i64);
    document.insert("next_attempt_at_ms", now_ms);
    document.insert("lease_expires_at_ms", 0_i64);
    document.insert("created_at_ms", now_ms);
    match db.collection::<Document>(ENGINE_EVENT_COLLECTION).insert_one(document, None).await {
        Ok(_) => Ok(true),
        Err(error) if error.to_string().contains("E11000") || error.to_string().contains("duplicate key") => Ok(false),
        Err(error) => Err(error.to_string()),
    }
}

/// Claim one durable event using an atomic lease. The lease token is a monotonically
/// increasing fencing generation; consumers must include it when acknowledging.
pub async fn claim_engine_event(db: &Database, worker_id: &str, now_ms: i64, lease_ms: i64)
    -> mongodb::error::Result<Option<Document>>
{
    let lease_ms = lease_ms.clamp(1_000, MAX_LEASE_MS);
    let collection = db.collection::<Document>(ENGINE_EVENT_COLLECTION);
    collection.find_one_and_update(
        doc!{"delivery_state":{"$in":["pending","retry"]},"next_attempt_at_ms":{"$lte":now_ms},
            "$or":[{"lease_expires_at_ms":{"$lte":now_ms}},{"lease_expires_at_ms":{"$exists":false}}]},
        doc!{"$set":{"delivery_state":"leased","lease_owner":worker_id,
            "lease_expires_at_ms":now_ms.saturating_add(lease_ms)},
            "$inc":{"lease_generation":1_i64,"attempt_count":1_i64}},
        FindOneAndUpdateOptions::builder().sort(doc!{"occurred_at_ms":1})
            .return_document(ReturnDocument::After).build()
    ).await
}

/// Acknowledge only the current lease generation. A stale worker cannot complete
/// an event reclaimed by another worker after lease expiry.
pub async fn acknowledge_engine_event(db: &Database, event_id: &str, worker_id: &str,
    lease_generation: i64, now_ms: i64) -> mongodb::error::Result<bool>
{
    let result = db.collection::<Document>(ENGINE_EVENT_COLLECTION).update_one(
        doc!{"event_id":event_id,"delivery_state":"leased","lease_owner":worker_id,
            "lease_generation":lease_generation,"lease_expires_at_ms":{"$gt":now_ms}},
        doc!{"$set":{"delivery_state":"delivered","delivered_at_ms":now_ms},
            "$unset":{"lease_owner":"","lease_expires_at_ms":""}},
        None
    ).await?;
    Ok(result.modified_count == 1)
}

fn retry_delay_ms(attempt: i64) -> i64 {
    let exponent = attempt.saturating_sub(1).clamp(0, 5) as u32;
    2_000_i64.saturating_mul(1_i64 << exponent).min(60_000)
}

pub async fn retry_engine_event(db: &Database, event_id: &str, worker_id: &str,
    lease_generation: i64, now_ms: i64, error_code: &str) -> mongodb::error::Result<bool>
{
    let collection = db.collection::<Document>(ENGINE_EVENT_COLLECTION);
    let filter = doc!{"event_id":event_id,"delivery_state":"leased","lease_owner":worker_id,
        "lease_generation":lease_generation,"lease_expires_at_ms":{"$gt":now_ms}};
    let Some(current) = collection.find_one(filter.clone(),None).await? else { return Ok(false); };
    let attempts = current.get_i64("attempt_count").unwrap_or(1);
    let dead_letter = attempts >= 8;
    let state = if dead_letter { "dead_letter" } else { "retry" };
    let mut update = doc!{"$set":{"delivery_state":state,
        "last_error_code":error_code.chars().take(64).collect::<String>()},
        "$unset":{"lease_owner":"","lease_expires_at_ms":""}};
    if !dead_letter {
        update.insert("$set",doc!{"delivery_state":state,
            "next_attempt_at_ms":now_ms.saturating_add(retry_delay_ms(attempts)),
            "last_error_code":error_code.chars().take(64).collect::<String>()});
    } else {
        update.insert("$set",doc!{"delivery_state":state,"dead_lettered_at_ms":now_ms,
            "last_error_code":error_code.chars().take(64).collect::<String>()});
    }
    let result=collection.update_one(filter,update,None).await?;
    Ok(result.modified_count==1)
}

/// Archive insertion is idempotent on the deterministic opportunity identity.
/// The original evidence document is immutable; later lifecycle transitions belong
/// in a separate append-only history collection.
pub async fn persist_archive_opportunity(db: &Database, opportunity: &ArchiveOpportunity)
    -> Result<bool, String>
{
    opportunity.validate_economics().map_err(str::to_owned)?;
    opportunity.timing.validate(opportunity.created_at_ms).map_err(str::to_owned)?;
    if opportunity.owner_uid.trim().is_empty() || opportunity.opportunity_id.trim().is_empty()
        || opportunity.event_id.trim().is_empty() || opportunity.direction == OpportunityDirection::Neutral
        || opportunity.validation_status != "validated"
    { return Err("only fully validated, directional, owner-scoped opportunities may enter the Archive".into()); }
    let collection=db.collection::<Document>(ARCHIVE_COLLECTION);
    let document = mongodb::bson::to_document(opportunity).map_err(|e| e.to_string())?;
    let created=match collection.insert_one(document, None).await {
        Ok(_) => true,
        Err(error) if error.to_string().contains("E11000") || error.to_string().contains("duplicate key") => false,
        Err(error) => return Err(error.to_string()),
    };
    // Durable owner-scoped notification is upserted even on a replay, so a prior
    // Archive insert followed by a notification outage is repaired on retry.
    let event_id=format!("archive:{}",opportunity.opportunity_id);
    db.collection::<Document>(ARCHIVE_EVENT_COLLECTION).update_one(
        doc!{"event_id":&event_id},
        doc!{"$setOnInsert":{
            "event_id":&event_id,"event_type":"opportunity_validated",
            "owner_uid":&opportunity.owner_uid,"opportunity_id":&opportunity.opportunity_id,
            "instrument_id":&opportunity.instrument_id,"created_at_ms":opportunity.created_at_ms,
            "delivery_state":"pending","attempt_count":0_i64
        }},
        Some(mongodb::options::UpdateOptions::builder().upsert(true).build())
    ).await.map_err(|e|format!("archive notification outbox write failed: {e}"))?;
    Ok(created)
}


/// Stable execution identity prevents duplicate intents across retries, event
/// replay and process restarts. Every dimension is length-delimited before hashing.
pub fn deterministic_execution_identity(owner_uid:&str,account_id:&str,instrument_id:&str,
    opportunity_id:&str,strategy_version:&str,intent:&str)->Result<String,&'static str>
{
    let parts=[owner_uid,account_id,instrument_id,opportunity_id,strategy_version,intent];
    if parts.iter().any(|part|part.trim().is_empty()||part.len()>512) {
        return Err("execution identity dimensions are incomplete or oversized");
    }
    let mut hasher=Sha256::new();
    for part in parts {
        hasher.update((part.len() as u64).to_be_bytes());
        hasher.update(part.as_bytes());
    }
    Ok(format!("qoin-exec-{}",hex::encode(hasher.finalize())))
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum LiveInstructionKind {
    EntryEligible,
    EntryWindowOpen,
    EntryWindowExpired,
    Hold,
    Reassess,
    ReduceExposure,
    ExitRequested,
    Invalidated,
    Expired,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LivePositionInstruction {
    pub instruction_id: String,
    pub owner_uid: String,
    pub account_id: String,
    pub instrument_id: String,
    pub position_id: Option<String>,
    pub source_opportunity_id: String,
    pub kind: LiveInstructionKind,
    pub timing_model_version: String,
    pub calculated_at_ms: i64,
    pub expires_at_ms: i64,
    pub reason: String,
    pub trigger_conditions: Vec<String>,
    pub risk_context: Document,
}

impl LivePositionInstruction {
    pub fn validate(&self, now_ms: i64) -> Result<(), &'static str> {
        if self.instruction_id.trim().is_empty() || self.owner_uid.trim().is_empty()
            || self.account_id.trim().is_empty() || self.instrument_id.trim().is_empty()
            || self.source_opportunity_id.trim().is_empty()
            || self.timing_model_version.trim().is_empty()
        { return Err("Live instruction identity is incomplete"); }
        if self.calculated_at_ms <= 0 || self.expires_at_ms <= self.calculated_at_ms
            || self.calculated_at_ms > now_ms.saturating_add(5_000)
            || now_ms > self.expires_at_ms
        { return Err("Live instruction is stale or has invalid expiry"); }
        if self.reason.trim().is_empty() || self.trigger_conditions.is_empty() {
            return Err("Live instruction requires an explicit reason and trigger");
        }
        if matches!(self.kind,LiveInstructionKind::Hold|LiveInstructionKind::Reassess
            |LiveInstructionKind::ReduceExposure|LiveInstructionKind::ExitRequested
            |LiveInstructionKind::Invalidated|LiveInstructionKind::Expired)
            && self.position_id.as_deref().is_none_or(str::is_empty)
        { return Err("position-management instruction requires an exact position identity"); }
        Ok(())
    }
}

/// Persist a server-side instruction only. This function never calls a broker.
/// The execution service must revalidate the owner/account/position and then
/// transition to awaiting_broker_confirmation after a real provider submission.
pub async fn persist_live_instruction(db:&Database,instruction:&LivePositionInstruction,now_ms:i64)
    -> Result<bool,String>
{
    instruction.validate(now_ms).map_err(str::to_owned)?;
    let mut document=mongodb::bson::to_document(instruction).map_err(|e|e.to_string())?;
    document.insert("status","pending");
    document.insert("created_at_ms",now_ms);
    document.insert("execution_authorized",false);
    match db.collection::<Document>(LIVE_INSTRUCTION_COLLECTION).insert_one(document,None).await {
        Ok(_)=>Ok(true),
        Err(error) if error.to_string().contains("E11000")||error.to_string().contains("duplicate key")=>Ok(false),
        Err(error)=>Err(error.to_string()),
    }
}

/// Record a real provider submission attempt without treating acceptance as a fill.
/// The caller must supply the provider's request/order identity; timeout ambiguity
/// remains awaiting reconciliation and must never be retried as a fresh intent.
pub async fn mark_live_instruction_submitted(db:&Database,instruction_id:&str,
    broker_request_id:&str,submitted_at_ms:i64)->Result<bool,String>
{
    if instruction_id.trim().is_empty()||broker_request_id.trim().is_empty()||submitted_at_ms<=0 {
        return Err("provider submission evidence is incomplete".into());
    }
    let result=db.collection::<Document>(LIVE_INSTRUCTION_COLLECTION).update_one(
        doc!{"instruction_id":instruction_id,"status":"pending"},
        doc!{"$set":{"status":"awaiting_broker_confirmation",
            "broker_request_id":broker_request_id,"submitted_at_ms":submitted_at_ms}},
        None
    ).await.map_err(|e|e.to_string())?;
    Ok(result.modified_count==1)
}

/// An instruction becomes confirmed only after the provider has supplied a
/// broker execution identity and the reconciliation layer has confirmed it.
pub async fn confirm_live_instruction(db:&Database,instruction_id:&str,broker_execution_id:&str,
    reconciliation_status:&str,confirmed_at_ms:i64)->Result<bool,String>
{
    if instruction_id.trim().is_empty()||broker_execution_id.trim().is_empty()
        ||reconciliation_status!="confirmed"||confirmed_at_ms<=0 {
        return Err("broker confirmation evidence is incomplete".into());
    }
    let result=db.collection::<Document>(LIVE_INSTRUCTION_COLLECTION).update_one(
        doc!{"instruction_id":instruction_id,"status":"awaiting_broker_confirmation"},
        doc!{"$set":{"status":"confirmed","broker_execution_id":broker_execution_id,
            "reconciliation_status":"confirmed","confirmed_at_ms":confirmed_at_ms}},
        None
    ).await.map_err(|e|e.to_string())?;
    Ok(result.modified_count==1)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstrumentTimingOutcome {
    pub outcome_id: String,
    pub instrument_id: String,
    pub edge_id: String,
    pub timing_model_version: String,
    pub decision_at_ms: i64,
    pub available_at_ms: i64,
    pub evidence_id: String,
    pub predicted_entry_quality: Option<f64>,
    pub actual_entry_quality: Option<f64>,
    pub predicted_edge_duration_ms: Option<u64>,
    pub actual_edge_duration_ms: Option<u64>,
    pub predicted_holding_ms: Option<u64>,
    pub actual_holding_ms: Option<u64>,
    pub predicted_exit_quality: Option<f64>,
    pub actual_exit_quality: Option<f64>,
    pub slippage_bps: Option<f64>,
}

impl InstrumentTimingOutcome {
    pub fn validate(&self)->Result<(), &'static str>{
        if self.outcome_id.trim().is_empty()||self.instrument_id.trim().is_empty()
            ||self.edge_id.trim().is_empty()||self.timing_model_version.trim().is_empty()
            ||self.evidence_id.trim().is_empty(){return Err("timing outcome identity is incomplete");}
        if self.decision_at_ms<=0||self.available_at_ms<=self.decision_at_ms {
            return Err("timing outcome must be recorded only after its evidence becomes available");
        }
        for value in [self.predicted_entry_quality,self.actual_entry_quality,
            self.predicted_exit_quality,self.actual_exit_quality] {
            if value.is_some_and(|v|!v.is_finite()||!(0.0..=1.0).contains(&v)) {
                return Err("timing outcome quality is invalid");
            }
        }
        if self.slippage_bps.is_some_and(|v|!v.is_finite()||v<0.0) {
            return Err("timing outcome slippage is invalid");
        }
        Ok(())
    }
}

pub async fn persist_timing_outcome(db:&Database,outcome:&InstrumentTimingOutcome)->Result<bool,String>{
    outcome.validate().map_err(str::to_owned)?;
    let document=mongodb::bson::to_document(outcome).map_err(|e|e.to_string())?;
    match db.collection::<Document>(TIMING_OUTCOME_COLLECTION).insert_one(document,None).await {
        Ok(_)=>Ok(true),
        Err(error) if error.to_string().contains("E11000")||error.to_string().contains("duplicate key")=>Ok(false),
        Err(error)=>Err(error.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn timing() -> TimingEvidence {
        TimingEvidence {
            model_version:"timing-v1".into(), calculated_at_ms:1_000, market_state_at_ms:900,
            confidence:0.85, uncertainty:0.15,
            entry:AdaptiveEntryWindow { earliest_entry_at_ms:1_100, latest_entry_at_ms:2_000,
                signal_fresh_until_ms:2_000, opportunity_expires_at_ms:2_100,
                max_entry_slippage_bps:4.0, trigger_conditions:vec!["price_reclaims_level".into()],
                invalidation_conditions:vec!["edge_reverses".into()] },
            exit:AdaptiveExitPolicy { expected_holding_ms:3_600_000,
                expected_edge_expires_at_ms:3_602_000, reassess_every_ms:30_000,
                protective_stop_required:true, exit_conditions:vec!["edge_expires".into()],
                invalidation_conditions:vec!["direction_reverses".into()] },
        }
    }

    #[test]
    fn timing_window_has_developing_open_and_expired_states() {
        let value=timing();
        assert_eq!(value.entry_state(1_050),EntryState::Developing);
        assert_eq!(value.entry_state(1_500),EntryState::WindowOpen);
        assert_eq!(value.entry_state(2_101),EntryState::Expired);
    }

    #[test]
    fn timing_fails_closed_without_protective_stop_or_conditions() {
        let mut value=timing();
        assert!(value.validate(1_000).is_ok());
        value.exit.protective_stop_required=false;
        assert_eq!(value.validate(1_000),Err("exit policy is incomplete or unsafe"));
        value.exit.protective_stop_required=true;
        value.entry.trigger_conditions.clear();
        assert_eq!(value.validate(1_000),Err("entry timing contract is invalid"));
    }

    #[test]
    fn timing_rejects_low_confidence_and_stale_market_state() {
        let mut value=timing();
        value.confidence=0.49;
        assert_eq!(value.validate(1_000),Err("timing confidence is insufficient"));
        value.confidence=0.9;
        assert_eq!(value.validate(40_000),Err("timing timestamps are invalid"));
    }

    #[test]
    fn retry_backoff_is_bounded_and_exhaustion_threshold_is_explicit() {
        assert_eq!(retry_delay_ms(1),2_000);
        assert_eq!(retry_delay_ms(2),4_000);
        assert_eq!(retry_delay_ms(8),60_000);
    }

    #[test]
    fn execution_identity_is_deterministic_and_owner_account_scoped() {
        let first=deterministic_execution_identity("owner-a","account-1","venue:BTCUSDT","op-1","model-v1","entry").unwrap();
        let replay=deterministic_execution_identity("owner-a","account-1","venue:BTCUSDT","op-1","model-v1","entry").unwrap();
        let other_owner=deterministic_execution_identity("owner-b","account-1","venue:BTCUSDT","op-1","model-v1","entry").unwrap();
        let other_account=deterministic_execution_identity("owner-a","account-2","venue:BTCUSDT","op-1","model-v1","entry").unwrap();
        assert_eq!(first,replay);
        assert_ne!(first,other_owner);
        assert_ne!(first,other_account);
        assert!(deterministic_execution_identity("","account-1","i","o","m","entry").is_err());
    }

    #[test]
    fn position_management_instruction_requires_exact_position_and_fresh_expiry() {
        let mut instruction=LivePositionInstruction {
            instruction_id:"ins-1".into(),owner_uid:"owner-1".into(),account_id:"account-1".into(),
            instrument_id:"venue:BTCUSDT".into(),position_id:None,source_opportunity_id:"op-1".into(),
            kind:LiveInstructionKind::ExitRequested,timing_model_version:"timing-v1".into(),
            calculated_at_ms:900,expires_at_ms:2_000,reason:"edge invalidated".into(),
            trigger_conditions:vec!["edge_reversal".into()],risk_context:doc!{"risk":1}
        };
        assert_eq!(instruction.validate(1_000),Err("position-management instruction requires an exact position identity"));
        instruction.position_id=Some("position-1".into());
        assert!(instruction.validate(1_000).is_ok());
        assert_eq!(instruction.validate(2_001),Err("Live instruction is stale or has invalid expiry"));
    }

    #[test]
    fn timing_outcome_requires_causally_available_evidence() {
        let mut outcome=InstrumentTimingOutcome {
            outcome_id:"out-1".into(),instrument_id:"venue:BTCUSDT".into(),edge_id:"edge-1".into(),
            timing_model_version:"timing-v1".into(),decision_at_ms:1_000,available_at_ms:2_000,
            evidence_id:"broker-fill-and-exit-reconciliation".into(),
            predicted_entry_quality:Some(0.8),actual_entry_quality:Some(0.7),
            predicted_edge_duration_ms:Some(60_000),actual_edge_duration_ms:Some(55_000),
            predicted_holding_ms:Some(90_000),actual_holding_ms:Some(85_000),
            predicted_exit_quality:Some(0.75),actual_exit_quality:Some(0.7),slippage_bps:Some(1.5)
        };
        assert!(outcome.validate().is_ok());
        outcome.available_at_ms=outcome.decision_at_ms;
        assert_eq!(outcome.validate(),Err("timing outcome must be recorded only after its evidence becomes available"));
    }

    #[test]
    fn archive_costs_are_mandatory_and_net_edge_must_reconcile() {
        let base=ArchiveOpportunity {
            owner_uid:"owner-1".into(),opportunity_id:"op-1".into(),event_id:"evt-1".into(),instrument_id:"venue:BTCUSDT".into(),
            provider_id:"binance_usdm".into(),provider_instrument_id:"BTCUSDT".into(),
            direction:OpportunityDirection::Long,engine_version:"engine-v1".into(),model_version:"model-v1".into(),
            vector_evidence:doc!{"v":1},edge_evidence:doc!{"edge":0.8},
            expected_gross_edge:Some(12.0),spread_cost:Some(1.0),commission_cost:Some(0.5),
            slippage_cost:Some(0.5),expected_net_edge:Some(10.0),timing:timing(),
            validation_status:"validated".into(),created_at_ms:1_000,updated_at_ms:1_000
        };
        assert_eq!(base.validate_economics(),Ok(10.0));
        let mut missing=base.clone();
        missing.commission_cost=None;
        assert_eq!(missing.validate_economics(),Err("mandatory cost evidence is missing"));
        let mut wrong=base;
        wrong.expected_net_edge=Some(11.0);
        assert_eq!(wrong.validate_economics(),Err("net edge does not reconcile with validated costs"));
    }
}
