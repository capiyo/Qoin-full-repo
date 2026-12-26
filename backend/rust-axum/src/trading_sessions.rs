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
        "desired_state": { "$ne": "running" }
    }
}

/// The Live control is deliberately separate from Scanner. A Live start request
/// must nevertheless ensure the read-only Scanner is running first, otherwise
/// Live can arm against a stale or empty opportunity set. Scanner remains
/// execution-disabled and can continue independently after Live is stopped.
fn scanner_start_filter(owner_uid: &str) -> Document {
    doc! { "owner_uid": owner_uid, "desired_state": { "$ne": "running" } }
}

fn scanner_start_update(
    owner_uid: &str,
    brokers: &[String],
    instruments: &[String],
    accounts: &[String],
    scope: &str,
    now_ms: i64,
) -> Document {
    doc! {
        "$set": {
            "owner_uid": owner_uid,
            "selected_broker_ids": brokers,
            "selected_instruments": instruments,
            "selected_account_ids": accounts,
            "scanner_instrument_scope": scope,
            "scanner_version": "multi-asset-v1",
            "live_scanner_enabled": true,
            "live_trading_enabled": false,
            "execution_enabled": false,
            "execution_mode": "disabled",
            "desired_state": "running",
            "status": "starting",
            "last_error": mongodb::bson::Bson::Null,
            "requested_at_ms": now_ms,
            "updated_at_ms": now_ms
        },
        "$inc": { "generation": 1_i64 },
        "$setOnInsert": { "created_at_ms": now_ms }
    }
}

async fn ensure_scanner_running(
    state: &AppState,
    owner_uid: &str,
    brokers: &[String],
    instruments: &[String],
    accounts: &[String],
    scope: &str,
    now_ms: i64,
) -> Result<(), StatusCode> {
    let controls: mongodb::Collection<Document> = state.database.collection("scanner_controls");
    let existing = controls.find_one(doc! { "owner_uid": owner_uid }, None).await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    if existing.as_ref().and_then(|document| document.get_str("desired_state").ok()) == Some("running") {
        return Ok(());
    }
    match controls.find_one_and_update(
        scanner_start_filter(owner_uid),
        scanner_start_update(owner_uid, brokers, instruments, accounts, scope, now_ms),
        Some(mongodb::options::FindOneAndUpdateOptions::builder()
            .upsert(true)
            .return_document(mongodb::options::ReturnDocument::After)
            .build()),
    ).await {
        Ok(Some(_)) => Ok(()),
        Ok(None) => Err(StatusCode::SERVICE_UNAVAILABLE),
        Err(error) => {
            // A competing start may have won the owner-scoped upsert. Treat it
            // as success only after rereading the durable desired state.
            if controls.find_one(doc! { "owner_uid": owner_uid, "desired_state": "running" }, None)
                .await.map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?.is_some() {
                return Ok(());
            }
            tracing::error!(error=%error, owner_uid, "Live could not ensure the independent Scanner session is running");
            Err(StatusCode::SERVICE_UNAVAILABLE)
        }
    }
}

