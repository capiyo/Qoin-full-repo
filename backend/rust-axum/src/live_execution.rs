//! Bind every live opening order to the latest authoritative state-paced vector decision.
//! The wrapper validates the signal before delegating to the existing broker-neutral
//! execution pipeline; quote, margin, wallet, account and portfolio-risk checks remain there.
use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use mongodb::bson::{doc, oid::ObjectId, Document};
use mongodb::options::{FindOneAndUpdateOptions, IndexOptions, ReturnDocument};
use mongodb::IndexModel;
use rust_decimal::Decimal;
use sha2::{Digest, Sha256};
use futures_util::{stream, StreamExt, TryStreamExt};
use std::collections::HashSet;
use crate::broker_allocation_policy::{
    validate_aggregate_portfolio_risk, AggregatePortfolioSnapshot, AggregateRiskPolicy,
    AggregateRiskRequest,
};
use crate::broker_contract::{
    BrokerAccountSnapshot, BrokerQuote, InstrumentSpec, PortfolioRiskPolicy,
};
use crate::{handlers, models::{AppState, BrokerOrderSubmission}};

const PORTFOLIO_RISK_LOCK_LEASE_MS: i64 = 120_000;
const PORTFOLIO_RISK_LOCK_HEARTBEAT_SECONDS: u64 = 30;

fn parse_owner_portfolio_risk_lock_enabled(value: Option<&str>) -> Result<bool, &'static str> {
    // Owner-wide risk reservations are mandatory for every Live entry. An
    // explicit false value is a configuration error, never a bypass.
    match value.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
        None | Some("1") | Some("true") | Some("yes") | Some("on") => Ok(true),
        Some("0") | Some("false") | Some("no") | Some("off") =>
            Err("QOIN_OWNER_PORTFOLIO_RISK_LOCK_ENABLED cannot be disabled for Live execution"),
        _ => Err("QOIN_OWNER_PORTFOLIO_RISK_LOCK_ENABLED must be a boolean"),
    }
}

fn owner_portfolio_risk_lock_enabled() -> Result<bool, &'static str> {
    match std::env::var("QOIN_OWNER_PORTFOLIO_RISK_LOCK_ENABLED") {
        Ok(value) => parse_owner_portfolio_risk_lock_enabled(Some(&value)),
        Err(std::env::VarError::NotPresent) => Ok(true),
        Err(_) => Err("QOIN_OWNER_PORTFOLIO_RISK_LOCK_ENABLED is not valid UTF-8"),
    }
}

/// Resolve account authorization through the selected provider adapter.
/// Shared execution never inspects provider names or provider credential stores.
async fn broker_account_authorized(
    state: &AppState,
    owner_uid: &str,
    broker_id: &str,
    account_id: &str,
) -> bool {
    let adapter = match state.broker_registry.resolve(broker_id) {
        Ok(adapter) => adapter,
        Err(error) => {
            tracing::error!(error=%error, broker_id=%broker_id, "broker adapter resolution failed during account authorization");
            return false;
        }
    };
    if let Err(error) = adapter.authorize_account(
        owner_uid, account_id, &state.broker_environment, &state.database
    ).await {
        tracing::warn!(error=%error, broker_id=%broker_id, "broker adapter rejected account authorization");
        return false;
    }
    true
}

pub(crate) async fn current_scanner_lease(
    state: &AppState,
    owner_uid: &str,
) -> Result<(String, i64), String> {
    let now_ms = chrono::Utc::now().timestamp_millis();
    let controls = state.database.collection::<Document>("scanner_controls");
    let lease = controls.find_one(doc! {
        "owner_uid": owner_uid,
        "desired_state": "running",
        "execution_enabled": true,
        "execution_mode": "live",
        "lease_owner": { "$type": "string" },
        "lease_generation": { "$gt": 0_i64 },
        "lease_expires_at_ms": { "$gt": now_ms }
    }, None).await.map_err(|error| format!("scanner lease lookup failed: {error}"))?
        .ok_or_else(|| "scanner has no active lease".to_owned())?;
    let lease_owner = lease.get_str("lease_owner").map_err(|_| "scanner lease owner is missing".to_owned())?.to_owned();
    let generation = lease.get_i64("lease_generation").map_err(|_| "scanner lease generation is missing".to_owned())?;
    Ok((lease_owner, generation))
}

pub(crate) async fn scanner_lease_is_current(
    state: &AppState,
    owner_uid: &str,
    lease_owner: Option<&str>,
    lease_generation: Option<i64>,
) -> Result<bool, String> {
    let (Some(lease_owner), Some(lease_generation)) = (lease_owner, lease_generation) else {
        return Ok(false);
    };
    let now_ms = chrono::Utc::now().timestamp_millis();
    let controls = state.database.collection::<Document>("scanner_controls");
    controls.find_one(doc! {
        "owner_uid": owner_uid,
        "desired_state": "running",
        "execution_enabled": true,
        "execution_mode": "live",
        "lease_owner": lease_owner,
        "lease_generation": lease_generation,
        "lease_expires_at_ms": { "$gt": now_ms }
    }, None).await.map(|value| value.is_some())
        .map_err(|error| format!("scanner lease ownership check failed: {error}"))
}

pub(crate) fn requires_live_entry_session(reduce_only: bool) -> bool {
    !reduce_only
}

/// Account-scoped startup/restart recovery barrier. Only authoritative terminal
/// reconciliation can remove these records; reduce-only paths do not call it.
pub(crate) async fn ensure_live_entry_recovery_ready(
    state: &AppState,
    owner_uid: &str,
    broker_id: &str,
    account_id: &str,
) -> Result<(), String> {
    let now_ms = chrono::Utc::now().timestamp_millis();
    let queue = state.database.collection::<Document>("live_order_intent_queue");
    let unresolved_queue = queue.find_one(doc! {
        "owner_uid": owner_uid,
        "submission.broker_id": broker_id,
        "submission.order.account_id": account_id,
        "status": { "$in": ["processing", "reconciliation_required", "unknown"] },
    }, None).await.map_err(|error| format!("Live queue recovery barrier unavailable: {error}"))?;
    if unresolved_queue.is_some() {
        return Err("Live entry blocked: this broker account has an unresolved queue intent".into());
    }
    let alerts = state.database.collection::<Document>("live_session_alerts");
    let active_alert = alerts.find_one(doc! {
        "owner_uid": owner_uid,
        "status": "active",
        "$or": [
            { "account_id": account_id, "broker_id": broker_id },
            { "account_id": { "$exists": false }, "broker_id": { "$exists": false } }
        ]
    }, None).await.map_err(|error| format!("Live alert recovery barrier unavailable: {error}"))?;
    if active_alert.is_some() {
        return Err("Live entry blocked: an active account or owner-level recovery alert requires authoritative resolution".into());
    }
    let operations = state.database.collection::<Document>("broker_position_operations");
    let unresolved_operation = operations.find_one(doc! {
        "owner_uid": owner_uid,
        "broker_id": broker_id,
        "account_id": account_id,
        "status": { "$in": ["dispatching", "unknown", "reconciliation_required", "accounting_pending", "awaiting_execution_reports", "protection_pending"] },
    }, None).await.map_err(|error| format!("Live position recovery barrier unavailable: {error}"))?;
    if unresolved_operation.is_some() {
        return Err("Live entry blocked: a position close or protective-stop operation is unresolved".into());
    }
    let orders = state.orders.find_one(doc! {
        "owner_uid": owner_uid,
        "broker_id": broker_id,
        "account_id": account_id,
        "$or": [
            { "reconciliation_required": true },
            { "status": { "$in": ["unknown", "submitting", "partially_filled", "cancel_pending"] } }
        ],
    }, None).await.map_err(|error| format!("Live order recovery barrier unavailable: {error}"))?;
    if orders.is_some() {
        return Err("Live entry blocked: pending or ambiguous broker orders require reconciliation".into());
    }
    // A clean queue/operation ledger is not sufficient after process restart:
    // take a fresh provider-owned account and position snapshot before entries.
    // Providers that cannot expose complete inventory fail closed here.
    let adapter = state.broker_registry.resolve(broker_id)
        .map_err(|error| format!("Live startup recovery adapter unavailable: {error}"))?;
    let account = adapter.account_snapshot(owner_uid, account_id).await
        .map_err(|error| format!("Live startup recovery account snapshot unavailable: {error}"))?;
    account.validate().map_err(|error| format!("Live startup recovery account snapshot invalid: {error}"))?;
    if !account.broker_id.eq_ignore_ascii_case(broker_id) || account.account_id != account_id
        || now_ms.saturating_sub(account.observed_at_ms) > 30_000
        || account.observed_at_ms > now_ms
    {
        return Err("Live entry blocked: provider account recovery snapshot is stale or belongs to another account".into());
    }
    let pending_orders = adapter.pending_order_inventory(owner_uid, account_id).await
        .map_err(|error| format!("Live startup recovery pending-order inventory unavailable: {error}"))?;
    if pending_orders.len() != account.pending_orders {
        return Err("Live entry blocked: provider pending-order inventory is incomplete or inconsistent with the account snapshot".into());
    }
    let mut pending_order_documents = Vec::with_capacity(pending_orders.len());
    for order in pending_orders {
        order.validate(broker_id, account_id)
            .map_err(|error| format!("Live startup recovery pending order is invalid: {error}"))?;
        if order.observed_at_ms > now_ms || now_ms.saturating_sub(order.observed_at_ms) > 30_000 {
            return Err("Live entry blocked: provider pending-order inventory is stale".into());
        }
        pending_order_documents.push(mongodb::bson::to_document(&order)
            .map_err(|error| format!("Live recovery pending-order serialization failed: {error}"))?);
    }
    // Do not infer that a working/partially-filled order is safe merely because
    // it appears in inventory. It must first be reconciled against immutable
    // execution history by the dedicated settlement lifecycle.
    if !pending_order_documents.is_empty() {
        return Err("Live entry blocked: provider has working or partially-filled orders requiring order/execution reconciliation".into());
    }
    let positions = adapter.open_positions(owner_uid, account_id).await
        .map_err(|error| format!("Live startup recovery position inventory unavailable: {error}"))?;
    if positions.len() != account.open_positions {
        return Err("Live entry blocked: provider position inventory count does not match the account snapshot".into());
    }
    let mut position_documents = Vec::with_capacity(positions.len());
    for position in positions {
        position.validate(broker_id, account_id)
            .map_err(|error| format!("Live startup recovery position is invalid: {error}"))?;
        if position.observed_at_ms > now_ms
            || now_ms.saturating_sub(position.observed_at_ms) > 30_000
        {
            return Err("Live entry blocked: provider position inventory is stale".into());
        }
        let stop = position.stop_loss.ok_or_else(|| format!(
            "Live entry blocked: position {} has no provider-confirmed protective stop",
            position.position_id
        ))?;
        let stop_is_valid = match position.side {
            crate::broker_contract::OrderSide::Buy => stop < position.entry_price,
            crate::broker_contract::OrderSide::Sell => stop > position.entry_price,
        };
        if !stop_is_valid {
            return Err(format!(
                "Live entry blocked: position {} has a protective stop on the unsafe side of entry",
                position.position_id
            ));
        }
        position_documents.push(mongodb::bson::to_document(&position)
            .map_err(|error| format!("Live recovery position serialization failed: {error}"))?);
    }

    // Rebuild each instrument's signed FIFO quantity from the immutable journal
    // and compare it with the provider's complete open-position inventory before
    // allowing a new entry. Multiple native positions for one instrument cannot
    // be safely netted without provider position-to-execution attribution.
    let ledger = state.database.collection::<Document>("broker_execution_ledger");
    let mut ledger_cursor = ledger.find(doc! {
        "owner_uid": owner_uid,
        "broker_id": broker_id.to_ascii_lowercase(),
        "account_id": account_id,
        "journal_version": 1_i32,
    }, None).await.map_err(|error| format!("Live recovery execution journal unavailable: {error}"))?;
    let mut journal_instruments = HashSet::new();
    while let Some(fill) = ledger_cursor.try_next().await
        .map_err(|error| format!("Live recovery execution journal cursor failed: {error}"))?
    {
        let instrument = fill.get_str("instrument_id")
            .map_err(|_| "Live recovery journal contains a fill without instrument identity".to_owned())?;
        if instrument.trim().is_empty() {
            return Err("Live recovery journal contains an empty instrument identity".into());
        }
        journal_instruments.insert(instrument.to_owned());
    }
    let mut provider_by_instrument: std::collections::HashMap<String, Vec<crate::broker_contract::BrokerPositionSnapshot>> =
        std::collections::HashMap::new();
    for raw in &position_documents {
        let position = mongodb::bson::from_document::<crate::broker_contract::BrokerPositionSnapshot>(raw.clone())
            .map_err(|error| format!("Live recovery provider position checkpoint is invalid: {error}"))?;
        provider_by_instrument.entry(position.instrument_id.clone()).or_default().push(position);
    }
    for instrument_id in journal_instruments.iter().chain(provider_by_instrument.keys()) {
        let book = crate::execution_accounting::rebuild_scoped_position_from_journal(
            &ledger, owner_uid, broker_id, account_id, instrument_id,
        ).await.map_err(|error| format!(
            "Live recovery FIFO reconstruction failed for {instrument_id}: {error}"
        ))?;
        let journal_quantity = book.quantity()
            .map_err(|error| format!("Live recovery FIFO quantity failed for {instrument_id}: {error}"))?;
        let provider_positions = provider_by_instrument.get(instrument_id).map(Vec::as_slice).unwrap_or(&[]);
        if provider_positions.len() > 1 {
            return Err(format!(
                "Live entry blocked: multiple native positions for {instrument_id} cannot be reconciled to the net FIFO journal without exact position-level attribution"
            ));
        }
        let provider_quantity = provider_positions.first().map(|position| {
            if position.side == crate::broker_contract::OrderSide::Buy {
                position.quantity
            } else {
                -position.quantity
            }
        }).unwrap_or(Decimal::ZERO);
        if journal_quantity != provider_quantity {
            return Err(format!(
                "Live entry blocked: immutable FIFO quantity {journal_quantity} for {instrument_id} does not match provider inventory quantity {provider_quantity}"
            ));
        }
    }

    let snapshot = doc! {
        "owner_uid": owner_uid,
        "broker_id": broker_id,
        "account_id": account_id,
        "account_observed_at_ms": account.observed_at_ms,
        "positions_observed_at_ms": now_ms,
        "position_count": position_documents.len() as i64,
        "pending_order_count": account.pending_orders as i64,
        "positions": position_documents.clone(),
        "status": "ready",
        "updated_at_ms": now_ms,
    };
    let snapshot_bytes = mongodb::bson::to_vec(&snapshot)
        .map_err(|error| format!("Live recovery checkpoint fingerprint serialization failed: {error}"))?;
    let snapshot_hash = hex::encode(Sha256::digest(&snapshot_bytes));
    let checkpoints = state.database.collection::<Document>("live_account_recovery_checkpoints");
    checkpoints.update_one(
        doc! { "_id": format!("{}|{}|{}", owner_uid, broker_id, account_id) },
        doc! { "$set": {
            "owner_uid": owner_uid,
            "broker_id": broker_id,
            "account_id": account_id,
            "status": "ready",
            "snapshot_sha256": snapshot_hash,
            "account_observed_at_ms": account.observed_at_ms,
            "positions_observed_at_ms": now_ms,
            "position_count": position_documents.len() as i64,
            "pending_order_count": account.pending_orders as i64,
            "positions": position_documents,
            "updated_at_ms": now_ms,
        }},
        mongodb::options::UpdateOptions::builder().upsert(true).build(),
    ).await.map_err(|error| format!("Live account recovery checkpoint persistence failed: {error}"))?;
    Ok(())
}

/// Atomically revalidate the exact durable queue claim immediately before the
/// broker adapter boundary. This is an additional fence, not a replacement for
/// the lease heartbeat or the queue's fenced completion update.
pub(crate) async fn authorize_live_queue_submission(
    state: &AppState,
    owner_uid: &str,
    submission: &BrokerOrderSubmission,
) -> Result<(), String> {
    let intent_id = submission.live_queue_intent_id.as_deref()
        .ok_or_else(|| "durable Live queue intent proof is missing".to_owned())?;
    let worker_id = submission.live_queue_worker_id.as_deref()
        .ok_or_else(|| "durable Live queue worker proof is missing".to_owned())?;
    let generation = submission.live_queue_lease_generation
        .filter(|value| *value > 0)
        .ok_or_else(|| "durable Live queue fencing generation is missing".to_owned())?;
    let now_ms = chrono::Utc::now().timestamp_millis();
    let queue = state.database.collection::<Document>("live_order_intent_queue");
    let authorized = queue.find_one_and_update(
        doc! {
            "_id": intent_id,
            "owner_uid": owner_uid,
            "status": "processing",
            "lease_owner": worker_id,
            "lease_generation": generation,
            "lease_expires_at_ms": { "$gt": now_ms },
        },
        doc! { "$set": {
            "submission_boundary_authorized_at_ms": now_ms,
            "submission_boundary_worker_id": worker_id,
            "submission_boundary_lease_generation": generation,
            "updated_at_ms": now_ms,
        }},
        Some(FindOneAndUpdateOptions::builder()
            .return_document(ReturnDocument::After).build()),
    ).await.map_err(|error|
        format!("atomic Live queue submission fence lookup failed: {error}")
    )?;
    if authorized.is_none() {
        return Err("Live queue claim expired or was replaced before the broker submission boundary".into());
    }
    Ok(())
}

/// A Live session is bound to one exact Archive START. A fresh START for a
/// different instrument (or account outside the saved session scope) must not
/// authorize dispatch merely because it belongs to the same owner.
fn live_session_matches_archive_start(
    controls: &Document,
    broker_id: &str,
    account_id: &str,
    instrument_id: &str,
    archive_signal_ts_ms: i64,
) -> bool {
    let account_key = format!("{}:{}", broker_id.trim().to_ascii_lowercase(), account_id.trim());
    controls.get_str("live_session_state").ok() == Some("active")
        && controls.get_bool("execution_enabled").ok() == Some(true)
        && controls.get_str("execution_mode").ok() == Some("live")
        && controls.get_str("live_start_instrument_id").ok() == Some(instrument_id)
        && controls.get_i64("live_start_archive_signal_ts_ms").ok() == Some(archive_signal_ts_ms)
        && controls.get_array("selected_account_ids").ok().is_some_and(|accounts|
            accounts.iter().any(|value| value.as_str() == Some(account_key.as_str())))
}

pub(crate) fn deterministic_client_order_id(decision_id: &str, account_id: &str) -> Result<String, &'static str> {
    let decision_id = decision_id.trim();
    let account_id = account_id.trim();
    if decision_id.is_empty() || account_id.is_empty() || decision_id.len() > 512 || account_id.len() > 256 {
        return Err("decision and account identities are required for deterministic client-order identity");
    }
    let identity = format!("{decision_id}:{account_id}");
    let digest = Sha256::digest(identity.as_bytes());
    Ok(format!("Q{}", hex::encode(&digest[..16])))
}

pub(crate) fn canonical_symbol(value: &str) -> String {
    let mut symbol = value.trim().to_ascii_uppercase();
    if let Some((_, tail)) = symbol.rsplit_once(':') {
        symbol = tail.to_owned();
    }
    // Instrument identity is canonical and provider-neutral. Provider symbol
    // aliases are translated by the selected adapter, never by shared execution.
    symbol.chars().filter(|character| character.is_ascii_alphanumeric()).collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct AdaptiveEdgeExecutionLink {
    edge_id: String,
    generation: i64,
    direction: String,
    venue_id: String,
    schema_fingerprint: String,
    relationship_fingerprint: String,
    model_version: String,
    eligible_at_ms: i64,
}

fn adaptive_opportunity_execution_link(
    opportunity: &Document,
    instrument_id: &str,
    venue_id: &str,
    side: crate::broker_contract::OrderSide,
    now_ms: i64,
    max_age_ms: i64,
) -> Result<Option<AdaptiveEdgeExecutionLink>, &'static str> {
    if opportunity.get_str("strategy_version").ok() != Some("adaptive-mechanics-v1") {
        return Ok(None);
    }
    let mechanics = opportunity.get_document("adaptive_mechanics")
        .map_err(|_| "adaptive opportunity is missing persisted Mechanics eligibility")?;
    if mechanics.get_bool("edge_execution_eligible").ok() != Some(true) {
        return Err("adaptive edge has not established persisted execution eligibility");
    }
    let edge = mechanics.get_document("edge_lifecycle")
        .map_err(|_| "adaptive opportunity is missing its persisted edge lifecycle")?;
    let edge_id = edge.get_str("edge_id").unwrap_or_default().trim();
    let edge_instrument = edge.get_str("instrument_id").unwrap_or_default();
    let edge_venue = edge.get_str("venue_id").unwrap_or_default();
    let direction = edge.get_str("direction").unwrap_or_default().to_ascii_lowercase();
    let schema_fingerprint = edge.get_str("schema_fingerprint").unwrap_or_default().trim();
    let relationship_fingerprint = edge.get_str("relationship_fingerprint").unwrap_or_default().trim();
    let model_version = edge.get_str("model_version").unwrap_or_default().trim();
    let expected_direction = match side {
        crate::broker_contract::OrderSide::Buy => "buy",
        crate::broker_contract::OrderSide::Sell => "sell",
    };
    let lifecycle = edge.get_str("lifecycle_status").unwrap_or_default();
    let signal_decision = opportunity.get_str("decision").unwrap_or_default().to_ascii_uppercase();
    let eligible_at_ms = edge.get_i64("decision_eligible_at_ms")
        .or_else(|_| edge.get_i32("decision_eligible_at_ms").map(i64::from))
        .unwrap_or_default();
    let last_event_time_ms = edge.get_i64("last_event_time_ms")
        .or_else(|_| edge.get_i32("last_event_time_ms").map(i64::from))
        .unwrap_or_default();
    let generation = edge.get_i64("generation")
        .or_else(|_| edge.get_i32("generation").map(i64::from))
        .unwrap_or_default();
    if edge_id.is_empty() || edge_id.len() > 160
        || schema_fingerprint.is_empty()
        || relationship_fingerprint.is_empty() || relationship_fingerprint.len() > 192
        || model_version != crate::adaptive_mechanics::ADAPTIVE_MECHANICS_MODEL_VERSION
        || canonical_symbol(edge_instrument) != canonical_symbol(instrument_id)
        || edge_venue != venue_id
        || direction != expected_direction
        || signal_decision != expected_direction.to_ascii_uppercase()
        || lifecycle != "DECISION_ELIGIBLE"
        || eligible_at_ms <= 0
        || last_event_time_ms < eligible_at_ms
        || last_event_time_ms > now_ms
        || now_ms.saturating_sub(last_event_time_ms) > max_age_ms
        || edge.get("expired_at_ms").is_some_and(|value| !matches!(value, mongodb::bson::Bson::Null))
        || edge.get("invalidated_at_ms").is_some_and(|value| !matches!(value, mongodb::bson::Bson::Null))
        || generation <= 0
    {
        return Err("adaptive edge lifecycle is stale, terminal, mismatched or not decision-eligible");
    }
    Ok(Some(AdaptiveEdgeExecutionLink {
        edge_id: edge_id.to_owned(),
        generation,
        direction,
        venue_id: edge_venue.to_owned(),
        schema_fingerprint: schema_fingerprint.to_owned(),
        relationship_fingerprint: relationship_fingerprint.to_owned(),
        model_version: model_version.to_owned(),
        eligible_at_ms,
    }))
}

fn account_execution_session_id(
    worker_key: &crate::instrument_workers::InstrumentWorkerKey,
) -> String {
    format!(
        "{}|live-session",
        crate::instrument_workers::adaptive_mechanics_workflow_id(worker_key),
    )
}

async fn persist_account_execution_session(
    state: &AppState,
    worker_key: &crate::instrument_workers::InstrumentWorkerKey,
    decision_id: &str,
    schema_fingerprint: &str,
    edge_id: &str,
    edge_generation: i64,
    scanner_lease_owner: &str,
    scanner_lease_generation: i64,
    session_generation: i64,
    now_ms: i64,
) -> Result<(String, i64), String> {
    let worker_leases = state.database.collection::<Document>("instrument_worker_leases");
    let worker_lease = worker_leases.find_one(doc! {
        "owner_uid": &worker_key.owner,
        "broker_id": &worker_key.broker,
        "account_id": &worker_key.account,
        "instrument_id": &worker_key.instrument,
        "lease_expires_at_ms": { "$gt": now_ms },
        "session_active": { "$ne": false },
        "session_paused": { "$ne": true },
    }, None).await.map_err(|error| format!("account worker lease lookup failed: {error}"))?
        .ok_or_else(|| "exact account worker lease is unavailable for live session persistence".to_owned())?;
    let worker_lease_owner = worker_lease.get_str("lease_owner")
        .map_err(|_| "account worker lease owner is missing".to_owned())?.to_owned();
    let worker_fencing_generation = worker_lease.get_i64("fencing_generation")
        .map_err(|_| "account worker fencing generation is missing".to_owned())?;
    if worker_lease_owner.trim().is_empty() || worker_fencing_generation <= 0 {
        return Err("account worker lease proof is invalid".into());
    }
    let session_id = account_execution_session_id(worker_key);
    let sessions = state.database.collection::<Document>("live_account_execution_sessions");
    sessions.update_one(
        doc! {
            "_id": &session_id,
            "owner_uid": &worker_key.owner,
            "broker_id": &worker_key.broker,
            "account_id": &worker_key.account,
            "instrument_id": &worker_key.instrument,
        },
        doc! {
            "$set": {
                "session_state": "active",
                "session_authority": "server_scanner_worker",
                "scanner_lease_owner": scanner_lease_owner,
                "scanner_lease_generation": scanner_lease_generation,
                "session_generation": session_generation,
                "worker_lease_owner": &worker_lease_owner,
                "worker_fencing_generation": worker_fencing_generation,
                "last_account_decision_id": decision_id,
                "schema_fingerprint": schema_fingerprint,
                "edge_id": edge_id,
                "edge_generation": edge_generation,
                "last_seen_at_ms": now_ms,
                "updated_at_ms": now_ms,
            },
            "$setOnInsert": {
                "owner_uid": &worker_key.owner,
                "broker_id": &worker_key.broker,
                "account_id": &worker_key.account,
                "instrument_id": &worker_key.instrument,
                "created_at_ms": now_ms,
            }
        },
        Some(mongodb::options::UpdateOptions::builder().upsert(true).build()),
    ).await.map_err(|error| format!("durable account execution session persistence failed: {error}"))?;
    Ok((worker_lease_owner, worker_fencing_generation))
}

pub(crate) async fn account_execution_session_is_current(
    state: &AppState,
    worker_key: &crate::instrument_workers::InstrumentWorkerKey,
    decision_id: &str,
    schema_fingerprint: &str,
    edge_id: &str,
    edge_generation: i64,
    scanner_lease_owner: &str,
    scanner_lease_generation: i64,
    session_generation: i64,
    worker_lease_owner: &str,
    worker_fencing_generation: i64,
    now_ms: i64,
) -> Result<bool, String> {
    let session_id = format!(
        "{}|live-session",
        crate::instrument_workers::adaptive_mechanics_workflow_id(worker_key),
    );
    let sessions = state.database.collection::<Document>("live_account_execution_sessions");
    let session = sessions.find_one(doc! {
        "_id": &session_id,
        "owner_uid": &worker_key.owner,
        "broker_id": &worker_key.broker,
        "account_id": &worker_key.account,
        "instrument_id": &worker_key.instrument,
        "session_state": "active",
        "session_authority": "server_scanner_worker",
        "scanner_lease_owner": scanner_lease_owner,
        "scanner_lease_generation": scanner_lease_generation,
        "session_generation": session_generation,
        "worker_lease_owner": worker_lease_owner,
        "worker_fencing_generation": worker_fencing_generation,
        "last_account_decision_id": decision_id,
        "schema_fingerprint": schema_fingerprint,
        "edge_id": edge_id,
        "edge_generation": edge_generation,
    }, None).await.map_err(|error| format!("durable account execution session lookup failed: {error}"))?;
    if session.is_none() { return Ok(false); }
    let leases = state.database.collection::<Document>("instrument_worker_leases");
    let current_worker_lease = leases.find_one(doc! {
        "owner_uid": &worker_key.owner,
        "broker_id": &worker_key.broker,
        "account_id": &worker_key.account,
        "instrument_id": &worker_key.instrument,
        "lease_owner": worker_lease_owner,
        "fencing_generation": worker_fencing_generation,
        "lease_expires_at_ms": { "$gt": now_ms },
        "session_active": { "$ne": false },
        "session_paused": { "$ne": true },
    }, None).await.map_err(|error| format!("account worker fencing lease recheck failed: {error}"))?;
    Ok(current_worker_lease.is_some())
}

fn account_mechanics_execution_link(
    record: &Document,
    owner_uid: &str,
    broker_id: &str,
    account_id: &str,
    instrument_id: &str,
    venue_id: &str,
    expected_workflow_id: &str,
    side: crate::broker_contract::OrderSide,
    now_ms: i64,
    max_age_ms: i64,
) -> Result<AdaptiveEdgeExecutionLink, &'static str> {
    let record_owner = record.get_str("owner_uid").unwrap_or_default();
    let record_broker = record.get_str("broker_id").unwrap_or_default();
    let record_account = record.get_str("account_id").unwrap_or_default();
    let record_instrument = record.get_str("instrument_id").unwrap_or_default();
    let record_venue = record.get_str("venue_id").unwrap_or_default();
    let workflow_id = record.get_str("hierarchy_workflow_id").unwrap_or_default();
    let event_time_ms = record.get_i64("event_time_ms").unwrap_or_default();
    let schema_fingerprint = record.get_str("schema_fingerprint").unwrap_or_default().trim();
    let decision = record.get_document("decision")
        .map_err(|_| "account Mechanics decision payload is missing")?;
    let edge = record.get_document("edge_lifecycle")
        .map_err(|_| "account Mechanics decision is missing its persisted edge lifecycle")?;
    let edge_id = edge.get_str("edge_id").unwrap_or_default().trim();
    let edge_instrument = edge.get_str("instrument_id").unwrap_or_default();
    let edge_venue = edge.get_str("venue_id").unwrap_or_default();
    let edge_schema = edge.get_str("schema_fingerprint").unwrap_or_default();
    let relationship_fingerprint = edge.get_str("relationship_fingerprint").unwrap_or_default().trim();
    let model_version = edge.get_str("model_version").unwrap_or_default().trim();
    let lifecycle = edge.get_str("lifecycle_status").unwrap_or_default();
    let direction = edge.get_str("direction").unwrap_or_default().to_ascii_lowercase();
    let generation = edge.get_i64("generation")
        .or_else(|_| edge.get_i32("generation").map(i64::from))
        .unwrap_or_default();
    let eligible_at_ms = edge.get_i64("decision_eligible_at_ms")
        .or_else(|_| edge.get_i32("decision_eligible_at_ms").map(i64::from))
        .unwrap_or_default();
    let last_event_time_ms = edge.get_i64("last_event_time_ms")
        .or_else(|_| edge.get_i32("last_event_time_ms").map(i64::from))
        .unwrap_or_default();
    let action = decision.get_str("action").unwrap_or_default().to_ascii_lowercase();
    let expected_direction = match side {
        crate::broker_contract::OrderSide::Buy => "buy",
        crate::broker_contract::OrderSide::Sell => "sell",
    };
    let ready = decision.get_document("evidence_readiness")
        .and_then(|readiness| readiness.get_bool("ready"))
        .unwrap_or(false);
    let terminal_timestamp = |field: &str| edge.get(field)
        .is_some_and(|value| !matches!(value, mongodb::bson::Bson::Null));
    if record_owner != owner_uid
        || !record_broker.eq_ignore_ascii_case(broker_id)
        || record_account != account_id
        || canonical_symbol(record_instrument) != canonical_symbol(instrument_id)
        || record_venue != venue_id
        || workflow_id != expected_workflow_id
        || record.get_str("decision_source").ok() != Some("completed_window")
        || record.get_bool("edge_execution_eligible").ok() != Some(true)
        || schema_fingerprint.is_empty()
        || event_time_ms <= 0
        || event_time_ms > now_ms
        || now_ms.saturating_sub(event_time_ms) > max_age_ms
        || edge_id.is_empty()
        || canonical_symbol(edge_instrument) != canonical_symbol(instrument_id)
        || edge_venue != venue_id
        || edge_schema != schema_fingerprint
        || relationship_fingerprint.is_empty()
        || model_version != crate::adaptive_mechanics::ADAPTIVE_MECHANICS_MODEL_VERSION
        || lifecycle != "DECISION_ELIGIBLE"
        || generation <= 0
        || direction != expected_direction
        || action != expected_direction
        || !ready
        || decision.get_str("schema_fingerprint").unwrap_or_default() != schema_fingerprint
        || eligible_at_ms <= 0
        || eligible_at_ms > last_event_time_ms
        || last_event_time_ms > event_time_ms
        || last_event_time_ms > now_ms
        || event_time_ms.saturating_sub(last_event_time_ms) > max_age_ms
        || now_ms.saturating_sub(event_time_ms) > max_age_ms
        || terminal_timestamp("expired_at_ms")
        || terminal_timestamp("invalidated_at_ms")
    {
        return Err("account Mechanics edge is stale, terminal, unready or mismatched");
    }
    Ok(AdaptiveEdgeExecutionLink {
        edge_id: edge_id.to_owned(),
        generation,
        direction,
        venue_id: edge_venue.to_owned(),
        schema_fingerprint: edge_schema.to_owned(),
        relationship_fingerprint: relationship_fingerprint.to_owned(),
        model_version: model_version.to_owned(),
        eligible_at_ms,
    })
}

fn validate_decision_record(
    decision: &Document,
    decision_id: &str,
    instrument_id: &str,
    side: crate::broker_contract::OrderSide,
    now_ms: i64,
    max_age_ms: i64,
    require_signal_direction: bool,
) -> Result<(), &'static str> {
    if decision.get_str("decision_id").ok() != Some(decision_id) {
        return Err("state-paced decision identity does not match the requested decision");
    }
    if decision.get_str("strategy_key").ok() != Some("qoin-vector-baseline")
        || decision.get_str("model_version").ok() != Some(crate::state_paced::DEFAULT_MODEL_VERSION)
    {
        return Err("live orders require the authoritative state-paced vector engine");
    }
    let decision_symbol = decision.get_str("symbol").unwrap_or_default();
    if canonical_symbol(decision_symbol).is_empty()
        || canonical_symbol(decision_symbol) != canonical_symbol(instrument_id)
    {
        return Err("state-paced decision symbol does not match the selected broker instrument");
    }
    let decision_side = decision.get_str("decision").unwrap_or_default().to_ascii_uppercase();
    let reduce_only = decision.get_bool("reduce_only").unwrap_or(false);
    let order_side = match side {
        crate::broker_contract::OrderSide::Buy => "BUY",
        crate::broker_contract::OrderSide::Sell => "SELL",
    };
    if !reduce_only && require_signal_direction
        && !(matches!(decision_side.as_str(), "BUY" | "SELL") && decision_side == order_side) {
        return Err("live order side must match a current BUY/SELL account decision; WAIT cannot open positions");
    }
    let window_end_ms = decision.get_i64("window_end_ms").unwrap_or_default();
    if now_ms <= 0 || window_end_ms <= 0 || window_end_ms > now_ms.saturating_add(5_000)
        || now_ms.saturating_sub(window_end_ms) > max_age_ms
    {
        return Err("state-paced vector decision is stale or has an invalid timestamp");
    }
    let venue = decision.get_str("venue").unwrap_or_default();
    if venue.trim().is_empty() {
        return Err("state-paced decision is missing its market venue");
    }
    let size = decision.get_f64("size").unwrap_or_default();
    if !reduce_only && require_signal_direction && (!size.is_finite() || size <= 0.0) {
        return Err("state-paced decision has no positive finite risk-approved size");
    }
    Ok(())
}

