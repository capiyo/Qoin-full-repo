//! Broker funding intents and reconciliation boundary.
//!
//! This module deliberately does not move money. It records an owner-scoped
//! request and reports whether an official broker funding adapter exists.
//! A transfer can become confirmed only after a provider adapter has submitted
//! it and independently reconciled the broker-side balance/receipt.
use axum::{extract::{Path, State}, http::{HeaderMap, StatusCode}, Json};
use mongodb::{bson::{doc, DateTime, Document}, options::IndexOptions};
use serde::Deserialize;
use rand::RngCore;
use crate::{AppState, qoin_auth};

#[derive(Deserialize)]
pub(crate) struct CreateIntent {
    broker_id: String,
    account_id: String,
    amount_kes: i64,
}

fn valid_id(value: &str) -> bool {
    !value.trim().is_empty() && value.len() <= 64
        && value.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
}

async fn owner(state: &AppState, headers: &HeaderMap) -> Result<String, StatusCode> {
    let raw = headers.get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .ok_or(StatusCode::UNAUTHORIZED)?;
    let (uid, _) = qoin_auth::verify_session(&state.auth_secret, raw)?;
    state.users.find_one(doc! {"_id": &uid, "status": "active"}, None).await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
        .ok_or(StatusCode::UNAUTHORIZED)?;
    Ok(uid)
}

pub(crate) async fn initialize(state: &AppState) -> Result<(), StatusCode> {
    let intents = state.database.collection::<Document>("broker_funding_transfers");
    intents.create_index(
        mongodb::IndexModel::builder()
            .keys(doc! {"owner_uid": 1, "idempotency_key": 1})
            .options(IndexOptions::builder().unique(true).name("uniq_owner_funding_idempotency".to_owned()).build())
            .build(), None
    ).await.map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    intents.create_index(
        mongodb::IndexModel::builder()
            .keys(doc! {"owner_uid": 1, "created_at": -1})
            .options(IndexOptions::builder().name("owner_funding_history".to_owned()).build())
            .build(), None
    ).await.map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    Ok(())
}

pub(crate) async fn create(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(request): Json<CreateIntent>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    let uid = owner(&state, &headers).await?;
    let key = headers.get("idempotency-key").and_then(|v| v.to_str().ok())
        .filter(|v| (16..=128).contains(&v.len()) && v.bytes().all(|b| b.is_ascii_graphic()))
        .ok_or(StatusCode::BAD_REQUEST)?;
    if !valid_id(&request.broker_id) || !valid_id(&request.account_id)
        || !(10..=150_000).contains(&request.amount_kes) {
        return Err(StatusCode::BAD_REQUEST);
    }

    let purpose_selected = crate::broker_account_management::account_is_selected_for_purpose(
        &state.database, &uid, "funding", &request.broker_id, &request.account_id
    ).await.map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    if !purpose_selected { return Err(StatusCode::FORBIDDEN); }

    // Only an account discovered and authorized for this same owner is eligible.
    // Pending verification/demo accounts cannot receive a live-funding intent.
    let account = state.broker_accounts.find_one(doc! {
        "owner_uid": &uid,
        "broker_id": &request.broker_id,
        "account_id": &request.account_id,
        "account_type": "live",
        "status": "active",
        "account_verified": true,
        "provider_account_healthy": true
    }, None).await.map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
        .ok_or(StatusCode::FORBIDDEN)?;

    // Enforce globally unique broker-account ownership before creating a
    // funding intent. Duplicated or ambiguous mappings must fail closed.
    let owners = state.broker_accounts.count_documents(doc! {
        "broker_id": &request.broker_id,
        "account_id": &request.account_id,
        "status": "active"
    }, None).await.map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    if owners != 1 {
        return Err(StatusCode::FORBIDDEN);
    }

    let intents = state.database.collection::<Document>("broker_funding_transfers");
    if let Some(existing) = intents.find_one(doc! {"owner_uid": &uid, "idempotency_key": key}, None)
        .await.map_err(|_| StatusCode::SERVICE_UNAVAILABLE)? {
        if existing.get_str("broker_id").ok() != Some(request.broker_id.as_str())
            || existing.get_str("account_id").ok() != Some(request.account_id.as_str())
            || existing.get_i64("amount_kes").ok() != Some(request.amount_kes) {
            return Err(StatusCode::CONFLICT);
        }
        return Ok(Json(serde_json::json!({
            "transfer": existing,
            "reused": true,
            "funding_mode": "manual_required",
            "message": "This broker has no verified automatic funding adapter configured. Complete funding through the broker's official portal, then wait for verified reconciliation."
        })));
    }

    let mut random = [0_u8; 16];
    rand::thread_rng().fill_bytes(&mut random);
    let transfer_id = format!("bft-{}", hex::encode(random));
    let now = DateTime::now();
    let record = doc! {
        "_id": &transfer_id,
        "transfer_id": &transfer_id,
        "owner_uid": &uid,
        "broker_id": &request.broker_id,
        "account_id": &request.account_id,
        "account_name": account.get_str("account_name").unwrap_or(request.account_id.as_str()),
        "amount_kes": request.amount_kes,
        "source": "qoin_wallet",
        "status": "manual_required",
        "funding_mode": "manual_required",
        "provider_submission": "not_attempted",
        "broker_balance_verified": false,
        "reconciled": false,
        "idempotency_key": key,
        "created_at": now,
        "updated_at": now
    };
    intents.insert_one(record.clone(), None).await.map_err(|error| {
        if error.to_string().contains("E11000") { StatusCode::CONFLICT }
        else { StatusCode::SERVICE_UNAVAILABLE }
    })?;
    Ok(Json(serde_json::json!({
        "transfer": record,
        "reused": false,
        "funding_mode": "manual_required",
        "message": "No funds have moved. This broker has no verified automatic funding adapter configured; use the broker's official funding channel."
    })))
}

