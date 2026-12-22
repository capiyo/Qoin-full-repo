//! Owner-scoped broker withdrawal intents.
//!
//! This module records a withdrawal request only. It never calls a provider,
//! debits a broker account, or credits the Funspot wallet. Settlement must be
//! implemented by a verified provider rail and reconciled before wallet credit.
use axum::{extract::State, http::{HeaderMap, StatusCode}, Json};
use mongodb::{bson::{doc, DateTime, Document}, options::IndexOptions};
use rust_decimal::Decimal;
use serde::Deserialize;
use std::str::FromStr;
use rand::RngCore;
use crate::{AppState, qoin_auth};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CreateIntent {
    broker_id: String,
    account_id: String,
    amount: String,
    currency: String,
}

fn valid_id(value: &str) -> bool {
    !value.trim().is_empty() && value.len() <= 128
        && value.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
}

async fn owner(state: &AppState, headers: &HeaderMap) -> Result<String, StatusCode> {
    let raw = headers.get(axum::http::header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .ok_or(StatusCode::UNAUTHORIZED)?;
    let (uid, _) = qoin_auth::verify_session(&state.auth_secret, raw)?;
    state.users.find_one(doc! {"_id": &uid, "status": "active"}, None).await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
        .ok_or(StatusCode::UNAUTHORIZED)?;
    Ok(uid)
}

pub(crate) async fn initialize(state: &AppState) -> Result<(), StatusCode> {
    let intents = state.database.collection::<Document>("broker_withdrawal_intents");
    intents.create_index(
        mongodb::IndexModel::builder()
            .keys(doc! {"owner_uid": 1, "idempotency_key": 1})
            .options(IndexOptions::builder().unique(true).name("uniq_owner_withdrawal_idempotency".to_owned()).build())
            .build(), None
    ).await.map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    intents.create_index(
        mongodb::IndexModel::builder()
            .keys(doc! {"owner_uid": 1, "created_at": -1})
            .options(IndexOptions::builder().name("owner_withdrawal_history".to_owned()).build())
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
    let key = headers.get("idempotency-key").and_then(|value| value.to_str().ok())
        .filter(|value| (16..=128).contains(&value.len()) && value.bytes().all(|byte| byte.is_ascii_graphic()))
        .ok_or(StatusCode::BAD_REQUEST)?;
    let broker_id = request.broker_id.trim().to_ascii_lowercase();
    let account_id = request.account_id.trim();
    let currency = request.currency.trim().to_ascii_uppercase();
    let amount = Decimal::from_str(request.amount.trim()).map_err(|_| StatusCode::BAD_REQUEST)?;
    if !valid_id(&broker_id) || !valid_id(account_id)
        || amount <= Decimal::ZERO || amount > Decimal::from(1_000_000_000_i64)
        || currency.len() != 3 || !currency.bytes().all(|byte| byte.is_ascii_uppercase()) {
        return Err(StatusCode::BAD_REQUEST);
    }

    let account = state.broker_accounts.find_one(doc! {
        "owner_uid": &uid,
        "broker_id": &broker_id,
        "account_id": account_id,
        "account_type": "live",
        "status": "active",
        "account_verified": true,
        "provider_account_healthy": true
    }, None).await.map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
        .ok_or(StatusCode::FORBIDDEN)?;
    let account_currency = account.get_str("base_currency").unwrap_or_default().to_ascii_uppercase();
    if account_currency != currency {
        return Err(StatusCode::UNPROCESSABLE_ENTITY);
    }
    let owners = state.broker_accounts.count_documents(doc! {
        "broker_id": &broker_id,
        "account_id": account_id,
        "status": "active"
    }, None).await.map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    if owners != 1 {
        return Err(StatusCode::FORBIDDEN);
    }

    let intents = state.database.collection::<Document>("broker_withdrawal_intents");
    if let Some(existing) = intents.find_one(doc! {"owner_uid": &uid, "idempotency_key": key}, None)
        .await.map_err(|_| StatusCode::SERVICE_UNAVAILABLE)? {
        if existing.get_str("broker_id").ok() != Some(broker_id.as_str())
            || existing.get_str("account_id").ok() != Some(account_id)
            || existing.get_str("amount").ok() != Some(amount.to_string().as_str())
            || existing.get_str("currency").ok() != Some(currency.as_str()) {
            return Err(StatusCode::CONFLICT);
        }
        return Ok(Json(serde_json::json!({
            "withdrawal": existing,
            "reused": true,
            "withdrawal_mode": "manual_required",
            "message": "This provider has no verified broker-to-wallet settlement adapter. No funds have moved and no wallet credit has been made."
        })));
    }

    let now = DateTime::now();
    let mut random = [0_u8; 16];
    rand::thread_rng().fill_bytes(&mut random);
    let id = format!("bwi-{}", hex::encode(random));
    let record = doc! {
        "_id": &id,
        "withdrawal_id": &id,
        "owner_uid": &uid,
        "broker_id": &broker_id,
        "account_id": account_id,
        "account_name": account.get_str("account_name").unwrap_or(account_id),
        "amount": amount.to_string(),
        "currency": &currency,
        "destination": "funspot_wallet",
        "status": "manual_required",
        "withdrawal_mode": "manual_required",
        "provider_submission": "not_attempted",
        "broker_balance_verified": false,
        "wallet_credit_posted": false,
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
        "withdrawal": record,
        "reused": false,
        "withdrawal_mode": "manual_required",
        "message": "No funds have moved and no Funspot wallet credit has been made. Complete the withdrawal through the provider's official channel; credit requires independently verified settlement."
    })))
}

pub(crate) async fn list(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>, StatusCode> {
    use futures_util::TryStreamExt;
    let uid = owner(&state, &headers).await?;
    let mut cursor = state.database.collection::<Document>("broker_withdrawal_intents")
        .find(doc! {"owner_uid": &uid}, Some(mongodb::options::FindOptions::builder()
            .sort(doc! {"created_at": -1}).limit(100).build()))
        .await.map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    let mut items = Vec::new();
    while let Some(item) = cursor.try_next().await.map_err(|_| StatusCode::SERVICE_UNAVAILABLE)? {
        items.push(item);
    }
    Ok(Json(serde_json::json! {"items": items}))
}