fn build_aggregate_risk_request(
    order: &crate::broker_contract::NormalizedOrder,
    preflight: &crate::broker_contract::ExecutionPreflight,
    instrument: &InstrumentSpec,
    quote: &BrokerQuote,
    now_ms: i64,
) -> Result<AggregateRiskRequest, String> {
    instrument.validate().map_err(|error| error.to_string())?;
    order.validate(instrument).map_err(|error| error.to_string())?;
    if !quote.broker_id.eq_ignore_ascii_case(&instrument.broker_id)
        || quote.account_id != order.account_id
        || quote.instrument_id != instrument.instrument_id
        || quote.observed_at_ms <= 0
        || quote.observed_at_ms > now_ms
        || now_ms.saturating_sub(quote.observed_at_ms) > 5_000
        || instrument.conversion_rate_observed_at_ms > now_ms
        || now_ms.saturating_sub(instrument.conversion_rate_observed_at_ms) > 5_000
    {
        return Err("selected broker quote or conversion evidence is stale or mismatched".into());
    }
    let entry_price = order.margin_reference_price(quote).map_err(|error| error.to_string())?;
    let quantity_exposure = order.quantity
        .checked_mul(instrument.contract_multiplier)
        .ok_or_else(|| "aggregate order quantity arithmetic overflow".to_string())?;
    let parent_notional = quantity_exposure
        .checked_mul(entry_price)
        .and_then(|value| value.checked_mul(instrument.price_currency_to_account_rate))
        .ok_or_else(|| "aggregate parent notional arithmetic overflow".to_string())?;
    let maximum_loss = if order.reduce_only {
        Decimal::ZERO
    } else if let Some(stop) = preflight.protective_stop_price {
        let stop_distance = match order.side {
            crate::broker_contract::OrderSide::Buy if stop > Decimal::ZERO && stop < entry_price =>
                entry_price.checked_sub(stop),
            crate::broker_contract::OrderSide::Sell if stop > entry_price =>
                stop.checked_sub(entry_price),
            _ => return Err("protective stop is on the wrong side of the selected entry price".into()),
        }.ok_or_else(|| "protective stop distance arithmetic failed".to_string())?;
        stop_distance
            .checked_mul(quantity_exposure)
            .and_then(|value| value.checked_mul(instrument.price_currency_to_account_rate))
            .ok_or_else(|| "aggregate stop-loss arithmetic overflow".to_string())?
    } else {
        Decimal::ZERO
    };
    let market_data_observed_at_ms = quote.observed_at_ms.min(instrument.conversion_rate_observed_at_ms);
    if parent_notional <= Decimal::ZERO
        || maximum_loss < Decimal::ZERO
        || market_data_observed_at_ms <= 0
    {
        return Err("aggregate order risk inputs are incomplete".into());
    }
    Ok(AggregateRiskRequest {
        instrument_id: order.instrument_id.clone(),
        parent_notional_portfolio: parent_notional,
        maximum_loss_at_stop_portfolio: maximum_loss,
        market_data_observed_at_ms,
        now_ms,
        reduce_only: order.reduce_only,
        additional_open_positions: if order.reduce_only { 0 } else { 1 },
    })
}

/// Convert complete provider execution reports into the immutable, tenant-scoped
/// FIFO accounting journal. Provider fees are never defaulted to zero: absent
/// fees remain unknown and therefore keep daily-loss reconstruction incomplete.
pub(crate) async fn persist_scoped_live_execution_accounting(
    state: &AppState,
    adapter: &dyn crate::broker_contract::BrokerAdapter,
    owner_uid: &str,
    receipt: &crate::broker_contract::BrokerOrderReceipt,
    instrument_id: &str,
    side: crate::broker_contract::OrderSide,
    reports: &[crate::broker_contract::BrokerExecutionReport],
) -> Result<(), String> {
    if reports.is_empty() {
        return Ok(());
    }
    let account = adapter.account_snapshot(owner_uid, &receipt.account_id).await
        .map_err(|error| format!("account currency unavailable for execution accounting: {error}"))?;
    if !account.broker_id.eq_ignore_ascii_case(&receipt.broker_id)
        || account.account_id != receipt.account_id
        || account.validate().is_err()
    {
        return Err("execution accounting account snapshot is invalid or belongs to another account".into());
    }
    let instrument = adapter.instrument_spec(owner_uid, &receipt.account_id, instrument_id).await
        .map_err(|error| format!("instrument contract specification unavailable for execution accounting: {error}"))?;
    instrument.validate().map_err(|error| format!("execution accounting instrument specification is invalid: {error}"))?;
    if !instrument.broker_id.eq_ignore_ascii_case(&receipt.broker_id)
        || instrument.instrument_id != instrument_id
    {
        return Err("execution accounting instrument specification is scoped to another broker or instrument".into());
    }

    let fills = state.database.collection::<Document>("broker_execution_ledger");
    let fee_evidence = state.database.collection::<Document>("broker_execution_fee_evidence");
    let fee_conversions = state.database.collection::<Document>("broker_execution_fee_conversion_evidence");
    let now_ms = chrono::Utc::now().timestamp_millis();
    for report in reports {
        if !report.broker_id.eq_ignore_ascii_case(&receipt.broker_id)
            || report.account_id != receipt.account_id
            || report.broker_order_id != receipt.broker_order_id
            || report.execution_id.trim().is_empty()
            || report.last_fill_quantity <= Decimal::ZERO
            || report.last_fill_price <= Decimal::ZERO
            || report.event_time_ms <= 0
            || report.event_time_ms > now_ms
        {
            return Err("provider execution report failed scoped accounting identity/economics validation".into());
        }
        let fee = match (report.fee_amount, report.fee_currency.as_deref()) {
            (Some(amount), Some(currency)) => {
                if amount < Decimal::ZERO || currency.trim().is_empty() {
                    return Err("provider fee evidence is negative or has no currency; refusing to normalize it".into());
                }
                let position_id = report.provider_position_id.as_deref()
                    .filter(|value| !value.trim().is_empty())
                    .ok_or_else(|| "provider fee evidence has no exact native position identity".to_owned())?;
                let (rate, source_id, observed_at_ms) =
                    if currency.eq_ignore_ascii_case(&account.account_currency) {
                        (Decimal::ONE, "same_currency_identity".to_owned(), now_ms)
                    } else {
                        let quote = adapter.authenticated_fx_quote(
                            owner_uid, &receipt.account_id, currency, &account.account_currency,
                        ).await.map_err(|error|
                            format!("authenticated fee FX conversion unavailable for {currency}/{}: {error}", account.account_currency)
                        )?;
                        crate::execution_accounting::resolve_broker_fee_fx_quote(
                            owner_uid, &receipt.broker_id, &receipt.account_id,
                            currency, &account.account_currency, Some(&quote), now_ms,
                        ).map_err(|error| format!("fee FX provenance validation failed: {error}"))?
                    };
                crate::execution_accounting::persist_execution_fee_evidence(
                    &fee_evidence,
                    &crate::execution_accounting::ExecutionFeeEvidence {
                        owner_uid: owner_uid.to_owned(),
                        broker_id: receipt.broker_id.to_ascii_lowercase(),
                        account_id: receipt.account_id.clone(),
                        instrument_id: instrument_id.to_owned(),
                        provider_position_id: position_id.to_owned(),
                        execution_id: report.execution_id.clone(),
                        amount,
                        currency: currency.trim().to_ascii_uppercase(),
                        observed_at_ms: report.event_time_ms,
                    },
                ).await.map_err(|error| format!("immutable provider fee evidence persistence failed: {error}"))?;
                crate::execution_accounting::persist_execution_fee_conversion_evidence_at(
                    &fee_evidence,
                    &fee_conversions,
                    &crate::execution_accounting::ExecutionFeeConversionEvidence {
                        owner_uid: owner_uid.to_owned(),
                        broker_id: receipt.broker_id.to_ascii_lowercase(),
                        account_id: receipt.account_id.clone(),
                        instrument_id: instrument_id.to_owned(),
                        provider_position_id: position_id.to_owned(),
                        execution_id: report.execution_id.clone(),
                        fee_currency: currency.trim().to_ascii_uppercase(),
                        account_currency: account.account_currency.trim().to_ascii_uppercase(),
                        source_id: source_id.clone(),
                        rate,
                        observed_at_ms,
                    },
                    now_ms,
                ).await.map_err(|error| format!("immutable fee FX provenance persistence failed: {error}"))?;
                Some(crate::execution_accounting::FillFee {
                    amount,
                    currency: currency.trim().to_ascii_uppercase(),
                    to_account_rate: rate,
                    conversion_observed_at_ms: observed_at_ms,
                })
            }
            (None, None) => None,
            _ => return Err("provider fee amount and fee currency must either both be present or both be absent".into()),
        };
        let fill = crate::execution_accounting::VerifiedFill {
            execution_id: report.execution_id.clone(),
            account_id: receipt.account_id.clone(),
            instrument_id: instrument_id.to_owned(),
            side: match side {
                crate::broker_contract::OrderSide::Buy => crate::execution_accounting::FillSide::Buy,
                crate::broker_contract::OrderSide::Sell => crate::execution_accounting::FillSide::Sell,
            },
            quantity: report.last_fill_quantity,
            price: report.last_fill_price,
            contract_multiplier: instrument.contract_multiplier,
            account_currency: account.account_currency.trim().to_ascii_uppercase(),
            fee,
            observed_at_ms: report.event_time_ms,
        };
        crate::execution_accounting::persist_scoped_verified_fill(
            &fills, owner_uid, &receipt.broker_id.to_ascii_lowercase(), &fill,
        ).await.map_err(|error| format!("immutable scoped execution journal append failed: {error}"))?;
    }
    Ok(())
}

async fn load_owner_portfolio_snapshot(
    state: &AppState,
    owner_uid: &str,
    selected_account: &BrokerAccountSnapshot,
    now_ms: i64,
    max_age_ms: i64,
) -> Result<AggregatePortfolioSnapshot, String> {
    let cursor = state.broker_accounts.find(
        doc! {
            "owner_uid": owner_uid,
            "account_type": "live",
            "status": "active",
            "account_verified": true,
            "provider_account_healthy": true
        },
        None,
    ).await.map_err(|error| format!("live broker account inventory unavailable: {error}"))?;
    let account_documents: Vec<Document> = cursor.try_collect().await
        .map_err(|error| format!("live broker account inventory cursor failed: {error}"))?;
    if account_documents.is_empty() {
        return Err("no active live broker accounts were found for portfolio aggregation".into());
    }

    let registry = state.broker_registry.clone();
    let uid = owner_uid.to_owned();
    let selected = selected_account.clone();
    let snapshots: Vec<(String, String, BrokerAccountSnapshot)> = stream::iter(account_documents.into_iter().map(|document| {
        let registry = registry.clone();
        let uid = uid.clone();
        let selected = selected.clone();
        async move {
            let broker_id = document.get_str("broker_id")
                .map_err(|_| "live broker account is missing broker_id".to_string())?
                .trim().to_ascii_lowercase();
            let account_id = document.get_str("account_id")
                .map_err(|_| "live broker account is missing account_id".to_string())?
                .trim().to_owned();
            if broker_id.is_empty() || account_id.is_empty() {
                return Err(String::from("live broker account identity is incomplete"));
            }
            if broker_id == selected.broker_id.to_ascii_lowercase() && account_id == selected.account_id {
                return Ok((broker_id, account_id, selected));
            }
            let adapter = registry.resolve(&broker_id).map_err(|error| error.to_string())?;
            let snapshot = adapter.account_snapshot(&uid, &account_id).await
                .map_err(|error| error.to_string())?;
            Ok((broker_id, account_id, snapshot))
        }
    })).buffer_unordered(8).try_collect().await?;

    let mut seen = HashSet::new();
    let mut equity = Decimal::ZERO;
    let mut gross_exposure = Decimal::ZERO;
    let mut daily_loss = Decimal::ZERO;
    let mut open_positions = 0_usize;
    let mut observed_at_ms = i64::MAX;
    let portfolio_currency = selected_account.account_currency.trim().to_ascii_uppercase();
    let mut selected_seen = false;
    for (expected_broker_id, expected_account_id, snapshot) in snapshots {
        let identity = format!("{}:{}", expected_broker_id, expected_account_id);
        if !seen.insert(identity) {
            return Err("duplicate broker account appeared in the owner portfolio inventory".into());
        }
        if !snapshot.broker_id.eq_ignore_ascii_case(&expected_broker_id)
            || snapshot.account_id != expected_account_id
        {
            return Err("broker returned a risk snapshot for a different account identity".into());
        }
        if expected_broker_id == selected_account.broker_id.to_ascii_lowercase()
            && expected_account_id == selected_account.account_id
        {
            selected_seen = true;
        }
        if snapshot.validate().is_err()
            || snapshot.observed_at_ms > now_ms
            || now_ms.saturating_sub(snapshot.observed_at_ms) > max_age_ms
            || snapshot.account_currency.trim().to_ascii_uppercase() != portfolio_currency
        {
            return Err(format!(
                "portfolio account {}/{} is unhealthy, stale, or uses an unconverted currency",
                snapshot.broker_id, snapshot.account_id
            ));
        }
        equity = equity.checked_add(snapshot.equity)
            .ok_or_else(|| "portfolio equity aggregation overflow".to_string())?;
        gross_exposure = gross_exposure.checked_add(snapshot.gross_exposure)
            .ok_or_else(|| "portfolio gross exposure aggregation overflow".to_string())?;
        // A provider balance snapshot is not a substitute for the immutable
        // execution ledger. Before authorizing any new entry, prove that every
        // provider execution event for this exact account has a corresponding
        // scoped FIFO journal row, then reconstruct today's net realized P&L.
        // Missing fills, unresolved fees, or a mismatch with the provider's
        // account-day figure fail closed; exits are handled by a separate path.
        let execution_events = state.database.collection::<Document>("broker_execution_events");
        let verified_fills = state.database.collection::<Document>("broker_execution_ledger");
        let event_filter = doc! {
            "owner_uid": owner_uid,
            "broker_id": expected_broker_id.to_ascii_lowercase(),
            "account_id": &expected_account_id,
        };
        let mut event_cursor = execution_events.find(event_filter.clone(), None).await
            .map_err(|error| format!("account execution-event completeness lookup failed: {error}"))?;
        let mut provider_execution_ids = HashSet::new();
        while let Some(event) = event_cursor.try_next().await
            .map_err(|error| format!("account execution-event completeness cursor failed: {error}"))?
        {
            let execution_id = event.get_str("execution_id")
                .map_err(|_| "provider execution event is missing its immutable execution identity".to_owned())?;
            if execution_id.trim().is_empty() || !provider_execution_ids.insert(execution_id.to_owned()) {
                return Err("provider execution-event history contains an empty or duplicate execution identity".into());
            }
        }
        let mut journal_cursor = verified_fills.find(doc! {
            "owner_uid": owner_uid,
            "broker_id": expected_broker_id.to_ascii_lowercase(),
            "account_id": &expected_account_id,
            "journal_version": 1_i32,
        }, None).await.map_err(|error|
            format!("account verified-fill journal completeness lookup failed: {error}")
        )?;
        let mut journal_execution_ids = HashSet::new();
        while let Some(fill) = journal_cursor.try_next().await
            .map_err(|error| format!("account verified-fill journal cursor failed: {error}"))?
        {
            let execution_id = fill.get_str("execution_id")
                .map_err(|_| "verified-fill journal row is missing its immutable execution identity".to_owned())?;
            if execution_id.trim().is_empty() || !journal_execution_ids.insert(execution_id.to_owned()) {
                return Err("verified-fill journal contains an empty or duplicate execution identity".into());
            }
        }
        if provider_execution_ids != journal_execution_ids {
            return Err(format!(
                "Live entry blocked: provider execution history and immutable scoped FIFO journal disagree for {}/{} (provider events: {}, journal fills: {})",
                expected_broker_id, expected_account_id,
                provider_execution_ids.len(), journal_execution_ids.len()
            ));
        }
        let day_start_ms = now_ms.div_euclid(86_400_000).saturating_mul(86_400_000);
        let day_end_ms = now_ms.saturating_add(1);
        let fee_conversion_evidence = state.database.collection::<Document>("broker_execution_fee_conversion_evidence");
        let reconstructed = crate::execution_accounting::reconstruct_scoped_daily_loss_with_fee_conversions(
            &verified_fills,
            &fee_conversion_evidence,
            owner_uid,
            &expected_broker_id,
            &expected_account_id,
            &snapshot.account_currency,
            day_start_ms,
            day_end_ms,
        ).await.map_err(|error|
            format!("account-wide daily realized-loss reconstruction failed: {error}")
        )?;
        if !reconstructed.complete || !reconstructed.unresolved_execution_ids.is_empty() {
            return Err(format!(
                "Live entry blocked: account-wide daily realized loss is incomplete for {}/{}; unresolved executions: {}",
                expected_broker_id, expected_account_id,
                reconstructed.unresolved_execution_ids.join(",")
            ));
        }
        if reconstructed.net_realized_pnl_account != snapshot.daily_realized_pnl {
            return Err(format!(
                "Live entry blocked: immutable journal net realized P&L ({}) does not reconcile with provider account-day realized P&L ({}) for {}/{}",
                reconstructed.net_realized_pnl_account, snapshot.daily_realized_pnl,
                expected_broker_id, expected_account_id
            ));
        }
        let reconstructed_realized_loss = if reconstructed.net_realized_pnl_account < Decimal::ZERO {
            Decimal::ZERO.checked_sub(reconstructed.net_realized_pnl_account)
                .ok_or_else(|| "reconstructed daily realized-loss arithmetic overflow".to_string())?
        } else {
            Decimal::ZERO
        };
        let provider_daily_loss = snapshot.current_daily_loss()
            .map_err(|error| error.to_string())?;
        let account_daily_loss = provider_daily_loss.max(reconstructed_realized_loss);
        daily_loss = daily_loss.checked_add(account_daily_loss)
            .ok_or_else(|| "portfolio daily loss aggregation overflow".to_string())?;
        open_positions = open_positions.checked_add(snapshot.open_positions)
            .ok_or_else(|| "portfolio open-position aggregation overflow".to_string())?;
        observed_at_ms = observed_at_ms.min(snapshot.observed_at_ms);
    }
    if !selected_seen || equity <= Decimal::ZERO || observed_at_ms == i64::MAX {
        return Err("selected live account is absent from the complete portfolio snapshot".into());
    }
    Ok(AggregatePortfolioSnapshot {
        equity_portfolio: equity,
        gross_exposure_portfolio: gross_exposure,
        daily_loss_portfolio: daily_loss,
        open_positions,
        observed_at_ms,
    })
}

async fn acquire_owner_portfolio_risk_lock(
    state: &AppState,
    owner_uid: &str,
    lock_id: &str,
    now_ms: i64,
) -> Result<(), String> {
    let locks = state.database.collection::<Document>("portfolio_risk_locks");
    let index = IndexModel::builder()
        .keys(doc! { "owner_uid": 1 })
        .options(IndexOptions::builder().unique(true).name("uq_portfolio_risk_lock_owner".to_string()).build())
        .build();
    locks.create_index(index, None).await
        .map_err(|error| format!("portfolio risk lock index unavailable: {error}"))?;
    let filter = doc! {
        "owner_uid": owner_uid,
        "$or": [
            { "lease_expires_at_ms": { "$lte": now_ms } },
            { "lease_expires_at_ms": { "$exists": false } },
        ]
    };
    let update = doc! {
        "$set": {
            "lease_owner": lock_id,
            "lease_expires_at_ms": now_ms.saturating_add(PORTFOLIO_RISK_LOCK_LEASE_MS),
            "updated_at_ms": now_ms
        },
        "$setOnInsert": { "created_at_ms": now_ms }
    };
    match locks.find_one_and_update(
        filter,
        update,
        Some(FindOneAndUpdateOptions::builder().upsert(true).return_document(ReturnDocument::After).build()),
    ).await {
        Ok(Some(document)) if document.get_str("lease_owner").ok() == Some(lock_id) => Ok(()),
        Ok(_) => Err("owner portfolio risk lock could not be confirmed".into()),
        Err(error) if error.to_string().contains("E11000") =>
            Err("another live order is currently reserving this owner's portfolio risk budget".into()),
        Err(error) => Err(format!("portfolio risk lock acquisition failed: {error}")),
    }
}

async fn owner_portfolio_risk_lock_is_owned(
    state: &AppState,
    owner_uid: &str,
    lock_id: &str,
    now_ms: i64,
) -> Result<bool, String> {
    let locks = state.database.collection::<Document>("portfolio_risk_locks");
    locks.find_one(
        doc! {
            "owner_uid": owner_uid,
            "lease_owner": lock_id,
            "lease_expires_at_ms": { "$gt": now_ms }
        },
        None,
    ).await
    .map(|record| record.is_some())
    .map_err(|error| format!("portfolio risk reservation ownership check failed: {error}"))
}

/// Keep the owner's risk reservation alive while broker and portfolio
/// preflight calls are in flight. A crashed process still leaves a bounded
/// lease that can be reclaimed after expiry.
fn spawn_owner_portfolio_risk_lock_heartbeat(
    state: AppState,
    owner_uid: String,
    lock_id: String,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let locks = state.database.collection::<Document>("portfolio_risk_locks");
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(PORTFOLIO_RISK_LOCK_HEARTBEAT_SECONDS)).await;
            let now_ms = chrono::Utc::now().timestamp_millis();
            match locks.update_one(
                doc! { "owner_uid": &owner_uid, "lease_owner": &lock_id },
                doc! { "$set": {
                    "lease_expires_at_ms": now_ms.saturating_add(120_000_i64),
                    "updated_at_ms": now_ms
                } },
                None,
            ).await {
                Ok(result) if result.matched_count == 1 => {}
                Ok(_) => {
                    tracing::error!(owner_uid=%owner_uid, lock_id=%lock_id,
                        "portfolio risk reservation ownership was lost during live dispatch");
                    break;
                }
                Err(error) => {
                    // Retry transient Mongo failures while the original lease
                    // remains valid; never replace or acquire another owner's lock.
                    tracing::error!(error=%error, owner_uid=%owner_uid,
                        "portfolio risk reservation heartbeat failed; retrying");
                }
            }
        }
    })
}

async fn release_owner_portfolio_risk_lock(
    state: &AppState,
    owner_uid: &str,
    lock_id: &str,
) {
    let locks = state.database.collection::<Document>("portfolio_risk_locks");
    if let Err(error) = locks.update_one(
        doc! { "owner_uid": owner_uid, "lease_owner": lock_id },
        doc! { "$set": { "lease_owner": "", "lease_expires_at_ms": 0_i64, "updated_at_ms": chrono::Utc::now().timestamp_millis() } },
        None,
    ).await {
        tracing::error!(error=%error, owner_uid=%owner_uid, "portfolio risk lock release failed; lease will expire");
    }
}

fn account_local_risk_fraction(policy: &PortfolioRiskPolicy) -> Decimal {
    let conservative_cap = Decimal::new(25, 4); // 0.25% of this exact account's equity per entry.
    if policy.max_risk_fraction < conservative_cap {
        policy.max_risk_fraction
    } else {
        conservative_cap
    }
}

fn account_local_protective_stop_price(
    order: &crate::broker_contract::NormalizedOrder,
    quote: &BrokerQuote,
    instrument: &InstrumentSpec,
    account: &BrokerAccountSnapshot,
    policy: &PortfolioRiskPolicy,
    expected_move_bps: f64,
) -> Result<(Decimal, Decimal, Decimal), &'static str> {
    if !expected_move_bps.is_finite() || expected_move_bps <= 0.0
        || account.equity <= Decimal::ZERO
        || policy.max_risk_fraction <= Decimal::ZERO
        || policy.max_risk_fraction > Decimal::ONE
        || order.quantity <= Decimal::ZERO
        || instrument.contract_multiplier <= Decimal::ZERO
        || instrument.price_currency_to_account_rate <= Decimal::ZERO
        || instrument.tick_size <= Decimal::ZERO
        || quote.bid <= Decimal::ZERO || quote.ask < quote.bid
    {
        return Err("account-local risk inputs are invalid");
    }
    let expected_move = expected_move_bps.to_string().parse::<Decimal>()
        .map_err(|_| "account timing expected move cannot be normalized")?;
    let midpoint = quote.bid.checked_add(quote.ask)
        .and_then(|value| value.checked_div(Decimal::from(2)))
        .ok_or("account quote midpoint arithmetic failed")?;
    let expected_distance = midpoint.checked_mul(expected_move)
        .and_then(|value| value.checked_div(Decimal::from(10_000)))
        .ok_or("account timing stop distance arithmetic failed")?;
    let risk_budget = account.equity.checked_mul(account_local_risk_fraction(policy))
        .ok_or("account risk budget arithmetic failed")?;
    let account_value_per_price_unit = order.quantity
        .checked_mul(instrument.contract_multiplier)
        .and_then(|value| value.checked_mul(instrument.price_currency_to_account_rate))
        .ok_or("account exposure conversion arithmetic failed")?;
    let risk_distance = risk_budget.checked_div(account_value_per_price_unit)
        .ok_or("account risk distance arithmetic failed")?;
    let stop_distance = if expected_distance < risk_distance { expected_distance } else { risk_distance };
    if stop_distance <= Decimal::ZERO {
        return Err("account-local protective stop distance is not positive");
    }
    let raw_stop = match order.side {
        crate::broker_contract::OrderSide::Buy => quote.bid.checked_sub(stop_distance),
        crate::broker_contract::OrderSide::Sell => quote.ask.checked_add(stop_distance),
    }.ok_or("account-local protective stop price arithmetic failed")?;
    let ticks = raw_stop.checked_div(instrument.tick_size)
        .ok_or("account-local protective stop tick normalization failed")?;
    // Round toward the market so tick normalization can only reduce risk.
    let stop_price = match order.side {
        crate::broker_contract::OrderSide::Buy => ticks.ceil() * instrument.tick_size,
        crate::broker_contract::OrderSide::Sell => ticks.floor() * instrument.tick_size,
    };
    if stop_price <= Decimal::ZERO
        || (order.side == crate::broker_contract::OrderSide::Buy && stop_price >= quote.bid)
        || (order.side == crate::broker_contract::OrderSide::Sell && stop_price <= quote.ask)
    {
        return Err("account-local protective stop is not safely beyond the executable quote");
    }
    instrument.validate_price(stop_price)
        .map_err(|_| "account-local protective stop violates the instrument tick contract")?;
    Ok((stop_price, risk_budget, expected_distance))
}

fn aggregate_risk_policy(policy: PortfolioRiskPolicy) -> AggregateRiskPolicy {
    AggregateRiskPolicy {
        max_risk_fraction: policy.max_risk_fraction,
        max_order_notional_fraction: policy.max_order_notional_fraction,
        max_gross_leverage: policy.max_gross_leverage,
        max_daily_loss_fraction: policy.max_daily_loss_fraction,
        max_open_positions: policy.max_open_positions,
        max_snapshot_age_ms: policy.max_market_data_age_ms,
    }
}


#[derive(Debug, serde::Deserialize)]
pub struct ClosePositionRequest {
    pub broker_id: String,
    pub account_id: String,
    pub volume: Option<String>,
}


#[derive(Debug, serde::Deserialize)]
pub struct PositionInventoryQuery {
    pub broker_id: String,
    pub account_id: String,
}

pub(crate) async fn get_live_positions(
    State(state): State<AppState>,
    headers: HeaderMap,
    axum::extract::Query(query): axum::extract::Query<PositionInventoryQuery>,
) -> Response {
    let owner_uid = match handlers::authenticated_owner_uid(&state, &headers).await {
        Ok(uid) => uid,
        Err(status) => return (status, Json(serde_json::json!({"error":"valid signed-in user is required"}))).into_response(),
    };
    let broker_id = query.broker_id.trim().to_ascii_lowercase();
    let account_id = query.account_id.trim();
    if broker_id.is_empty() || account_id.is_empty() {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"broker_id and account_id are required"}))).into_response();
    }
    // Portfolio reads use their own account scope. A live-trading selection
    // must not implicitly authorize portfolio reporting (or vice versa).
    let selected_for_reporting = match crate::broker_account_management::account_is_selected_for_purpose(
        &state.database, &owner_uid, "portfolio_reporting", &broker_id, account_id
    ).await {
        Ok(selected) => selected,
        Err(error) => {
            tracing::error!(error=%error, owner_uid=%owner_uid, broker_id, account_id,
                "portfolio reporting account selection could not be revalidated");
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                "error":"portfolio reporting account selection could not be revalidated"
            }))).into_response();
        }
    };
    if !selected_for_reporting {
        return (StatusCode::FORBIDDEN, Json(serde_json::json!({
            "error":"broker account is not selected for the portfolio_reporting purpose"
        }))).into_response();
    }
    match state.broker_accounts.find_one(doc! {
        "owner_uid":&owner_uid,"broker_id":&broker_id,"account_id":account_id,
        "account_type":"live","status":"active","account_verified":true,"account_verified":true,
        "provider_account_healthy":true
    },None).await {
        Ok(Some(_)) => {},
        Ok(None) => return (StatusCode::FORBIDDEN, Json(serde_json::json!({"error":"selected live broker account is not mapped to this user"}))).into_response(),
        Err(error) => {
            tracing::error!(error=%error, owner_uid=%owner_uid, "live position account lookup failed");
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"broker account could not be verified"}))).into_response();
        }
    }
    let credentials_authorized = broker_account_authorized(&state, &owner_uid, &broker_id, &account_id).await;
    if !credentials_authorized {
        return (StatusCode::FORBIDDEN, Json(serde_json::json!({"error":"selected broker account has no active credential connection for this user"}))).into_response();
    }
    let adapter = match state.broker_registry.resolve(&broker_id) {
        Ok(adapter) => adapter,
        Err(error) => return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":error.to_string()}))).into_response(),
    };
    match adapter.open_positions(&owner_uid,account_id).await {
        Ok(positions) => {
            let now_ms = chrono::Utc::now().timestamp_millis();
            if positions.iter().any(|position| position.validate(&broker_id,account_id).is_err()
                || position.observed_at_ms > now_ms
                || now_ms.saturating_sub(position.observed_at_ms) > 5_000)
            {
                return (StatusCode::BAD_GATEWAY, Json(serde_json::json!({"error":"broker position inventory is stale or contains mismatched records"}))).into_response();
            }
            (StatusCode::OK, Json(serde_json::json!({
                "broker_id":broker_id,"account_id":account_id,
                "observed_at_ms":now_ms,"positions":positions
            }))).into_response()
        }
        Err(crate::broker_contract::ContractError::Unsupported(reason)) =>
            (StatusCode::NOT_IMPLEMENTED, Json(serde_json::json!({"error":reason}))).into_response(),
        Err(error) => (StatusCode::BAD_GATEWAY, Json(serde_json::json!({"error":error.to_string()}))).into_response(),
    }
}

fn protective_stop_tightens(
    side: &crate::broker_contract::OrderSide,
    current: Option<Decimal>,
    proposed: Decimal,
) -> bool {
    match side {
        crate::broker_contract::OrderSide::Buy => current.map_or(true, |old| proposed > old),
        crate::broker_contract::OrderSide::Sell => current.map_or(true, |old| proposed < old),
    }
}