pub(crate) async fn list(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>, StatusCode> {
    use futures_util::TryStreamExt;
    let uid = owner(&state, &headers).await?;
    let mut cursor = state.database.collection::<Document>("broker_funding_transfers")
        .find(doc! {"owner_uid": &uid}, Some(mongodb::options::FindOptions::builder()
            .sort(doc! {"created_at": -1}).limit(100).build()))
        .await.map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    let mut items = Vec::new();
    while let Some(item) = cursor.try_next().await.map_err(|_| StatusCode::SERVICE_UNAVAILABLE)? {
        items.push(item);
    }
    Ok(Json(serde_json::json!({"items": items})))
}


/// Return funding rails exposed by the exact owner-linked, verified provider account.
/// The adapter is scoped to the owner's credentials; catalogue metadata never grants support.
pub(crate) async fn methods(
    State(state): State<AppState>,
    Path((raw_broker_id, raw_account_id)): Path<(String, String)>,
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>, StatusCode> {
    let uid = owner(&state, &headers).await?;
    let broker_id = raw_broker_id.trim().to_ascii_lowercase();
    let account_id = raw_account_id.trim();
    if broker_id.is_empty() || broker_id.len() > 64
        || !broker_id.bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'_' | b'-'))
        || account_id.is_empty() || account_id.len() > 256
        || account_id.chars().any(char::is_control) {
        return Err(StatusCode::BAD_REQUEST);
    }
    let purpose_selected = crate::broker_account_management::account_is_selected_for_purpose(
        &state.database, &uid, "funding", &broker_id, account_id
    ).await.map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    if !purpose_selected { return Err(StatusCode::FORBIDDEN); }

    let linked = state.broker_accounts.find_one(doc! {
        "owner_uid": &uid, "broker_id": &broker_id, "account_id": account_id,
        "account_type": "live", "status": "active", "account_verified": true, "provider_account_healthy": true
    }, None).await.map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
        .ok_or(StatusCode::FORBIDDEN)?;
    let owners = state.broker_accounts.count_documents(doc! {
        "broker_id": &broker_id, "account_id": account_id, "status": "active"
    }, None).await.map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    if owners != 1 { return Err(StatusCode::FORBIDDEN); }

    let registered = state.broker_registry.resolve(&broker_id)
        .map_err(|_| StatusCode::NOT_IMPLEMENTED)?;
    registered.authorize_account(&uid, account_id, &state.broker_environment, &state.database)
        .await.map_err(|_| StatusCode::FORBIDDEN)?;
    let adapter = registered.account_scoped_adapter(&uid, account_id, &state.database)
        .await.map_err(|_| StatusCode::FORBIDDEN)?
        .unwrap_or(registered);
    let methods = adapter.funding_methods(&uid, account_id).await
        .map_err(|error| match error {
            crate::broker_contract::ContractError::Unsupported(_) => StatusCode::NOT_IMPLEMENTED,
            crate::broker_contract::ContractError::InvalidAccount(_) => StatusCode::FORBIDDEN,
            _ => StatusCode::BAD_GATEWAY,
        })?;
    crate::broker_contract::validate_financial_methods(&methods)
        .map_err(|_| StatusCode::BAD_GATEWAY)?;
    Ok(Json(serde_json::json!({
        "broker_id": broker_id,
        "account_id": account_id,
        "account_currency": linked.get_str("base_currency").ok(),
        "methods": methods,
        "wallet_settlement_supported": false,
        "message": "Available provider methods do not imply Funspot wallet settlement; transfers require separate verified reconciliation."
    })))
}