pub(crate) fn spawn_status_reconciler(state: AppState) {
    tokio::spawn(async move {
        let controls: mongodb::Collection<Document> = state.database.collection("live_controls");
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
    let controls: mongodb::Collection<Document> = state.database.collection("live_controls");
    let record = controls.find_one(doc! { "owner_uid": &uid }, None).await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    let Some(mut session) = record else {
        return Ok(Json(serde_json::json!({ "items": [], "server_authoritative": true })));
    };
    // Never return internal lease ownership identifiers or provider credentials.
    session.remove("lease_owner");
    session.remove("worker_instance");
    session.remove("credentials");
    session.remove("api_key");
    session.remove("secret");
    Ok(Json(serde_json::json!({ "items": [session], "server_authoritative": true })))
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
    if saved.get_array("selected_broker_ids").map(|values| values.is_empty()).unwrap_or(true)
        || saved.get_array("selected_instruments").map(|values| values.is_empty()).unwrap_or(true) {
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
    let controls: mongodb::Collection<Document> = state.database.collection("live_controls");
    let existing = controls.find_one(doc! { "owner_uid": &uid }, None).await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    if existing.as_ref().and_then(|d| d.get_str("desired_state").ok()) == Some("running") {
        return Err(StatusCode::CONFLICT);
    }

    // Start Scanner before arming Live. Scanner's control is a distinct,
    // execution-disabled document; it is never granted broker-order authority.
    // If Live's later atomic start loses a race, leaving Scanner on is safe.
    ensure_scanner_running(
        &state, &uid, &brokers, &instruments, &accounts, scope, now,
    ).await?;

    let phase_durations = saved.get_array("phase_durations_minutes")
        .ok()
        .filter(|values| !values.is_empty())
        .cloned()
        .unwrap_or_else(|| vec![mongodb::bson::Bson::Int64(60)]);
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
                "live_scanner_enabled": false,
                "live_trading_enabled": true,
                "active_opportunities": 0_i64,
                "instruments_observed": 0_i64,
                "directional_signals_observed": 0_i64,
                "scanner_instrument_scope": scope,
                "desired_state": "running",
                "execution_enabled": true,
                "execution_mode": "live",
                "status": "starting",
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
                doc! { "owner_uid": &uid, "desired_state": "running" }, None,
            ).await.map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?.is_some();
            if already_running { return Err(StatusCode::CONFLICT); }
            tracing::error!(error=%error, owner_uid=%uid, "durable scanner session start failed");
            return Err(StatusCode::SERVICE_UNAVAILABLE);
        }
    };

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
    let controls: mongodb::Collection<Document> = state.database.collection("live_controls");
    let existing = controls.find_one(doc! { "owner_uid": &uid }, None).await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
        .ok_or(StatusCode::NOT_FOUND)?;
    let now = chrono::Utc::now().timestamp_millis();
    let (desired, status) = match command.as_str() {
        "pause" => ("paused", "pausing"),
        "resume" => ("running", "starting"),
        "stop" => ("stopped", "stopping"),
        "emergency_stop" => ("stopped", "emergency_stopped"),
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
        let saved = preferences.find_one(doc! { "owner_uid": &uid }, None).await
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
                "desired_state": desired,
                "execution_enabled": desired == "running",
                "execution_mode": if desired == "running" { "live" } else { "disabled" },
                "live_trading_enabled": desired == "running",
                "live_scanner_enabled": false,
                "status": status,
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
    if matches!(command.as_str(), "pause" | "stop" | "emergency_stop") {
        let _ = state.task_supervisor.cancel(&format!("live:{uid}"));
    }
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
    fn live_start_ensures_a_separate_execution_disabled_scanner() {
        let brokers = vec!["alpaca".to_owned(), "binance_usdm".to_owned()];
        let instruments = vec!["AAPL".to_owned(), "BTCUSDT".to_owned()];
        let accounts = vec!["alpaca:paper-1".to_owned(), "binance_usdm:paper-2".to_owned()];
        let filter = super::scanner_start_filter("owner-1");
        assert_eq!(filter.get_str("owner_uid").unwrap(), "owner-1");
        assert_eq!(
            filter.get_document("desired_state").unwrap().get_str("$ne").unwrap(),
            "running"
        );
        let update = super::scanner_start_update(
            "owner-1", &brokers, &instruments, &accounts, "selected_only", 123,
        );
        let set = update.get_document("$set").unwrap();
        assert_eq!(set.get_str("desired_state").unwrap(), "running");
        assert_eq!(set.get_str("execution_mode").unwrap(), "disabled");
        assert!(!set.get_bool("execution_enabled").unwrap());
        assert!(!set.get_bool("live_trading_enabled").unwrap());
        assert!(set.get_bool("live_scanner_enabled").unwrap());
        assert_eq!(set.get_array("selected_broker_ids").unwrap().len(), 2);
        assert_eq!(set.get_array("selected_instruments").unwrap().len(), 2);
        assert_eq!(set.get_array("selected_account_ids").unwrap().len(), 2);
        assert_eq!(set.get_i64("requested_at_ms").unwrap(), 123);
        assert_eq!(update.get_document("$inc").unwrap().get_i64("generation").unwrap(), 1);
    }

    #[test]
    fn concurrent_start_filter_excludes_an_already_running_owner_session() {
        let filter = super::session_start_filter("owner-1");
        assert_eq!(filter.get_str("owner_uid").unwrap(), "owner-1");
        assert_eq!(
            filter.get_document("desired_state").unwrap().get_str("$ne").unwrap(),
            "running"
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