fn broker_snapshot_confirms_protection(
    before: &crate::broker_contract::BrokerPositionSnapshot,
    after: &crate::broker_contract::BrokerPositionSnapshot,
    broker_id: &str,
    account_id: &str,
    requested_stop: Option<Decimal>,
    requested_take_profit: Option<Decimal>,
    checked_at_ms: i64,
) -> bool {
    after.validate(broker_id, account_id).is_ok()
        && after.position_id == before.position_id
        && after.instrument_id == before.instrument_id
        && after.side == before.side
        && after.observed_at_ms <= checked_at_ms
        && checked_at_ms.saturating_sub(after.observed_at_ms) <= 5_000
        && requested_stop.map_or(true, |requested| after.stop_loss == Some(requested))
        && requested_take_profit.map_or(true, |requested| after.take_profit == Some(requested))
        && match (before.stop_loss, after.stop_loss) {
            (Some(_), None) => false,
            (Some(old), Some(observed)) => match before.side {
                crate::broker_contract::OrderSide::Buy => observed >= old,
                crate::broker_contract::OrderSide::Sell => observed <= old,
            },
            (None, _) => true,
        }
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModifyPositionProtectionRequest {
    pub broker_id: String,
    pub account_id: String,
    pub stop_loss: Option<rust_decimal::Decimal>,
    pub take_profit: Option<rust_decimal::Decimal>,
}

pub(crate) async fn modify_live_position_protection(
    State(state): State<AppState>,
    headers: HeaderMap,
    axum::extract::Path(position_id): axum::extract::Path<String>,
    Json(request): Json<ModifyPositionProtectionRequest>,
) -> Response {
    let owner_uid=match handlers::authenticated_owner_uid(&state,&headers).await {
        Ok(uid)=>uid,
        Err(status)=>return (status,Json(serde_json::json!({"error":"valid signed-in user is required"}))).into_response(),
    };
    let broker_id=request.broker_id.trim().to_ascii_lowercase();
    let account_id=request.account_id.trim();
    let position_id=position_id.trim();
    let key=headers.get("idempotency-key").and_then(|v|v.to_str().ok()).unwrap_or("").trim();
    if broker_id.is_empty()||account_id.is_empty()||position_id.is_empty()||position_id.len()>128
        ||key.len()<12||key.len()>128
        ||!key.bytes().all(|b|b.is_ascii_alphanumeric()||matches!(b,b'.'|b'_'|b'-'|b'~'))
        ||request.stop_loss.is_none()&&request.take_profit.is_none()
        ||request.stop_loss.is_some_and(|v|v<=rust_decimal::Decimal::ZERO)
        ||request.take_profit.is_some_and(|v|v<=rust_decimal::Decimal::ZERO)
    {
        return (StatusCode::BAD_REQUEST,Json(serde_json::json!({"error":"valid broker account, position, idempotency key and at least one positive protection level are required"}))).into_response();
    }
    match state.broker_accounts.find_one(doc!{"owner_uid":&owner_uid,"broker_id":&broker_id,"account_id":account_id,"account_type":"live","status":"active","account_verified":true},None).await {
        Ok(Some(_))=>{},
        Ok(None)=>return (StatusCode::FORBIDDEN,Json(serde_json::json!({"error":"selected live broker account is not mapped and enabled for this user"}))).into_response(),
        Err(error)=>{tracing::error!(error=%error,"live position protection account lookup failed");return (StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"broker account could not be verified"}))).into_response();}
    }
    let authorized = broker_account_authorized(&state, &owner_uid, &broker_id, &account_id).await;
    if !authorized{return (StatusCode::FORBIDDEN,Json(serde_json::json!({"error":"selected broker account has no active credential connection for this user"}))).into_response();}
    let operations=state.database.collection::<Document>("broker_position_operations");
    let index=IndexModel::builder().keys(doc!{"owner_uid":1,"idempotency_key":1})
        .options(IndexOptions::builder().unique(true).name("uq_broker_position_operation_owner_key".to_string()).build()).build();
    if let Err(error)=operations.create_index(index,None).await {
        tracing::error!(error=%error,"broker position operation index unavailable");
        return (StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"broker position operation ledger unavailable"}))).into_response();
    }
    let fingerprint=format!("{broker_id}|{account_id}|protection|{position_id}|{}|{}",
        request.stop_loss.map(|v|v.normalize().to_string()).unwrap_or_default(),
        request.take_profit.map(|v|v.normalize().to_string()).unwrap_or_default());
    if let Ok(Some(existing))=operations.find_one(doc!{"owner_uid":&owner_uid,"idempotency_key":key},None).await {
        if existing.get_str("fingerprint").ok()!=Some(fingerprint.as_str()) {
            return (StatusCode::CONFLICT,Json(serde_json::json!({"error":"idempotency key conflicts with another position operation"}))).into_response();
        }
        if existing.get_str("status").ok()==Some("protection_confirmed") {
            let receipt=existing.get_document("receipt").ok().cloned();
            let position=existing.get_document("confirmed_position").ok().cloned();
            return (StatusCode::OK,Json(serde_json::json!({
                "status":"protection_confirmed",
                "receipt":receipt,
                "position":position
            }))).into_response();
        }
        if existing.get_str("status").ok()==Some("accepted_unconfirmed") {
            return (StatusCode::ACCEPTED,Json(serde_json::json!({
                "status":"accepted_unconfirmed",
                "error":"provider acknowledgement is not confirmation; reconcile authoritative position inventory before treating protection as active"
            }))).into_response();
        }
        return (StatusCode::CONFLICT,Json(serde_json::json!({"error":"position-protection outcome unresolved; reconcile position before retry"}))).into_response();
    }
    let now=chrono::Utc::now().timestamp_millis();
    let inserted=match operations.insert_one(doc!{"owner_uid":&owner_uid,"idempotency_key":key,"fingerprint":&fingerprint,
        "broker_id":&broker_id,"account_id":account_id,"position_id":position_id,
        "requested_stop_loss":request.stop_loss.map(|v|v.normalize().to_string()).unwrap_or_default(),
        "requested_take_profit":request.take_profit.map(|v|v.normalize().to_string()).unwrap_or_default(),
        "operation":"modify_position_protection","status":"dispatching","created_at_ms":now,"updated_at_ms":now},None).await {
        Ok(value)=>value.inserted_id,
        Err(error)=>{tracing::error!(error=%error,"broker position protection reservation failed");return (StatusCode::CONFLICT,Json(serde_json::json!({"error":"position-protection reservation already exists or could not be created; do not resubmit"}))).into_response();}
    };
    let adapter=match state.broker_registry.resolve(&broker_id) {
        Ok(value)=>value,
        Err(error)=>{let _=operations.update_one(doc!{"_id":&inserted},doc!{"$set":{"status":"unsupported","error":error.to_string()}},None).await;return (StatusCode::NOT_IMPLEMENTED,Json(serde_json::json!({"error":error.to_string()}))).into_response();}
    };
    // Capture authoritative pre-change inventory. A protection acknowledgement
    // alone is not evidence that the broker has installed the requested stop.
    let before_positions=match adapter.open_positions(&owner_uid,account_id).await {
        Ok(positions)=>positions,
        Err(error)=>{
            let _=operations.update_one(doc!{"_id":&inserted},doc!{"$set":{"status":"protection_snapshot_unavailable","error":error.to_string(),"updated_at_ms":chrono::Utc::now().timestamp_millis()}},None).await;
            return (StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"authoritative pre-change position snapshot unavailable; protection was not dispatched"}))).into_response();
        }
    };
    let before_checked_at_ms=chrono::Utc::now().timestamp_millis();
    let Some(before)=before_positions.into_iter().find(|position|position.position_id==position_id) else {
        let _=operations.update_one(doc!{"_id":&inserted},doc!{"$set":{"status":"position_missing","updated_at_ms":before_checked_at_ms}},None).await;
        return (StatusCode::NOT_FOUND,Json(serde_json::json!({"error":"position is not present in authoritative broker inventory; protection was not dispatched"}))).into_response();
    };
    if before.validate(&broker_id,account_id).is_err() || before.observed_at_ms>before_checked_at_ms
        || before_checked_at_ms.saturating_sub(before.observed_at_ms)>5_000 {
        let _=operations.update_one(doc!{"_id":&inserted},doc!{"$set":{"status":"protection_snapshot_stale","updated_at_ms":before_checked_at_ms}},None).await;
        return (StatusCode::CONFLICT,Json(serde_json::json!({"error":"fresh authoritative position snapshot required; protection was not dispatched"}))).into_response();
    }
    if let Some(proposed)=request.stop_loss {
        if !protective_stop_tightens(&before.side,before.stop_loss,proposed) {
            let _=operations.update_one(doc!{"_id":&inserted},doc!{"$set":{"status":"rejected_widening_stop","updated_at_ms":chrono::Utc::now().timestamp_millis()}},None).await;
            return (StatusCode::CONFLICT,Json(serde_json::json!({"error":"requested stop would not tighten the broker-confirmed protective stop; no modification dispatched"}))).into_response();
        }
    }
    match adapter.modify_position_protection(&owner_uid,account_id,position_id,request.stop_loss,request.take_profit,key).await {
        Ok(receipt)=>{
            // The broker operation ID is distinct from the position ID. Keep
            // position_id in the durable operation record and validate the
            // receipt's provider operation identity independently.
            if !receipt.broker_id.eq_ignore_ascii_case(&broker_id)||receipt.account_id!=account_id
                ||receipt.broker_order_id.trim().is_empty()||receipt.client_order_id!=key {
                let _=operations.update_one(doc!{"_id":&inserted},doc!{"$set":{"status":"unknown","error":"position-protection receipt identity mismatch"}},None).await;
                return (StatusCode::BAD_GATEWAY,Json(serde_json::json!({"error":"broker protection acknowledgement identity mismatch; reconcile before retry"}))).into_response();
            }
            let receipt_doc=match mongodb::bson::to_document(&receipt){Ok(v)=>v,Err(_)=>return (StatusCode::INTERNAL_SERVER_ERROR,Json(serde_json::json!({"error":"broker acknowledged protection but receipt serialization failed"}))).into_response()};
            if let Err(error)=operations.update_one(doc!{"_id":&inserted},doc!{"$set":{"status":"accepted_unconfirmed","receipt":receipt_doc,"pre_change_position":mongodb::bson::to_document(&before).unwrap_or_default(),"updated_at_ms":chrono::Utc::now().timestamp_millis()}},None).await {
                tracing::error!(error=%error,"broker position protection accepted but receipt persistence failed");
                return (StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"broker protection accepted but receipt persistence failed; reconcile before retry"}))).into_response();
            }
            // Re-read provider inventory after acknowledgement. Only this fresh
            // provider snapshot can promote the requested protection to confirmed.
            let after_positions=match adapter.open_positions(&owner_uid,account_id).await {
                Ok(positions)=>positions,
                Err(error)=>{
                    let _=operations.update_one(doc!{"_id":&inserted},doc!{"$set":{"status":"accepted_unconfirmed","confirmation_error":error.to_string(),"updated_at_ms":chrono::Utc::now().timestamp_millis()}},None).await;
                    return (StatusCode::ACCEPTED,Json(serde_json::json!({"status":"accepted_unconfirmed","error":"broker acknowledged protection but authoritative confirmation is unavailable; do not treat the stop as active"}))).into_response();
                }
            };
            let checked_at_ms=chrono::Utc::now().timestamp_millis();
            let confirmed=after_positions.into_iter().find(|position|
                broker_snapshot_confirms_protection(
                    &before,position,&broker_id,account_id,request.stop_loss,
                    request.take_profit,checked_at_ms,
                ));
            let Some(confirmed)=confirmed else {
                let _=operations.update_one(doc!{"_id":&inserted},doc!{"$set":{"status":"accepted_unconfirmed","confirmation_error":"fresh provider inventory did not confirm the exact requested protection","updated_at_ms":checked_at_ms}},None).await;
                return (StatusCode::ACCEPTED,Json(serde_json::json!({"status":"accepted_unconfirmed","error":"provider acknowledgement received but exact protective levels are not confirmed; do not treat the requested stop as active"}))).into_response();
            };
            let confirmed_doc=match mongodb::bson::to_document(&confirmed) {
                Ok(value)=>value,
                Err(_)=>return (StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"provider confirmed protection but confirmation snapshot could not be serialized; reconcile before retry"}))).into_response(),
            };
            if let Err(error)=operations.update_one(doc!{"_id":&inserted,"status":"accepted_unconfirmed"},doc!{"$set":{"status":"protection_confirmed","confirmed_position":confirmed_doc,"confirmed_at_ms":checked_at_ms,"updated_at_ms":checked_at_ms}},None).await {
                tracing::error!(error=%error,"confirmed broker protection could not be durably recorded");
                return (StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"provider confirmed protection but durable confirmation failed; reconcile before retry"}))).into_response();
            }
            (StatusCode::OK,Json(serde_json::json!({"status":"protection_confirmed","receipt":receipt,"position":confirmed}))).into_response()
        },
        Err(error)=>{
            let (status,label)=match &error {
                crate::broker_contract::ContractError::Unsupported(_)=>(StatusCode::NOT_IMPLEMENTED,"unsupported"),
                crate::broker_contract::ContractError::InvalidAccount(_)|crate::broker_contract::ContractError::InvalidOrder(_)=>(StatusCode::BAD_REQUEST,"rejected"),
                crate::broker_contract::ContractError::Rejected(_)=>(StatusCode::UNPROCESSABLE_ENTITY,"rejected"),
                _=>(StatusCode::BAD_GATEWAY,"unknown"),
            };
            let _=operations.update_one(doc!{"_id":&inserted},doc!{"$set":{"status":label,"error":error.to_string(),"updated_at_ms":chrono::Utc::now().timestamp_millis()}},None).await;
            (status,Json(serde_json::json!({"error":error.to_string(),"outcome":if label=="unknown" {"unknown_reconcile_before_retry"} else {label}}))).into_response()
        }
    }
}

pub(crate) async fn close_live_position(
    State(state): State<AppState>,
    headers: HeaderMap,
    axum::extract::Path(position_id): axum::extract::Path<String>,
    Json(request): Json<ClosePositionRequest>,
) -> Response {
    let owner_uid = match handlers::authenticated_owner_uid(&state, &headers).await {
        Ok(uid) => uid,
        Err(status) => return (status, Json(serde_json::json!({"error":"valid signed-in user is required"}))).into_response(),
    };
    let broker_id = request.broker_id.trim().to_ascii_lowercase();
    let account_id = request.account_id.trim();
    let position_id = position_id.trim();
    let idempotency_key = headers.get("idempotency-key")
        .and_then(|value| value.to_str().ok()).unwrap_or("").trim();
    if broker_id.is_empty() || account_id.is_empty() || position_id.is_empty()
        || position_id.len() > 128 || idempotency_key.len() < 12 || idempotency_key.len() > 128
        || !idempotency_key.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-' | b'~'))
    {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({
            "error":"broker_id, account_id, position_id and a valid Idempotency-Key header are required"
        }))).into_response();
    }
    let volume = match request.volume.as_deref() {
        None => None,
        Some(value) => match value.parse::<Decimal>() {
            Ok(quantity) if quantity > Decimal::ZERO => Some(quantity),
            _ => return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"close volume must be a positive decimal string"}))).into_response(),
        }
    };
    close_live_position_for_owner(
        state,
        owner_uid,
        broker_id,
        account_id.to_owned(),
        position_id.to_owned(),
        None,
        idempotency_key.to_owned(),
        volume,
    ).await
}

pub(crate) async fn close_live_position_for_owner(
    state: AppState,
    owner_uid: String,
    broker_id: String,
    account_id: String,
    position_id: String,
    expected_instrument_id: Option<String>,
    idempotency_key: String,
    volume: Option<Decimal>,
) -> Response {
    if broker_id.trim().is_empty()
        || account_id.trim().is_empty()
        || position_id.trim().is_empty()
        || position_id.len() > 128
        || idempotency_key.len() < 12
        || idempotency_key.len() > 128
        || !idempotency_key.bytes().all(|byte|
            byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-' | b'~'))
        || volume.is_some_and(|quantity| quantity <= Decimal::ZERO)
    {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({
            "error":"invalid owner-scoped position close identity, idempotency key or volume"
        }))).into_response();
    }
    // Closing reduces exposure and must remain available when new trading is
    // disabled; account ownership and active status are still mandatory.
    let _account = match state.broker_accounts.find_one(doc! {
        "owner_uid": &owner_uid, "broker_id": &broker_id, "account_id": &account_id,
        "account_type": "live", "status": "active", "account_verified": true
    }, None).await {
        Ok(Some(account)) => account,
        Ok(None) => return (StatusCode::FORBIDDEN, Json(serde_json::json!({"error":"selected live broker account is not mapped and enabled for this user"}))).into_response(),
        Err(error) => {
            tracing::error!(error=%error, owner_uid=%owner_uid, "position close account lookup failed");
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"broker account could not be verified"}))).into_response();
        }
    };
    let credentials_authorized = broker_account_authorized(&state, &owner_uid, &broker_id, &account_id).await;
    if !credentials_authorized {
        return (StatusCode::FORBIDDEN, Json(serde_json::json!({"error":"selected broker account has no active credential connection for this user"}))).into_response();
    }
    let operations = state.database.collection::<Document>("broker_position_operations");
    let index = IndexModel::builder()
        .keys(doc! { "owner_uid": 1, "idempotency_key": 1 })
        .options(IndexOptions::builder().unique(true).name("uq_position_operation_owner_key".to_string()).build())
        .build();
    if let Err(error) = operations.create_index(index, None).await {
        tracing::error!(error=%error, "position operation idempotency index unavailable");
        return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"position operation ledger is unavailable"}))).into_response();
    }
    let volume_key = volume.map(|value| value.normalize().to_string()).unwrap_or_else(|| "all".into());
    let fingerprint = match expected_instrument_id.as_deref() {
        Some(instrument) => format!("{broker_id}|{account_id}|{position_id}|{instrument}|{volume_key}"),
        None => format!("{broker_id}|{account_id}|{position_id}|{volume_key}"),
    };
    if let Ok(Some(existing)) = operations.find_one(doc! {"owner_uid":&owner_uid,"idempotency_key":&idempotency_key}, None).await {
        if existing.get_str("fingerprint").ok() != Some(fingerprint.as_str()) {
            return (StatusCode::CONFLICT, Json(serde_json::json!({"error":"idempotency key was already used for a different position operation"}))).into_response();
        }
        if let Ok(receipt) = existing.get_document("receipt") {
            return (StatusCode::OK, Json(serde_json::to_value(receipt).unwrap_or(serde_json::Value::Null))).into_response();
        }
        return (StatusCode::CONFLICT, Json(serde_json::json!({
            "error":"position close has an unresolved outcome; reconcile broker position/history before retrying",
            "operation_id":existing.get_object_id("_id").ok().map(|id|id.to_hex())
        }))).into_response();
    }
    let now_ms = chrono::Utc::now().timestamp_millis();
    let reservation = doc! {
        "owner_uid": &owner_uid, "idempotency_key": &idempotency_key,
        "broker_id": &broker_id, "account_id": &account_id, "position_id": &position_id,
        "operation": "position_close", "volume": &volume_key, "fingerprint": &fingerprint,
        "status": "dispatching", "created_at_ms": now_ms, "updated_at_ms": now_ms
    };
    let inserted = match operations.insert_one(reservation, None).await {
        Ok(result) => result.inserted_id,
        Err(error) => {
            if let Ok(Some(existing)) = operations.find_one(doc! {"owner_uid":&owner_uid,"idempotency_key":&idempotency_key}, None).await {
                if existing.get_str("fingerprint").ok() == Some(fingerprint.as_str()) {
                    return (StatusCode::CONFLICT, Json(serde_json::json!({"error":"matching close operation is already being processed; do not resubmit"}))).into_response();
                }
                return (StatusCode::CONFLICT, Json(serde_json::json!({"error":"idempotency key conflicts with an existing operation"}))).into_response();
            }
            tracing::error!(error=%error, "position close reservation failed before broker dispatch");
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"position close could not be durably reserved; no broker request was sent"}))).into_response();
        }
    };
    let adapter = match state.broker_registry.resolve(&broker_id) {
        Ok(adapter) => adapter,
        Err(error) => {
            let _ = operations.update_one(doc! {"_id":&inserted}, doc! {"$set":{"status":"unsupported","error":error.to_string(),"updated_at_ms":chrono::Utc::now().timestamp_millis()}}, None).await;
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":error.to_string(),"dispatch_started":false}))).into_response();
        }
    };
    // Capture the exact pre-close inventory and account currency before the
    // broker mutation. Without these durable inputs, realized P&L cannot be
    // reconstructed safely after a restart or partial execution.
    let pre_close_positions = match adapter.open_positions(&owner_uid, &account_id).await {
        Ok(positions) => positions,
        Err(error) => {
            let _ = operations.update_one(doc! {"_id":&inserted}, doc! {"$set":{
                "status":"accounting_snapshot_unavailable",
                "error":format!("pre-close position inventory unavailable; no close request sent: {error}"),
                "updated_at_ms":chrono::Utc::now().timestamp_millis()
            }}, None).await;
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                "error":"authoritative pre-close position inventory is required before settlement-safe close; no broker request was sent",
                "dispatch_started":false
            }))).into_response();
        }
    };
    let Some(pre_close_position) = pre_close_positions.into_iter().find(|position| {
        position.position_id == position_id
            && expected_instrument_id.as_deref()
                .is_none_or(|expected| position.instrument_id.eq_ignore_ascii_case(expected))
    }) else {
        let _ = operations.update_one(doc! {"_id":&inserted}, doc! {"$set":{
            "status":"rejected","error":"requested position is not present in the broker's authoritative open-position inventory",
            "updated_at_ms":chrono::Utc::now().timestamp_millis()
        }}, None).await;
        return (StatusCode::NOT_FOUND, Json(serde_json::json!({
            "error":"position is not open at the broker; no close request was sent",
            "dispatch_started":false
        }))).into_response();
    };
    let pre_close_checked_at_ms = chrono::Utc::now().timestamp_millis();
    if pre_close_position.validate(&broker_id, &account_id).is_err()
        || pre_close_position.observed_at_ms > pre_close_checked_at_ms
        || pre_close_checked_at_ms.saturating_sub(pre_close_position.observed_at_ms) > 5_000
        || volume.is_some_and(|requested| requested > pre_close_position.quantity)
    {
        let _ = operations.update_one(doc! {"_id":&inserted}, doc! {"$set":{
            "status":"rejected","error":"pre-close position identity, freshness or requested close quantity is invalid",
            "updated_at_ms":chrono::Utc::now().timestamp_millis()
        }}, None).await;
        return (StatusCode::CONFLICT, Json(serde_json::json!({
            "error":"fresh broker position snapshot does not support this close request; no broker request was sent",
            "dispatch_started":false
        }))).into_response();
    }
    let timing_associations = state.database.collection::<Document>("live_position_timing_associations");
    let mut timing_association = match timing_associations.find_one(doc! {
        "owner_uid": &owner_uid,
        "broker_id": broker_id.to_ascii_lowercase(),
        "account_id": &account_id,
        "provider_position_id": &position_id,
        "instrument_id": &pre_close_position.instrument_id,
    }, None).await {
        Ok(value) => value,
        Err(error) => {
            // The provider position identity is already verified from the
            // authenticated account inventory. A timing association outage
            // must not prevent a reduce-only manual/hard-risk close.
            tracing::warn!(error=%error, owner_uid=%owner_uid, broker_id=%broker_id,
                account_id=%account_id, position_id=%position_id,
                "opening timing association unavailable; continuing exact provider-position close without optional timing metadata");
            None
        }
    };
    if timing_association.as_ref().is_some_and(|association|
        association.get_str("instrument_id").ok() != Some(pre_close_position.instrument_id.as_str())
            || association.get_str("owner_uid").ok() != Some(owner_uid.as_str())
            || !association.get_str("broker_id").unwrap_or_default().eq_ignore_ascii_case(&broker_id)
            || association.get_str("account_id").ok() != Some(account_id.as_str())
            || association.get_str("provider_position_id").ok() != Some(position_id.as_str())
    ) {
        tracing::error!(owner_uid=%owner_uid, broker_id=%broker_id, account_id=%account_id,
            position_id=%position_id,
            "opening timing association identity mismatch; ignoring association metadata while preserving provider-verified close");
        timing_association = None;
    }
    let association_field = |name: &str| timing_association.as_ref()
        .and_then(|association| association.get(name)).cloned()
        .unwrap_or(mongodb::bson::Bson::Null);
    let account_snapshot = match adapter.account_snapshot(&owner_uid, &account_id).await {
        Ok(snapshot) => snapshot,
        Err(error) => {
            let _ = operations.update_one(doc! {"_id":&inserted}, doc! {"$set":{
                "status":"accounting_snapshot_unavailable",
                "error":format!("account currency unavailable before close; no close request sent: {error}"),
                "updated_at_ms":chrono::Utc::now().timestamp_millis()
            }}, None).await;
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                "error":"broker account currency snapshot is required before close settlement; no broker request was sent",
                "dispatch_started":false
            }))).into_response();
        }
    };
    let account_snapshot_checked_at_ms = chrono::Utc::now().timestamp_millis();
    if !account_snapshot.broker_id.eq_ignore_ascii_case(&broker_id)
        || account_snapshot.account_id != account_id
        || account_snapshot.account_currency.trim().is_empty()
        || account_snapshot.observed_at_ms <= 0
        || account_snapshot_checked_at_ms.saturating_sub(account_snapshot.observed_at_ms) > 5_000
        || account_snapshot.observed_at_ms > account_snapshot_checked_at_ms
    {
        let _ = operations.update_one(doc! {"_id":&inserted}, doc! {"$set":{
            "status":"accounting_snapshot_unavailable","error":"account currency snapshot identity or freshness validation failed",
            "updated_at_ms":chrono::Utc::now().timestamp_millis()
        }}, None).await;
        return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
            "error":"fresh authenticated account currency snapshot is required before close; no broker request was sent",
            "dispatch_started":false
        }))).into_response();
    }
    let instrument_spec = match adapter.instrument_spec(&owner_uid, &account_id, &pre_close_position.instrument_id).await {
        Ok(spec) => spec,
        Err(error) => {
            let _ = operations.update_one(doc! {"_id":&inserted}, doc! {"$set":{
                "status":"accounting_snapshot_unavailable",
                "error":format!("instrument contract specification unavailable before close; no close request sent: {error}"),
                "updated_at_ms":chrono::Utc::now().timestamp_millis()
            }}, None).await;
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                "error":"verified instrument contract multiplier is required before close settlement; no broker request was sent",
                "dispatch_started":false
            }))).into_response();
        }
    };
    if instrument_spec.validate().is_err()
        || !instrument_spec.broker_id.eq_ignore_ascii_case(&broker_id)
        || instrument_spec.instrument_id != pre_close_position.instrument_id
        || instrument_spec.contract_multiplier <= Decimal::ZERO
    {
        let _ = operations.update_one(doc! {"_id":&inserted}, doc! {"$set":{
            "status":"accounting_snapshot_unavailable","error":"instrument contract specification identity or multiplier is invalid",
            "updated_at_ms":chrono::Utc::now().timestamp_millis()
        }}, None).await;
        return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
            "error":"verified instrument contract specification is required before close; no broker request was sent",
            "dispatch_started":false
        }))).into_response();
    }
    let instrument_spec_doc = match mongodb::bson::to_document(&instrument_spec) {
        Ok(document) => document,
        Err(error) => {
            let _ = operations.update_one(doc! {"_id":&inserted}, doc! {"$set":{
                "status":"accounting_snapshot_unavailable","error":format!("instrument specification serialization failed: {error}"),
                "updated_at_ms":chrono::Utc::now().timestamp_millis()
            }}, None).await;
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                "error":"instrument contract specification could not be persisted; no broker request was sent",
                "dispatch_started":false
            }))).into_response();
        }
    };
    let position_snapshot_doc = match mongodb::bson::to_document(&pre_close_position) {
        Ok(document) => document,
        Err(error) => {
            tracing::error!(error=%error,"pre-close position snapshot serialization failed");
            let _ = operations.update_one(doc! {"_id":&inserted}, doc! {"$set":{
                "status":"accounting_snapshot_unavailable","error":"pre-close position snapshot serialization failed",
                "updated_at_ms":chrono::Utc::now().timestamp_millis()
            }}, None).await;
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                "error":"pre-close position snapshot could not be serialized; no broker request was sent",
                "dispatch_started":false
            }))).into_response();
        }
    };
    if let Err(error) = operations.update_one(
        doc! {"_id":&inserted,"status":"dispatching"},
        doc! {"$set":{
            "pre_close_position":position_snapshot_doc,
            "instrument_spec":instrument_spec_doc,
            "account_currency":account_snapshot.account_currency.to_ascii_uppercase(),
            "account_snapshot_observed_at_ms":account_snapshot.observed_at_ms,
            "accounting_status":"awaiting_execution_reports",
            "instrument_id": &pre_close_position.instrument_id,
            "opening_account_mechanics_decision_id": association_field("account_mechanics_decision_id"),
            "opening_account_risk_plan_id": association_field("account_risk_plan_id"),
            "opening_schema_fingerprint": association_field("schema_fingerprint"),
            "opening_edge_id": association_field("opening_edge_id"),
            "opening_pattern_key": association_field("opening_pattern_key"),
            "opening_model_version": association_field("opening_model_version"),
            "opening_edge_generation": association_field("edge_generation"),
            "opening_session_generation": association_field("session_generation"),
            "opening_worker_fencing_generation": association_field("worker_fencing_generation"),
            "association_fencing_generation": association_field("association_fencing_generation"),
            "updated_at_ms":chrono::Utc::now().timestamp_millis()
        }},
        None,
    ).await {
        tracing::error!(error=%error,"pre-close settlement inputs could not be persisted");
        let _ = operations.update_one(doc! {"_id":&inserted}, doc! {"$set":{
            "status":"accounting_snapshot_unavailable","error":"pre-close settlement inputs could not be persisted",
            "updated_at_ms":chrono::Utc::now().timestamp_millis()
        }}, None).await;
        return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
            "error":"pre-close settlement inputs could not be persisted; no broker request was sent",
            "dispatch_started":false
        }))).into_response();
    }
    let result = adapter.close_position(&owner_uid, &account_id, &position_id, volume, &idempotency_key).await;
    match result {
        Ok(receipt) => {
            if !receipt.broker_id.eq_ignore_ascii_case(&broker_id) || receipt.account_id != account_id
                || receipt.client_order_id != idempotency_key || receipt.broker_order_id.trim().is_empty()
            {
                let _ = operations.update_one(doc! {"_id":&inserted}, doc! {"$set":{"status":"unknown","error":"broker receipt identity mismatch","updated_at_ms":chrono::Utc::now().timestamp_millis()}}, None).await;
                return (StatusCode::BAD_GATEWAY, Json(serde_json::json!({"error":"broker close acknowledgement did not match the requested operation; reconcile before retry"}))).into_response();
            }
            let receipt_doc = match mongodb::bson::to_document(&receipt) {
                Ok(value) => value,
                Err(_) => return (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({"error":"broker acknowledged close but receipt serialization failed; reconcile before retry"}))).into_response(),
            };
            if let Err(error) = operations.update_one(doc! {"_id":&inserted}, doc! {"$set":{
                "status":"accepted","receipt":receipt_doc,"updated_at_ms":chrono::Utc::now().timestamp_millis()
            }}, None).await {
                tracing::error!(error=%error, "broker accepted position close but receipt persistence failed");
                return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"broker accepted close but durable acknowledgement failed; reconcile before retry"}))).into_response();
            }
            (StatusCode::OK, Json(serde_json::to_value(receipt).unwrap_or(serde_json::Value::Null))).into_response()
        }
        Err(error) => {
            // A provider error alone never authorizes a retry. One reduce-only
            // retry is permitted only when complete client-ID history returns
            // an explicit terminal rejection, complete execution history is
            // empty, and fresh exact-position inventory is unchanged.
            if matches!(&error, crate::broker_contract::ContractError::Rejected(_)) {
                let proof_time_ms = chrono::Utc::now().timestamp_millis();
                let proof = async {
                    let original = crate::broker_contract::lookup_order_by_client_order_id(
                        adapter.as_ref(), &owner_uid, &account_id, &idempotency_key,
                    ).await.map_err(|error| format!("complete original close order history unavailable: {error}"))?
                        .ok_or_else(|| "original close order history did not return a terminal rejection".to_owned())?;
                    if !original.broker_id.eq_ignore_ascii_case(&broker_id)
                        || original.account_id != account_id
                        || original.client_order_id != idempotency_key
                        || original.broker_order_id.trim().is_empty()
                        || original.normalized_state() != crate::broker_contract::BrokerOrderState::Rejected
                    {
                        return Err("original close is not authoritatively rejected for this exact account and client order".to_owned());
                    }
                    let reports = adapter.execution_reports(
                        &owner_uid, &account_id, &original.broker_order_id,
                        pre_close_position.observed_at_ms, proof_time_ms,
                    ).await.map_err(|error| format!("complete original close execution history unavailable: {error}"))?;
                    if !reports.is_empty() {
                        return Err("original close has execution reports; replacement close is prohibited".into());
                    }
                    let inventory = adapter.open_positions(&owner_uid, &account_id).await
                        .map_err(|error| format!("fresh position inventory unavailable for safe retry: {error}"))?;
                    let exact = inventory.into_iter().find(|position| position.position_id == position_id
                        && position.instrument_id == pre_close_position.instrument_id);
                    let exact = exact.ok_or_else(|| "exact provider position is no longer open; replacement close is prohibited".to_owned())?;
                    if exact.validate(&broker_id, &account_id).is_err()
                        || exact.observed_at_ms <= 0 || exact.observed_at_ms > proof_time_ms
                        || proof_time_ms.saturating_sub(exact.observed_at_ms) > 5_000
                        || exact.quantity != pre_close_position.quantity
                        || exact.side != pre_close_position.side
                    {
                        return Err("fresh provider inventory does not prove the exact original position quantity remains open".into());
                    }
                    Ok((original, exact, proof_time_ms))
                }.await;
                match proof {
                    Ok((original, exact_position, proven_at_ms)) => {
                        let digest = Sha256::digest(format!(
                            "qoin-safe-exit-retry:v1:{owner_uid}:{broker_id}:{account_id}:{position_id}:{idempotency_key}"
                        ).as_bytes());
                        let retry_key = format!("QEXIT{}", hex::encode(&digest[..16]));
                        let retry_fingerprint = format!("{fingerprint}|retry:1");
                        let retry_position_snapshot = match mongodb::bson::to_document(&exact_position) {
                            Ok(document) => document,
                            Err(error) => {
                                tracing::error!(%error, "safe exit retry position snapshot serialization failed");
                                return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                                    "error":"safe exit retry could not persist its exact position snapshot; no retry request was sent"
                                }))).into_response();
                            }
                        };
                        let retry_instrument_spec = match mongodb::bson::to_document(&instrument_spec) {
                            Ok(document) => document,
                            Err(error) => {
                                tracing::error!(%error, "safe exit retry instrument specification serialization failed");
                                return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                                    "error":"safe exit retry could not persist its instrument specification; no retry request was sent"
                                }))).into_response();
                            }
                        };
                        let retry_record = doc! {
                            "_id": format!("{}|{}", owner_uid, retry_key),
                            "owner_uid": &owner_uid,
                            "idempotency_key": &retry_key,
                            "broker_id": &broker_id,
                            "account_id": &account_id,
                            "position_id": &position_id,
                            "instrument_id": &pre_close_position.instrument_id,
                            "pre_close_position": retry_position_snapshot,
                            "instrument_spec": retry_instrument_spec,
                            "account_currency": account_snapshot.account_currency.to_ascii_uppercase(),
                            "account_snapshot_observed_at_ms": account_snapshot.observed_at_ms,
                            "accounting_status": "awaiting_execution_reports",
                            "operation": "position_close",
                            "volume": &volume_key,
                            "fingerprint": &retry_fingerprint,
                            "status": "dispatching",
                            "retry_of_idempotency_key": &idempotency_key,
                            "retry_attempt": 1_i64,
                            "retry_authorized_at_ms": proven_at_ms,
                            "retry_proof": {
                                "original_broker_order_id": &original.broker_order_id,
                                "original_order_status": &original.status,
                                "execution_count": 0_i64,
                                "position_observed_at_ms": exact_position.observed_at_ms,
                                "position_quantity": exact_position.quantity.to_string(),
                                "position_side": format!("{:?}", exact_position.side),
                            },
                            "created_at_ms": proven_at_ms,
                            "updated_at_ms": proven_at_ms,
                        };
                        match operations.insert_one(retry_record, None).await {
                            Ok(_) => {
                                let _ = operations.update_one(
                                    doc! {"_id":&inserted,"owner_uid":&owner_uid,"idempotency_key":&idempotency_key},
                                    doc! {"$set":{
                                        "status":"retry_authorized",
                                        "retry_idempotency_key":&retry_key,
                                        "retry_authorized_at_ms":proven_at_ms,
                                        "retry_original_broker_order_id":&original.broker_order_id,
                                        "retry_execution_count":0_i64,
                                        "retry_position_observed_at_ms":exact_position.observed_at_ms,
                                        "updated_at_ms":proven_at_ms,
                                    }},
                                    None,
                                ).await;
                                match adapter.close_position(&owner_uid,&account_id,&position_id,volume,&retry_key).await {
                                    Ok(retry_receipt) if retry_receipt.broker_id.eq_ignore_ascii_case(&broker_id)
                                        && retry_receipt.account_id == account_id
                                        && retry_receipt.client_order_id == retry_key
                                        && !retry_receipt.broker_order_id.trim().is_empty() => {
                                        let receipt_doc = match mongodb::bson::to_document(&retry_receipt) {
                                            Ok(document) => document,
                                            Err(serialize_error) => {
                                                let _ = operations.update_one(
                                                    doc! {"owner_uid":&owner_uid,"idempotency_key":&retry_key},
                                                    doc! {"$set":{"status":"unknown","error":serialize_error.to_string(),"updated_at_ms":chrono::Utc::now().timestamp_millis()}},
                                                    None,
                                                ).await;
                                                return (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({
                                                    "error":"retry was acknowledged but its receipt could not be serialized; reconcile before any further close",
                                                    "retry_idempotency_key":retry_key
                                                }))).into_response();
                                            }
                                        };
                                        let _ = operations.update_one(
                                            doc! {"owner_uid":&owner_uid,"idempotency_key":&retry_key},
                                            doc! {"$set":{"status":"accepted","receipt":receipt_doc.clone(),"updated_at_ms":chrono::Utc::now().timestamp_millis()}},
                                            None,
                                        ).await;
                                        let _ = operations.update_one(
                                            doc! {"_id":&inserted},
                                            doc! {"$set":{"status":"retry_submitted","retry_receipt":receipt_doc.clone(),"updated_at_ms":chrono::Utc::now().timestamp_millis()}},
                                            None,
                                        ).await;
                                        return (StatusCode::OK, Json(serde_json::json!({
                                            "receipt":retry_receipt,
                                            "retry":true,
                                            "retry_idempotency_key":retry_key,
                                            "original_order_proven_rejected":true,
                                            "original_execution_count":0,
                                            "position_quantity_reconfirmed":exact_position.quantity.to_string()
                                        }))).into_response();
                                    }
                                    Ok(_) => {
                                        let _ = operations.update_one(doc! {"owner_uid":&owner_uid,"idempotency_key":&retry_key},
                                            doc! {"$set":{"status":"unknown","error":"retry receipt identity mismatch","updated_at_ms":chrono::Utc::now().timestamp_millis()}},None).await;
                                        return (StatusCode::BAD_GATEWAY,Json(serde_json::json!({"error":"retry outcome is ambiguous; reconcile before any further close","retry_idempotency_key":retry_key}))).into_response();
                                    }
                                    Err(retry_error) => {
                                        let label = if matches!(&retry_error, crate::broker_contract::ContractError::Rejected(_)) {"rejected"} else {"unknown"};
                                        let _ = operations.update_one(doc! {"owner_uid":&owner_uid,"idempotency_key":&retry_key},
                                            doc! {"$set":{"status":label,"error":retry_error.to_string(),"updated_at_ms":chrono::Utc::now().timestamp_millis()}},None).await;
                                        return (StatusCode::BAD_GATEWAY,Json(serde_json::json!({"error":retry_error.to_string(),"retry_idempotency_key":retry_key,"outcome":"reconcile_before_any_further_retry"}))).into_response();
                                    }
                                }
                            }
                            Err(insert_error) => {
                                let _ = operations.update_one(doc! {"_id":&inserted},
                                    doc! {"$set":{"status":"unknown","retry_reservation_error":insert_error.to_string(),"updated_at_ms":chrono::Utc::now().timestamp_millis()}},None).await;
                                return (StatusCode::CONFLICT,Json(serde_json::json!({"error":"safe retry identity could not be durably reserved; no retry request was sent"}))).into_response();
                            }
                        }
                    }
                    Err(proof_error) => {
                        let _ = operations.update_one(doc! {"_id":&inserted},
                            doc! {"$set":{"status":"reconciliation_required","retry_denied_reason":&proof_error,"updated_at_ms":chrono::Utc::now().timestamp_millis()}},None).await;
                    }
                }
            }
            let (status, state_label) = match &error {
                crate::broker_contract::ContractError::Unsupported(_) => (StatusCode::NOT_IMPLEMENTED, "unsupported"),
                crate::broker_contract::ContractError::InvalidAccount(_) | crate::broker_contract::ContractError::InvalidOrder(_) => (StatusCode::BAD_REQUEST, "rejected"),
                crate::broker_contract::ContractError::Rejected(_) => (StatusCode::UNPROCESSABLE_ENTITY, "rejected"),
                _ => (StatusCode::BAD_GATEWAY, "unknown"),
            };
            let _ = operations.update_one(doc! {"_id":&inserted,"status":{"$nin":["retry_submitted","reconciliation_required"]}}, doc! {"$set":{
                "status":state_label,"error":error.to_string(),"updated_at_ms":chrono::Utc::now().timestamp_millis()
            }}, None).await;
            (status, Json(serde_json::json!({
                "error":error.to_string(),
                "outcome":if state_label == "unknown" {"unknown_reconcile_before_retry"} else {state_label}
            }))).into_response()
        }
    }
}



