//! Durable, owner-scoped controls for the existing live scanner worker.
//!
//! The scanner worker already owns market ingestion, adaptive decisions, risk checks,
//! broker-neutral dispatch and its MongoDB lease. This API exposes that durable worker
//! lifecycle to mobile/web clients without tying execution to a client connection.
use axum::{extract::State, http::{HeaderMap, StatusCode}, Json};
use mongodb::bson::{doc, Document};
use serde::Deserialize;
use std::collections::HashSet;
use crate::AppState;

const MAX_BROKERS: usize = 16;
const MAX_INSTRUMENTS: usize = 200;
const MAX_ACCOUNTS: usize = 50;

#[derive(Debug, Deserialize)]
pub(crate) struct StartSessionRequest {
    selected_broker_ids: Vec<String>,
    selected_instruments: Vec<String>,
    selected_account_ids: Option<Vec<String>>,
    scanner_instrument_scope: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct SessionCommand {
    command: String,
}

async fn owner(state: &AppState, headers: &HeaderMap) -> Result<String, StatusCode> {
    crate::handlers::authenticated_owner_uid(state, headers).await
}

fn normalized_unique(values: &[String], maximum: usize, uppercase: bool) -> Result<Vec<String>, StatusCode> {
    if values.is_empty() || values.len() > maximum { return Err(StatusCode::BAD_REQUEST); }
    let mut seen = HashSet::new();
    let mut output = Vec::with_capacity(values.len());
    for value in values {
        // Reject control characters before trimming: trim() would otherwise erase
        // leading/trailing newlines and allow ambiguous account/instrument input.
        if value.chars().any(|character| character.is_control() || character == '\\') { return Err(StatusCode::BAD_REQUEST); }
        let item = if uppercase { value.trim().to_ascii_uppercase() } else { value.trim().to_ascii_lowercase() };
        if item.is_empty() || item.len() > 128 || !seen.insert(item.clone()) {
            return Err(StatusCode::BAD_REQUEST);
        }
        output.push(item);
    }
    Ok(output)
}

fn normalize_account_keys(values: &[String]) -> Result<Vec<String>, StatusCode> {
    if values.is_empty() || values.len() > MAX_ACCOUNTS { return Err(StatusCode::BAD_REQUEST); }
    let mut seen = HashSet::new();
    let mut output = Vec::with_capacity(values.len());
    for value in values {
        // Check the original key before trim/split so control characters cannot
        // disappear at component boundaries.
        if value.chars().any(|character| character.is_control() || character == '\\') { return Err(StatusCode::BAD_REQUEST); }
        let (broker, account) = value.trim().split_once(':').ok_or(StatusCode::BAD_REQUEST)?;
        let broker = broker.trim().to_ascii_lowercase();
        let account = account.trim();
        if broker.is_empty() || account.is_empty() || broker.len() > 64 || account.len() > 128
            || account.chars().any(char::is_control) {
            return Err(StatusCode::BAD_REQUEST);
        }
        let key = format!("{broker}:{account}");
        if !seen.insert(key.clone()) { return Err(StatusCode::BAD_REQUEST); }
        output.push(key);
    }
    Ok(output)
}

/// Atomic owner-scoped start guard. The unique owner index makes a racing
/// upsert fail rather than allowing two requests to advance the same live session.
fn session_start_filter(owner_uid: &str) -> Document {
    doc! {
        "owner_uid": owner_uid,
        "live_session_state": { "$ne": "active" }
    }
}

pub(crate) fn spawn_status_reconciler(state: AppState) {
    tokio::spawn(async move {
        let controls: mongodb::Collection<Document> = state.database.collection("scanner_controls");
        loop {
            let now = chrono::Utc::now().timestamp_millis();
            let cursor = controls.find(
                doc! {
                    "desired_state": { "$in": ["paused", "stopped"] },
                    "status": { "$in": ["pausing", "stopping"] },
                    "$or": [
                        { "lease_expires_at_ms": { "$lte": now } },
                        { "lease_expires_at_ms": { "$exists": false } },
                        { "lease_expires_at_ms": mongodb::bson::Bson::Null }
                    ]
                },
                Some(mongodb::options::FindOptions::builder().limit(200).build()),
            ).await;
            match cursor {
                Ok(mut cursor) => {
                    use futures_util::TryStreamExt;
                    while let Ok(Some(item)) = cursor.try_next().await {
                        let Some(owner_uid) = item.get_str("owner_uid").ok() else { continue; };
                        let generation = item.get_i64("generation").unwrap_or_default();
                        let desired = item.get_str("desired_state").unwrap_or("stopped");
                        let final_status = if desired == "paused" { "paused" } else { "stopped" };
                        let _ = controls.update_one(
                            doc! {
                                "owner_uid": owner_uid,
                                "generation": generation,
                                "desired_state": desired,
                                "$or": [
                                    { "lease_expires_at_ms": { "$lte": now } },
                                    { "lease_expires_at_ms": { "$exists": false } },
                                    { "lease_expires_at_ms": mongodb::bson::Bson::Null }
                                ]
                            },
                            doc! { "$set": {
                                "status": final_status,
                                "lease_owner": mongodb::bson::Bson::Null,
                                "worker_instance": mongodb::bson::Bson::Null,
                                "updated_at_ms": now
                            }},
                            None,
                        ).await;
                    }
                }
                Err(error) => tracing::warn!(error=%error, "trading session status reconciliation query failed"),
            }
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        }
    });
}

pub(crate) async fn list(
    State(state): State<AppState>, headers: HeaderMap,
) -> Result<Json<serde_json::Value>, StatusCode> {
    let uid = owner(&state, &headers).await?;
    let controls: mongodb::Collection<Document> = state.database.collection("scanner_controls");
    let record = controls.find_one(doc! { "owner_uid": &uid }, None).await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    let Some(mut session) = record else {
        return Ok(Json(serde_json::json!({
            "items": [],
            "account_sessions": [],
            "live_queue": [],
            "live_alerts": [],
            "live_worker_heartbeats": [],
            "recovery_ready": false,
            "server_authoritative": true
        })));
    };
    // Never return internal lease ownership identifiers or provider credentials.
    session.remove("lease_owner");
    session.remove("worker_instance");
    session.remove("credentials");
    session.remove("api_key");
    session.remove("secret");
    let account_sessions: mongodb::Collection<Document> = state.database.collection("live_account_execution_sessions");
    let mut cursor = account_sessions.find(
        doc! { "owner_uid": &uid },
        Some(mongodb::options::FindOptions::builder()
            .sort(doc! { "updated_at_ms": -1_i32 }).limit(250).build()),
    ).await.map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    use futures_util::TryStreamExt;
    let mut account_items = Vec::new();
    while let Some(mut item) = cursor.try_next().await.map_err(|_| StatusCode::SERVICE_UNAVAILABLE)? {
        item.remove("scanner_lease_owner");
        item.remove("scanner_lease_generation");
        item.remove("worker_lease_owner");
        item.remove("worker_fencing_generation");
        account_items.push(item);
    }
    // Owner-scoped queue and alert visibility. Internal lease owner/generation
    // fields and provider credentials are deliberately excluded from this API.
    let queue = state.database.collection::<Document>("live_order_intent_queue");
    let mut queue_cursor = queue.find(
        doc! { "owner_uid": &uid },
        Some(mongodb::options::FindOptions::builder()
            .sort(doc! { "updated_at_ms": -1_i32 }).limit(100).build()),
    ).await.map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    let mut live_queue = Vec::new();
    while let Some(mut item) = queue_cursor.try_next().await.map_err(|_| StatusCode::SERVICE_UNAVAILABLE)? {
        item.remove("lease_owner");
        item.remove("lease_generation");
        item.remove("submission");
        item.remove("dispatch_response");
        item.remove("provider_execution_reports");
        item.remove("provider_position_inventory");
        live_queue.push(item);
    }
    let alerts = state.database.collection::<Document>("live_session_alerts");
    let mut alert_cursor = alerts.find(
        doc! { "owner_uid": &uid, "status": { "$in": ["active", "acknowledged"] } },
        Some(mongodb::options::FindOptions::builder()
            .sort(doc! { "created_at_ms": -1_i32 }).limit(100).build()),
    ).await.map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    let mut live_alerts = Vec::new();
    while let Some(mut item) = alert_cursor.try_next().await.map_err(|_| StatusCode::SERVICE_UNAVAILABLE)? {
        item.remove("worker_id");
        item.remove("lease_owner");
        live_alerts.push(item);
    }
    let workers = state.database.collection::<Document>("live_order_queue_workers");
    let mut worker_cursor = workers.find(
        doc! {},
        Some(mongodb::options::FindOptions::builder()
            .sort(doc! { "heartbeat_at_ms": -1_i32 }).limit(10).build()),
    ).await.map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    let mut live_worker_heartbeats = Vec::new();
    let mut worker_heartbeat_active = false;
    while let Some(item) = worker_cursor.try_next().await.map_err(|_| StatusCode::SERVICE_UNAVAILABLE)? {
        let lease_expires_at_ms = item.get_i64("lease_expires_at_ms").unwrap_or_default();
        let heartbeat_at_ms = item.get_i64("heartbeat_at_ms").unwrap_or_default();
        let active = lease_expires_at_ms > chrono::Utc::now().timestamp_millis()
            && heartbeat_at_ms > 0;
        worker_heartbeat_active |= active;
        live_worker_heartbeats.push(serde_json::json!({
            "status": if active { "active" } else { "expired" },
            "heartbeat_at_ms": heartbeat_at_ms,
            "lease_expires_at_ms": lease_expires_at_ms
        }));
    }
    let queue_clear = live_queue.iter().all(|item|
        !matches!(item.get_str("status").ok(), Some("reconciliation_required" | "processing" | "unknown"))
    );
    let recovery_ready = queue_clear && live_alerts.is_empty() && worker_heartbeat_active;
    Ok(Json(serde_json::json!({
        "items": [session],
        "account_sessions": account_items,
        "live_queue": live_queue,
        "live_alerts": live_alerts,
        "live_worker_heartbeats": live_worker_heartbeats,
        "worker_heartbeat_active": worker_heartbeat_active,
        "recovery_ready": recovery_ready,
        "server_authoritative": true
    })))
}

pub(crate) async fn start(
    State(state): State<AppState>, headers: HeaderMap, Json(input): Json<StartSessionRequest>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    let uid = owner(&state, &headers).await?;
    let mut brokers = normalized_unique(&input.selected_broker_ids, MAX_BROKERS, false)?;
    let instruments = normalized_unique(&input.selected_instruments, MAX_INSTRUMENTS, true)?;
    let scope = input.scanner_instrument_scope.as_deref().unwrap_or("selected_only");
    if !matches!(scope, "selected_only" | "discover_more") { return Err(StatusCode::BAD_REQUEST); }

    // The server-persisted Settings are canonical. A client cannot broaden its
    // live broker, instrument or account scope by editing this start request.
    let preferences: mongodb::Collection<Document> = state.database.collection("trading_preferences");
    let saved = preferences.find_one(doc! { "owner_uid": &uid }, None).await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?.ok_or(StatusCode::CONFLICT)?;
    if !saved.get_bool("scanner_enabled").unwrap_or(false)
        || saved.get_array("phase_durations_minutes").map(|values| values.is_empty()).unwrap_or(true) {
        return Err(StatusCode::CONFLICT);
    }
    let saved_brokers = saved.get_array("selected_broker_ids").map_err(|_| StatusCode::CONFLICT)?
        .iter().filter_map(|value| value.as_str().map(|v| v.trim().to_ascii_lowercase())).collect::<Vec<_>>();
    let saved_instruments = saved.get_array("selected_instruments").map_err(|_| StatusCode::CONFLICT)?
        .iter().filter_map(|value| value.as_str().map(|v| v.trim().to_ascii_uppercase())).collect::<Vec<_>>();
    let saved_scope = saved.get_str("scanner_instrument_scope").unwrap_or("selected_only");
    let mut saved_brokers = saved_brokers;
    let mut saved_instruments = saved_instruments;
    let mut requested_brokers = brokers.clone();
    let mut requested_instruments = instruments.clone();
    saved_brokers.sort();
    saved_instruments.sort();
    requested_brokers.sort();
    requested_instruments.sort();
    if requested_brokers != saved_brokers || requested_instruments != saved_instruments || scope != saved_scope {
        return Err(StatusCode::CONFLICT);
    }
    let purpose_selections: mongodb::Collection<Document> = state.database.collection("broker_account_purpose_selections");
    let live_selection = purpose_selections.find_one(
        doc! { "owner_uid": &uid, "purpose": "live_trading", "configured": true }, None,
    ).await.map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?.ok_or(StatusCode::CONFLICT)?;
    let saved_accounts = live_selection.get_array("accounts").map_err(|_| StatusCode::CONFLICT)?
        .iter().filter_map(|value| value.as_document())
        .filter_map(|account| Some(format!("{}:{}", account.get_str("broker_id").ok()?, account.get_str("account_id").ok()?)))
        .collect::<Vec<_>>();
    let accounts = normalize_account_keys(&saved_accounts)?;
    if let Some(requested) = input.selected_account_ids.as_deref() {
        if !requested.is_empty() {
            let mut requested_accounts = normalize_account_keys(requested)?;
            let mut authoritative_accounts = accounts.clone();
            requested_accounts.sort();
            authoritative_accounts.sort();
            if requested_accounts != authoritative_accounts { return Err(StatusCode::CONFLICT); }
        }
    }
    for key in &accounts {
        if let Some((broker_id, _)) = key.split_once(':') {
            if !brokers.iter().any(|selected| selected == broker_id) {
                brokers.push(broker_id.to_owned());
            }
        }
    }

    // Validate every selected account against this authenticated owner before
    // changing the durable desired state. Never trust a client-supplied owner ID.
    let mut account_pairs = Vec::with_capacity(accounts.len());
    for key in &accounts {
        let (broker_id, account_id) = key.split_once(':').ok_or(StatusCode::BAD_REQUEST)?;
        if broker_id.is_empty() || account_id.is_empty()
            || !brokers.iter().any(|selected| selected == broker_id) {
            return Err(StatusCode::BAD_REQUEST);
        }
        account_pairs.push(doc! { "broker_id": broker_id, "account_id": account_id });
    }
    for key in &accounts {
        let (broker_id, account_id) = key.split_once(':').ok_or(StatusCode::BAD_REQUEST)?;
        let selected_for_live = crate::broker_account_management::account_is_selected_for_purpose(
            &state.database, &uid, "live_trading", broker_id, account_id,
        ).await.map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
        if !selected_for_live { return Err(StatusCode::FORBIDDEN); }
    }
    let account_filter = doc! {
        "owner_uid": &uid,
        "$or": account_pairs,
        "account_type": "live",
        "status": "active",
        "account_verified": true,
        "provider_account_healthy": true,
        "trading_enabled": true
    };
    let found = state.broker_accounts.count_documents(account_filter, None).await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    if found != accounts.len() as u64 { return Err(StatusCode::FORBIDDEN); }

    let owner_controls: mongodb::Collection<Document> = state.database.collection("owner_trading_controls");
    if owner_controls.find_one(doc! { "owner_uid": &uid, "enabled": false }, None).await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?.is_some() {
        return Err(StatusCode::FORBIDDEN);
    }
    let now = chrono::Utc::now().timestamp_millis();
    let controls: mongodb::Collection<Document> = state.database.collection("scanner_controls");
    let existing = controls.find_one(doc! { "owner_uid": &uid }, None).await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    if existing.as_ref().and_then(|d| d.get_str("live_session_state").ok()) == Some("active") {
        return Err(StatusCode::CONFLICT);
    }

    // A long-press starts discovery first. It must not activate Live merely
    // because the user pressed the control: only a fresh, validated Archive
    // opportunity carrying an explicit engine START can advance to Live.
    let archive_now_ms = chrono::Utc::now().timestamp_millis();
    let archive_fresh_cutoff_ms = archive_now_ms.saturating_sub(120_000_i64);
    let opportunities: mongodb::Collection<Document> = state.database.collection("instrument_opportunities");
    let start_candidate = opportunities.find_one(doc! {
        "owner_uid": &uid,
        "status": "active",
        "validation_state": "validated",
        "edge_validated": true,
        "cost_model_verified": true,
        "risk_approved": true,
        "net_edge_bps": { "$gt": 0.0 },
        "decision": { "$in": ["BUY", "SELL"] },
        "native_symbol": { "$in": &instruments },
        "engine_action": "START",
        "live_timing_eligible": true,
        "signal_ts_ms": { "$gte": archive_fresh_cutoff_ms, "$lte": archive_now_ms + 5_000_i64 },
        "validation_evidence_observed_at_ms": { "$gte": archive_fresh_cutoff_ms, "$lte": archive_now_ms },
        "validation_evidence_expires_at_ms": { "$gt": archive_now_ms },
        "expires_at_ms": { "$gt": archive_now_ms },
        "execution_authorized": false
    }, Some(mongodb::options::FindOneOptions::builder()
        .sort(doc! { "signal_ts_ms": -1_i32 })
        .projection(doc! { "_id": 1, "instrument_id": 1, "signal_ts_ms": 1, "engine_action": 1 })
        .build())).await.map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;

    // Ensure Scanner discovery is running independently of Live. Preserve the
    // configured scope and all owner/account settings; this update grants no
    // broker-order authority.
    if existing.as_ref().and_then(|d| d.get_str("desired_state").ok()) != Some("running") {
        controls.update_one(
            doc! { "owner_uid": &uid },
            doc! { "$set": {
                "desired_state": "running",
                "status": "requested",
                "scanner_worker": "requested",
                "live_scanner_enabled": true,
                "live_trading_enabled": false,
                "live_session_state": "inactive",
                "live_session_status": "waiting",
                "execution_enabled": false,
                "execution_mode": "disabled",
                "updated_at_ms": archive_now_ms
            }},
            Some(mongodb::options::UpdateOptions::builder().upsert(true).build()),
        ).await.map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    }
    let Some(start_candidate) = start_candidate else {
        return Ok(Json(serde_json::json!({
            "accepted": true,
            "status": "waiting",
            "live_session_state": "inactive",
            "scanner_desired_state": "running",
            "execution_enabled": false,
            "execution_mode": "disabled",
            "message": "Scanner is running. Waiting for a fresh, validated Archive opportunity with an explicit engine START; no broker entry is authorized."
        })));
    };

    let phase_durations = saved.get_array("phase_durations_minutes").map_err(|_| StatusCode::CONFLICT)?.clone();
    let phase_count = phase_durations.len() as i64;
    let total_duration_minutes = phase_durations.iter().filter_map(|value| value.as_i64()).sum::<i64>();
    let result = controls.find_one_and_update(
        session_start_filter(&uid),
        doc! {
            "$set": {
                "owner_uid": &uid,
                "selected_broker_ids": &brokers,
                "selected_instruments": &instruments,
                "selected_account_ids": &accounts,
                "phase_durations_minutes": phase_durations,
                "phase_count": phase_count,
                "total_duration_minutes": total_duration_minutes,
                "scanner_version": "multi-asset-v1",
                "live_scanner_enabled": true,
                "live_trading_enabled": true,
                "active_opportunities": 0_i64,
                "instruments_observed": 0_i64,
                "directional_signals_observed": 0_i64,
                "scanner_instrument_scope": scope,
                "desired_state": "running",
                "live_session_state": "active",
                "execution_enabled": true,
                "execution_mode": "live",
                "live_start_instrument_id": start_candidate.get_str("instrument_id").unwrap_or_default(),
                "live_start_archive_signal_ts_ms": start_candidate.get_i64("signal_ts_ms").unwrap_or_default(),
                "live_session_status": "starting",
                "last_error": mongodb::bson::Bson::Null,
                "requested_at_ms": now,
                "updated_at_ms": now
            },
            "$inc": { "generation": 1_i64 },
            "$setOnInsert": { "created_at_ms": now }
        },
        Some(mongodb::options::FindOneAndUpdateOptions::builder()
            .upsert(true)
            .return_document(mongodb::options::ReturnDocument::After)
            .build()),
    ).await;
    let result = match result {
        Ok(Some(document)) => document,
        Ok(None) => return Err(StatusCode::CONFLICT),
        Err(error) => {
            // A concurrent request may have won the unique owner-scoped upsert.
            // Report a state conflict rather than falsely acknowledging a second start.
            let already_running = controls.find_one(
                doc! { "owner_uid": &uid, "live_session_state": "active" }, None,
            ).await.map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?.is_some();
            if already_running { return Err(StatusCode::CONFLICT); }
            tracing::error!(error=%error, owner_uid=%uid, "durable scanner session start failed");
            return Err(StatusCode::SERVICE_UNAVAILABLE);
        }
    };

    let account_sessions: mongodb::Collection<Document> = state.database.collection("live_account_execution_sessions");
    account_sessions.update_many(
        doc! { "owner_uid": &uid },
        doc! { "$set": {
            "session_state": "active",
            "session_generation": result.get_i64("generation").unwrap_or_default(),
            "updated_at_ms": now,
        }},
        None,
    ).await.map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;

    Ok(Json(serde_json::json!({
        "session": {
            "owner_uid": uid,
            "generation": result.get_i64("generation").unwrap_or_default(),
            "status": "starting",
            "desired_state": "running",
            "requested_at_ms": now,
            "selected_broker_ids": brokers,
            "selected_instruments": instruments,
            "selected_account_ids": accounts,
            "scanner_instrument_scope": scope
        },
        "accepted": true,
        "message": "The durable session request is stored. The backend scanner worker must acquire its lease and report scanning before the session is considered active."
    })))
}

pub(crate) async fn command(
    State(state): State<AppState>, headers: HeaderMap, Json(input): Json<SessionCommand>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    let uid = owner(&state, &headers).await?;
    let command = input.command.trim().to_ascii_lowercase();
    if !matches!(command.as_str(), "pause" | "resume" | "stop" | "emergency_stop") {
        return Err(StatusCode::BAD_REQUEST);
    }
    let controls: mongodb::Collection<Document> = state.database.collection("scanner_controls");
    let existing = controls.find_one(doc! { "owner_uid": &uid }, None).await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
        .ok_or(StatusCode::NOT_FOUND)?;
    let now = chrono::Utc::now().timestamp_millis();
    let (desired, enabled, status) = match command.as_str() {
        "pause" => ("running", false, "pausing"),
        "resume" => ("running", true, "starting"),
        "stop" => ("running", false, "stopping"),
        "emergency_stop" => ("running", false, "emergency_stopped"),
        _ => unreachable!(),
    };
    if command == "resume" {
        for field in ["selected_broker_ids", "selected_instruments", "selected_account_ids"] {
            if existing.get_array(field).map(|v| v.is_empty()).unwrap_or(true) {
                return Err(StatusCode::CONFLICT);
            }
        }
    }
    if command == "resume" {
        let owner_controls: mongodb::Collection<Document> = state.database.collection("owner_trading_controls");
        if owner_controls.find_one(doc! { "owner_uid": &uid, "enabled": false }, None).await
            .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?.is_some() {
            return Err(StatusCode::FORBIDDEN);
        }
        let brokers = existing.get_array("selected_broker_ids").map_err(|_| StatusCode::CONFLICT)?
            .iter().filter_map(|value| value.as_str().map(|v| v.to_owned())).collect::<Vec<_>>();
        let instruments = existing.get_array("selected_instruments").map_err(|_| StatusCode::CONFLICT)?
            .iter().filter_map(|value| value.as_str().map(|v| v.to_owned())).collect::<Vec<_>>();
        let account_keys = existing.get_array("selected_account_ids").map_err(|_| StatusCode::CONFLICT)?
            .iter().filter_map(|value| value.as_str().map(|v| v.to_owned())).collect::<Vec<_>>();
        let mut account_pairs = Vec::new();
        for key in &account_keys {
            let (broker_id, account_id) = key.split_once(':').ok_or(StatusCode::CONFLICT)?;
            let selected = crate::broker_account_management::account_is_selected_for_purpose(
                &state.database, &uid, "live_trading", broker_id, account_id,
            ).await.map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
            if !selected { return Err(StatusCode::FORBIDDEN); }
            account_pairs.push(doc! { "broker_id": broker_id, "account_id": account_id });
        }
        let healthy_accounts = state.broker_accounts.count_documents(doc! {
            "owner_uid": &uid,
            "broker_id": { "$in": brokers },
            "$or": account_pairs,
            "account_type": "live",
            "status": "active",
            "account_verified": true,
            "provider_account_healthy": true,
            "trading_enabled": true
        }, None).await.map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
        if healthy_accounts != account_keys.len() as u64 || instruments.is_empty() {
            return Err(StatusCode::FORBIDDEN);
        }
        let preferences: mongodb::Collection<Document> = state.database.collection("trading_preferences");
        let saved = preferences.find_one(doc! { "owner_uid": &uid, "scanner_enabled": true }, None).await
            .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?.ok_or(StatusCode::CONFLICT)?;
        let configured_instruments = saved.get_array("selected_instruments").map_err(|_| StatusCode::CONFLICT)?;
        let mut saved_symbols = configured_instruments.iter().filter_map(|value| value.as_str().map(str::to_owned)).collect::<Vec<_>>();
        let mut session_symbols = instruments;
        saved_symbols.sort();
        session_symbols.sort();
        if saved_symbols != session_symbols { return Err(StatusCode::CONFLICT); }
    }
    if command == "emergency_stop" {
        let owner_controls: mongodb::Collection<Document> = state.database.collection("owner_trading_controls");
        owner_controls.update_one(
            doc! { "owner_uid": &uid },
            doc! { "$set": { "owner_uid": &uid, "enabled": false, "updated_at_ms": now, "reason": "user_emergency_stop" } },
            Some(mongodb::options::UpdateOptions::builder().upsert(true).build()),
        ).await.map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    }
    let updated = controls.find_one_and_update(
        doc! { "owner_uid": &uid },
        doc! {
            "$set": {
                "live_session_state": if enabled { "active" } else if command == "pause" { "paused" } else { "stopped" },
                "execution_enabled": enabled,
                "execution_mode": if enabled { "live" } else { "disabled" },
                "live_session_status": if enabled { "starting" } else if command == "pause" { "paused" } else { "stopped" },
                "updated_at_ms": now,
                "last_command": &command,
                "last_command_at_ms": now
            },
            "$inc": { "generation": 1_i64 }
        },
        Some(mongodb::options::FindOneAndUpdateOptions::builder()
            .return_document(mongodb::options::ReturnDocument::After).build()),
    ).await.map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
        .ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
    let account_session_state = if enabled { "active" }
        else if command == "pause" { "paused" }
        else if command == "emergency_stop" { "emergency_stopped" }
        else { "stopped" };
    let account_sessions: mongodb::Collection<Document> = state.database.collection("live_account_execution_sessions");
    account_sessions.update_many(
        doc! { "owner_uid": &uid },
        doc! { "$set": {
            "session_state": account_session_state,
            "session_generation": updated.get_i64("generation").unwrap_or_default(),
            "updated_at_ms": now,
            "last_command": &command,
        }},
        None,
    ).await.map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    Ok(Json(serde_json::json!({
        "accepted": true,
        "session": {
            "generation": updated.get_i64("generation").unwrap_or_default(),
            "status": status,
            "desired_state": desired,
            "updated_at_ms": now
        }
    })))
}

#[cfg(test)]
mod tests {
    use super::normalized_unique;