#[derive(Debug, serde::Deserialize)]
pub struct CancelOrderRequest {
    pub broker_id: String,
    pub account_id: String,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModifyOrderRequest {
    pub broker_id: String,
    pub account_id: String,
    pub price: Option<rust_decimal::Decimal>,
    pub stop_loss: Option<rust_decimal::Decimal>,
    pub take_profit: Option<rust_decimal::Decimal>,
}

pub(crate) async fn modify_live_order(
    State(state): State<AppState>,
    headers: HeaderMap,
    axum::extract::Path(broker_order_id): axum::extract::Path<String>,
    Json(request): Json<ModifyOrderRequest>,
) -> Response {
    let owner_uid = match handlers::authenticated_owner_uid(&state, &headers).await {
        Ok(uid) => uid,
        Err(status) => return (status, Json(serde_json::json!({"error":"valid signed-in user is required"}))).into_response(),
    };
    let broker_id=request.broker_id.trim().to_ascii_lowercase();
    let account_id=request.account_id.trim();
    let broker_order_id=broker_order_id.trim();
    let key=headers.get("idempotency-key").and_then(|v|v.to_str().ok()).unwrap_or("").trim();
    if broker_id.is_empty()||account_id.is_empty()||broker_order_id.is_empty()
        || key.len()<12||key.len()>128
        || !key.bytes().all(|b|b.is_ascii_alphanumeric()||matches!(b,b'.'|b'_'|b'-'|b'~'))
        || request.price.is_none()&&request.stop_loss.is_none()&&request.take_profit.is_none()
        || request.price.is_some_and(|v|v<=rust_decimal::Decimal::ZERO)
        || request.stop_loss.is_some_and(|v|v<=rust_decimal::Decimal::ZERO)
        || request.take_profit.is_some_and(|v|v<=rust_decimal::Decimal::ZERO)
    {
        return (StatusCode::BAD_REQUEST,Json(serde_json::json!({"error":"valid broker account, order, idempotency key and at least one positive entry/protection price are required"}))).into_response();
    }
    match state.broker_accounts.find_one(doc!{"owner_uid":&owner_uid,"broker_id":&broker_id,"account_id":account_id,"account_type":"live","status":"active","account_verified":true},None).await {
        Ok(Some(_))=>{},
        Ok(None)=>return (StatusCode::FORBIDDEN,Json(serde_json::json!({"error":"selected live broker account is not mapped and enabled for this user"}))).into_response(),
        Err(error)=>{tracing::error!(error=%error,"live order modification account lookup failed");return (StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"broker account could not be verified"}))).into_response();}
    }
    let authorized = broker_account_authorized(&state, &owner_uid, &broker_id, account_id).await;
    if !authorized { return (StatusCode::FORBIDDEN,Json(serde_json::json!({"error":"selected broker account has no active credential connection for this user"}))).into_response(); }
    let operations=state.database.collection::<Document>("broker_order_operations");
    let index=IndexModel::builder().keys(doc!{"owner_uid":1,"idempotency_key":1})
        .options(IndexOptions::builder().unique(true).name("uq_broker_order_operation_owner_key".to_string()).build()).build();
    if let Err(error)=operations.create_index(index,None).await {
        tracing::error!(error=%error,"broker order operation index unavailable");
        return (StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"broker order operation ledger unavailable"}))).into_response();
    }
    // Preserve the pre-entry-price fingerprint for protective-only replays
    // so in-flight operations created by the previous API version remain idempotent.
    let fingerprint=if request.price.is_none() {
        format!("{broker_id}|{account_id}|modify|{broker_order_id}|{}|{}",
            request.stop_loss.map(|v|v.normalize().to_string()).unwrap_or_default(),
            request.take_profit.map(|v|v.normalize().to_string()).unwrap_or_default())
    } else {
        format!("{broker_id}|{account_id}|modify|{broker_order_id}|{}|{}|{}",
            request.price.map(|v|v.normalize().to_string()).unwrap_or_default(),
            request.stop_loss.map(|v|v.normalize().to_string()).unwrap_or_default(),
            request.take_profit.map(|v|v.normalize().to_string()).unwrap_or_default())
    };
    if let Ok(Some(existing))=operations.find_one(doc!{"owner_uid":&owner_uid,"idempotency_key":key},None).await {
        if existing.get_str("fingerprint").ok()!=Some(fingerprint.as_str()) {
            return (StatusCode::CONFLICT,Json(serde_json::json!({"error":"idempotency key conflicts with another order operation"}))).into_response();
        }
        if let Ok(receipt)=existing.get_document("receipt") { return (StatusCode::OK,Json(serde_json::to_value(receipt).unwrap_or(serde_json::Value::Null))).into_response(); }
        return (StatusCode::CONFLICT,Json(serde_json::json!({"error":"modification outcome unresolved; reconcile broker order before retry"}))).into_response();
    }
    let now=chrono::Utc::now().timestamp_millis();
    let inserted=match operations.insert_one(doc!{"owner_uid":&owner_uid,"idempotency_key":key,"fingerprint":&fingerprint,
        "broker_id":&broker_id,"account_id":account_id,"broker_order_id":broker_order_id,
        "operation":"modify_order","requested_price":request.price.map(|v|v.normalize().to_string()),
        "requested_stop_loss":request.stop_loss.map(|v|v.normalize().to_string()),
        "requested_take_profit":request.take_profit.map(|v|v.normalize().to_string()),
        "status":"dispatching","created_at_ms":now,"updated_at_ms":now},None).await {
        Ok(value)=>value.inserted_id,
        Err(error)=>{tracing::error!(error=%error,"broker order modification reservation failed");return (StatusCode::CONFLICT,Json(serde_json::json!({"error":"modification reservation already exists or could not be created; do not resubmit"}))).into_response();}
    };
    let adapter=match state.broker_registry.resolve(&broker_id) {
        Ok(value)=>value,
        Err(error)=>{let _=operations.update_one(doc!{"_id":&inserted},doc!{"$set":{"status":"unsupported","error":error.to_string()}},None).await;return (StatusCode::NOT_IMPLEMENTED,Json(serde_json::json!({"error":error.to_string()}))).into_response();}
    };
    match adapter.modify_order(&owner_uid,account_id,broker_order_id,request.price,request.stop_loss,request.take_profit,key).await {
        Ok(receipt)=>{
            if !receipt.broker_id.eq_ignore_ascii_case(&broker_id)||receipt.account_id!=account_id||receipt.broker_order_id!=broker_order_id {
                let _=operations.update_one(doc!{"_id":&inserted},doc!{"$set":{"status":"unknown","error":"modification receipt identity mismatch"}},None).await;
                return (StatusCode::BAD_GATEWAY,Json(serde_json::json!({"error":"broker modification acknowledgement identity mismatch; reconcile before retry"}))).into_response();
            }
            let receipt_doc=match mongodb::bson::to_document(&receipt) {Ok(v)=>v,Err(_)=>return (StatusCode::INTERNAL_SERVER_ERROR,Json(serde_json::json!({"error":"broker acknowledged modification but receipt serialization failed"}))).into_response()};
            if let Err(error)=operations.update_one(doc!{"_id":&inserted},doc!{"$set":{"status":"accepted","receipt":receipt_doc,"updated_at_ms":chrono::Utc::now().timestamp_millis()}},None).await {
                tracing::error!(error=%error,"broker modification accepted but receipt persistence failed");
                return (StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"broker modification accepted but receipt persistence failed; reconcile before retry"}))).into_response();
            }
            (StatusCode::OK,Json(serde_json::to_value(receipt).unwrap_or(serde_json::Value::Null))).into_response()
        },
        Err(error)=>{
            let (status,label)=match &error {
                crate::broker_contract::ContractError::Unsupported(_)=>(StatusCode::NOT_IMPLEMENTED,"unsupported"),
                crate::broker_contract::ContractError::InvalidAccount(_)|crate::broker_contract::ContractError::InvalidOrder(_)=>(StatusCode::BAD_REQUEST,"rejected"),
                crate::broker_contract::ContractError::Rejected(_)=>(StatusCode::UNPROCESSABLE_ENTITY,"rejected"),
                _=>(StatusCode::BAD_GATEWAY,"unknown"),
            };
            let _=operations.update_one(doc!{"_id":&inserted},doc!{"$set":{"status":label,"error":error.to_string(),"updated_at_ms":chrono::Utc::now().timestamp_millis()}},None).await;
            (status,Json(serde_json::json!({"error":error.to_string(),"outcome":if label=="unknown" {"unknown_reconcile_before_retry"} else {label}}))).into_response()
        }
    }
}

pub(crate) async fn cancel_live_order(
    State(state): State<AppState>,
    headers: HeaderMap,
    axum::extract::Path(broker_order_id): axum::extract::Path<String>,
    Json(request): Json<CancelOrderRequest>,
) -> Response {
    let owner_uid = match handlers::authenticated_owner_uid(&state, &headers).await {
        Ok(uid) => uid,
        Err(status) => return (status, Json(serde_json::json!({"error":"valid signed-in user is required"}))).into_response(),
    };
    let broker_id = request.broker_id.trim().to_ascii_lowercase();
    let account_id = request.account_id.trim();
    let broker_order_id = broker_order_id.trim();
    let idempotency_key = headers.get("idempotency-key")
        .and_then(|value| value.to_str().ok()).unwrap_or("").trim();
    if broker_id.is_empty() || account_id.is_empty() || broker_order_id.is_empty()
        || broker_order_id.len() > 128 || idempotency_key.len() < 12 || idempotency_key.len() > 128
        || !idempotency_key.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-' | b'~'))
    {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"broker_id, account_id, broker order ID and valid Idempotency-Key are required"}))).into_response();
    }
    match state.broker_accounts.find_one(doc! {
        "owner_uid":&owner_uid,"broker_id":&broker_id,"account_id":account_id,
        "account_type":"live","status":"active","account_verified":true
    },None).await {
        Ok(Some(_)) => {},
        Ok(None) => return (StatusCode::FORBIDDEN, Json(serde_json::json!({"error":"selected live broker account is not mapped and enabled for this user"}))).into_response(),
        Err(error) => {
            tracing::error!(error=%error, owner_uid=%owner_uid, "live order cancel account lookup failed");
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"broker account could not be verified"}))).into_response();
        }
    }
    let authorized = broker_account_authorized(&state, &owner_uid, &broker_id, account_id).await;
    if !authorized {
        return (StatusCode::FORBIDDEN, Json(serde_json::json!({"error":"selected broker account has no active credential connection for this user"}))).into_response();
    }
    let operations = state.database.collection::<Document>("broker_order_operations");
    let index = IndexModel::builder()
        .keys(doc! {"owner_uid":1,"idempotency_key":1})
        .options(IndexOptions::builder().unique(true).name("uq_broker_order_operation_owner_key".to_string()).build())
        .build();
    if let Err(error) = operations.create_index(index,None).await {
        tracing::error!(error=%error,"broker order operation index unavailable");
        return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"broker order operation ledger unavailable"}))).into_response();
    }
    let fingerprint = format!("{broker_id}|{account_id}|cancel|{broker_order_id}");
    if let Ok(Some(existing)) = operations.find_one(doc! {"owner_uid":&owner_uid,"idempotency_key":idempotency_key},None).await {
        if existing.get_str("fingerprint").ok()!=Some(fingerprint.as_str()) {
            return (StatusCode::CONFLICT,Json(serde_json::json!({"error":"idempotency key conflicts with another order operation"}))).into_response();
        }
        if let Ok(receipt)=existing.get_document("receipt") {
            return (StatusCode::OK,Json(serde_json::to_value(receipt).unwrap_or(serde_json::Value::Null))).into_response();
        }
        return (StatusCode::CONFLICT,Json(serde_json::json!({"error":"cancel outcome is unresolved; reconcile broker order before retrying"}))).into_response();
    }
    let now_ms=chrono::Utc::now().timestamp_millis();
    let inserted=match operations.insert_one(doc!{
        "owner_uid":&owner_uid,"idempotency_key":idempotency_key,"fingerprint":&fingerprint,
        "broker_id":&broker_id,"account_id":account_id,"broker_order_id":broker_order_id,
        "operation":"cancel_order","status":"dispatching","created_at_ms":now_ms,"updated_at_ms":now_ms
    },None).await {
        Ok(result)=>result.inserted_id,
        Err(error)=>{
            tracing::error!(error=%error,"broker order cancel reservation failed");
            return (StatusCode::CONFLICT,Json(serde_json::json!({"error":"cancel reservation already exists or could not be created; do not resubmit"}))).into_response();
        }
    };
    let adapter=match state.broker_registry.resolve(&broker_id) {
        Ok(adapter)=>adapter,
        Err(error)=>{
            let _=operations.update_one(doc!{"_id":&inserted},doc!{"$set":{"status":"unsupported","error":error.to_string()}},None).await;
            return (StatusCode::NOT_IMPLEMENTED,Json(serde_json::json!({"error":error.to_string()}))).into_response();
        }
    };
    match adapter.cancel_order(&owner_uid,account_id,broker_order_id).await {
        Ok(receipt)=>{
            if !receipt.broker_id.eq_ignore_ascii_case(&broker_id)||receipt.account_id!=account_id||receipt.broker_order_id!=broker_order_id {
                let _=operations.update_one(doc!{"_id":&inserted},doc!{"$set":{"status":"unknown","error":"cancel receipt identity mismatch"}},None).await;
                return (StatusCode::BAD_GATEWAY,Json(serde_json::json!({"error":"broker cancel acknowledgement identity mismatch; reconcile before retry"}))).into_response();
            }
            let receipt_doc=match mongodb::bson::to_document(&receipt) {
                Ok(value)=>value,
                Err(_)=>return (StatusCode::INTERNAL_SERVER_ERROR,Json(serde_json::json!({"error":"broker acknowledged cancel but receipt serialization failed"}))).into_response()
            };
            if let Err(error)=operations.update_one(doc!{"_id":&inserted},doc!{"$set":{"status":"accepted","receipt":receipt_doc,"updated_at_ms":chrono::Utc::now().timestamp_millis()}},None).await {
                tracing::error!(error=%error,"broker cancel accepted but durable receipt update failed");
                return (StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"broker cancel accepted but receipt persistence failed; reconcile before retry"}))).into_response();
            }
            (StatusCode::OK,Json(serde_json::to_value(receipt).unwrap_or(serde_json::Value::Null))).into_response()
        }
        Err(error)=>{
            let (status,label)=match &error {
                crate::broker_contract::ContractError::Unsupported(_)=>(StatusCode::NOT_IMPLEMENTED,"unsupported"),
                crate::broker_contract::ContractError::InvalidAccount(_)|crate::broker_contract::ContractError::InvalidOrder(_)=>(StatusCode::BAD_REQUEST,"rejected"),
                crate::broker_contract::ContractError::Rejected(_)=>(StatusCode::UNPROCESSABLE_ENTITY,"rejected"),
                _=>(StatusCode::BAD_GATEWAY,"unknown"),
            };
            let _=operations.update_one(doc!{"_id":&inserted},doc!{"$set":{"status":label,"error":error.to_string(),"updated_at_ms":chrono::Utc::now().timestamp_millis()}},None).await;
            (status,Json(serde_json::json!({"error":error.to_string(),"outcome":if label=="unknown" {"unknown_reconcile_before_retry"} else {label}}))).into_response()
        }
    }
}


fn close_order_allows_partial_settlement(
    state: Option<crate::broker_contract::BrokerOrderState>,
    filled_quantity: Decimal,
) -> bool {
    filled_quantity > Decimal::ZERO && matches!(
        state,
        Some(crate::broker_contract::BrokerOrderState::Cancelled)
        | Some(crate::broker_contract::BrokerOrderState::Expired)
        | Some(crate::broker_contract::BrokerOrderState::Rejected)
    )
}

fn close_inventory_quantity_converged(
    pre_close_quantity: Decimal,
    filled_quantity: Decimal,
    current_quantity: Option<Decimal>,
) -> bool {
    let Some(expected_remaining) = pre_close_quantity.checked_sub(filled_quantity) else {
        return false;
    };
    if expected_remaining.is_zero() {
        current_quantity.is_none()
    } else {
        current_quantity == Some(expected_remaining)
    }
}

#[cfg(test)]
mod live_queue_fencing_tests {
    use super::{
        live_order_queue_completion_status, live_order_queue_expired_processing_status,
        live_order_queue_should_retry,
    };

    #[test]
    fn expired_processing_claim_requires_reconciliation_not_replay() {
        assert_eq!(live_order_queue_expired_processing_status(), "reconciliation_required");
        assert!(!live_order_queue_should_retry(false, false));
        assert!(!live_order_queue_should_retry(true, false));
    }

    #[test]
    fn queue_only_marks_provider_acceptance_after_success_response() {
        assert_eq!(live_order_queue_completion_status(true), "dispatch_accepted");
        assert_eq!(live_order_queue_completion_status(false), "reconciliation_required");
    }
}

#[cfg(test)]
mod live_archive_session_binding_tests {
    use super::live_session_matches_archive_start;
    use mongodb::bson::doc;

    #[test]
    fn live_session_must_match_exact_archive_start_and_account_scope() {
        let controls = doc! {
            "live_session_state": "active",
            "execution_enabled": true,
            "execution_mode": "live",
            "live_start_instrument_id": "broker:exness:EURUSD",
            "live_start_archive_signal_ts_ms": 1_800_000_000_000_i64,
            "selected_account_ids": ["exness:account-1"]
        };
        assert!(live_session_matches_archive_start(
            &controls, "Exness", "account-1", "broker:exness:EURUSD", 1_800_000_000_000
        ));
        assert!(!live_session_matches_archive_start(
            &controls, "Exness", "account-1", "broker:exness:GBPUSD", 1_800_000_000_000
        ));
        assert!(!live_session_matches_archive_start(
            &controls, "Exness", "account-2", "broker:exness:EURUSD", 1_800_000_000_000
        ));
        assert!(!live_session_matches_archive_start(
            &controls, "Exness", "account-1", "broker:exness:EURUSD", 1_800_000_000_001
        ));
    }

    #[test]
    fn inactive_or_disabled_live_session_never_authorizes_archive_start() {
        let mut controls = doc! {
            "live_session_state": "active",
            "execution_enabled": true,
            "execution_mode": "live",
            "live_start_instrument_id": "EURUSD",
            "live_start_archive_signal_ts_ms": 100_i64,
            "selected_account_ids": ["exness:account-1"]
        };
        assert!(live_session_matches_archive_start(&controls, "exness", "account-1", "EURUSD", 100));
        controls.insert("live_session_state", "inactive");
        assert!(!live_session_matches_archive_start(&controls, "exness", "account-1", "EURUSD", 100));
        controls.insert("live_session_state", "active");
        controls.insert("execution_enabled", false);
        assert!(!live_session_matches_archive_start(&controls, "exness", "account-1", "EURUSD", 100));
    }
}

#[cfg(test)]
mod partial_close_terminal_tests {
    use super::*;
    use crate::broker_contract::BrokerOrderState;

    #[test]
    fn partial_fill_requires_explicit_terminal_provider_state() {
        assert!(!close_order_allows_partial_settlement(Some(BrokerOrderState::Accepted), Decimal::ONE));
        assert!(!close_order_allows_partial_settlement(Some(BrokerOrderState::Pending), Decimal::ONE));
        assert!(!close_order_allows_partial_settlement(Some(BrokerOrderState::PartiallyFilled), Decimal::ONE));
        assert!(!close_order_allows_partial_settlement(Some(BrokerOrderState::Unknown), Decimal::ONE));
        assert!(!close_order_allows_partial_settlement(None, Decimal::ONE));
        assert!(close_order_allows_partial_settlement(Some(BrokerOrderState::Cancelled), Decimal::ONE));
        assert!(close_order_allows_partial_settlement(Some(BrokerOrderState::Expired), Decimal::ONE));
        assert!(close_order_allows_partial_settlement(Some(BrokerOrderState::Rejected), Decimal::ONE));
        assert!(!close_order_allows_partial_settlement(Some(BrokerOrderState::Cancelled), Decimal::ZERO));
    }

    #[test]
    fn partial_close_inventory_must_equal_exact_remaining_quantity() {
        assert!(close_inventory_quantity_converged(Decimal::from(3), Decimal::ONE, Some(Decimal::from(2))));
        assert!(!close_inventory_quantity_converged(Decimal::from(3), Decimal::ONE, Some(Decimal::ONE)));
        assert!(!close_inventory_quantity_converged(Decimal::from(3), Decimal::ONE, None));
        assert!(close_inventory_quantity_converged(Decimal::from(3), Decimal::from(3), None));
        assert!(!close_inventory_quantity_converged(Decimal::from(3), Decimal::from(3), Some(Decimal::ONE)));
    }
}

fn summarize_close_execution_reports(
    reports: &[crate::broker_contract::BrokerExecutionReport],
    broker_id: &str,
    account_id: &str,
    position_id: &str,
    broker_order_id: &str,
    from_ms: i64,
    to_ms: i64,
) -> Result<Decimal, String> {
    let mut cumulative = Decimal::ZERO;
    let mut previous_time_ms: Option<i64> = None;
    let mut execution_ids = HashSet::new();
    for report in reports {
        if !report.broker_id.eq_ignore_ascii_case(broker_id)
            || report.account_id != account_id
            || report.provider_position_id.as_deref() != Some(position_id)
            || report.broker_order_id != broker_order_id
            || report.execution_id.trim().is_empty()
            || report.event_time_ms < from_ms
            || report.event_time_ms > to_ms
            || report.last_fill_quantity <= Decimal::ZERO
            || report.last_fill_price <= Decimal::ZERO
            || report.cumulative_quantity <= Decimal::ZERO
            || !execution_ids.insert(report.execution_id.clone())
        {
            return Err("broker execution report identity, time, fill or uniqueness validation failed".into());
        }
        if previous_time_ms.is_some_and(|previous| report.event_time_ms < previous) {
            return Err("broker execution reports are not ordered by event time".into());
        }
        cumulative = cumulative.checked_add(report.last_fill_quantity)
            .ok_or_else(|| "broker execution cumulative quantity overflowed".to_owned())?;
        if report.cumulative_quantity != cumulative {
            return Err("broker execution cumulative quantity does not match its fill sequence".into());
        }
        previous_time_ms = Some(report.event_time_ms);
    }
    Ok(cumulative)
}

pub(crate) async fn get_order_operation(
    State(state): State<AppState>,
    headers: HeaderMap,
    axum::extract::Path(idempotency_key): axum::extract::Path<String>,
) -> Response {
    let owner_uid = match handlers::authenticated_owner_uid(&state, &headers).await {
        Ok(uid) => uid,
        Err(status) => return (status, Json(serde_json::json!({"error":"valid signed-in user is required"}))).into_response(),
    };
    if idempotency_key.len() < 12 || idempotency_key.len() > 128
        || !idempotency_key.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-' | b'~'))
    {
        return (StatusCode::BAD_REQUEST,Json(serde_json::json!({"error":"invalid order operation idempotency key"}))).into_response();
    }
    let operations=state.database.collection::<Document>("broker_order_operations");
    match operations.find_one(doc!{"owner_uid":&owner_uid,"idempotency_key":&idempotency_key},None).await {
        Ok(Some(operation))=>{
            let receipt=operation.get_document("receipt").ok()
                .and_then(|value|mongodb::bson::from_document::<crate::broker_contract::BrokerOrderReceipt>(value.clone()).ok());
            (StatusCode::OK,Json(serde_json::json!({
                "operation":operation.get_str("operation").unwrap_or(""),
                "broker_id":operation.get_str("broker_id").unwrap_or(""),
                "account_id":operation.get_str("account_id").unwrap_or(""),
                "broker_order_id":operation.get_str("broker_order_id").unwrap_or(""),
                "status":operation.get_str("status").unwrap_or("unknown"),
                "error":operation.get_str("error").ok(),
                "receipt":receipt,
                "reconciliation_required":matches!(operation.get_str("status").ok(),Some("dispatching"|"unknown"))
            }))).into_response()
        }
        Ok(None)=>(StatusCode::NOT_FOUND,Json(serde_json::json!({"error":"order operation not found"}))).into_response(),
        Err(error)=>{
            tracing::error!(error=%error,owner_uid=%owner_uid,"order operation lookup failed");
            (StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"order operation ledger unavailable"}))).into_response()
        }
    }
}

fn close_operation_matches_opening_association(
    operation: &Document,
    association: &Document,
) -> bool {
    operation.get_str("owner_uid").ok() == association.get_str("owner_uid").ok()
        && operation.get_str("broker_id").ok() == association.get_str("broker_id").ok()
        && operation.get_str("account_id").ok() == association.get_str("account_id").ok()
        && operation.get_str("position_id").ok() == association.get_str("provider_position_id").ok()
        && operation.get_str("instrument_id").ok() == association.get_str("instrument_id").ok()
        && operation.get_str("opening_edge_id").ok() == association.get_str("opening_edge_id").ok()
        && operation.get_str("opening_pattern_key").ok() == association.get_str("opening_pattern_key").ok()
        && operation.get_str("opening_model_version").ok() == association.get_str("opening_model_version").ok()
        && operation.get_str("opening_account_mechanics_decision_id").unwrap_or_default()
            == association.get_str("account_mechanics_decision_id").unwrap_or_default()
        && operation.get_str("opening_account_risk_plan_id").unwrap_or_default()
            == association.get_str("account_risk_plan_id").unwrap_or_default()
        && operation.get_str("opening_schema_fingerprint").unwrap_or_default()
            == association.get_str("schema_fingerprint").unwrap_or_default()
        && operation.get_i64("opening_edge_generation").unwrap_or_default()
            == association.get_i64("edge_generation").unwrap_or_default()
        && operation.get_i64("opening_session_generation").unwrap_or_default()
            == association.get_i64("session_generation").unwrap_or_default()
        && operation.get_i64("opening_worker_fencing_generation").unwrap_or_default()
            == association.get_i64("worker_fencing_generation").unwrap_or_default()
        && operation.get_i64("association_fencing_generation").unwrap_or_default()
            == association.get_i64("association_fencing_generation").unwrap_or_default()
}

fn position_operation_requires_reconciliation(status: &str, operation: &str) -> bool {
    matches!(status,
        "dispatching"|"unknown"|"accepted"|"incomplete"|"reconciliation_required"
        |"still_open"|"partial_close_requires_fill_reconciliation"|"partial_close_incomplete"
        |"close_fill_exceeds_requested_volume"|"position_closed_but_fill_quantity_mismatch"
        |"position_quantity_not_converged"|"accounting_pending"|"provider_pending"
        |"provider_status_unavailable"|"partial_close_settled"
        |"fee_reconciliation_pending"|"partial_close_fee_pending"
    ) && matches!(operation, "position_close" | "modify_position_protection")
}

fn position_operation_status_after_reconciliation(result: &str) -> &'static str {
    match result {
        "provider_rejected" => "rejected",
        "settled" => "settled",
        "protection_confirmed" => "reconciled",
        "confirmed_closed" | "partial_close_filled" | "partial_close_settled" => "incomplete",
        _ => "incomplete",
    }
}

pub(crate) async fn get_position_operation(
    State(state): State<AppState>,
    headers: HeaderMap,
    axum::extract::Path(idempotency_key): axum::extract::Path<String>,
) -> Response {
    let owner_uid = match handlers::authenticated_owner_uid(&state, &headers).await {
        Ok(uid) => uid,
        Err(status) => return (status, Json(serde_json::json!({"error":"valid signed-in user is required"}))).into_response(),
    };
    if idempotency_key.len() < 12 || idempotency_key.len() > 128
        || !idempotency_key.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-' | b'~'))
    {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"invalid position operation idempotency key"}))).into_response();
    }
    let operations = state.database.collection::<Document>("broker_position_operations");
    match operations.find_one(doc! {"owner_uid":&owner_uid,"idempotency_key":&idempotency_key}, None).await {
        Ok(Some(mut operation)) => {
            let operation_kind=operation.get_str("operation").unwrap_or("").to_owned();
            let current_status=operation.get_str("status").unwrap_or("unknown").to_owned();
            let mut reconciliation_status: Option<String>=None;
            let mut reconciliation_error: Option<String>=None;
            let mut execution_reconciliation: Option<Document>=None;
            if position_operation_requires_reconciliation(&current_status, &operation_kind) {
                let broker_id=operation.get_str("broker_id").unwrap_or("").to_owned();
                let account_id=operation.get_str("account_id").unwrap_or("").to_owned();
                let position_id=operation.get_str("position_id").unwrap_or("").to_owned();
                let mapped=state.broker_accounts.find_one(doc!{
                    "owner_uid":&owner_uid,"broker_id":&broker_id,"account_id":&account_id,
                    "account_type":"live","status":"active"
                },None).await;
                match mapped {
                    Ok(Some(_))=>{
                        let authorized = broker_account_authorized(&state, &owner_uid, &broker_id, &account_id).await;
                        if authorized {
                            match state.broker_registry.resolve(&broker_id) {
                                Ok(adapter)=>{
                                    // Reconcile every provider through the same normalized
                                    // order-status contract before trusting position convergence.
                                    let provider_status = operation.get_document("receipt").ok()
                                        .and_then(|value| mongodb::bson::from_document::<crate::broker_contract::BrokerOrderReceipt>(value.clone()).ok());
                                    let provider_status = if let Some(receipt) = provider_status {
                                        if !receipt.broker_id.eq_ignore_ascii_case(&broker_id)
                                            || receipt.account_id != account_id
                                            || receipt.client_order_id != idempotency_key
                                            || receipt.broker_order_id.trim().is_empty()
                                        {
                                            reconciliation_error = Some("durable close receipt does not match the exact owner/broker/account/idempotency identity".into());
                                            None
                                        } else {
                                        match adapter.order_status(&owner_uid, &account_id, &receipt.broker_order_id).await {
                                            Ok(status) => Some(status.normalized_state()),
                                            Err(error) => {
                                                reconciliation_error = Some(error.to_string());
                                                None
                                            }
                                        }
                                        }
                                    } else {
                                        reconciliation_error = Some("broker operation receipt is unavailable; provider final status cannot be verified".into());
                                        None
                                    };
                                    if !matches!(provider_status,
                                        Some(crate::broker_contract::BrokerOrderState::Filled)
                                        | Some(crate::broker_contract::BrokerOrderState::Cancelled)
                                        | Some(crate::broker_contract::BrokerOrderState::Expired)
                                        | Some(crate::broker_contract::BrokerOrderState::Rejected)
                                    ) {
                                        reconciliation_status = Some(match provider_status {
                                            Some(crate::broker_contract::BrokerOrderState::Accepted)
                                            | Some(crate::broker_contract::BrokerOrderState::Pending)
                                            | Some(crate::broker_contract::BrokerOrderState::PartiallyFilled) => "provider_pending",
                                            _ => "provider_status_unavailable",
                                        }.into());
                                    } else {
                                        match adapter.open_positions(&owner_uid,&account_id).await {
                                    Ok(positions)=>{
                                        let inventory_checked_at_ms = chrono::Utc::now().timestamp_millis();
                                        let inventory_is_fresh = positions.iter().all(|position|
                                            position.validate(&broker_id, &account_id).is_ok()
                                                && position.observed_at_ms <= inventory_checked_at_ms
                                                && inventory_checked_at_ms.saturating_sub(position.observed_at_ms) <= 5_000
                                        );
                                        let current_by_id = positions.iter().find(|position|position.position_id==position_id);
                                        let operation_instrument = operation.get_str("instrument_id").ok()
                                            .or_else(|| operation.get_document("pre_close_position").ok()
                                                .and_then(|position| position.get_str("instrument_id").ok()))
                                            .unwrap_or_default();
                                        let current = current_by_id.filter(|position|
                                            operation_instrument.is_empty()
                                                || position.instrument_id == operation_instrument
                                        );
                                        if !inventory_is_fresh || (current_by_id.is_some() && current.is_none()) {
                                            reconciliation_error = Some("provider position inventory is stale or the exact position ID maps to a different instrument".into());
                                            reconciliation_status = Some("provider_status_unavailable".into());
                                        } else if operation_kind=="position_close" {
                                            let receipt=operation.get_document("receipt").ok()
                                                .and_then(|value|mongodb::bson::from_document::<crate::broker_contract::BrokerOrderReceipt>(value.clone()).ok());
                                            let from_ms=operation.get_i64("created_at_ms").unwrap_or(0);
                                            let to_ms=chrono::Utc::now().timestamp_millis();
                                            let pre_close_position=operation.get_document("pre_close_position").ok()
                                                .and_then(|value|mongodb::bson::from_document::<crate::broker_contract::BrokerPositionSnapshot>(value.clone()).ok());
                                            let account_currency=operation.get_str("account_currency").ok().map(str::to_owned);
                                            let instrument_spec=operation.get_document("instrument_spec").ok()
                                                .and_then(|value|mongodb::bson::from_document::<crate::broker_contract::InstrumentSpec>(value.clone()).ok());
                                            if let (Some(receipt),Some(pre_close_position),Some(account_currency),Some(instrument_spec))=(receipt,pre_close_position,account_currency,instrument_spec) {
                                                let opening_decision_id = operation.get_str("opening_account_mechanics_decision_id").unwrap_or_default();
                                                let opening_association_matches = if opening_decision_id.is_empty() {
                                                    true
                                                } else {
                                                    let associations = state.database.collection::<Document>("live_position_timing_associations");
                                                    match associations.find_one(doc! {
                                                        "owner_uid": &owner_uid,
                                                        "broker_id": &broker_id,
                                                        "account_id": &account_id,
                                                        "provider_position_id": &position_id,
                                                        "instrument_id": &pre_close_position.instrument_id,
                                                        "opening_edge_id": operation.get_str("opening_edge_id").unwrap_or_default(),
                                                        "association_fencing_generation": operation.get_i64("association_fencing_generation").unwrap_or_default(),
                                                    }, None).await {
                                                        Ok(Some(association)) => close_operation_matches_opening_association(&operation, &association),
                                                        Ok(None) => false,
                                                        Err(error) => {
                                                            reconciliation_error = Some(format!("opening account association lookup failed: {error}"));
                                                            false
                                                        }
                                                    }
                                                };
                                                let operation_instrument = operation.get_str("instrument_id").unwrap_or_default();
                                                if !opening_association_matches {
                                                    reconciliation_error.get_or_insert_with(|| "opening account association no longer matches the durable close operation".into());
                                                    reconciliation_status = Some("accounting_pending".into());
                                                } else if !receipt.broker_id.eq_ignore_ascii_case(&broker_id)
                                                    || receipt.account_id != account_id
                                                    || receipt.client_order_id != idempotency_key
                                                    || receipt.broker_order_id.trim().is_empty()
                                                    || pre_close_position.validate(&broker_id, &account_id).is_err()
                                                    || pre_close_position.position_id != position_id
                                                    || (!operation_instrument.is_empty() && operation_instrument != pre_close_position.instrument_id)
                                                    || instrument_spec.validate().is_err()
                                                    || !instrument_spec.broker_id.eq_ignore_ascii_case(&broker_id)
                                                    || instrument_spec.instrument_id != pre_close_position.instrument_id
                                                {
                                                    reconciliation_error = Some("pre-close snapshot, instrument contract and provider receipt do not share the exact durable position identity".into());
                                                    reconciliation_status = Some("accounting_pending".into());
                                                } else {
                                                match adapter.execution_reports(
                                                    &owner_uid,&account_id,&receipt.broker_order_id,from_ms,to_ms
                                                ).await {
                                                    Ok(reports)=>{
                                                        match summarize_close_execution_reports(
                                                            &reports,&broker_id,&account_id,&position_id,
                                                            &receipt.broker_order_id,from_ms,to_ms
                                                        ) {
                                                            Ok(filled)=>{
                                                                let requested=if operation.get_str("volume").ok()==Some("all") {
                                                                    Some(pre_close_position.quantity)
                                                                } else {
                                                                    operation.get_str("volume").ok().and_then(|value|value.parse::<Decimal>().ok())
                                                                };
                                                                if let Some(requested)=requested {
                                                                    if let Err(error) = crate::handlers::persist_broker_execution_reports(
                                                                        &state.database, &owner_uid, &receipt, &reports, requested,
                                                                    ).await {
                                                                        reconciliation_error = Some(format!(
                                                                            "provider close execution events could not be durably recorded: {error}"
                                                                        ));
                                                                        reconciliation_status = Some("accounting_pending".into());
                                                                    }
                                                                    let closing_side = match pre_close_position.side {
                                                                        crate::broker_contract::OrderSide::Buy => crate::broker_contract::OrderSide::Sell,
                                                                        crate::broker_contract::OrderSide::Sell => crate::broker_contract::OrderSide::Buy,
                                                                    };
                                                                    if let Err(error) = persist_scoped_live_execution_accounting(
                                                                        &state, adapter.as_ref(), &owner_uid, &receipt,
                                                                        &pre_close_position.instrument_id, closing_side, &reports,
                                                                    ).await {
                                                                        reconciliation_error = Some(format!(
                                                                            "provider close fills could not be reconciled into scoped FIFO accounting: {error}"
                                                                        ));
                                                                        reconciliation_status = Some("accounting_pending".into());
                                                                    }
                                                                    let position_converged=close_inventory_quantity_converged(
                                                                        pre_close_position.quantity,
                                                                        filled,
                                                                        current.map(|position| position.quantity),
                                                                    );
                                                                    let fill_complete=filled==requested;
                                                                    let terminal_partial=close_order_allows_partial_settlement(provider_status,filled);
                                                                    execution_reconciliation=Some(doc!{
                                                                        "broker_order_id":&receipt.broker_order_id,
                                                                        "fill_count":reports.len() as i64,
                                                                        "filled_quantity":filled.normalize().to_string(),
                                                                        "requested_quantity":requested.normalize().to_string(),
                                                                        "execution_ids":reports.iter().map(|report|report.execution_id.clone()).collect::<Vec<_>>(),
                                                                        "position_converged":position_converged,
                                                                        "accounting_status":"pending"
                                                                    });
                                                                    if reconciliation_error.is_some() {
                                                                        // Never persist a settlement when either immutable provider-event
                                                                        // evidence or the scoped FIFO journal failed to commit.
                                                                        reconciliation_status=Some("accounting_pending".into());
                                                                    } else if !fill_complete && !terminal_partial {
                                                                        reconciliation_status=Some(if filled<requested {
                                                                            "partial_close_incomplete"
                                                                        } else {
                                                                            "close_fill_exceeds_requested_volume"
                                                                        }.into());
                                                                    } else if filled.is_zero() && provider_status==Some(crate::broker_contract::BrokerOrderState::Rejected) {
                                                                        reconciliation_status=Some("provider_rejected".into());
                                                                    } else if !position_converged {
                                                                        reconciliation_status=Some(if current.is_none() {
                                                                            "position_closed_but_fill_quantity_mismatch"
                                                                        } else {
                                                                            "position_quantity_not_converged"
                                                                        }.into());
                                                                    } else {
                                                                        // Instrument quote conversion prices execution economics only.
                                                                        // Each foreign commission is converted exclusively with its own
                                                                        // authenticated exact-pair FX evidence; unsupported currencies
                                                                        // remain durably fee-pending.
                                                                        let mut fee_conversion_rates: std::collections::HashMap<
                                                                            String, (Decimal, String, i64)
                                                                        > = std::collections::HashMap::new();
                                                                        for report in &reports {
                                                                            let (Some(_fee_amount), Some(fee_currency)) =
                                                                                (report.fee_amount, report.fee_currency.as_deref())
                                                                            else { continue };
                                                                            let fee_currency = fee_currency.trim().to_ascii_uppercase();
                                                                            if fee_currency.is_empty()
                                                                                || fee_currency.eq_ignore_ascii_case(&account_currency)
                                                                                || fee_conversion_rates.contains_key(&fee_currency)
                                                                            {
                                                                                continue;
                                                                            }
                                                                            match adapter.authenticated_fx_quote(
                                                                                &owner_uid, &account_id, &fee_currency, &account_currency,
                                                                            ).await {
                                                                                Ok(quote) => {
                                                                                    match crate::execution_accounting::resolve_broker_fee_fx_quote(
                                                                                        &owner_uid, &broker_id, &account_id,
                                                                                        &fee_currency, &account_currency,
                                                                                        Some(&quote), to_ms,
                                                                                    ) {
                                                                                        Ok((rate, source_id, observed_at_ms)) => {
                                                                                            fee_conversion_rates.insert(
                                                                                                fee_currency, (rate, source_id, observed_at_ms),
                                                                                            );
                                                                                        }
                                                                                        Err(error) => {
                                                                                            tracing::warn!(
                                                                                                error=?error, owner_uid=%owner_uid,
                                                                                                broker_id=%broker_id, account_id=%account_id,
                                                                                                fee_currency=%fee_currency,
                                                                                                "authenticated fee FX quote failed strict accounting validation; fee remains pending"
                                                                                            );
                                                                                        }
                                                                                    }
                                                                                }
                                                                                Err(error) => {
                                                                                    tracing::warn!(
                                                                                        error=?error, owner_uid=%owner_uid,
                                                                                        broker_id=%broker_id, account_id=%account_id,
                                                                                        fee_currency=%fee_currency,
                                                                                        "broker does not provide an authenticated exact-pair fee FX quote; fee remains pending"
                                                                                    );
                                                                                }
                                                                            }
                                                                        }
                                                                        match crate::execution_accounting::settle_position_close(
                                                                            &pre_close_position,&account_currency,&reports,
                                                                            &fee_conversion_rates,&instrument_spec.quote_currency,
                                                                            instrument_spec.price_currency_to_account_rate,
                                                                            instrument_spec.contract_multiplier,to_ms
                                                                        ) {
                                                                            Ok(settlement)=>{
                                                                                let fill_ledger=state.database.collection::<Document>("broker_execution_ledger");
                                                                                let settlement_ledger=state.database.collection::<Document>("broker_position_settlements");
                                                                                let fee_evidence_ledger=state.database.collection::<Document>("broker_execution_fee_evidence");
                                                                                let fee_conversion_ledger=state.database.collection::<Document>("broker_execution_fee_conversion_evidence");
                                                                                let close_identity = crate::execution_accounting::PositionCloseIdentity {
                                                                                    owner_uid: owner_uid.clone(),
                                                                                    broker_id: settlement.broker_id.clone(),
                                                                                    account_id: settlement.account_id.clone(),
                                                                                    instrument_id: settlement.instrument_id.clone(),
                                                                                    position_id: settlement.position_id.clone(),
                                                                                    opening_account_mechanics_decision_id: operation.get_str("opening_account_mechanics_decision_id").ok().map(str::to_owned),
                                                                                    opening_account_risk_plan_id: operation.get_str("opening_account_risk_plan_id").ok().map(str::to_owned),
                                                                                    opening_schema_fingerprint: operation.get_str("opening_schema_fingerprint").ok().map(str::to_owned),
                                                                                    opening_edge_id: operation.get_str("opening_edge_id").ok().map(str::to_owned),
                                                                                    opening_edge_generation: operation.get_i64("opening_edge_generation").ok(),
                                                                                    opening_session_generation: operation.get_i64("opening_session_generation").ok(),
                                                                                    opening_worker_fencing_generation: operation.get_i64("opening_worker_fencing_generation").ok(),
                                                                                    association_fencing_generation: operation.get_i64("association_fencing_generation").ok(),
                                                                                };
                                                                                if settlement.broker_id != broker_id
                                                                                    || settlement.account_id != account_id
                                                                                    || settlement.position_id != position_id
                                                                                    || operation.get_str("instrument_id").ok()
                                                                                        .is_some_and(|instrument| instrument != settlement.instrument_id)
                                                                                {
                                                                                    reconciliation_error = Some("close settlement identity does not match the exact durable operation and provider position".into());
                                                                                    reconciliation_status = Some("accounting_pending".into());
                                                                                } else {
                                                                                match crate::execution_accounting::persist_position_close_settlement(
                                                                                    &fill_ledger,&settlement_ledger,&fee_evidence_ledger,&fee_conversion_ledger,
                                                                                    &close_identity,&idempotency_key,&settlement
                                                                                ).await {
                                                                                    Ok(())=>{
                                                                                        // Rebuild the opening position outcome from every
                                                                                        // durable partial-close summary. The outbox is
                                                                                        // emitted only after a terminal zero-quantity
                                                                                        // settlement and complete fee/FX evidence.
                                                                                        let learning_outbox = state.database.collection::<Document>(
                                                                                            "adaptive_live_position_outcomes",
                                                                                        );
                                                                                        match crate::execution_accounting::persist_finalized_position_outcome_outbox(
                                                                                            &settlement_ledger, &learning_outbox,
                                                                                            &owner_uid, &broker_id, &account_id,
                                                                                            &settlement.instrument_id, &settlement.position_id,
                                                                                            to_ms,
                                                                                        ).await {
                                                                                            Ok(Some(_)) => {
                                                                                                tracing::info!(
                                                                                                    owner_uid=%owner_uid, broker_id=%broker_id,
                                                                                                    account_id=%account_id, position_id=%position_id,
                                                                                                    "fully reconciled live position outcome durably queued for account-scoped Adaptive Mechanics consumption"
                                                                                                );
                                                                                            }
                                                                                            Ok(None) => {}
                                                                                            Err(error) => {
                                                                                                reconciliation_error = Some(format!(
                                                                                                    "position settlement is durable but final outcome outbox reconstruction is pending: {error}"
                                                                                                ));
                                                                                                reconciliation_status = Some("learning_outbox_pending".into());
                                                                                            }
                                                                                        }
                                                                                        match mongodb::bson::to_document(&settlement) {
                                                                                            Ok(settlement_doc)=>{
                                                                                                if let Some(details)=execution_reconciliation.as_mut() {
                                                                                                    details.insert("settlement",settlement_doc);
                                                                                                    details.insert("accounting_status", if settlement.fee_reconciliation_pending {
                                                                                                        "fee_pending"
                                                                                                    } else {
                                                                                                        "settled"
                                                                                                    });
                                                                                                }
                                                                                                reconciliation_status=Some(if settlement.fee_reconciliation_pending {
                                                                                                    if settlement.remaining_quantity.is_zero() {
                                                                                                        "fee_reconciliation_pending"
                                                                                                    } else {
                                                                                                        "partial_close_fee_pending"
                                                                                                    }
                                                                                                } else if settlement.remaining_quantity.is_zero() {
                                                                                                    "settled"
                                                                                                } else {
                                                                                                    "partial_close_settled"
                                                                                                }.into());
                                                                                            }
                                                                                            Err(error)=>{
                                                                                                reconciliation_error=Some(format!("settlement ledger is durable but response serialization failed: {error}"));
                                                                                                reconciliation_status=Some("accounting_pending".into());
                                                                                            }
                                                                                        }
                                                                                    }
                                                                                    Err(error)=>{
                                                                                        reconciliation_error=Some(format!("broker fills were reconciled but durable settlement ledger append failed: {error}"));
                                                                                        reconciliation_status=Some("accounting_pending".into());
                                                                                    }
                                                                                }
                                                                                }
                                                                            }
                                                                            Err(error)=>{
                                                                                reconciliation_error=Some(format!("fills and position were reconciled, but accounting requires additional verified inputs: {error}"));
                                                                                reconciliation_status=Some("accounting_pending".into());
                                                                            }
                                                                        }
                                                                    }
                                                                } else {
                                                                    reconciliation_error=Some("requested close quantity is missing or invalid in the durable operation record".into());
                                                                    reconciliation_status=Some("accounting_pending".into());
                                                                }
                                                            }
                                                            Err(error)=>reconciliation_error=Some(error),
                                                        }
                                                    }
                                                    Err(error)=>reconciliation_error=Some(error.to_string()),
                                                }
                                                }
                                            } else {
                                                reconciliation_error=Some("pre-close position, account currency, instrument specification or broker receipt is missing; settlement cannot be reconstructed".into());
                                                reconciliation_status=Some("accounting_pending".into());
                                            }
                                        } else if let Some(position)=current {
                                            let expected_sl=operation.get_str("requested_stop_loss").unwrap_or("");
                                            let expected_tp=operation.get_str("requested_take_profit").unwrap_or("");
                                            let actual_sl=position.stop_loss.map(|value|value.normalize().to_string()).unwrap_or_default();
                                            let actual_tp=position.take_profit.map(|value|value.normalize().to_string()).unwrap_or_default();
                                            if (expected_sl.is_empty()||actual_sl==expected_sl)
                                                && (expected_tp.is_empty()||actual_tp==expected_tp)
                                            {
                                                reconciliation_status=Some("protection_confirmed".into());
                                            } else {
                                                reconciliation_status=Some("protection_not_converged".into());
                                            }
                                        } else {
                                            reconciliation_status=Some("position_not_open".into());
                                        }
                                    },
                                    Err(error)=>reconciliation_error=Some(error.to_string()),
                                        }
                                    }
                                },
                                Err(error)=>reconciliation_error=Some(error.to_string()),
                            }
                        } else {
                            reconciliation_error=Some("broker account credentials are no longer authorized".into());
                        }
                    },
                    Ok(None)=>reconciliation_error=Some("active broker account mapping is unavailable".into()),
                    Err(error)=>reconciliation_error=Some(error.to_string()),
                }
            }
            if let Some(result)=reconciliation_status.as_deref() {
                let mut update=doc!{
                    "reconciliation_status":result,
                    "last_reconciled_at_ms":chrono::Utc::now().timestamp_millis()
                };
                if matches!(result, "provider_rejected" | "confirmed_closed" | "protection_confirmed" | "partial_close_filled" | "settled") {
                    update.insert("status", position_operation_status_after_reconciliation(result));
                }
                if result=="confirmed_closed"||result=="partial_close_filled" {
                    update.insert("reconciliation_status", "provider_position_change_observed_accounting_pending");
                }
                if result=="settled" || result=="partial_close_settled" {
                    update.insert("accounting_status","settled");
                } else if result=="accounting_pending"
                    || result=="fee_reconciliation_pending"
                    || result=="partial_close_fee_pending" {
                    update.insert("accounting_status","pending");
                }
                if let Some(details)=execution_reconciliation.take() {
                    update.insert("execution_reconciliation",details);
                }
                if let Err(error)=operations.update_one(
                    doc!{"_id":operation.get("_id").cloned().unwrap_or(mongodb::bson::Bson::Null)},
                    doc!{"$set":update.clone()},None
                ).await {
                    tracing::error!(error=%error,owner_uid=%owner_uid,"position operation reconciliation update failed");
                    reconciliation_error=Some("broker state was observed but reconciliation could not be persisted".into());
                } else {
                    operation.extend(update);
                }
            }
            let receipt = operation.get_document("receipt").ok()
                .and_then(|value| mongodb::bson::from_document::<crate::broker_contract::BrokerOrderReceipt>(value.clone()).ok());
            let status=operation.get_str("status").unwrap_or("unknown");
            (StatusCode::OK, Json(serde_json::json!({
                "operation": operation_kind,
                "broker_id": operation.get_str("broker_id").unwrap_or(""),
                "account_id": operation.get_str("account_id").unwrap_or(""),
                "position_id": operation.get_str("position_id").unwrap_or(""),
                "status": status,
                "error": operation.get_str("error").ok(),
                "receipt": receipt,
                "reconciliation_status": operation.get_str("reconciliation_status").ok().or(reconciliation_status.as_deref()),
                "reconciliation_error": reconciliation_error,
                "accounting_status": operation.get_str("accounting_status").ok(),
                "execution_reconciliation": operation.get_document("execution_reconciliation").ok(),
                "reconciliation_required": matches!(status, "dispatching" | "unknown" | "accepted" | "incomplete" | "reconciliation_required" | "manual_reconciliation_required" | "still_open" | "protection_not_converged" | "partial_close_requires_fill_reconciliation" | "partial_close_incomplete" | "close_fill_exceeds_requested_volume" | "position_closed_but_fill_quantity_mismatch" | "position_quantity_not_converged" | "accounting_pending" | "provider_pending" | "provider_status_unavailable")
            }))).into_response()
        }
        Ok(None) => (StatusCode::NOT_FOUND, Json(serde_json::json!({"error":"position operation not found"}))).into_response(),
        Err(error) => {
            tracing::error!(error=%error, owner_uid=%owner_uid, "position operation lookup failed");
            (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"position operation ledger is unavailable"}))).into_response()
        }
    }
}

const LIVE_ORDER_QUEUE_LEASE_MS: i64 = 120_000;
const LIVE_ORDER_QUEUE_HEARTBEAT_MS: i64 = 20_000;

fn live_order_queue_should_retry(reduce_only: bool, dispatch_succeeded: bool) -> bool {
    // Never retry a possibly submitted order without reconciling broker state.
    // Failed reduce-only intents remain durable in reconciliation_required.
    let _ = reduce_only;
    let _ = dispatch_succeeded;
    false
}

fn live_order_queue_expired_processing_status() -> &'static str {
    "reconciliation_required"
}

fn live_order_queue_completion_status(dispatch_succeeded: bool) -> &'static str {
    if dispatch_succeeded { "dispatch_accepted" } else { "reconciliation_required" }
}

/// Persist a broker-neutral Live intent for the single fenced queue consumer.
/// Duplicate submissions are idempotent only when the complete serialized
/// request fingerprint is identical; a reused client identity with changed
/// parameters is rejected rather than silently replaced.
pub(crate) async fn enqueue_state_paced_order(
    state: &AppState,
    owner_uid: &str,
    submission: BrokerOrderSubmission,
) -> Result<String, String> {
    let owner_uid = owner_uid.trim();
    let broker_id = submission.broker_id.trim();
    let account_id = submission.order.account_id.trim();
    let client_order_id = submission.order.client_order_id.trim();
    if owner_uid.is_empty() || broker_id.is_empty() || account_id.is_empty() || client_order_id.is_empty() {
        return Err("exact owner/broker/account/client-order identity is incomplete".into());
    }
    if submission.order.quantity <= Decimal::ZERO {
        return Err("Live queue quantity must be positive".into());
    }
    if submission.decision_id.trim().is_empty() {
        return Err("Live queue requires its authoritative state-paced decision identity".into());
    }
    let registered = state.broker_registry.resolve(broker_id)
        .map_err(|error| format!("Live queue broker adapter unavailable: {error}"))?;
    registered.authorize_account(
        owner_uid, account_id, &state.broker_environment, &state.database,
    ).await.map_err(|error| format!("Live queue account authorization failed: {error}"))?;

    let canonical = serde_json::to_vec(&submission)
        .map_err(|error| format!("Live queue submission serialization failed: {error}"))?;
    let fingerprint = format!("{:x}", Sha256::digest(&canonical));
    let identity_material = format!("{owner_uid}\n{broker_id}\n{account_id}\n{client_order_id}");
    let intent_id = format!("live-intent:{:x}", Sha256::digest(identity_material.as_bytes()));
    let queue = state.database.collection::<Document>("live_order_intent_queue");
    let now_ms = chrono::Utc::now().timestamp_millis();

    if let Some(existing) = queue.find_one(doc! {
        "_id": &intent_id, "owner_uid": owner_uid
    }, None).await.map_err(|error| format!("Live queue idempotency lookup failed: {error}"))? {
        if existing.get_str("submission_fingerprint").ok() != Some(fingerprint.as_str()) {
            return Err("client-order identity was already used for a different Live submission".into());
        }
        return Ok(intent_id);
    }

    let submission_doc = mongodb::bson::to_document(&submission)
        .map_err(|error| format!("Live queue submission BSON conversion failed: {error}"))?;
    let mut record = doc! {
        "_id": &intent_id,
        "owner_uid": owner_uid,
        "broker_id": broker_id,
        "account_id": account_id,
        "client_order_id": client_order_id,
        "submission": submission_doc,
        "submission_fingerprint": &fingerprint,
        "status": "queued",
        "dispatch_started": false,
        "attempt_count": 0_i64,
        "lease_generation": 0_i64,
        "created_at_ms": now_ms,
        "updated_at_ms": now_ms,
        "next_attempt_at_ms": now_ms
    };
    if let Some(lease_owner) = submission.scanner_lease_owner.as_deref() {
        record.insert("scanner_lease_owner", lease_owner);
    }
    if let Some(lease_generation) = submission.scanner_lease_generation {
        record.insert("scanner_lease_generation", lease_generation);
    }
    match queue.insert_one(record, None).await {
        Ok(_) => Ok(intent_id),
        Err(error) if error.to_string().contains("E11000") => {
            let existing = queue.find_one(doc! { "_id": &intent_id, "owner_uid": owner_uid }, None)
                .await.map_err(|lookup| format!("Live queue duplicate reconciliation failed: {lookup}"))?
                .ok_or_else(|| "Live queue duplicate key has no matching owner-scoped intent".to_owned())?;
            if existing.get_str("submission_fingerprint").ok() == Some(fingerprint.as_str()) {
                Ok(intent_id)
            } else {
                Err("client-order identity collided with a different Live submission".into())
            }
        }
        Err(error) => Err(format!("durable Live intent enqueue failed: {error}")),
    }
}

async fn renew_live_order_queue_lease(
    queue: mongodb::Collection<Document>,
    intent_id: String,
    worker_id: String,
    lease_generation: i64,
) {
    loop {
        tokio::time::sleep(std::time::Duration::from_millis(
            LIVE_ORDER_QUEUE_HEARTBEAT_MS as u64
        )).await;
        let now_ms = chrono::Utc::now().timestamp_millis();
        match queue.update_one(
            doc! {
                "_id": &intent_id,
                "status": "processing",
                "lease_owner": &worker_id,
                "lease_generation": lease_generation,
                "lease_expires_at_ms": { "$gt": now_ms }
            },
            doc! { "$set": {
                "lease_expires_at_ms": now_ms.saturating_add(LIVE_ORDER_QUEUE_LEASE_MS),
                "lease_heartbeat_at_ms": now_ms,
                "updated_at_ms": now_ms
            }},
            None,
        ).await {
            Ok(result) if result.matched_count == 1 => {}
            Ok(_) => {
                tracing::error!(intent_id, lease_generation, "Live order queue lease lost; stale worker will not finalize intent");
                return;
            }
            Err(error) => {
                tracing::error!(intent_id, lease_generation, error=%error,
                    "Live order queue lease heartbeat failed; stale worker will not finalize intent");
                return;
            }
        }
    }
}

/// Reconcile one ambiguous queue intent against the exact authenticated provider account.
/// A provider None result is authoritative only under the BrokerAdapter complete-history contract.
async fn reconcile_live_order_intent(
    state: &AppState,
    queue: &mongodb::Collection<Document>,
    record: &Document,
) -> Result<(), String> {
    let intent_id = record.get_str("_id").map_err(|_| "queue intent identity is missing")?.to_owned();
    let owner_uid = record.get_str("owner_uid").map_err(|_| "queue intent owner is missing")?.to_owned();
    let submission_document = record.get_document("submission")
        .map_err(|error| format!("queue submission is missing: {error}"))?;
    let submission = mongodb::bson::from_document::<BrokerOrderSubmission>(submission_document.clone())
        .map_err(|error| format!("queue submission is invalid: {error}"))?;
    let broker_id = submission.broker_id.trim().to_owned();
    let account_id = submission.order.account_id.trim().to_owned();
    let client_order_id = submission.order.client_order_id.trim().to_owned();
    if owner_uid.trim().is_empty() || broker_id.is_empty() || account_id.is_empty() || client_order_id.is_empty() {
        return Err("exact owner/broker/account/client-order identity is incomplete".into());
    }
    let registered = state.broker_registry.resolve(&broker_id).map_err(|error| error.to_string())?;
    registered.authorize_account(&owner_uid, &account_id, &state.broker_environment, &state.database)
        .await.map_err(|error| format!("provider account authorization unavailable: {error}"))?;
    let adapter = match registered.account_scoped_adapter(&owner_uid, &account_id, &state.database).await
        .map_err(|error| format!("owner-scoped provider adapter unavailable: {error}"))? {
        Some(adapter) => adapter,
        None => registered,
    };
    let now_ms = chrono::Utc::now().timestamp_millis();
    match crate::broker_contract::lookup_order_by_client_order_id(
        adapter.as_ref(), &owner_uid, &account_id, &client_order_id
    ).await {
        Ok(Some(receipt)) => {
            let provider_state = receipt.normalized_state();
            let receipt_doc = mongodb::bson::to_document(&receipt)
                .map_err(|error| format!("provider receipt serialization failed: {error}"))?;
            let created_at_ms = record.get_i64("created_at_ms").unwrap_or(receipt.accepted_at_ms)
                .min(now_ms).max(0);
            let execution_reports = adapter.execution_reports(
                &owner_uid, &account_id, &receipt.broker_order_id, created_at_ms, now_ms
            ).await.map_err(|error|
                format!("authoritative execution history unavailable for provider order {}: {error}", receipt.broker_order_id)
            )?;
            let mut execution_ids = std::collections::HashSet::new();
            let mut cumulative_fill_quantity = Decimal::ZERO;
            let mut last_fill_quantity = Decimal::ZERO;
            let mut previous_event_time_ms = created_at_ms;
            for report in &execution_reports {
                let next_cumulative = cumulative_fill_quantity
                    .checked_add(report.last_fill_quantity)
                    .ok_or_else(|| "provider execution quantity arithmetic overflow".to_string())?;
                if !report.broker_id.eq_ignore_ascii_case(&broker_id)
                    || report.account_id != account_id
                    || report.broker_order_id != receipt.broker_order_id
                    || report.execution_id.trim().is_empty()
                    || report.cumulative_quantity <= Decimal::ZERO
                    || report.last_fill_quantity <= Decimal::ZERO
                    || report.last_fill_price <= Decimal::ZERO
                    || report.event_time_ms < previous_event_time_ms
                    || report.event_time_ms < created_at_ms
                    || report.event_time_ms > now_ms
                    || report.cumulative_quantity != next_cumulative
                    || !execution_ids.insert(report.execution_id.clone())
                {
                    return Err("provider execution history contains a mismatched, duplicate, out-of-order or cumulative-inconsistent fill report".into());
                }
                cumulative_fill_quantity = next_cumulative;
                last_fill_quantity = last_fill_quantity.checked_add(report.last_fill_quantity)
                    .ok_or_else(|| "provider execution quantity arithmetic overflow".to_string())?;
                previous_event_time_ms = report.event_time_ms;
            }
            if cumulative_fill_quantity != last_fill_quantity {
                return Err("provider execution history cumulative quantity does not equal its immutable fill sum".into());
            }
            // Persist provider history in the same immutable execution-event
            // ledger used by synchronous order reconciliation before treating
            // the response as durable recovery evidence.
            crate::handlers::persist_broker_execution_reports(
                &state.database,
                &owner_uid,
                &receipt,
                &execution_reports,
                submission.order.quantity,
            ).await.map_err(|error| format!(
                "provider execution history could not be appended to the immutable execution ledger: {error}"
            ))?;
            persist_scoped_live_execution_accounting(
                state,
                adapter.as_ref(),
                &owner_uid,
                &receipt,
                &submission.order.instrument_id,
                submission.order.side,
                &execution_reports,
            ).await.map_err(|error| format!(
                "provider execution history could not be reconciled into immutable scoped accounting: {error}"
            ))?;
            let execution_docs = execution_reports.iter()
                .map(mongodb::bson::to_document)
                .collect::<Result<Vec<_>, _>>()
                .map_err(|error| format!("provider execution history serialization failed: {error}"))?;
            let positions = adapter.open_positions(&owner_uid, &account_id).await
                .map_err(|error| format!("authoritative position inventory unavailable after order lookup: {error}"))?;
            if positions.iter().any(|position| position.validate(&broker_id, &account_id).is_err()
                || position.observed_at_ms > now_ms
                || now_ms.saturating_sub(position.observed_at_ms) > 5_000) {
                return Err("provider position inventory is stale or mismatched after order lookup".into());
            }
            let position_docs = positions.iter().map(mongodb::bson::to_document)
                .collect::<Result<Vec<_>, _>>()
                .map_err(|error| format!("provider position inventory serialization failed: {error}"))?;
            let mut position_delta_converged = false;
            let mut recovered_position_id: Option<String> = None;
            if !submission.order.reduce_only && !execution_reports.is_empty() {
                let baseline_rows = record.get_array("pre_dispatch_position_inventory")
                    .map_err(|_| "durable pre-dispatch position baseline is missing; position delta cannot be proven".to_owned())?;
                let baseline = baseline_rows.iter().map(|value| {
                    mongodb::bson::from_bson::<crate::broker_contract::BrokerPositionSnapshot>(value.clone())
                        .map_err(|error| format!("pre-dispatch position baseline is invalid: {error}"))
                }).collect::<Result<Vec<_>, _>>()?;
                let position_ids = execution_reports.iter().map(|report|
                    report.provider_position_id.as_deref().filter(|value| !value.trim().is_empty())
                        .ok_or_else(|| "provider fill omitted its native position identity".to_owned())
                ).collect::<Result<std::collections::HashSet<_>, _>>()?;
                if position_ids.len() != 1 {
                    return Err("entry execution reports do not resolve to exactly one provider position".into());
                }
                let position_id = position_ids.into_iter().next().ok_or_else(|| "provider position identity is missing".to_owned())?;
                let before = baseline.iter().find(|position| position.position_id == position_id);
                let after_matches = positions.iter().filter(|position| position.position_id == position_id).collect::<Vec<_>>();
                if after_matches.len() != 1 {
                    return Err("filled entry does not converge to exactly one current provider position".into());
                }
                let after = after_matches[0];
                if !after.instrument_id.eq_ignore_ascii_case(&submission.order.instrument_id)
                    || after.side != submission.order.side
                {
                    return Err("post-fill provider position instrument or side does not match the submitted entry".into());
                }
                let expected_quantity = if let Some(before) = before {
                    if !before.instrument_id.eq_ignore_ascii_case(&submission.order.instrument_id)
                        || before.side != submission.order.side
                    {
                        return Err("entry fill would reverse or cross an existing provider position; automatic reconciliation is unsafe".into());
                    }
                    before.quantity.checked_add(cumulative_fill_quantity)
                        .ok_or_else(|| "provider position delta arithmetic overflow".to_owned())?
                } else {
                    cumulative_fill_quantity
                };
                if after.quantity != expected_quantity {
                    return Err(format!(
                        "provider position quantity did not converge to pre-dispatch quantity plus immutable fills (expected {expected_quantity}, observed {})",
                        after.quantity
                    ));
                }
                position_delta_converged = true;
                recovered_position_id = Some(position_id.to_owned());
            }
            // Position state alone cannot prove that an accepted, partially
            // filled or terminal order has left the provider's working book.
            // Require the same complete native inventory used by startup gates.
            let pending_orders = adapter.pending_order_inventory(&owner_uid, &account_id).await
                .map_err(|error| format!("authoritative pending-order inventory unavailable after order lookup: {error}"))?;
            for pending in &pending_orders {
                pending.validate(&broker_id, &account_id)
                    .map_err(|error| format!("provider pending-order inventory is invalid: {error}"))?;
                if pending.observed_at_ms > now_ms || now_ms.saturating_sub(pending.observed_at_ms) > 5_000 {
                    return Err("provider pending-order inventory is stale after order lookup".into());
                }
            }
            let pending_order_docs = pending_orders.iter().map(mongodb::bson::to_document)
                .collect::<Result<Vec<_>, _>>()
                .map_err(|error| format!("provider pending-order inventory serialization failed: {error}"))?;
            let matching_pending_order = pending_orders.iter().any(|pending|
                pending.broker_order_id == receipt.broker_order_id
                    || pending.client_order_id == client_order_id
            );
            let reconciliation_state = match provider_state {
                crate::broker_contract::BrokerOrderState::Accepted => "accepted",
                crate::broker_contract::BrokerOrderState::Pending => "pending",
                crate::broker_contract::BrokerOrderState::PartiallyFilled => "partially_filled",
                crate::broker_contract::BrokerOrderState::Filled => "filled",
                crate::broker_contract::BrokerOrderState::Rejected => "rejected",
                crate::broker_contract::BrokerOrderState::Cancelled => "cancelled",
                crate::broker_contract::BrokerOrderState::Expired => "expired",
                crate::broker_contract::BrokerOrderState::Unknown => "unknown",
            };
            // A terminal no-fill order is the only state this recovery worker
            // can conclusively close without a position-delta accounting pass.
            // A receipt alone is insufficient: the provider's complete execution
            // history must also be available and empty.
            let terminal_no_fill = matches!(
                provider_state,
                crate::broker_contract::BrokerOrderState::Rejected
                    | crate::broker_contract::BrokerOrderState::Cancelled
                    | crate::broker_contract::BrokerOrderState::Expired
            ) && execution_reports.is_empty()
                && cumulative_fill_quantity.is_zero()
                && last_fill_quantity.is_zero()
                && !matching_pending_order;
            let next_queue_status = if terminal_no_fill {
                "reconciled_no_fill"
            } else {
                "reconciliation_required"
            };
            let update = queue.update_one(
                doc! { "_id": &intent_id, "status": "reconciliation_required" },
                doc! { "$set": {
                    "status": next_queue_status,
                    "reconciliation_state": reconciliation_state,
                    "provider_receipt": receipt_doc,
                    "provider_order_id": &receipt.broker_order_id,
                    "provider_execution_reports": execution_docs,
                    "provider_cumulative_fill_quantity": cumulative_fill_quantity.to_string(),
                    "provider_reported_last_fill_quantity_sum": last_fill_quantity.to_string(),
                    "provider_position_inventory": position_docs,
                    "provider_pending_order_inventory": pending_order_docs,
                    "provider_position_delta_converged": position_delta_converged,
                    "provider_recovered_position_id": recovered_position_id,
                    "provider_reconciled_at_ms": now_ms,
                    "last_reconciliation_error": mongodb::bson::Bson::Null,
                    "next_reconciliation_at_ms": if terminal_no_fill { 0_i64 } else { now_ms.saturating_add(30_000) },
                    "updated_at_ms": now_ms
                }},
                None,
            ).await.map_err(|error| format!("provider reconciliation persistence failed: {error}"))?;
            if update.matched_count != 1 {
                return Err("queue intent was fenced or changed before reconciliation could be committed".into());
            }
            if terminal_no_fill {
                // Clear only alerts for this exact owner/intent after the
                // terminal provider status and empty complete execution history
                // have both been durably recorded.
                let alerts = state.database.collection::<Document>("live_session_alerts");
                alerts.update_many(
                    doc! {
                        "owner_uid": &owner_uid,
                        "intent_id": &intent_id,
                        "status": "active",
                        "alert_type": { "$in": ["live_worker_heartbeat_lost", "live_order_reconciliation_required"] }
                    },
                    doc! { "$set": {
                        "status": "resolved",
                        "resolution": "provider_terminal_no_fill_confirmed",
                        "resolved_at_ms": now_ms,
                        "updated_at_ms": now_ms
                    }},
                    None,
                ).await.map_err(|error| format!("resolved Live alert lifecycle persistence failed: {error}"))?;
            }
        }
        Ok(None) => {
            let positions = adapter.open_positions(&owner_uid, &account_id).await
                .map_err(|error| format!("authoritative position inventory unavailable: {error}"))?;
            if positions.iter().any(|position| position.validate(&broker_id, &account_id).is_err()
                || position.observed_at_ms > now_ms
                || now_ms.saturating_sub(position.observed_at_ms) > 5_000) {
                return Err("provider position inventory is stale or mismatched".into());
            }
            let pending_orders = adapter.pending_order_inventory(&owner_uid, &account_id).await
                .map_err(|error| format!("authoritative pending-order inventory unavailable: {error}"))?;
            for pending in &pending_orders {
                pending.validate(&broker_id, &account_id)
                    .map_err(|error| format!("provider pending-order inventory is invalid: {error}"))?;
                if pending.observed_at_ms > now_ms || now_ms.saturating_sub(pending.observed_at_ms) > 5_000 {
                    return Err("provider pending-order inventory is stale".into());
                }
                if pending.client_order_id == client_order_id {
                    return Err("client-order lookup returned absent while the same client identity remains in the provider working-order inventory".into());
                }
            }
            let pending_order_docs = pending_orders.iter().map(mongodb::bson::to_document)
                .collect::<Result<Vec<_>, _>>()
                .map_err(|error| format!("provider pending-order inventory serialization failed: {error}"))?;
            let matching_instrument_open = positions.iter().any(|position|
                position.instrument_id.eq_ignore_ascii_case(&submission.order.instrument_id));
            queue.update_one(
                doc! { "_id": &intent_id, "status": "reconciliation_required" },
                doc! { "$set": {
                    "reconciliation_state": "order_absent_authoritatively",
                    "provider_order_absent_confirmed": true,
                    "provider_pending_order_inventory": pending_order_docs,
                    "provider_inventory_checked_at_ms": now_ms,
                    "matching_instrument_position_open": matching_instrument_open,
                    "next_reconciliation_at_ms": now_ms.saturating_add(30_000),
                    "updated_at_ms": now_ms
                }},
                None,
            ).await.map_err(|error| format!("absent-order reconciliation persistence failed: {error}"))?;
        }
        Err(error) => return Err(format!("provider order lookup did not produce authoritative evidence: {error}")),
    }
    Ok(())
}