    #[test]
    fn live_start_filter_allows_an_existing_scanner_but_excludes_an_active_live_session() {
        let filter = super::session_start_filter("owner-1");
        assert_eq!(filter.get_str("owner_uid").unwrap(), "owner-1");
        assert_eq!(
            filter.get_document("live_session_state").unwrap().get_str("$ne").unwrap(),
            "active"
        );
    }

    #[test]
    fn selection_normalization_rejects_empty_duplicate_and_control_values() {
        assert!(normalized_unique(&[], 10, false).is_err());
        assert!(normalized_unique(&["EURUSD".into(), "eurusd".into()], 10, false).is_err());
        assert!(normalized_unique(&["EURUSD\n".into()], 10, true).is_err());
        assert_eq!(normalized_unique(&[" eurusd ".into()], 10, true).unwrap(), vec!["EURUSD"]);
        assert_eq!(super::normalize_account_keys(&["Broker-A:AccountABC".into()]).unwrap(), vec!["broker-a:AccountABC"]);
        assert!(super::normalize_account_keys(&["broker-a:AccountABC".into(), "BROKER-A:AccountABC".into()]).is_err());
        assert!(super::normalize_account_keys(&["broker-a\\n:AccountABC".into()]).is_err());
        assert!(super::normalize_account_keys(&["broker-a:AccountABC\\n".into()]).is_err());
    }
}