/// One durable Live-owned queue is the only broker dispatch consumer. Each
/// claim increments a fencing generation; the lease heartbeat renews only that
/// generation. Expired in-flight submissions are never blindly replayed.
pub(crate) fn spawn_live_order_queue_worker(state: AppState) {
    let worker_id = format!("live-queue:{}:{}",
        std::process::id(), chrono::Utc::now().timestamp_millis());
    let heartbeat_collection = state.database.collection::<Document>("live_order_queue_workers");
    let heartbeat_worker_id = worker_id.clone();
    tokio::spawn(async move {
        loop {
            let now_ms = chrono::Utc::now().timestamp_millis();
            if let Err(error) = heartbeat_collection.update_one(
                doc! { "_id": &heartbeat_worker_id },
                doc! { "$set": {
                    "worker_id": &heartbeat_worker_id,
                    "process_id": i64::from(std::process::id()),
                    "status": "running",
                    "heartbeat_at_ms": now_ms,
                    "lease_expires_at_ms": now_ms.saturating_add(LIVE_ORDER_QUEUE_LEASE_MS),
                    "updated_at_ms": now_ms
                }, "$setOnInsert": { "created_at_ms": now_ms } },
                Some(mongodb::options::UpdateOptions::builder().upsert(true).build()),
            ).await {
                tracing::error!(error=%error, worker_id=%heartbeat_worker_id,
                    "Live order queue worker heartbeat persistence failed");
            }
            tokio::time::sleep(std::time::Duration::from_millis(
                LIVE_ORDER_QUEUE_HEARTBEAT_MS as u64
            )).await;
        }
    });
    tokio::spawn(async move {
        let queue = state.database.collection::<Document>("live_order_intent_queue");
        loop {
            let now_ms = chrono::Utc::now().timestamp_millis();

            // Persist owner-scoped heartbeat-loss alerts before converting expired
            // processing claims to reconciliation-required. The queue lease is the
            // per-intent authority; process heartbeats alone are only telemetry.
            let expired = queue.find(
                doc! {
                    "status": "processing",
                    "lease_expires_at_ms": { "$lte": now_ms }
                },
                Some(mongodb::options::FindOptions::builder().limit(500).build()),
            ).await;
            match expired {
                Ok(mut cursor) => {
                    while let Ok(Some(item)) = cursor.try_next().await {
                        let (Some(intent_id), Some(owner_uid)) = (
                            item.get_str("_id").ok(),
                            item.get_str("owner_uid").ok(),
                        ) else { continue; };
                        let alert_id = format!("live-worker-heartbeat-loss:{intent_id}");
                        let alerts = state.database.collection::<Document>("live_session_alerts");
                        let _ = alerts.update_one(
                            doc! { "_id": &alert_id, "owner_uid": owner_uid },
                            doc! { "$set": {
                                "alert_type": "live_worker_heartbeat_lost",
                                "severity": "critical",
                                "intent_id": intent_id,
                                "message": "The Live queue worker lease expired while this intent was processing. Provider acceptance is ambiguous; reconciliation is required and no replay was attempted.",
                                "status": "active",
                                "updated_at_ms": now_ms,
                            }, "$setOnInsert": { "created_at_ms": now_ms } },
                            Some(mongodb::options::UpdateOptions::builder().upsert(true).build()),
                        ).await;
                    }
                }
                Err(error) => tracing::error!(error=%error,
                    "expired Live queue claims could not be scanned for owner alerts"),
            }

            // A process may have died after the provider accepted an order but
            // before Mongo recorded the response. Such intents require broker
            // reconciliation; reclaiming them could duplicate exposure or exits.
            if let Err(error) = queue.update_many(
                doc! {
                    "status": "processing",
                    "lease_expires_at_ms": { "$lte": now_ms }
                },
                doc! { "$set": {
                    "status": live_order_queue_expired_processing_status(),
                    "reconciliation_reason": "worker_lease_expired_during_dispatch",
                    "reconciliation_required_at_ms": now_ms,
                    "updated_at_ms": now_ms
                }, "$unset": { "lease_owner": "" } },
                None,
            ).await {
                tracing::error!(error=%error, "expired Live order queue leases could not be fenced");
                tokio::time::sleep(std::time::Duration::from_secs(2)).await;
                continue;
            }

            // Reconcile ambiguous submissions before claiming any fresh intent.
            // Every lookup is owner/account/client-ID scoped and rate-limited in Mongo.
            match queue.find_one(
                doc! {
                    "status": "reconciliation_required",
                    "$or": [
                        { "next_reconciliation_at_ms": { "$lte": now_ms } },
                        { "next_reconciliation_at_ms": { "$exists": false } }
                    ]
                },
                Some(mongodb::options::FindOneOptions::builder()
                    .sort(doc! { "reconciliation_required_at_ms": 1_i32 })
                    .build()),
            ).await {
                Ok(Some(record)) => {
                    if let Err(error) = reconcile_live_order_intent(&state, &queue, &record).await {
                        let intent_id = record.get_str("_id").unwrap_or("unknown");
                        tracing::warn!(intent_id, error=%error, "Live order intent remains unresolved; no replay will occur");
                        let _ = queue.update_one(
                            doc! { "_id": intent_id, "status": "reconciliation_required" },
                            doc! { "$set": {
                                "last_reconciliation_error": &error,
                                "next_reconciliation_at_ms": now_ms.saturating_add(30_000),
                                "updated_at_ms": now_ms
                            }},
                            None,
                        ).await;
                        if let Some(owner_uid) = record.get_str("owner_uid").ok() {
                            let alerts = state.database.collection::<Document>("live_session_alerts");
                            let alert_id = format!("live-reconciliation:{intent_id}");
                            let _ = alerts.update_one(
                                doc! { "_id": &alert_id, "owner_uid": owner_uid },
                                doc! { "$set": {
                                    "owner_uid": owner_uid,
                                    "alert_type": "live_order_reconciliation_required",
                                    "severity": "critical",
                                    "intent_id": intent_id,
                                    "message": "A Live broker order needs authoritative reconciliation. No automatic replay was attempted.",
                                    "last_error": &error,
                                    "status": "active",
                                    "updated_at_ms": now_ms
                                }, "$setOnInsert": { "created_at_ms": now_ms } },
                                Some(mongodb::options::UpdateOptions::builder().upsert(true).build()),
                            ).await;
                        }
                    }
                    continue;
                }
                Ok(None) => {}
                Err(error) => {
                    tracing::error!(error=%error, "Live reconciliation queue scan failed");
                    tokio::time::sleep(std::time::Duration::from_secs(2)).await;
                    continue;
                }
            }

            let candidate = match queue.find_one(
                doc! {
                    "status": "queued",
                    "$or": [
                        { "next_attempt_at_ms": { "$lte": now_ms } },
                        { "next_attempt_at_ms": { "$exists": false } }
                    ]
                },
                Some(mongodb::options::FindOneOptions::builder()
                    .sort(doc! { "reduce_only": -1_i32, "created_at_ms": 1_i32 })
                    .build()),
            ).await {
                Ok(value) => value,
                Err(error) => {
                    tracing::error!(error=%error, "Live order queue read failed");
                    tokio::time::sleep(std::time::Duration::from_secs(2)).await;
                    continue;
                }
            };
            let Some(candidate) = candidate else {
                tokio::time::sleep(std::time::Duration::from_millis(250)).await;
                continue;
            };
            let Some(intent_id) = candidate.get_str("_id").ok().map(str::to_owned) else {
                tracing::error!("Live order queue record has no deterministic identity");
                tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                continue;
            };
            let claimed = match queue.find_one_and_update(
                doc! {
                    "_id": &intent_id,
                    "status": "queued",
                    "$or": [
                        { "next_attempt_at_ms": { "$lte": now_ms } },
                        { "next_attempt_at_ms": { "$exists": false } }
                    ]
                },
                doc! { "$set": {
                    "status": "processing",
                    "lease_owner": &worker_id,
                    "lease_expires_at_ms": now_ms.saturating_add(LIVE_ORDER_QUEUE_LEASE_MS),
                    "lease_heartbeat_at_ms": now_ms,
                    "updated_at_ms": now_ms
                }, "$inc": {
                    "attempt_count": 1_i64,
                    "lease_generation": 1_i64
                } },
                Some(FindOneAndUpdateOptions::builder()
                    .return_document(ReturnDocument::After).build()),
            ).await {
                Ok(value) => value,
                Err(error) => {
                    tracing::warn!(error=%error, intent_id, "Live order queue claim failed");
                    None
                }
            };
            let Some(record) = claimed else { continue; };
            let lease_generation = record.get_i64("lease_generation").unwrap_or_default();
            if lease_generation <= 0 {
                let _ = queue.update_one(
                    doc! { "_id": &intent_id, "lease_owner": &worker_id },
                    doc! { "$set": {
                        "status": "reconciliation_required",
                        "reconciliation_reason": "invalid_lease_fencing_generation",
                        "updated_at_ms": now_ms
                    }},
                    None,
                ).await;
                continue;
            }
            let heartbeat = tokio::spawn(renew_live_order_queue_lease(
                queue.clone(), intent_id.clone(), worker_id.clone(), lease_generation
            ));
            let owner_uid = match record.get_str("owner_uid") {
                Ok(value) => value.to_owned(),
                Err(_) => {
                    heartbeat.abort();
                    let _ = queue.update_one(doc! {
                        "_id": &intent_id, "lease_owner": &worker_id,
                        "lease_generation": lease_generation
                    }, doc! { "$set": {
                        "status": "blocked_invalid_owner", "updated_at_ms": now_ms
                    }, "$unset": { "lease_owner": "" } }, None).await;
                    continue;
                }
            };
            let mut submission = match record.get_document("submission")
                .ok().cloned().and_then(|document|
                    mongodb::bson::from_document::<BrokerOrderSubmission>(document).ok()) {
                Some(value) => value,
                None => {
                    heartbeat.abort();
                    let _ = queue.update_one(doc! {
                        "_id": &intent_id, "lease_owner": &worker_id,
                        "lease_generation": lease_generation
                    }, doc! { "$set": {
                        "status": "blocked_invalid_submission", "updated_at_ms": now_ms
                    }, "$unset": { "lease_owner": "" } }, None).await;
                    continue;
                }
            };
            submission.scanner_lease_owner = record.get_str("scanner_lease_owner").ok().map(str::to_owned);
            submission.scanner_lease_generation = record.get_i64("scanner_lease_generation").ok();
            submission.live_queue_intent_id = Some(intent_id.clone());
            submission.live_queue_worker_id = Some(worker_id.clone());
            submission.live_queue_lease_generation = Some(lease_generation);

            // Persist an authoritative before-image while this worker still
            // owns the unexpired queue fence. Recovery can then prove the
            // provider position delta instead of guessing from post-fill state.
            let baseline_result = async {
                let registered = state.broker_registry.resolve(&submission.broker_id)
                    .map_err(|error| format!("recovery baseline adapter unavailable: {error}"))?;
                registered.authorize_account(
                    &owner_uid, &submission.order.account_id,
                    &state.broker_environment, &state.database,
                ).await.map_err(|error| format!("recovery baseline account authorization failed: {error}"))?;
                let adapter = match registered.account_scoped_adapter(
                    &owner_uid, &submission.order.account_id, &state.database,
                ).await.map_err(|error| format!("recovery baseline owner-scoped adapter unavailable: {error}"))? {
                    Some(adapter) => adapter,
                    None => registered,
                };
                let observed_at_ms = chrono::Utc::now().timestamp_millis();
                let account = match adapter.account_snapshot(&owner_uid, &submission.order.account_id).await {
                    Ok(account) => {
                        account.validate().map_err(|error| format!("recovery baseline account snapshot invalid: {error}"))?;
                        if !account.broker_id.eq_ignore_ascii_case(&submission.broker_id)
                            || account.account_id != submission.order.account_id
                            || account.observed_at_ms > observed_at_ms
                            || observed_at_ms.saturating_sub(account.observed_at_ms) > 5_000
                        {
                            return Err("recovery baseline account snapshot is stale or mismatched".to_owned());
                        }
                        Some(account)
                    }
                    Err(error) if submission.order.reduce_only => {
                        tracing::warn!(broker_id=%submission.broker_id, account_id=%submission.order.account_id,
                            error=%error, "Reduce-only Live baseline continues without account valuation snapshot");
                        None
                    }
                    Err(error) => return Err(format!("recovery baseline account snapshot unavailable: {error}")),
                };
                let spec = adapter.instrument_spec(
                    &owner_uid, &submission.order.account_id, &submission.order.instrument_id,
                ).await.map_err(|error| format!("recovery baseline instrument contract unavailable: {error}"))?;
                spec.validate().map_err(|error| format!("recovery baseline instrument contract invalid: {error}"))?;
                if !spec.broker_id.eq_ignore_ascii_case(&submission.broker_id)
                    || spec.instrument_id != submission.order.instrument_id
                {
                    return Err("recovery baseline instrument contract belongs to another broker or instrument".to_owned());
                }
                let positions = adapter.open_positions(&owner_uid, &submission.order.account_id).await
                    .map_err(|error| format!("recovery baseline position inventory unavailable: {error}"))?;
                for position in &positions {
                    position.validate(&submission.broker_id, &submission.order.account_id)
                        .map_err(|error| format!("recovery baseline position invalid: {error}"))?;
                    if position.observed_at_ms > observed_at_ms
                        || observed_at_ms.saturating_sub(position.observed_at_ms) > 5_000
                    {
                        return Err("recovery baseline position inventory is stale".to_owned());
                    }
                }
                let pending = adapter.pending_order_inventory(&owner_uid, &submission.order.account_id).await
                    .map_err(|error| format!("recovery baseline pending-order inventory unavailable: {error}"))?;
                if account.as_ref().is_some_and(|snapshot| pending.len() != snapshot.pending_orders) {
                    return Err("recovery baseline pending-order inventory does not match account snapshot count".to_owned());
                }
                for order in &pending {
                    order.validate(&submission.broker_id, &submission.order.account_id)
                        .map_err(|error| format!("recovery baseline pending order invalid: {error}"))?;
                    if order.observed_at_ms > observed_at_ms
                        || observed_at_ms.saturating_sub(order.observed_at_ms) > 5_000
                    {
                        return Err("recovery baseline pending-order inventory is stale".to_owned());
                    }
                }
                let account_doc = account.as_ref().map(mongodb::bson::to_document)
                    .transpose().map_err(|error| format!("recovery baseline account serialization failed: {error}"))?
                    .unwrap_or_default();
                let spec_doc = mongodb::bson::to_document(&spec)
                    .map_err(|error| format!("recovery baseline instrument serialization failed: {error}"))?;
                let position_docs = positions.iter().map(mongodb::bson::to_document)
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(|error| format!("recovery baseline positions serialization failed: {error}"))?;
                let pending_docs = pending.iter().map(mongodb::bson::to_document)
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(|error| format!("recovery baseline pending orders serialization failed: {error}"))?;
                Ok::<_, String>(doc! {
                    "pre_dispatch_observed_at_ms": observed_at_ms,
                    "pre_dispatch_account_snapshot": account_doc,
                    "pre_dispatch_instrument_spec": spec_doc,
                    "pre_dispatch_position_inventory": position_docs,
                    "pre_dispatch_pending_order_inventory": pending_docs
                })
            }.await;
            let baseline = match baseline_result {
                Ok(value) => value,
                Err(error) => {
                    heartbeat.abort();
                    let _ = queue.update_one(
                        doc! {
                            "_id": &intent_id, "owner_uid": &owner_uid,
                            "lease_owner": &worker_id, "lease_generation": lease_generation,
                            "status": "processing",
                            "lease_expires_at_ms": { "$gt": chrono::Utc::now().timestamp_millis() }
                        },
                        doc! { "$set": {
                            "status": "blocked_pre_dispatch_snapshot",
                            "dispatch_started": false,
                            "recovery_baseline_error": &error,
                            "updated_at_ms": chrono::Utc::now().timestamp_millis()
                        }, "$unset": { "lease_owner": "", "lease_expires_at_ms": "" } },
                        None,
                    ).await;
                    tracing::warn!(intent_id, error=%error, "Live order was not dispatched because authoritative recovery baseline was unavailable");
                    continue;
                }
            };
            let baseline_saved = queue.update_one(
                doc! {
                    "_id": &intent_id, "owner_uid": &owner_uid,
                    "lease_owner": &worker_id, "lease_generation": lease_generation,
                    "status": "processing",
                    "lease_expires_at_ms": { "$gt": chrono::Utc::now().timestamp_millis() }
                },
                doc! { "$set": baseline },
                None,
            ).await.map_err(|error| error.to_string());
            if !matches!(baseline_saved, Ok(ref result) if result.matched_count == 1) {
                heartbeat.abort();
                tracing::error!(intent_id, "Live order was not dispatched because its recovery baseline could not be durably fenced");
                continue;
            }
            let response = dispatch_state_paced_order(state.clone(), owner_uid.clone(), submission).await;
            let status_code = response.status();
            let body = match axum::body::to_bytes(response.into_body(), 1_048_576).await {
                Ok(bytes) => serde_json::from_slice::<serde_json::Value>(&bytes)
                    .unwrap_or(serde_json::Value::Null),
                Err(_) => serde_json::Value::Null,
            };
            heartbeat.abort();
            let completed_at_ms = chrono::Utc::now().timestamp_millis();
            let status = live_order_queue_completion_status(status_code.is_success());
            let mut set = doc! {
                "status": status,
                "http_status": i64::from(status_code.as_u16()),
                "dispatch_response": mongodb::bson::to_bson(&body).unwrap_or(mongodb::bson::Bson::Null),
                "completed_at_ms": completed_at_ms,
                "updated_at_ms": completed_at_ms,
                "lease_expires_at_ms": 0_i64
            };
            if !status_code.is_success() {
                set.insert("reconciliation_reason", "broker_dispatch_not_confirmed");
                set.insert("reconciliation_required_at_ms", completed_at_ms);
            }
            // Fencing generation and unexpired lease are both required. If the
            // heartbeat failed or another worker fenced this claim, this update
            // matches nothing and cannot overwrite the new owner's state.
            let finalized = queue.update_one(
                doc! {
                    "_id": &intent_id,
                    "lease_owner": &worker_id,
                    "lease_generation": lease_generation,
                    "status": "processing",
                    "lease_expires_at_ms": { "$gt": completed_at_ms }
                },
                doc! { "$set": set, "$unset": { "lease_owner": "" } },
                None,
            ).await;
            match finalized {
                Ok(result) if result.matched_count == 1 => {}
                Ok(_) => tracing::error!(intent_id, lease_generation,
                    "Live order result was not finalized because its fencing lease was lost; reconciliation required"),
                Err(error) => tracing::error!(intent_id, lease_generation, error=%error,
                    "Live order result persistence failed; reconciliation required"),
            }
        }
    });
}

pub(crate) async fn submit_state_paced_live_order(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(submission): Json<BrokerOrderSubmission>,
) -> Response {
    let owner_uid = match handlers::authenticated_owner_uid(&state, &headers).await {
        Ok(uid) => uid,
        Err(status) => return (status, Json(serde_json::json!({
            "error":"valid signed-in Qoin user is required for state-paced live execution",
            "dispatch_started":false
        }))).into_response(),
    };
    let mut submission = submission;
    if requires_live_entry_session(submission.order.reduce_only) {
        let (lease_owner, lease_generation) = match current_scanner_lease(&state, &owner_uid).await {
            Ok(lease) => lease,
            Err(error) => return (StatusCode::LOCKED, Json(serde_json::json!({
                "error":error,"dispatch_started":false
            }))).into_response(),
        };
        submission.scanner_lease_owner = Some(lease_owner);
        submission.scanner_lease_generation = Some(lease_generation);
    }
    match enqueue_state_paced_order(&state, &owner_uid, submission).await {
        Ok(intent_id) => (StatusCode::ACCEPTED, Json(serde_json::json!({
            "status": "queued",
            "intent_id": intent_id,
            "dispatch_started": false
        }))).into_response(),
        Err(error) => (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
            "error": error,
            "dispatch_started": false
        }))).into_response(),
    }
}


fn live_release_approved(value: Option<&str>) -> bool {
    matches!(
        value.map(str::trim).map(str::to_ascii_lowercase).as_deref(),
        Some("1") | Some("true") | Some("yes") | Some("on")
    )
}

fn live_release_approval_from_environment() -> bool {
    std::env::var("QOIN_LIVE_EXECUTION_APPROVED")
        .ok()
        .as_deref()
        .is_some_and(|value| live_release_approved(Some(value)))
}

async fn live_dispatch_kill_switch_clear(state: &AppState, owner_uid: &str) -> Result<(), String> {
    if std::env::var("QOIN_LIVE_KILL_SWITCH_ENGAGED")
        .map(|value| matches!(value.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on"))
        .unwrap_or(false) {
        return Err("QOIN_LIVE_KILL_SWITCH_ENGAGED environment override is active".into());
    }
    let global = state.trading_controls.find_one(doc! { "_id": "execution" }, None).await
        .map_err(|error| format!("global kill-switch lookup failed: {error}"))?;
    if !global.as_ref().and_then(|value| value.get_bool("enabled").ok()).unwrap_or(false) {
        return Err("global trading kill switch is engaged".into());
    }
    let controls = state.database.collection::<Document>("owner_trading_controls");
    let owner = controls.find_one(doc! { "owner_uid": owner_uid }, None).await
        .map_err(|error| format!("owner kill-switch lookup failed: {error}"))?;
    if !owner.as_ref().and_then(|value| value.get_bool("enabled").ok()).unwrap_or(true) {
        return Err("owner trading kill switch is engaged".into());
    }
    Ok(())
}

pub(crate) async fn dispatch_state_paced_order(
    state: AppState,
    owner_uid: String,
    mut submission: BrokerOrderSubmission,
) -> Response {
    // Never trust a client-supplied account decision reference. The exact
    // record is resolved again below from authenticated owner and order scope.
    submission.account_mechanics_decision_id.clear();
    // Session proof is backend-derived. Discard every client-supplied value
    // before resolving the current account decision and worker lease.
    submission.live_session_generation = None;
    submission.worker_lease_owner = None;
    submission.worker_fencing_generation = None;
    submission.account_edge_schema_fingerprint = None;
    submission.account_edge_id = None;
    submission.account_edge_generation = None;
    if requires_live_entry_session(submission.order.reduce_only) {
        if !live_release_approval_from_environment() {
            return (StatusCode::LOCKED, Json(serde_json::json!({
                "error":"QOIN_LIVE_EXECUTION_APPROVED is not explicitly enabled; new real-money entries are release-blocked",
                "dispatch_started":false
            }))).into_response();
        }
        if let Err(reason) = live_dispatch_kill_switch_clear(&state, &owner_uid).await {
            return (StatusCode::LOCKED, Json(serde_json::json!({"error":reason,"dispatch_started":false}))).into_response();
        }
        match scanner_lease_is_current(
            &state, &owner_uid,
            submission.scanner_lease_owner.as_deref(),
            submission.scanner_lease_generation,
        ).await {
            Ok(true) => {}
            Ok(false) => return (StatusCode::LOCKED, Json(serde_json::json!({
                "error":"scanner lease was lost before dispatch",
                "dispatch_started":false
            }))).into_response(),
            Err(error) => return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                "error":error,"dispatch_started":false
            }))).into_response(),
        }
    }
    let decision_id = submission.decision_id.trim().to_owned();
    if decision_id.is_empty() || decision_id.len() > 512 {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({
            "error":"decision_id is required and must identify an account Mechanics decision or a durable reduce-only exit",
            "dispatch_started":false
        }))).into_response();
    }
    let account_id = submission.order.account_id.trim().to_owned();
    let client_order_id = match deterministic_client_order_id(&decision_id, &account_id) {
        Ok(value) => value,
        Err(reason) => return (StatusCode::BAD_REQUEST, Json(serde_json::json!({
            "error":reason,
            "dispatch_started":false
        }))).into_response(),
    };
    submission.decision_id = decision_id.clone();
    submission.order.account_id = account_id.clone();
    submission.order.client_order_id = client_order_id;
    if requires_live_entry_session(submission.order.reduce_only) {
        let archive_now_ms = chrono::Utc::now().timestamp_millis();
        let archive_fresh_cutoff_ms = archive_now_ms.saturating_sub(120_000_i64);
        let opportunities = state.database.collection::<Document>("instrument_opportunities");
        let archived_start = match opportunities.find_one(doc! {
            "owner_uid": &owner_uid,
            "instrument_id": &submission.order.instrument_id,
            "status": "active",
            "validation_state": "validated",
            "edge_validated": true,
            "cost_model_verified": true,
            "risk_approved": true,
            "net_edge_bps": { "$gt": 0.0 },
            "decision": { "$in": ["BUY", "SELL"] },
            "engine_action": "START",
            "live_timing_eligible": true,
            "signal_ts_ms": { "$gte": archive_fresh_cutoff_ms, "$lte": archive_now_ms + 5_000_i64 },
            "validation_evidence_observed_at_ms": { "$gte": archive_fresh_cutoff_ms, "$lte": archive_now_ms },
            "validation_evidence_expires_at_ms": { "$gt": archive_now_ms },
            "expires_at_ms": { "$gt": archive_now_ms },
            "execution_authorized": false
        }, None).await {
            Ok(value) => value,
            Err(error) => return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                "error": format!("Archive START revalidation unavailable: {error}"),
                "dispatch_started": false
            }))).into_response(),
        };
        let Some(archived_start) = archived_start else {
            return (StatusCode::CONFLICT, Json(serde_json::json!({
                "error": "entry requires a currently fresh, validated Archive instrument with an explicit engine START",
                "dispatch_started": false
            }))).into_response();
        };
        let archive_signal_ts_ms = archived_start.get_i64("signal_ts_ms").unwrap_or_default();
        let controls = state.database.collection::<Document>("scanner_controls");
        let live_controls = match controls.find_one(doc! { "owner_uid": &owner_uid }, None).await {
            Ok(Some(value)) => value,
            Ok(None) => return (StatusCode::LOCKED, Json(serde_json::json!({
                "error": "an active Live session bound to this Archive START is required",
                "dispatch_started": false
            }))).into_response(),
            Err(error) => return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                "error": format!("Live session binding could not be revalidated: {error}"),
                "dispatch_started": false
            }))).into_response(),
        };
        if !live_session_matches_archive_start(
            &live_controls,
            &submission.broker_id,
            &account_id,
            &submission.order.instrument_id,
            archive_signal_ts_ms,
        ) {
            return (StatusCode::LOCKED, Json(serde_json::json!({
                "error": "Live session is not bound to this exact broker account, instrument and Archive START",
                "dispatch_started": false
            }))).into_response();
        }
    }
    if requires_live_entry_session(submission.order.reduce_only) {
        let pending_timing_exit = state.database.collection::<Document>("live_timing_exit_instructions")
            .find_one(doc! {
                "owner_uid": &owner_uid,
                "broker_id": submission.broker_id.to_ascii_lowercase(),
                "account_id": &account_id,
                "instrument_id": &submission.order.instrument_id,
                "status": { "$in": [
                    "pending", "dispatching", "accepted_unconfirmed",
                    "reconciliation_required", "rejected"
                ]},
            }, None).await;
        match pending_timing_exit {
            Ok(Some(_)) => return (StatusCode::LOCKED, Json(serde_json::json!({
                "error":"an Adaptive Timing position exit is pending or requires reconciliation; new exposure is blocked",
                "dispatch_started":false
            }))).into_response(),
            Ok(None) => {}
            Err(error) => return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                "error":format!("timing exit risk gate unavailable: {error}"),
                "dispatch_started":false
            }))).into_response(),
        }
    }
    let now_ms = chrono::Utc::now().timestamp_millis();
    let max_age_ms = crate::adaptive_mechanics::ADAPTIVE_WINDOW_DURATION_MS
        .saturating_mul(2).max(60_000);
    if submission.order.reduce_only {
        // A reduce-only order may bypass entry-session and kill-switch gates,
        // but it must still be causally tied to a fresh decision from this exact
        // owner/account/instrument. CLOSE/EXIT does not require a still-valid
        // entry edge; reverse-signal reductions require the original eligible edge.
        let decisions = state.database.collection::<Document>("account_live_mechanics_decisions");
        let record = match decisions.find_one(doc! {
            "_id": &decision_id,
            "owner_uid": &owner_uid,
            "broker_id": submission.broker_id.trim().to_ascii_lowercase(),
            "account_id": &account_id,
            "instrument_id": &submission.order.instrument_id,
            "decision_source": "completed_window",
            "event_time_ms": { "$lte": now_ms, "$gte": now_ms.saturating_sub(max_age_ms) },
        }, None).await {
            Ok(Some(value)) => value,
            Ok(None) => return (StatusCode::CONFLICT, Json(serde_json::json!({
                "error":"reduce-only instruction is not backed by a fresh account Mechanics decision for this exact instrument",
                "decision_id":decision_id,
                "dispatch_started":false
            }))).into_response(),
            Err(error) => return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                "error":format!("reduce-only Mechanics decision validation unavailable: {error}"),
                "dispatch_started":false
            }))).into_response(),
        };
        let action = record.get_document("decision").ok()
            .and_then(|value| value.get_str("action").ok())
            .unwrap_or_default().to_ascii_uppercase();
        let is_engine_exit = matches!(action.as_str(), "CLOSE" | "EXIT");
        let reverse_signal = matches!(action.as_str(), "BUY" | "SELL")
            && record.get_bool("edge_execution_eligible").unwrap_or(false);
        if !is_engine_exit && !reverse_signal {
            return (StatusCode::CONFLICT, Json(serde_json::json!({
                "error":"reduce-only instruction has no valid engine exit or eligible reverse-signal decision",
                "decision_id":decision_id,
                "dispatch_started":false
            }))).into_response();
        }
    }
    let adaptive_edge_link = if submission.order.reduce_only {
        None
    } else {
        let worker_key = crate::instrument_workers::InstrumentWorkerKey {
            owner: owner_uid.clone(),
            broker: submission.broker_id.trim().to_ascii_lowercase(),
            account: account_id.clone(),
            instrument: submission.order.instrument_id.clone(),
        };
        if !state.instrument_workers.owns_worker_lease(&worker_key).await {
            return (StatusCode::LOCKED, Json(serde_json::json!({
                "error":"the exact owner/broker/account/instrument worker lease is not active",
                "dispatch_started":false
            }))).into_response();
        }
        let workflow_id = crate::instrument_workers::adaptive_mechanics_workflow_id(&worker_key);
        let account_decisions = state.database.collection::<Document>("account_live_mechanics_decisions");
        let account_record = match account_decisions.find_one(
            doc! {
                "_id": &decision_id,
                "owner_uid": &owner_uid,
                "broker_id": &worker_key.broker,
                "account_id": &worker_key.account,
                "instrument_id": &worker_key.instrument,
                "decision_source": "completed_window",
                "edge_execution_eligible": true,
                "event_time_ms": { "$lte": now_ms, "$gte": now_ms.saturating_sub(max_age_ms) },
            }, None,
        ).await {
            Ok(Some(record)) => record,
            Ok(None) => return (StatusCode::CONFLICT, Json(serde_json::json!({
                "error":"the referenced account Mechanics decision is missing, stale or belongs to another account",
                "decision_id":decision_id,
                "dispatch_started":false
            }))).into_response(),
            Err(error) => {
                tracing::error!(error=%error, owner_uid=%owner_uid, broker_id=%worker_key.broker,
                    account_id=%worker_key.account, instrument=%worker_key.instrument,
                    "account-scoped Mechanics decision lookup failed before dispatch");
                return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                    "error":"account-scoped Mechanics decision could not be verified",
                    "dispatch_started":false
                }))).into_response();
            }
        };
        match account_mechanics_execution_link(
            &account_record, &owner_uid, &worker_key.broker, &worker_key.account,
            &worker_key.instrument,
            account_record.get_str("venue_id").unwrap_or_default(),
            &workflow_id, submission.order.side, now_ms, max_age_ms,
        ) {
            Ok(link) => {
                submission.account_mechanics_decision_id = decision_id.clone();
                Some(link)
            }
            Err(reason) => return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({
                "error":reason,
                "dispatch_started":false
            }))).into_response(),
        }
    };
    let broker_id = submission.broker_id.trim().to_ascii_lowercase();
    let account_id = submission.order.account_id.trim();
    // Re-check the dedicated live_trading selection at the final dispatch
    // boundary. Trading preferences and UI caches are not authorization sources.
    let selection_key = format!("{broker_id}:{account_id}");
    let selected_for_live_trading = match crate::broker_account_management::account_is_selected_for_purpose(
        &state.database, &owner_uid, "live_trading", &broker_id, account_id
    ).await {
        Ok(selected) => selected,
        Err(error) => {
            tracing::error!(error=%error, owner_uid=%owner_uid, broker_id, account_id, "live trading purpose selection could not be revalidated");
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                "error":"live trading account selection could not be revalidated",
                "dispatch_started":false
            }))).into_response();
        }
    };
    if !selected_for_live_trading {
        return (StatusCode::FORBIDDEN, Json(serde_json::json!({
            "error":"broker account is no longer selected for the live_trading purpose",
            "dispatch_started":false
        }))).into_response();
    }
    let controls = state.database.collection::<Document>("scanner_controls");
    let lease_owner = submission.scanner_lease_owner.as_deref().unwrap_or_default();
    let lease_generation = submission.scanner_lease_generation.unwrap_or_default();
    let current_control = if !requires_live_entry_session(submission.order.reduce_only) {
        None
    } else {
        match controls.find_one(doc! {
            "owner_uid": &owner_uid,
            "lease_generation": lease_generation,
            "lease_owner": lease_owner,
            "desired_state": "running",
            "execution_enabled": true,
            "execution_mode": "live",
            "live_session_state": "active",
            "lease_expires_at_ms": { "$gt": chrono::Utc::now().timestamp_millis() },
            "selected_account_ids": &selection_key
        }, None).await {
            Ok(value) => value,
            Err(error) => {
                tracing::error!(error=%error, owner_uid=%owner_uid, "scanner account selection lease could not be revalidated");
                return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                    "error":"scanner account selection lease could not be revalidated",
                    "dispatch_started":false
                }))).into_response();
            }
        }
    };
    if !submission.order.reduce_only && current_control.is_none() {
        return (StatusCode::LOCKED, Json(serde_json::json!({
            "error":"scanner lease or selected live account changed before dispatch",
            "dispatch_started":false
        }))).into_response();
    }
    let scanner_session_generation = current_control.as_ref()
        .and_then(|document| document.get_i64("generation").ok())
        .unwrap_or_default();
    if requires_live_entry_session(submission.order.reduce_only) && scanner_session_generation <= 0 {
        return (StatusCode::LOCKED, Json(serde_json::json!({
            "error":"durable Live session generation is missing",
            "dispatch_started":false
        }))).into_response();
    }
    let account_session_proof = if !requires_live_entry_session(submission.order.reduce_only) {
        None
    } else {
        let worker_key = crate::instrument_workers::InstrumentWorkerKey {
            owner: owner_uid.clone(),
            broker: broker_id.clone(),
            account: account_id.to_owned(),
            instrument: submission.order.instrument_id.clone(),
        };
        let scanner_owner = submission.scanner_lease_owner.as_deref().unwrap_or_default();
        let scanner_generation = submission.scanner_lease_generation.unwrap_or_default();
        let Some(edge) = adaptive_edge_link.as_ref() else {
            return (StatusCode::CONFLICT, Json(serde_json::json!({
                "error":"account Mechanics edge disappeared before session persistence",
                "dispatch_started":false
            }))).into_response();
        };
        match persist_account_execution_session(
            &state, &worker_key, &submission.account_mechanics_decision_id,
            &edge.schema_fingerprint, &edge.edge_id, edge.generation,
            scanner_owner, scanner_generation, scanner_session_generation, now_ms,
        ).await {
            Ok(proof) => Some((worker_key, proof)),
            Err(error) => {
                tracing::error!(error=%error, owner_uid=%owner_uid, broker_id=%broker_id,
                    account_id=%account_id, instrument=%submission.order.instrument_id,
                    "durable account execution session could not be persisted");
                return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                    "error":"the exact account live execution session could not be persisted",
                    "dispatch_started":false
                }))).into_response();
            }
        }
    };
    if let Some((_, (worker_lease_owner, worker_fencing_generation))) = account_session_proof.as_ref() {
        let edge = adaptive_edge_link.as_ref().ok_or_else(|| {
            (StatusCode::CONFLICT, Json(serde_json::json!({
                "error":"account Mechanics edge is unavailable for durable session proof",
                "dispatch_started":false
            }))).into_response()
        });
        let edge = match edge {
            Ok(value) => value,
            Err(response) => return response,
        };
        submission.live_session_generation = Some(scanner_session_generation);
        submission.worker_lease_owner = Some(worker_lease_owner.clone());
        submission.worker_fencing_generation = Some(*worker_fencing_generation);
        submission.account_edge_schema_fingerprint = Some(edge.schema_fingerprint.clone());
        submission.account_edge_id = Some(edge.edge_id.clone());
        submission.account_edge_generation = Some(edge.generation);
    }
    // Only explicitly live accounts may cross the live-money dispatch boundary.
    // Testnet, paper and demo environments remain separate simulation environments.
    let mapped_account_filter = doc! {
        "owner_uid":&owner_uid,
        "broker_id":&broker_id,
        "account_id":account_id,
        "account_type":"live",
        "status":"active",
        "account_verified":true,
        "provider_account_healthy":true,
        "trading_enabled":true
    };
    match state.broker_accounts.find_one(mapped_account_filter, None).await {
        Ok(Some(_)) => {},
        Ok(None) => return (StatusCode::FORBIDDEN, Json(serde_json::json!({
            "error":"selected live broker account is not mapped and enabled for this user",
            "dispatch_started":false
        }))).into_response(),
        Err(error) => {
            tracing::error!(error=%error, broker_id=%broker_id, "state-paced execution account lookup failed");
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                "error":"selected live account could not be verified",
                "dispatch_started":false
            }))).into_response();
        }
    }
    let credentials_authorized = broker_account_authorized(&state, &owner_uid, &broker_id, account_id).await;
    if !credentials_authorized {
        return (StatusCode::FORBIDDEN, Json(serde_json::json!({
            "error":"selected live broker account has no active credential connection for this user",
            "dispatch_started":false
        }))).into_response();
    }
    let registered_adapter = match state.broker_registry.resolve(&broker_id) {
        Ok(adapter) => adapter,
        Err(error) => return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
            "error":error.to_string(),
            "dispatch_started":false
        }))).into_response(),
    };
    let adapter = match registered_adapter.account_scoped_adapter(
        &owner_uid, account_id, &state.database,
    ).await {
        Ok(Some(adapter)) => adapter,
        Ok(None) => registered_adapter,
        Err(error) => return (StatusCode::FORBIDDEN, Json(serde_json::json!({
            "error":error.to_string(),
            "dispatch_started":false
        }))).into_response(),
    };
    let account_snapshot = match adapter.account_snapshot(&owner_uid, account_id).await {
        Ok(snapshot) => snapshot,
        Err(error) => {
            tracing::warn!(error=%error, broker_id=%broker_id, account_id=%account_id,
                "live account risk snapshot failed before state-paced order");
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                "error":"fresh broker account risk snapshot is unavailable; no order was submitted",
                "dispatch_started":false
            }))).into_response();
        }
    };
    let now_ms = chrono::Utc::now().timestamp_millis();
    if account_snapshot.validate().is_err()
        || !account_snapshot.trading_enabled
        || account_snapshot.broker_id != broker_id
        || account_snapshot.account_id != account_id
        || account_snapshot.observed_at_ms > now_ms
        || now_ms.saturating_sub(account_snapshot.observed_at_ms) > 5_000
    {
        return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
            "error":"broker account risk snapshot is stale, unhealthy or mismatched",
            "dispatch_started":false
        }))).into_response();
    }
    let portfolio_policy = match PortfolioRiskPolicy::from_env() {
        Ok(policy) => policy,
        Err(error) => return (StatusCode::LOCKED, Json(serde_json::json!({
            "error":format!("portfolio risk policy is invalid: {error}"),
            "dispatch_started":false
        }))).into_response(),
    };
    let (quote_result, instrument_result) = tokio::join!(
        adapter.latest_quote(&owner_uid, account_id, &submission.order.instrument_id),
        adapter.instrument_spec(&owner_uid, account_id, &submission.order.instrument_id),
    );
    let quote = match quote_result {
        Ok(value) => value,
        Err(error) => return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
            "error":format!("fresh execution quote unavailable for aggregate risk: {error}"),
            "dispatch_started":false
        }))).into_response(),
    };
    let instrument = match instrument_result {
        Ok(value) => value,
        Err(error) => return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
            "error":format!("broker instrument contract unavailable for aggregate risk: {error}"),
            "dispatch_started":false
        }))).into_response(),
    };
    if !instrument.broker_id.eq_ignore_ascii_case(&broker_id)
        || !instrument.instrument_id.eq_ignore_ascii_case(&submission.order.instrument_id)
    {
        return (StatusCode::LOCKED, Json(serde_json::json!({
            "error":"broker instrument contract belongs to a different provider or instrument",
            "dispatch_started":false
        }))).into_response();
    }
    if adaptive_edge_link.as_ref().is_some_and(|edge|
        !edge.venue_id.eq_ignore_ascii_case(&instrument.venue_id)
    ) {
        return (StatusCode::LOCKED, Json(serde_json::json!({
            "error":"account Mechanics decision venue does not match the selected broker instrument contract",
            "dispatch_started":false
        }))).into_response();
    }
    let mut account_risk_plan: Option<Document> = None;
    if requires_live_entry_session(submission.order.reduce_only) {
        let Some(edge) = adaptive_edge_link.as_ref() else {
            return (StatusCode::CONFLICT, Json(serde_json::json!({
                "error":"a current account Mechanics edge is required for new entries",
                "dispatch_started":false
            }))).into_response();
        };
        let worker_key = crate::instrument_workers::InstrumentWorkerKey {
            owner: owner_uid.clone(),
            broker: broker_id.clone(),
            account: account_id.to_owned(),
            instrument: submission.order.instrument_id.clone(),
        };
        let worker_snapshot = match state.instrument_workers.snapshot(&worker_key).await {
            Ok(snapshot) => snapshot,
            Err(error) => return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                "error":format!("account Mechanics risk checkpoint unavailable: {error}"),
                "dispatch_started":false
            }))).into_response(),
        };
        let Some(checkpoint) = worker_snapshot.state.adaptive_mechanics.as_ref() else {
            return (StatusCode::CONFLICT, Json(serde_json::json!({
                "error":"account Mechanics risk checkpoint is missing",
                "dispatch_started":false
            }))).into_response();
        };
        let Some(checkpoint_edge) = checkpoint.edge_lifecycle.as_ref().filter(|value|
            value.edge_id == edge.edge_id && value.generation as i64 == edge.generation
                && value.schema_fingerprint == edge.schema_fingerprint
                && value.execution_eligible(now_ms)
        ) else {
            return (StatusCode::CONFLICT, Json(serde_json::json!({
                "error":"account edge lifecycle no longer matches its owning worker checkpoint",
                "dispatch_started":false
            }))).into_response();
        };
        if checkpoint.schema.schema_fingerprint != edge.schema_fingerprint {
            return (StatusCode::CONFLICT, Json(serde_json::json!({
                "error":"account edge schema does not match its owning worker checkpoint",
                "dispatch_started":false
            }))).into_response();
        }
        let direction = if edge.direction == "buy" { 1_i8 } else { -1_i8 };
        let calibration = match checkpoint.relationship_state.timing_calibration_for_direction(direction) {
            Some(value) if value.expected_move_bps.is_finite() && value.expected_move_bps > 0.0 => value,
            _ => return (StatusCode::CONFLICT, Json(serde_json::json!({
                "error":"account-local timing calibration is unavailable for protective-stop planning",
                "dispatch_started":false
            }))).into_response(),
        };
        let (calculated_stop, risk_budget, expected_distance) = match account_local_protective_stop_price(
            &submission.order, &quote, &instrument, &account_snapshot, &portfolio_policy,
            calibration.expected_move_bps,
        ) {
            Ok(value) => value,
            Err(reason) => return (StatusCode::LOCKED, Json(serde_json::json!({
                "error":reason,
                "dispatch_started":false
            }))).into_response(),
        };
        let protective_stop_price = match submission.preflight.protective_stop_price {
            Some(requested) => {
                let tighter = match submission.order.side {
                    crate::broker_contract::OrderSide::Buy => requested >= calculated_stop && requested < quote.bid,
                    crate::broker_contract::OrderSide::Sell => requested <= calculated_stop && requested > quote.ask,
                };
                if !tighter {
                    return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({
                        "error":"client protective stop is wider than the account-local risk plan or on the wrong side of the quote",
                        "dispatch_started":false
                    }))).into_response();
                }
                requested
            }
            None => calculated_stop,
        };
        submission.preflight.protective_stop_price = Some(protective_stop_price);
        let actual_stop_distance = match submission.order.side {
            crate::broker_contract::OrderSide::Buy => quote.bid.checked_sub(protective_stop_price),
            crate::broker_contract::OrderSide::Sell => protective_stop_price.checked_sub(quote.ask),
        }.filter(|distance| *distance > Decimal::ZERO)
            .ok_or("account-local protective stop distance is invalid");
        let actual_stop_distance = match actual_stop_distance {
            Ok(value) => value,
            Err(reason) => return (StatusCode::LOCKED, Json(serde_json::json!({
                "error":reason,"dispatch_started":false
            }))).into_response(),
        };
        let estimated_stop_loss = actual_stop_distance
            .checked_mul(submission.order.quantity)
            .and_then(|value| value.checked_mul(instrument.contract_multiplier))
            .and_then(|value| value.checked_mul(instrument.price_currency_to_account_rate));
        let Some(estimated_stop_loss) = estimated_stop_loss else {
            return (StatusCode::LOCKED, Json(serde_json::json!({
                "error":"account-local stop loss arithmetic failed","dispatch_started":false
            }))).into_response();
        };
        if estimated_stop_loss > risk_budget {
            return (StatusCode::LOCKED, Json(serde_json::json!({
                "error":"account-local protective stop exceeds the account risk budget",
                "dispatch_started":false
            }))).into_response();
        }
        let plan = doc! {
            "owner_uid": &owner_uid,
            "broker_id": &broker_id,
            "account_id": account_id,
            "instrument_id": &submission.order.instrument_id,
            "account_mechanics_decision_id": &decision_id,
            "edge_id": &checkpoint_edge.edge_id,
            "edge_generation": i64::try_from(checkpoint_edge.generation).unwrap_or(i64::MAX),
            "relationship_fingerprint": &edge.relationship_fingerprint,
            "model_version": &edge.model_version,
            "direction": &edge.direction,
            "schema_fingerprint": &checkpoint.schema.schema_fingerprint,
            "account_equity": account_snapshot.equity.to_string(),
            "risk_fraction": account_local_risk_fraction(&portfolio_policy).to_string(),
            "risk_budget_account_currency": risk_budget.to_string(),
            "expected_move_bps": calibration.expected_move_bps.to_string(),
            "expected_move_distance": expected_distance.to_string(),
            "estimated_stop_loss_account_currency": estimated_stop_loss.to_string(),
            "quantity": i64::try_from(submission.order.quantity).unwrap_or(i64::MAX),
            "protective_stop_price": protective_stop_price.to_string(),
            "quote_bid": quote.bid.to_string(),
            "quote_ask": quote.ask.to_string(),
            "quote_observed_at_ms": quote.observed_at_ms,
            "account_snapshot_observed_at_ms": account_snapshot.observed_at_ms,
            "timing_validation_pass_id": i32::from(calibration.validation_pass_id),
            "updated_at_ms": now_ms,
        };
        let plans = state.database.collection::<Document>("account_live_execution_risk_plans");
        if let Err(error) = plans.update_one(
            doc! { "_id": &decision_id, "owner_uid": &owner_uid, "broker_id": &broker_id,
                "account_id": account_id, "instrument_id": &submission.order.instrument_id },
            doc! { "$set": plan.clone(), "$setOnInsert": { "created_at_ms": now_ms } },
            Some(mongodb::options::UpdateOptions::builder().upsert(true).build()),
        ).await {
            tracing::error!(error=%error, owner_uid=%owner_uid, broker_id=%broker_id,
                account_id=%account_id, instrument=%submission.order.instrument_id,
                "account-local risk plan persistence failed before order dispatch");
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                "error":"account-local risk plan could not be persisted; no order was submitted",
                "dispatch_started":false
            }))).into_response();
        }
        account_risk_plan = Some(plan);
    }
    let aggregate_request = match build_aggregate_risk_request(
        &submission.order,
        &submission.preflight,
        &instrument,
        &quote,
        now_ms,
    ) {
        Ok(request) => request,
        Err(reason) => return (StatusCode::LOCKED, Json(serde_json::json!({
            "error":reason,
            "dispatch_started":false
        }))).into_response(),
    };

    // Every opening order must be backed by both the persisted Mechanics edge
    // and the exact owner's validated, fresh adaptive timing state. Reduce-only
    // exits bypass this entry gate and remain available when timing has faded.
    if requires_live_entry_session(submission.order.reduce_only) {
        let Some(edge) = adaptive_edge_link.as_ref() else {
            return (StatusCode::CONFLICT, Json(serde_json::json!({
                "error":"a current adaptive Mechanics edge is required for new entries",
                "dispatch_started":false
            }))).into_response();
        };
        let capabilities = match adapter.capabilities(
            &owner_uid, account_id, &submission.order.instrument_id,
        ).await {
            Ok(value) => value,
            Err(error) => return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                "error":format!("broker protective-stop capability could not be verified: {error}"),
                "dispatch_started":false
            }))).into_response(),
        };
        let stop_guaranteed = submission.preflight.protective_stop_price.is_some()
            && capabilities.native_protective_orders;
        if !stop_guaranteed {
            return (StatusCode::LOCKED, Json(serde_json::json!({
                "error":"adaptive timing entries require a provider-guaranteed native protective stop",
                "dispatch_started":false
            }))).into_response();
        }
        let worker_key = crate::instrument_workers::InstrumentWorkerKey {
            owner: owner_uid.clone(),
            broker: broker_id.clone(),
            account: account_id.to_owned(),
            instrument: submission.order.instrument_id.clone(),
        };
        match state.instrument_workers.timing_entry_eligible_for_pattern(
            &worker_key, &edge.relationship_fingerprint, &edge.model_version, &edge.edge_id,
            if edge.direction == "buy" { 1 } else { -1 },
            max_age_ms, stop_guaranteed,
        ).await {
            Ok(true) => {}
            Ok(false) => return (StatusCode::CONFLICT, Json(serde_json::json!({
                "error":"the owning instrument timing learner has not validated a fresh, persistent, positive-net edge",
                "dispatch_started":false
            }))).into_response(),
            Err(error) => {
                tracing::warn!(owner_uid=%owner_uid, broker_id=%broker_id, account_id=%account_id,
                    instrument=%submission.order.instrument_id, error=%error,
                    "adaptive timing entry evidence unavailable; blocking new entry");
                return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                    "error":"the owning instrument timing learner is unavailable; no order was submitted",
                    "dispatch_started":false
                }))).into_response();
            }
        }
    }
    let risk_lock_enabled = match owner_portfolio_risk_lock_enabled() {
        Ok(value) => value,
        Err(error) => return (StatusCode::LOCKED, Json(serde_json::json!({
            "error":error,"dispatch_started":false
        }))).into_response(),
    };
    let lock_id = format!("{}:{}", std::process::id(), ObjectId::new().to_hex());
    if risk_lock_enabled {
        if let Err(reason) = acquire_owner_portfolio_risk_lock(
            &state, &owner_uid, &lock_id, now_ms,
        ).await {
            tracing::warn!(owner_uid=%owner_uid, reason=%reason,
                "concurrent live order blocked by owner portfolio risk reservation");
            return (StatusCode::LOCKED, Json(serde_json::json!({
                "error":format!("owner portfolio risk is currently reserved by another live order: {reason}"),
                "dispatch_started":false
            }))).into_response();
        }
    }
    let lock_heartbeat = if risk_lock_enabled {
        Some(spawn_owner_portfolio_risk_lock_heartbeat(
            state.clone(), owner_uid.clone(), lock_id.clone(),
        ))
    } else {
        None
    };
    let response = async {
    let portfolio_snapshot = match load_owner_portfolio_snapshot(
        &state,
        &owner_uid,
        &account_snapshot,
        now_ms,
        portfolio_policy.max_market_data_age_ms,
    ).await {
        Ok(snapshot) => snapshot,
        Err(reason) => {
            tracing::warn!(owner_uid=%owner_uid, broker_id=%broker_id, account_id=%account_id,
                reason=%reason, "owner-wide portfolio risk snapshot unavailable; live dispatch locked");
            return (StatusCode::LOCKED, Json(serde_json::json!({
                "error":format!("complete fresh owner portfolio risk is unavailable: {reason}"),
                "dispatch_started":false
            }))).into_response();
        }
    };
    let aggregate_approval = match validate_aggregate_portfolio_risk(
        &portfolio_snapshot,
        aggregate_risk_policy(portfolio_policy),
        &aggregate_request,
    ) {
        Ok(approval) => approval,
        Err(error) => return (StatusCode::LOCKED, Json(serde_json::json!({
            "error":format!("aggregate portfolio risk rejected the order: {error}"),
            "portfolio_equity":portfolio_snapshot.equity_portfolio.to_string(),
            "portfolio_gross_exposure":portfolio_snapshot.gross_exposure_portfolio.to_string(),
            "portfolio_daily_loss":portfolio_snapshot.daily_loss_portfolio.to_string(),
            "portfolio_open_positions":portfolio_snapshot.open_positions,
            "dispatch_started":false
        }))).into_response(),
    };
    tracing::info!(
        owner_uid=%owner_uid,
        decision_id=%decision_id,
        instrument_id=%aggregate_approval.instrument_id,
        portfolio_equity=%portfolio_snapshot.equity_portfolio,
        projected_gross_exposure=%aggregate_approval.projected_gross_exposure_portfolio,
        projected_daily_loss=%aggregate_approval.projected_daily_loss_portfolio,
        projected_open_positions=aggregate_approval.projected_open_positions,
        "owner-wide aggregate portfolio risk approved before live dispatch"
    );
    // A decision may be executed only once per Qoin owner, even if a client
    // retries with a different client_order_id. The partial unique index below
    // provides the final race-safe enforcement at the durable order ledger.
    let decision_order_lookup = if submission.order.reduce_only {
        state.orders.find_one(doc! {
            "owner_uid": &owner_uid,
            "request.decision_id": &decision_id,
        }, None).await
    } else {
        state.orders.find_one(doc! {
            "owner_uid": &owner_uid,
            "request.account_mechanics_decision_id": &submission.account_mechanics_decision_id,
        }, None).await
    };
    match decision_order_lookup {
        Ok(Some(_)) => return (StatusCode::CONFLICT, Json(serde_json::json!({
            "error":"this account Mechanics decision already has a live order intent; reconcile it instead of submitting again",
            "decision_id":decision_id,
            "account_mechanics_decision_id":submission.account_mechanics_decision_id,
            "dispatch_started":false
        }))).into_response(),
        Ok(None) => {},
        Err(error) => {
            tracing::error!(error=%error, decision_id=%decision_id,
                account_mechanics_decision_id=%submission.account_mechanics_decision_id,
                "live account decision idempotency lookup failed");
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                "error":"live order idempotency could not be verified; no broker order was submitted",
                "dispatch_started":false
            }))).into_response();
        }
    }
    let approval_collection = state.database.collection::<Document>("portfolio_risk_approvals");
    let approval_index = IndexModel::builder()
        .keys(doc! { "owner_uid": 1, "client_order_id": 1 })
        .options(IndexOptions::builder().unique(true).name("uq_portfolio_risk_approval_owner_order".to_string()).build())
        .build();
    if let Err(error) = approval_collection.create_index(approval_index, None).await {
        tracing::error!(error=%error, owner_uid=%owner_uid, "aggregate risk approval index unavailable");
        return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
            "error":"portfolio risk approval ledger is unavailable; no order was submitted",
            "dispatch_started":false
        }))).into_response();
    }
    if risk_lock_enabled {
        match owner_portfolio_risk_lock_is_owned(
            &state, &owner_uid, &lock_id, chrono::Utc::now().timestamp_millis(),
        ).await {
            Ok(true) => {}
            Ok(false) => return (StatusCode::LOCKED, Json(serde_json::json!({
                "error":"owner portfolio risk reservation expired before approval persistence",
                "dispatch_started":false
            }))).into_response(),
            Err(error) => return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                "error":error,
                "dispatch_started":false
            }))).into_response(),
        }
    }
    let snapshot_bson = match mongodb::bson::to_bson(&portfolio_snapshot) {
        Ok(value) => value,
        Err(error) => return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
            "error":format!("portfolio risk snapshot could not be persisted: {error}"),
            "dispatch_started":false
        }))).into_response(),
    };
    let approval_bson = match mongodb::bson::to_bson(&aggregate_approval) {
        Ok(value) => value,
        Err(error) => return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
            "error":format!("portfolio risk approval could not be persisted: {error}"),
            "dispatch_started":false
        }))).into_response(),
    };
    let mut approval_document = doc! {
        "owner_uid": &owner_uid,
        "decision_id": &decision_id,
        "account_mechanics_decision_id": &submission.account_mechanics_decision_id,
        "client_order_id": &submission.order.client_order_id,
        "broker_id": &broker_id,
        "account_id": &account_id,
        "instrument_id": &aggregate_approval.instrument_id,
        "status": "approved_pending_dispatch",
        "portfolio_snapshot": snapshot_bson,
        "approval": approval_bson,
        "parent_notional_portfolio": aggregate_approval.parent_notional_portfolio.to_string(),
        "maximum_loss_at_stop_portfolio": aggregate_approval.maximum_loss_at_stop_portfolio.to_string(),
        "created_at_ms": now_ms,
        "updated_at_ms": now_ms
    };
    if let Some(plan) = account_risk_plan.as_ref() {
        approval_document.insert("account_risk_plan_id", decision_id.clone());
        approval_document.insert("account_risk_plan", mongodb::bson::Bson::Document(plan.clone()));
    }
    if let Some(edge) = adaptive_edge_link.as_ref() {
        approval_document.insert("adaptive_edge_id", edge.edge_id.clone());
        approval_document.insert("adaptive_edge_generation", edge.generation);
        approval_document.insert("adaptive_edge_direction", edge.direction.clone());
        approval_document.insert("adaptive_edge_venue_id", edge.venue_id.clone());
        approval_document.insert("adaptive_edge_eligible_at_ms", edge.eligible_at_ms);
        approval_document.insert("adaptive_pattern_key", edge.relationship_fingerprint.clone());
        approval_document.insert("adaptive_model_version", edge.model_version.clone());
        approval_document.insert("adaptive_instrument_id", submission.order.instrument_id.clone());
        approval_document.insert("account_edge_id", edge.edge_id.clone());
        approval_document.insert("account_edge_generation", edge.generation);
        approval_document.insert("account_edge_relationship_fingerprint", edge.relationship_fingerprint.clone());
    }
    if let Err(error) = approval_collection.insert_one(approval_document, None).await {
        tracing::error!(error=%error, owner_uid=%owner_uid, client_order_id=%submission.order.client_order_id,
            "aggregate portfolio risk approval could not be durably recorded");
        return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
            "error":"portfolio risk approval could not be recorded; no order was submitted",
            "dispatch_started":false
        }))).into_response();
    }
    if risk_lock_enabled {
        match owner_portfolio_risk_lock_is_owned(
            &state, &owner_uid, &lock_id, chrono::Utc::now().timestamp_millis(),
        ).await {
            Ok(true) => {}
            Ok(false) => {
                let _ = approval_collection.update_one(
                    doc! { "owner_uid": &owner_uid, "client_order_id": &submission.order.client_order_id },
                    doc! { "$set": { "status": "blocked_risk_reservation_lost", "updated_at_ms": chrono::Utc::now().timestamp_millis() } },
                    None,
                ).await;
                return (StatusCode::LOCKED, Json(serde_json::json!({
                    "error":"owner portfolio risk reservation was lost before broker dispatch",
                    "dispatch_started":false
                }))).into_response();
            }
            Err(error) => return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                "error":error,
                "dispatch_started":false
            }))).into_response(),
        }
    }
    if let Some((worker_key, (worker_lease_owner, worker_fencing_generation))) =
        account_session_proof.as_ref() {
        let Some(edge) = adaptive_edge_link.as_ref() else {
            return (StatusCode::CONFLICT, Json(serde_json::json!({
                "error":"account Mechanics edge disappeared before final session check",
                "dispatch_started":false
            }))).into_response();
        };
        match account_execution_session_is_current(
            &state, worker_key, &submission.account_mechanics_decision_id,
            &edge.schema_fingerprint, &edge.edge_id, edge.generation,
            submission.scanner_lease_owner.as_deref().unwrap_or_default(),
            submission.scanner_lease_generation.unwrap_or_default(),
            scanner_session_generation, worker_lease_owner, *worker_fencing_generation,
            chrono::Utc::now().timestamp_millis(),
        ).await {
            Ok(true) => {}
            Ok(false) => return (StatusCode::LOCKED, Json(serde_json::json!({
                "error":"exact account execution session or worker fencing lease changed before broker dispatch",
                "dispatch_started":false
            }))).into_response(),
            Err(error) => return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                "error":error,"dispatch_started":false
            }))).into_response(),
        }
    }
    if requires_live_entry_session(submission.order.reduce_only) {
        match scanner_lease_is_current(
            &state, &owner_uid,
            submission.scanner_lease_owner.as_deref(),
            submission.scanner_lease_generation,
        ).await {
            Ok(true) => {}
            Ok(false) => return (StatusCode::LOCKED, Json(serde_json::json!({
                "error":"scanner lease was lost before broker dispatch",
                "dispatch_started":false
            }))).into_response(),
            Err(error) => return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                "error":error,"dispatch_started":false
            }))).into_response(),
        }
        if let Err(reason) = live_dispatch_kill_switch_clear(&state, &owner_uid).await {
            let _ = approval_collection.update_one(
                doc! { "owner_uid": &owner_uid, "client_order_id": &submission.order.client_order_id },
                doc! { "$set": { "status": "blocked_kill_switch", "updated_at_ms": chrono::Utc::now().timestamp_millis() } }, None,
            ).await;
            return (StatusCode::LOCKED, Json(serde_json::json!({"error":reason,"dispatch_started":false}))).into_response();
        }
    }
    let response = handlers::submit_live_order_for_owner(state.clone(), owner_uid.clone(), submission.clone()).await.into_response();
    let response_status = response.status();
    let (response_parts, response_body) = response.into_parts();
    let response_bytes = axum::body::to_bytes(response_body, 1_048_576).await.unwrap_or_default();
    let mut audit_payload: serde_json::Value = serde_json::from_slice(&response_bytes)
        .unwrap_or_else(|_| serde_json::json!({}));
    if !audit_payload.is_object() {
        audit_payload = serde_json::json!({});
    }
    if let Some(object) = audit_payload.as_object_mut() {
        object.insert("account_mechanics_decision_id".into(),
            serde_json::json!(submission.account_mechanics_decision_id));
        if account_risk_plan.is_some() {
            object.insert("account_risk_plan_id".into(), serde_json::json!(submission.account_mechanics_decision_id));
        }
        if let Some(edge) = adaptive_edge_link.as_ref() {
            object.insert("account_edge_id".into(), serde_json::json!(edge.edge_id));
            object.insert("account_edge_generation".into(), serde_json::json!(edge.generation));
            object.insert("account_edge_relationship_fingerprint".into(),
                serde_json::json!(edge.relationship_fingerprint));
            object.insert("account_edge_model_version".into(), serde_json::json!(edge.model_version));
            object.insert("account_edge_direction".into(), serde_json::json!(edge.direction));
        }
    }
    let audit_status = if response_status.is_success() { "submitted" }
        else if audit_payload.get("reconciliation_required").and_then(serde_json::Value::as_bool) == Some(true) { "reconciliation_required" }
        else { "rejected" };
    let audit_reason = audit_payload.get("error").and_then(serde_json::Value::as_str).map(str::to_owned);
    let audit_state = state.clone();
    let audit_owner_uid = owner_uid.clone();
    let audit_decision_id = submission.decision_id.clone();
    let audit_broker_id = submission.broker_id.clone();
    let audit_account_id = submission.order.account_id.clone();
    let audit_client_order_id = submission.order.client_order_id.clone();
    let audit_payload_for_task = audit_payload.clone();
    tokio::spawn(async move {
        crate::scanner_worker::record_state_paced_execution(
            &audit_state, &audit_owner_uid, &audit_decision_id, &audit_broker_id,
            &audit_account_id, audit_status, audit_reason.as_deref(),
            Some(&audit_client_order_id), chrono::Utc::now().timestamp_millis(), &audit_payload_for_task,
        ).await;
    });
    let response = Response::from_parts(response_parts, axum::body::Body::from(response_bytes));
    let approval_status = if response.status().is_success() { "dispatch_accepted" } else { "execution_blocked" };
    if let Err(error) = approval_collection.update_one(
        doc! { "owner_uid": &owner_uid, "client_order_id": &submission.order.client_order_id },
        doc! { "$set": { "status": approval_status, "execution_http_status": response.status().as_u16() as i32, "updated_at_ms": chrono::Utc::now().timestamp_millis() } },
        None,
    ).await {
        tracing::error!(error=%error, owner_uid=%owner_uid, client_order_id=%submission.order.client_order_id,
            "portfolio risk approval execution status update failed");
    }
    response

    }.await;
    if let Some(lock_heartbeat) = lock_heartbeat {
        lock_heartbeat.abort();
        let _ = lock_heartbeat.await;
        release_owner_portfolio_risk_lock(&state, &owner_uid, &lock_id).await;
    }
    response
}

#[cfg(test)]
mod tests {
    #[test]
    fn protection_confirmation_requires_exact_fresh_provider_state_and_preserves_existing_stop() {
        use crate::broker_contract::{BrokerPositionSnapshot,OrderSide};
        let position=|stop_loss:Option<Decimal>,observed_at_ms:i64| BrokerPositionSnapshot {
            broker_id:"broker-a".into(),account_id:"account-a".into(),position_id:"position-a".into(),
            instrument_id:"EURUSD".into(),side:OrderSide::Buy,quantity:Decimal::ONE,
            entry_price:Decimal::new(100,2),mark_price:Decimal::new(101,2),
            unrealized_pnl:Decimal::ZERO,stop_loss,take_profit:None,observed_at_ms,
        };
        let before=position(Some(Decimal::new(99,2)),10_000);
        assert!(broker_snapshot_confirms_protection(
            &before,&position(Some(Decimal::new(100,2)),10_500),"broker-a","account-a",
            Some(Decimal::new(100,2)),None,11_000,
        ));
        assert!(!broker_snapshot_confirms_protection(
            &before,&position(None,10_500),"broker-a","account-a",
            None,None,11_000,
        ));
        assert!(!broker_snapshot_confirms_protection(
            &before,&position(Some(Decimal::new(98,2)),10_500),"broker-a","account-a",
            None,None,11_000,
        ));
        assert!(!broker_snapshot_confirms_protection(
            &before,&position(Some(Decimal::new(100,2)),1_000),"broker-a","account-a",
            Some(Decimal::new(100,2)),None,11_000,
        ));
        assert!(!broker_snapshot_confirms_protection(
            &before,&position(Some(Decimal::new(100,2)),10_500),"other-broker","account-a",
            Some(Decimal::new(100,2)),None,11_000,
        ));
    }

    #[test]
    fn protective_stop_must_strictly_tighten_in_position_direction() {
        use crate::broker_contract::OrderSide;
        assert!(protective_stop_tightens(&OrderSide::Buy,Some(Decimal::new(100,2)),Decimal::new(101,2)));
        assert!(!protective_stop_tightens(&OrderSide::Buy,Some(Decimal::new(100,2)),Decimal::new(100,2)));
        assert!(!protective_stop_tightens(&OrderSide::Buy,Some(Decimal::new(100,2)),Decimal::new(99,2)));
        assert!(protective_stop_tightens(&OrderSide::Sell,Some(Decimal::new(100,2)),Decimal::new(99,2)));
        assert!(!protective_stop_tightens(&OrderSide::Sell,Some(Decimal::new(100,2)),Decimal::new(100,2)));
        assert!(!protective_stop_tightens(&OrderSide::Sell,Some(Decimal::new(100,2)),Decimal::new(101,2)));
    }


    use super::*;

    fn decision(symbol: &str, action: &str) -> Document {
        doc! {
            "decision_id":"decision-1",
            "strategy_key":"qoin-vector-baseline",
            "model_version":crate::state_paced::DEFAULT_MODEL_VERSION,
            "symbol":symbol,
            "venue":"test-venue",
            "decision":action,
            "size":1.0,
            "window_end_ms":100_000_i64
        }
    }

    fn account_mechanics_record(owner: &str, account: &str, edge_id: &str) -> Document {
        let worker = crate::instrument_workers::InstrumentWorkerKey {
            owner: owner.to_owned(),
            broker: "exness".to_owned(),
            account: account.to_owned(),
            instrument: "EURUSD".to_owned(),
        };
        doc! {
            "_id": format!("decision-{account}"),
            "owner_uid": owner,
            "broker_id": "exness",
            "account_id": account,
            "instrument_id": "EURUSD",
            "venue_id": "exness-fx",
            "event_time_ms": 100_000_i64,
            "schema_fingerprint": "schema-v1",
            "hierarchy_workflow_id": crate::instrument_workers::adaptive_mechanics_workflow_id(&worker),
            "decision_source": "completed_window",
            "edge_execution_eligible": true,
            "decision": {
                "action": "buy",
                "schema_fingerprint": "schema-v1",
                "evidence_readiness": { "ready": true }
            },
            "edge_lifecycle": {
                "edge_id": edge_id,
                "instrument_id": "EURUSD",
                "venue_id": "exness-fx",
                "schema_fingerprint": "schema-v1",
                "relationship_fingerprint": format!("relationship-{account}"),
                "model_version": crate::adaptive_mechanics::ADAPTIVE_MECHANICS_MODEL_VERSION,
                "lifecycle_status": "DECISION_ELIGIBLE",
                "direction": "buy",
                "generation": 3_i64,
                "decision_eligible_at_ms": 90_000_i64,
                "last_event_time_ms": 100_000_i64,
                "expired_at_ms": mongodb::bson::Bson::Null,
                "invalidated_at_ms": mongodb::bson::Bson::Null,
            }
        }
    }

    #[test]
    fn reduce_only_exit_does_not_depend_on_live_entry_session_authority() {
        assert!(requires_live_entry_session(false));
        assert!(!requires_live_entry_session(true));
    }

    #[test]
    fn durable_live_session_identity_is_unique_per_owner_broker_account_instrument() {
        let first = crate::instrument_workers::InstrumentWorkerKey {
            owner: "owner-1".into(), broker: "exness".into(),
            account: "account-a".into(), instrument: "EURUSD".into(),
        };
        let second = crate::instrument_workers::InstrumentWorkerKey {
            owner: "owner-1".into(), broker: "exness".into(),
            account: "account-b".into(), instrument: "EURUSD".into(),
        };
        let other_instrument = crate::instrument_workers::InstrumentWorkerKey {
            owner: "owner-1".into(), broker: "exness".into(),
            account: "account-a".into(), instrument: "GBPUSD".into(),
        };
        assert_ne!(account_execution_session_id(&first), account_execution_session_id(&second));
        assert_ne!(account_execution_session_id(&first), account_execution_session_id(&other_instrument));
        assert_eq!(account_execution_session_id(&first), account_execution_session_id(&first));
    }

    #[test]
    fn same_instrument_account_mechanics_decisions_cannot_cross_authorize() {
        use crate::broker_contract::OrderSide;
        let first = account_mechanics_record("owner-1", "account-a", "edge-a");
        let second = account_mechanics_record("owner-1", "account-b", "edge-b");
        let first_key = crate::instrument_workers::InstrumentWorkerKey {
            owner: "owner-1".into(), broker: "exness".into(),
            account: "account-a".into(), instrument: "EURUSD".into(),
        };
        let second_key = crate::instrument_workers::InstrumentWorkerKey {
            owner: "owner-1".into(), broker: "exness".into(),
            account: "account-b".into(), instrument: "EURUSD".into(),
        };
        let first_link = account_mechanics_execution_link(
            &first, "owner-1", "exness", "account-a", "EURUSD", "exness-fx",
            &crate::instrument_workers::adaptive_mechanics_workflow_id(&first_key),
            OrderSide::Buy, 110_000, 60_000,
        ).unwrap();
        let second_link = account_mechanics_execution_link(
            &second, "owner-1", "exness", "account-b", "EURUSD", "exness-fx",
            &crate::instrument_workers::adaptive_mechanics_workflow_id(&second_key),
            OrderSide::Buy, 110_000, 60_000,
        ).unwrap();
        assert_ne!(first_link.edge_id, second_link.edge_id);
        assert_ne!(first_link.relationship_fingerprint, second_link.relationship_fingerprint);
        let mut causally_earlier_edge = first.clone();
        causally_earlier_edge.get_document_mut("edge_lifecycle").unwrap()
            .insert("decision_eligible_at_ms", 99_000_i64);
        causally_earlier_edge.get_document_mut("edge_lifecycle").unwrap()
            .insert("last_event_time_ms", 99_500_i64);
        assert!(account_mechanics_execution_link(
            &causally_earlier_edge, "owner-1", "exness", "account-a", "EURUSD",
            "exness-fx", &crate::instrument_workers::adaptive_mechanics_workflow_id(&first_key),
            OrderSide::Buy, 110_000, 60_000,
        ).is_ok(), "edge event may precede the completed window cutoff without losing causal validity");
        assert!(account_mechanics_execution_link(
            &first, "owner-1", "exness", "account-b", "EURUSD", "exness-fx",
            &crate::instrument_workers::adaptive_mechanics_workflow_id(&second_key),
            OrderSide::Buy, 110_000, 60_000,
        ).is_err());
        assert!(account_mechanics_execution_link(
            &second, "owner-1", "exness", "account-a", "EURUSD", "exness-fx",
            &crate::instrument_workers::adaptive_mechanics_workflow_id(&first_key),
            OrderSide::Buy, 110_000, 60_000,
        ).is_err());
    }


    #[test]
    fn position_close_is_not_reconciled_before_financial_accounting() {
        assert_eq!(position_operation_status_after_reconciliation("confirmed_closed"), "incomplete");
        assert_eq!(position_operation_status_after_reconciliation("partial_close_filled"), "incomplete");
        assert_eq!(position_operation_status_after_reconciliation("protection_confirmed"), "reconciled");
        assert_eq!(position_operation_status_after_reconciliation("provider_rejected"), "rejected");
    }

    #[test]
    fn live_release_approval_requires_an_explicit_true_value() {
        assert!(!live_release_approved(None));
        assert!(!live_release_approved(Some("")));
        assert!(!live_release_approved(Some("false")));
        assert!(!live_release_approved(Some("0")));
        assert!(!live_release_approved(Some("enabled")));
        assert!(live_release_approved(Some("true")));
        assert!(live_release_approved(Some("1")));
        assert!(live_release_approved(Some(" YES ")));
        assert!(live_release_approved(Some("on")));
    }

    #[test]
    fn owner_portfolio_risk_lock_is_mandatory_and_cannot_be_disabled() {
        assert_eq!(parse_owner_portfolio_risk_lock_enabled(None), Ok(true));
        assert_eq!(parse_owner_portfolio_risk_lock_enabled(Some("true")), Ok(true));
        assert_eq!(parse_owner_portfolio_risk_lock_enabled(Some("1")), Ok(true));
        assert!(parse_owner_portfolio_risk_lock_enabled(Some("0")).is_err());
        assert!(parse_owner_portfolio_risk_lock_enabled(Some("false")).is_err());
        assert!(parse_owner_portfolio_risk_lock_enabled(Some("sometimes")).is_err());
    }

    #[test]
    fn portfolio_risk_lock_heartbeat_runs_well_inside_the_lease_window() {
        assert!(i64::try_from(PORTFOLIO_RISK_LOCK_HEARTBEAT_SECONDS)
            .unwrap()
            .saturating_mul(2_000) < PORTFOLIO_RISK_LOCK_LEASE_MS);
    }

    #[test]
    fn durable_live_queue_retries_failed_exits_but_never_auto_retries_entries() {
        assert!(live_order_queue_should_retry(true, false));
        assert!(!live_order_queue_should_retry(true, true));
        assert!(!live_order_queue_should_retry(false, false));
        assert!(!live_order_queue_should_retry(false, true));
    }

    #[test]
    fn state_paced_client_order_id_is_stable_per_decision_and_account() {
        let first = deterministic_client_order_id("decision-1", "account-1").unwrap();
        let retry = deterministic_client_order_id("decision-1", "account-1").unwrap();
        let other_account = deterministic_client_order_id("decision-1", "account-2").unwrap();
        assert_eq!(first, retry);
        assert_ne!(first, other_account);
        assert!(deterministic_client_order_id("decision-1", &"a".repeat(256)).is_ok());
        assert!(deterministic_client_order_id("decision-1", &"a".repeat(257)).is_err());
        assert!(deterministic_client_order_id(&"d".repeat(512), "account-1").is_ok());
        assert!(deterministic_client_order_id(&"d".repeat(513), "account-1").is_err());
        assert_eq!(first.len(), 33);
        assert!(first.bytes().all(|byte| byte.is_ascii_alphanumeric()));
    }

    #[test]
    fn canonical_symbols_match_broker_aliases() {
        assert_eq!(canonical_symbol("OANDA:EUR_USD"), "EURUSD");
        assert_eq!(canonical_symbol("FX:EURUSD"), "EURUSD");
        assert_eq!(canonical_symbol("BTCUSDT"), "BTCUSDT");
    }

    #[test]
    fn only_fresh_matching_vector_entries_can_open_live_orders() {
        assert!(validate_decision_record(&decision("EURUSD", "BUY"), "decision-1", "FX:EURUSD",
            crate::broker_contract::OrderSide::Buy, 110_000, 60_000, true).is_ok());
        assert!(validate_decision_record(&decision("EURUSD", "SELL"), "decision-1", "FX:EURUSD",
            crate::broker_contract::OrderSide::Buy, 110_000, 60_000, true).is_err());
        assert!(validate_decision_record(&decision("EURUSD", "WAIT"), "decision-1", "FX:EURUSD",
            crate::broker_contract::OrderSide::Buy, 110_000, 60_000, true).is_err());
        assert!(validate_decision_record(&decision("EURUSD", "BUY"), "decision-1", "GBPUSD",
            crate::broker_contract::OrderSide::Buy, 110_000, 60_000, true).is_err());
        assert!(validate_decision_record(&decision("EURUSD", "BUY"), "decision-1", "FX:EURUSD",
            crate::broker_contract::OrderSide::Buy, 200_001, 60_000, true).is_err());
        let mut missing_daily_loss = decision("EURUSD", "BUY");
        missing_daily_loss.remove("risk_results");
        assert!(validate_decision_record(&missing_daily_loss, "decision-1", "FX:EURUSD",
            crate::broker_contract::OrderSide::Buy, 110_000, 60_000, true).is_ok());
        let mut missing_size = decision("EURUSD", "BUY");
        missing_size.insert("size", 0.0);
        assert!(validate_decision_record(&missing_size, "decision-1", "FX:EURUSD",
            crate::broker_contract::OrderSide::Buy, 110_000, 60_000, true).is_err());
        let shared_wait_diagnostic = decision("EURUSD", "WAIT");
        assert!(validate_decision_record(&shared_wait_diagnostic, "decision-1", "FX:EURUSD",
            crate::broker_contract::OrderSide::Buy, 110_000, 60_000, false).is_ok(),
            "a shared market diagnostic must not veto an independently validated account decision");
        let mut reduce_only_wait = decision("EURUSD", "WAIT");
        reduce_only_wait.insert("reduce_only", true);
        assert!(validate_decision_record(&reduce_only_wait, "decision-1", "FX:EURUSD",
            crate::broker_contract::OrderSide::Sell, 110_000, 60_000, true).is_ok(),
            "reduce-only exits must not depend on the shared learner's directional action");
    }

    fn aggregate_risk_fixtures(now_ms: i64) -> (
        crate::broker_contract::NormalizedOrder,
        crate::broker_contract::ExecutionPreflight,
        crate::broker_contract::InstrumentSpec,
        crate::broker_contract::BrokerQuote,
    ) {
        use crate::broker_contract::{AssetClass, OrderSide, OrderType, QuantityUnit};
        let instrument = crate::broker_contract::InstrumentSpec {
            instrument_id: "EURUSD".into(),
            broker_id: "test-broker".into(),
            venue_id: "test-fx".into(),
            broker_symbol: "EURUSD".into(),
            asset_class: AssetClass::Forex,
            base_currency: Some("EUR".into()),
            quote_currency: "USD".into(),
            settlement_currency: "USD".into(),
            quantity_unit: QuantityUnit::Lots,
            contract_multiplier: Decimal::from(100_000),
            tick_size: Decimal::new(1, 5),
            quantity_step: Decimal::new(1, 2),
            minimum_quantity: Decimal::new(1, 2),
            minimum_notional: None,
            price_currency_to_account_rate: Decimal::ONE,
            conversion_rate_observed_at_ms: now_ms - 500,
            derivative_definition: None,
        };
        let quote = crate::broker_contract::BrokerQuote {
            broker_id: "test-broker".into(),
            account_id: "account-1".into(),
            instrument_id: "EURUSD".into(),
            bid: Decimal::new(10_999, 4),
            ask: Decimal::new(11_001, 4),
            observed_at_ms: now_ms - 400,
        };
        let order = crate::broker_contract::NormalizedOrder {
            client_order_id: "test-order-1".into(),
            account_id: "account-1".into(),
            instrument_id: "EURUSD".into(),
            side: OrderSide::Buy,
            order_type: OrderType::Market,
            quantity: Decimal::new(1, 2),
            limit_price: None,
            stop_price: None,
            time_in_force: None,
            reduce_only: false,
        };
        let preflight = crate::broker_contract::ExecutionPreflight {
            protective_stop_price: Some(Decimal::new(109, 2)),
        };
        (order, preflight, instrument, quote)
    }

    #[test]
    fn account_local_stop_is_bound_to_equity_contract_and_timing_calibration() {
        use crate::broker_contract::{BrokerAccountSnapshot, OrderSide, PortfolioRiskPolicy};
        let now_ms = 100_000_i64;
        let (mut order, _, instrument, quote) = aggregate_risk_fixtures(now_ms);
        let account = BrokerAccountSnapshot {
            broker_id: "test-broker".into(),
            account_id: "account-1".into(),
            account_currency: "USD".into(),
            balance: Some(Decimal::from(10_000)),
            account_healthy: true,
            trading_enabled: true,
            equity: Decimal::from(10_000),
            available_margin: Decimal::from(10_000),
            gross_exposure: Decimal::ZERO,
            daily_realized_pnl: Decimal::ZERO,
            daily_unrealized_pnl: Decimal::ZERO,
            open_positions: 0,
            pending_orders: 0,
            observed_at_ms: now_ms - 100,
        };
        let policy = PortfolioRiskPolicy::default();
        let (buy_stop, risk_budget, _) = account_local_protective_stop_price(
            &order, &quote, &instrument, &account, &policy, 100.0,
        ).unwrap();
        assert!(buy_stop < quote.bid);
        let buy_loss = (quote.bid - buy_stop) * order.quantity
            * instrument.contract_multiplier * instrument.price_currency_to_account_rate;
        assert!(buy_loss <= risk_budget);
        order.side = OrderSide::Sell;
        let (sell_stop, sell_budget, _) = account_local_protective_stop_price(
            &order, &quote, &instrument, &account, &policy, 100.0,
        ).unwrap();
        assert!(sell_stop > quote.ask);
        let sell_loss = (sell_stop - quote.ask) * order.quantity
            * instrument.contract_multiplier * instrument.price_currency_to_account_rate;
        assert!(sell_loss <= sell_budget);
        assert!(account_local_protective_stop_price(
            &order, &quote, &instrument, &account, &policy, 0.0,
        ).is_err());
    }

    #[test]
    fn adaptive_opportunity_requires_current_persisted_matching_edge_eligibility() {
        let mut opportunity = doc! {
            "strategy_version": "adaptive-mechanics-v1",
            "decision": "BUY",
            "adaptive_mechanics": {
                "edge_execution_eligible": true,
                "edge_lifecycle": {
                    "edge_id": "edge-1", "generation": 2_i64,
                    "instrument_id": "fx:EURUSD", "venue_id": "exness",
                    "direction": "buy", "schema_fingerprint": "schema-1",
                    "relationship_fingerprint": "relationship-1",
                    "model_version": "qoin-adaptive-temporal-v1",
                    "lifecycle_status": "DECISION_ELIGIBLE",
                    "decision_eligible_at_ms": 10_000_i64,
                    "last_event_time_ms": 10_500_i64,
                    "expired_at_ms": mongodb::bson::Bson::Null,
                    "invalidated_at_ms": mongodb::bson::Bson::Null,
                }
            }
        };
        let link = adaptive_opportunity_execution_link(
            &opportunity, "EURUSD", "exness",
            crate::broker_contract::OrderSide::Buy, 11_000, 2_000,
        ).unwrap().unwrap();
        assert_eq!(link.edge_id, "edge-1");
        assert_eq!(link.generation, 2);
        assert_eq!(link.relationship_fingerprint, "relationship-1");
        assert_eq!(link.model_version, crate::adaptive_mechanics::ADAPTIVE_MECHANICS_MODEL_VERSION);
        assert!(adaptive_opportunity_execution_link(
            &opportunity, "EURUSD", "exness",
            crate::broker_contract::OrderSide::Sell, 11_000, 2_000,
        ).is_err());
        assert!(adaptive_opportunity_execution_link(
            &opportunity, "GBPUSD", "exness",
            crate::broker_contract::OrderSide::Buy, 11_000, 2_000,
        ).is_err());
        let mut expired = opportunity.clone();
        expired.get_document_mut("adaptive_mechanics").unwrap()
            .get_document_mut("edge_lifecycle").unwrap()
            .insert("expired_at_ms", 10_900_i64);
        assert!(adaptive_opportunity_execution_link(
            &expired, "EURUSD", "exness",
            crate::broker_contract::OrderSide::Buy, 11_000, 2_000,
        ).is_err());

        let mut stale = opportunity.clone();
        stale.get_document_mut("adaptive_mechanics").unwrap()
            .get_document_mut("edge_lifecycle").unwrap()
            .insert("last_event_time_ms", 5_000_i64);
        assert!(adaptive_opportunity_execution_link(
            &stale, "EURUSD", "exness",
            crate::broker_contract::OrderSide::Buy, 11_000, 2_000,
        ).is_err());

        let mut wait = opportunity.clone();
        wait.insert("decision", "WAIT");
        assert!(adaptive_opportunity_execution_link(
            &wait, "EURUSD", "exness",
            crate::broker_contract::OrderSide::Buy, 11_000, 2_000,
        ).is_err());

        opportunity.get_document_mut("adaptive_mechanics").unwrap()
            .insert("edge_execution_eligible", false);
        assert!(adaptive_opportunity_execution_link(
            &opportunity, "EURUSD", "exness",
            crate::broker_contract::OrderSide::Buy, 11_000, 2_000,
        ).is_err());
    }

    #[test]
    fn legacy_opportunities_do_not_require_adaptive_edge_metadata() {
        let opportunity = doc! { "strategy_version": "legacy-strategy" };
        assert_eq!(adaptive_opportunity_execution_link(
            &opportunity, "EURUSD", "exness",
            crate::broker_contract::OrderSide::Buy, 11_000, 2_000,
        ), Ok(None));
    }

    #[test]
    fn same_instrument_account_mechanics_decisions_cannot_cross_contaminate() {
        let record = |owner: &str, account: &str, action: &str, schema: &str| {
            let key = crate::instrument_workers::InstrumentWorkerKey {
                owner: owner.to_owned(),
                broker: "exness".to_owned(),
                account: account.to_owned(),
                instrument: "EURUSD".to_owned(),
            };
            doc! {
                "_id": format!("{owner}:{account}:EURUSD:100000"),
                "owner_uid": owner,
                "broker_id": "exness",
                "account_id": account,
                "instrument_id": "EURUSD",
                "venue_id": "exness",
                "event_time_ms": 100_000_i64,
                "schema_fingerprint": schema,
                "hierarchy_workflow_id": crate::instrument_workers::adaptive_mechanics_workflow_id(&key),
                "decision_source": "completed_window",
                "edge_execution_eligible": true,
                "edge_lifecycle": {
                    "edge_id": format!("edge-{account}"),
                    "instrument_id": "EURUSD",
                    "venue_id": "exness",
                    "schema_fingerprint": schema,
                    "relationship_fingerprint": format!("relationship-{account}"),
                    "model_version": crate::adaptive_mechanics::ADAPTIVE_MECHANICS_MODEL_VERSION,
                    "lifecycle_status": "DECISION_ELIGIBLE",
                    "generation": 1_i64,
                    "direction": action,
                    "decision_eligible_at_ms": 99_000_i64,
                    "last_event_time_ms": 100_000_i64,
                    "expired_at_ms": mongodb::bson::Bson::Null,
                    "invalidated_at_ms": mongodb::bson::Bson::Null
                },
                "decision": {
                    "action": action,
                    "schema_fingerprint": schema,
                    "evidence_readiness": { "ready": true }
                }
            }
        };
        let account_a = record("owner-a", "account-a", "buy", "schema-a");
        let account_b = record("owner-a", "account-b", "sell", "schema-b");
        let link_a = account_mechanics_execution_link(
            &account_a, "owner-a", "exness", "account-a", "EURUSD", "exness",
            "live-account:7:owner-a|6:exness|9:account-a|6:EURUSD",
            crate::broker_contract::OrderSide::Buy, 100_500, 60_000,
        ).unwrap();
        let link_b = account_mechanics_execution_link(
            &account_b, "owner-a", "exness", "account-b", "EURUSD", "exness",
            "live-account:7:owner-a|6:exness|9:account-b|6:EURUSD",
            crate::broker_contract::OrderSide::Sell, 100_500, 60_000,
        ).unwrap();
        assert_ne!(link_a.edge_id, link_b.edge_id);
        assert_ne!(link_a.relationship_fingerprint, link_b.relationship_fingerprint);
        assert_eq!(link_a.direction, "buy");
        assert_eq!(link_b.direction, "sell");
        assert!(account_mechanics_execution_link(
            &account_a, "owner-b", "exness", "account-b", "EURUSD", "exness",
            "live-account:7:owner-a|6:exness|9:account-b|6:EURUSD",
            crate::broker_contract::OrderSide::Sell, 100_500, 60_000,
        ).is_err());
        assert!(account_mechanics_execution_link(
            &account_b, "owner-a", "exness", "account-a", "EURUSD", "exness",
            "live-account:7:owner-a|6:exness|9:account-a|6:EURUSD",
            crate::broker_contract::OrderSide::Buy, 100_500, 60_000,
        ).is_err());
    }

    #[test]
    fn aggregate_risk_request_uses_fresh_matching_quote_and_protective_stop() {
        let now_ms = 100_000;
        let (order, preflight, instrument, quote) = aggregate_risk_fixtures(now_ms);
        let request = build_aggregate_risk_request(
            &order, &preflight, &instrument, &quote, now_ms,
        ).expect("fresh matching inputs should produce a risk request");
        assert_eq!(request.instrument_id, "EURUSD");
        assert_eq!(request.market_data_observed_at_ms, now_ms - 500);
        assert!(request.parent_notional_portfolio > Decimal::ZERO);
        assert!(request.maximum_loss_at_stop_portfolio > Decimal::ZERO);
        assert_eq!(request.additional_open_positions, 1);
        assert!(!request.reduce_only);
    }

    #[test]
    fn aggregate_risk_request_rejects_stale_future_and_mismatched_quotes() {
        let now_ms = 100_000;
        let (order, preflight, instrument, mut quote) = aggregate_risk_fixtures(now_ms);

        quote.observed_at_ms = now_ms - 5_001;
        assert!(build_aggregate_risk_request(&order, &preflight, &instrument, &quote, now_ms).is_err());

        quote.observed_at_ms = now_ms + 1;
        assert!(build_aggregate_risk_request(&order, &preflight, &instrument, &quote, now_ms).is_err());

        quote.observed_at_ms = now_ms - 400;
        quote.account_id = "another-account".into();
        assert!(build_aggregate_risk_request(&order, &preflight, &instrument, &quote, now_ms).is_err());

        quote.account_id = order.account_id.clone();
        quote.instrument_id = "GBPUSD".into();
        assert!(build_aggregate_risk_request(&order, &preflight, &instrument, &quote, now_ms).is_err());
    }

    #[test]
    fn aggregate_risk_request_allows_no_stop_but_rejects_a_wrong_side_stop() {
        let now_ms = 100_000;
        let (order, mut preflight, instrument, quote) = aggregate_risk_fixtures(now_ms);

        preflight.protective_stop_price = None;
        let request = build_aggregate_risk_request(&order, &preflight, &instrument, &quote, now_ms).unwrap();
        assert_eq!(request.maximum_loss_at_stop_portfolio, Decimal::ZERO);

        preflight.protective_stop_price = Some(Decimal::new(111, 2));
        assert!(build_aggregate_risk_request(&order, &preflight, &instrument, &quote, now_ms).is_err());
    }

    #[test]
    fn close_operation_recovery_requires_exact_opening_account_association() {
        let operation = doc! {
            "owner_uid":"owner-1","broker_id":"exness","account_id":"account-a",
            "position_id":"position-1","instrument_id":"EURUSD","opening_edge_id":"edge-a",
            "opening_pattern_key":"pattern-a","opening_model_version":"qoin-adaptive-temporal-v1",
            "opening_account_mechanics_decision_id":"decision-a",
            "opening_account_risk_plan_id":"decision-a","opening_schema_fingerprint":"schema-a",
            "opening_edge_generation":4_i64,"opening_session_generation":7_i64,
            "opening_worker_fencing_generation":11_i64,"association_fencing_generation":3_i64
        };
        let association = doc! {
            "owner_uid":"owner-1","broker_id":"exness","account_id":"account-a",
            "provider_position_id":"position-1","instrument_id":"EURUSD","opening_edge_id":"edge-a",
            "opening_pattern_key":"pattern-a","opening_model_version":"qoin-adaptive-temporal-v1",
            "account_mechanics_decision_id":"decision-a",
            "account_risk_plan_id":"decision-a","schema_fingerprint":"schema-a",
            "edge_generation":4_i64,"session_generation":7_i64,
            "worker_fencing_generation":11_i64,"association_fencing_generation":3_i64
        };
        assert!(close_operation_matches_opening_association(&operation, &association));
        let mut other_account = association.clone();
        other_account.insert("account_id", "account-b");
        assert!(!close_operation_matches_opening_association(&operation, &other_account));
        let mut other_schema = association.clone();
        other_schema.insert("schema_fingerprint", "schema-b");
        assert!(!close_operation_matches_opening_association(&operation, &other_schema));
        let mut stale_fence = association.clone();
        stale_fence.insert("association_fencing_generation", 4_i64);
        assert!(!close_operation_matches_opening_association(&operation, &stale_fence));
    }

    #[test]
    fn close_execution_reports_require_complete_ordered_identity_matched_fills() {
        use crate::broker_contract::BrokerExecutionReport;
        let report = |execution_id: &str, time: i64, fill: &str, cumulative: &str| BrokerExecutionReport {
            broker_id: "test-broker".into(),
            account_id: "account-1".into(),
            broker_order_id: "9001".into(),
            execution_id: execution_id.into(),
            cumulative_quantity: fill.parse().unwrap_or(Decimal::ZERO) + cumulative.parse::<Decimal>().unwrap_or(Decimal::ZERO),
            last_fill_quantity: fill.parse().unwrap_or(Decimal::ZERO),
            last_fill_price: Decimal::new(11000, 2),
            fee_amount: None,
            fee_currency: None,
            realized_pnl: None,
            provider_position_id: Some("position-1".into()),
            event_time_ms: time,
        };
        let first = report("deal-1", 1_100, "0.04", "0");
        let second = report("deal-2", 1_200, "0.06", "0.04");
        let reports = vec![first.clone(), second.clone()];
        assert_eq!(
            summarize_close_execution_reports(&reports, "test-broker", "account-1", "position-1", "9001", 1_000, 1_300).unwrap(),
            Decimal::new(10, 2)
        );
        assert!(summarize_close_execution_reports(
            &reports, "test-broker", "account-1", "another-position", "9001", 1_000, 1_300,
        ).is_err());
        assert!(summarize_close_execution_reports(&reports, "test-broker", "another-account", "position-1", "9001", 1_000, 1_300).is_err());
        assert!(summarize_close_execution_reports(&reports, "test-broker", "account-1", "position-1", "9001", 1_150, 1_300).is_err());
        let mut missing_position_id = reports.clone();
        missing_position_id[0].provider_position_id = None;
        assert!(summarize_close_execution_reports(
            &missing_position_id, "test-broker", "account-1", "position-1", "9001", 1_000, 1_300,
        ).is_err());
        let duplicate = vec![first.clone(), first];
        assert!(summarize_close_execution_reports(&duplicate, "test-broker", "account-1", "position-1", "9001", 1_000, 1_300).is_err());
        let out_of_order = vec![second.clone(), report("deal-3", 1_150, "0.01", "0.10")];
        assert!(summarize_close_execution_reports(&out_of_order, "test-broker", "account-1", "position-1", "9001", 1_000, 1_300).is_err());
    }


}


#[cfg(test)]
mod position_operation_reconciliation_gate_tests {
    use super::*;

    #[test]
    fn protective_stop_updates_must_tighten_and_be_freshly_confirmed() {
        use crate::broker_contract::{BrokerPositionSnapshot, OrderSide};
        let buy_old: Decimal = "1.0800".parse().unwrap();
        let sell_old: Decimal = "1.1200".parse().unwrap();
        assert!(protective_stop_tightens(&OrderSide::Buy, Some(buy_old), "1.0810".parse().unwrap()));
        assert!(!protective_stop_tightens(&OrderSide::Buy, Some(buy_old), "1.0790".parse().unwrap()));
        assert!(protective_stop_tightens(&OrderSide::Sell, Some(sell_old), "1.1190".parse().unwrap()));
        assert!(!protective_stop_tightens(&OrderSide::Sell, Some(sell_old), "1.1210".parse().unwrap()));

        let before = BrokerPositionSnapshot {
            broker_id:"mock".into(), account_id:"account-1".into(),
            position_id:"position-1".into(), instrument_id:"EURUSD".into(),
            side:OrderSide::Buy, quantity:Decimal::ONE,
            entry_price:"1.1000".parse().unwrap(), mark_price:"1.1100".parse().unwrap(),
            unrealized_pnl:Decimal::ZERO, stop_loss:Some(buy_old), take_profit:None,
            observed_at_ms:9_000,
        };
        let mut after = before.clone();
        after.stop_loss = Some("1.0810".parse().unwrap());
        after.observed_at_ms = 10_000;
        assert!(broker_snapshot_confirms_protection(
            &before,&after,"mock","account-1",Some("1.0810".parse().unwrap()),None,10_100,
        ));
        after.stop_loss = Some("1.0790".parse().unwrap());
        assert!(!broker_snapshot_confirms_protection(
            &before,&after,"mock","account-1",Some("1.0810".parse().unwrap()),None,10_100,
        ));
        after.stop_loss = Some("1.0810".parse().unwrap());
        after.observed_at_ms = 1;
        assert!(!broker_snapshot_confirms_protection(
            &before,&after,"mock","account-1",Some("1.0810".parse().unwrap()),None,10_100,
        ));
    }

    #[test]
    fn incomplete_close_accounting_states_are_revisited() {
        for status in [
            "dispatching", "unknown", "accepted", "incomplete", "reconciliation_required",
            "still_open", "partial_close_requires_fill_reconciliation", "partial_close_incomplete",
            "close_fill_exceeds_requested_volume", "position_closed_but_fill_quantity_mismatch",
            "position_quantity_not_converged", "accounting_pending", "provider_pending",
            "provider_status_unavailable",
        ] {
            assert!(position_operation_requires_reconciliation(status, "position_close"), "{status}");
        }
        assert!(!position_operation_requires_reconciliation("settled", "position_close"));
        assert!(!position_operation_requires_reconciliation("rejected", "position_close"));
        assert!(!position_operation_requires_reconciliation("incomplete", "new_entry"));
    }
}
