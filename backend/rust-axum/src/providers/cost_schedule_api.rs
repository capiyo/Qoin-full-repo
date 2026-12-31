use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::IntoResponse,
    Json,
};
use mongodb::bson::{doc, Bson};
use serde_json::json;

use crate::{
    handlers::{ensure_user_record, qoin_uid_from_headers},
    models::AppState,
    providers::{cost_schedule::{resolve_schedule, ProviderCostOverrides}, descriptor},
};

fn valid_identity(broker_id: &str, account_id: &str) -> bool {
    !broker_id.trim().is_empty()
        && broker_id.len() <= 64
        && broker_id.bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'_' | b'-'))
        && !account_id.trim().is_empty()
        && account_id.len() <= 160
        && !account_id.chars().any(char::is_control)
}

async fn authenticated_owner(state: &AppState, headers: &HeaderMap) -> Result<String, StatusCode> {
    let owner = qoin_uid_from_headers(state.identity_verifier.as_ref(), headers).await?;
    ensure_user_record(&state.users, &owner).await?;
    Ok(owner)
}

async fn linked_account(
    state: &AppState,
    owner: &str,
    broker_id: &str,
    account_id: &str,
) -> Result<bool, StatusCode> {
    state.broker_accounts.find_one(doc! {
        "owner_uid": owner,
        "broker_id": broker_id,
        "account_id": account_id,
        "status": { "$in": ["active", "pending_verification"] }
    }, None).await.map(|value| value.is_some()).map_err(|error| {
        tracing::error!(%error, broker_id, account_id, "cost schedule account lookup failed");
        StatusCode::SERVICE_UNAVAILABLE
    })
}

/// Load a stored override from an already owner-scoped broker account collection.
async fn load_account_cost_overrides_from_collection(
    accounts: &mongodb::Collection<mongodb::bson::Document>,
    owner: &str,
    broker_id: &str,
    account_id: &str,
) -> Result<Option<ProviderCostOverrides>, StatusCode> {
    let account = accounts.find_one(doc! {
        "owner_uid": owner,
        "broker_id": broker_id,
        "account_id": account_id,
        "status": { "$in": ["active", "pending_verification"] }
    }, None).await.map_err(|error| {
        tracing::error!(%error, broker_id, account_id, "durable account cost override lookup failed");
        StatusCode::SERVICE_UNAVAILABLE
    })?;
    let Some(account) = account else { return Err(StatusCode::NOT_FOUND); };
    match account.get_document("cost_overrides") {
        Ok(document) => {
            let overrides = mongodb::bson::from_document::<ProviderCostOverrides>(document.clone())
                .map_err(|error| {
                    tracing::error!(%error, broker_id, account_id, "durable account cost overrides are invalid");
                    StatusCode::UNPROCESSABLE_ENTITY
                })?;
            Ok(Some(overrides))
        }
        Err(_) => Ok(None),
    }
}

/// Persist a complete validated account override without changing provider defaults.
async fn persist_account_cost_overrides_to_collection(
    accounts: &mongodb::Collection<mongodb::bson::Document>,
    owner: &str,
    broker_id: &str,
    account_id: &str,
    overrides: &ProviderCostOverrides,
) -> Result<bool, StatusCode> {
    let document = mongodb::bson::to_document(overrides).map_err(|error| {
        tracing::error!(%error, "account cost override serialization failed");
        StatusCode::INTERNAL_SERVER_ERROR
    })?;
    let result = accounts.update_one(
        doc! {
            "owner_uid": owner,
            "broker_id": broker_id,
            "account_id": account_id,
            "status": { "$in": ["active", "pending_verification"] }
        },
        doc! { "$set": { "cost_overrides": document, "cost_overrides_updated_at": mongodb::bson::DateTime::now() } },
        None,
    ).await.map_err(|error| {
        tracing::error!(%error, broker_id, account_id, "account cost override persistence failed");
        StatusCode::SERVICE_UNAVAILABLE
    })?;
    Ok(result.matched_count == 1)
}

/// Load the durable owner-scoped account override used by provider replay handlers.
/// A caller-supplied account ID is never trusted without resolving the linked account.
pub(crate) async fn load_account_cost_overrides(
    state: &AppState,
    owner: &str,
    broker_id: &str,
    account_id: Option<&str>,
) -> Result<Option<ProviderCostOverrides>, StatusCode> {
    let Some(account_id) = account_id else { return Ok(None); };
    if !valid_identity(broker_id, account_id)
        || !descriptor(broker_id).is_some_and(|provider| provider.historical) {
        return Err(StatusCode::BAD_REQUEST);
    }
    load_account_cost_overrides_from_collection(&state.broker_accounts, owner, broker_id, account_id).await
}

pub(crate) async fn get_account_cost_overrides(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((broker_id, account_id)): Path<(String, String)>,
) -> impl IntoResponse {
    if !valid_identity(&broker_id, &account_id)
        || !descriptor(&broker_id).is_some_and(|provider| provider.historical)
    {
        return (StatusCode::BAD_REQUEST, Json(json!({"error":"invalid historical provider or account identifier"})));
    }
    let owner = match authenticated_owner(&state, &headers).await {
        Ok(owner) => owner,
        Err(status) => return (status, Json(json!({"error":"authenticated account access is required"}))),
    };
    match linked_account(&state, &owner, &broker_id, &account_id).await {
        Ok(true) => {},
        Ok(false) => return (StatusCode::NOT_FOUND, Json(json!({"error":"linked broker account not found"}))),
        Err(status) => return (status, Json(json!({"error":"broker account lookup unavailable"}))),
    }
    let account = match state.broker_accounts.find_one(doc! {
        "owner_uid": &owner, "broker_id": &broker_id, "account_id": &account_id
    }, None).await {
        Ok(Some(account)) => account,
        Ok(None) => return (StatusCode::NOT_FOUND, Json(json!({"error":"linked broker account not found"}))),
        Err(error) => {
            tracing::error!(%error, broker_id, account_id, "account cost override read failed");
            return (StatusCode::SERVICE_UNAVAILABLE, Json(json!({"error":"account cost overrides unavailable"})));
        }
    };
    let overrides = match account.get_document("cost_overrides") {
        Ok(document) => match mongodb::bson::from_document::<ProviderCostOverrides>(document.clone()) {
            Ok(value) => value,
            Err(error) => {
                tracing::error!(%error, broker_id, account_id, "stored account cost overrides are invalid");
                return (StatusCode::UNPROCESSABLE_ENTITY, Json(json!({"error":"stored account cost overrides are invalid"})));
            }
        },
        Err(_) => ProviderCostOverrides::default(),
    };
    (StatusCode::OK, Json(json!({
        "broker_id":broker_id,
        "account_id":account_id,
        "cost_overrides":overrides
    })))
}

pub(crate) async fn put_account_cost_overrides(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((broker_id, account_id)): Path<(String, String)>,
    Json(overrides): Json<ProviderCostOverrides>,
) -> impl IntoResponse {
    if !valid_identity(&broker_id, &account_id)
        || !descriptor(&broker_id).is_some_and(|provider| provider.historical)
    {
        return (StatusCode::BAD_REQUEST, Json(json!({"error":"invalid historical provider or account identifier"})));
    }
    let owner = match authenticated_owner(&state, &headers).await {
        Ok(owner) => owner,
        Err(status) => return (status, Json(json!({"error":"authenticated account access is required"}))),
    };
    match linked_account(&state, &owner, &broker_id, &account_id).await {
        Ok(true) => {},
        Ok(false) => return (StatusCode::NOT_FOUND, Json(json!({"error":"linked broker account not found"}))),
        Err(status) => return (status, Json(json!({"error":"broker account lookup unavailable"}))),
    }
    // Validate the complete account override against the same shared rules used by replay.
    let Some(baseline) = crate::providers::default_cost_schedule(
        &broker_id, "ACCOUNT_DEFAULT", Some(&account_id),
    ) else {
        return (StatusCode::UNPROCESSABLE_ENTITY, Json(json!({"error":"provider has no historical cost schedule"})));
    };
    if let Err(error) = resolve_schedule(baseline, Some(&overrides), None) {
        return (StatusCode::BAD_REQUEST, Json(json!({"error":error})));
    }
    match persist_account_cost_overrides_to_collection(
        &state.broker_accounts, &owner, &broker_id, &account_id, &overrides,
    ).await {
        Ok(true) => (StatusCode::OK, Json(json!({
            "saved":true,"broker_id":broker_id,"account_id":account_id,"cost_overrides":overrides
        }))),
        Ok(false) => (StatusCode::NOT_FOUND, Json(json!({"error":"linked broker account not found"}))),
        Err(status) => (status, Json(json!({"error":"account cost overrides could not be saved"}))),
    }
}

#[cfg(test)]
mod account_cost_override_persistence_tests {
    use super::ProviderCostOverrides;
    use mongodb::bson::{doc, Document};

    #[tokio::test]
    #[ignore = "requires the disposable MongoDB service used by the broker integration workflow"]
    async fn mongodb_account_cost_overrides_persist_and_isolate_owner_provider_and_account() {
        let uri = std::env::var("QOIN_TEST_MONGODB_URI")
            .expect("integration workflow must provide a disposable MongoDB URI");
        let client = mongodb::Client::with_uri_str(&uri).await.expect("MongoDB client");
        let database = client.database(&format!(
            "qoin_cost_override_scope_{}",
            mongodb::bson::oid::ObjectId::new().to_hex()
        ));
        let accounts = database.collection::<Document>("broker_accounts");
        accounts.insert_many(vec![
            doc! { "owner_uid":"owner-a", "broker_id":"binance_usdm", "account_id":"account-1", "status":"active" },
            doc! { "owner_uid":"owner-a", "broker_id":"binance_usdm", "account_id":"account-2", "status":"active" },
            doc! { "owner_uid":"owner-a", "broker_id":"alpaca", "account_id":"account-1", "status":"active" },
            doc! { "owner_uid":"owner-b", "broker_id":"binance_usdm", "account_id":"account-1", "status":"active" },
            doc! { "owner_uid":"owner-a", "broker_id":"binance_usdm", "account_id":"disabled", "status":"disabled" },
        ], None).await.expect("seed linked accounts");

        let overrides = ProviderCostOverrides {
            commission_bps: Some(2.5),
            funding_bps_per_interval: Some(-1.25),
            ..Default::default()
        };
        let bson = mongodb::bson::to_bson(&overrides).expect("serialize cost overrides");
        let document = bson.as_document().expect("override BSON document").clone();
        let filter = doc! {
            "owner_uid":"owner-a",
            "broker_id":"binance_usdm",
            "account_id":"account-1",
            "status": { "$in": ["active", "pending_verification"] }
        };
        let saved = accounts.update_one(
            filter.clone(),
            doc! { "$set": { "cost_overrides": document, "cost_overrides_updated_at": mongodb::bson::DateTime::now() } },
            None,
        ).await.expect("persist account cost overrides");
        assert_eq!(saved.matched_count, 1);
        assert_eq!(saved.modified_count, 1);

        let stored = accounts.find_one(filter, None).await.expect("read persisted override").unwrap();
        let restored: ProviderCostOverrides = mongodb::bson::from_document(
            stored.get_document("cost_overrides").unwrap().clone()
        ).expect("deserialize persisted overrides");
        assert_eq!(restored, overrides);

        for (owner, broker, account) in [
            ("owner-a", "binance_usdm", "account-2"),
            ("owner-a", "alpaca", "account-1"),
            ("owner-b", "binance_usdm", "account-1"),
        ] {
            let untouched = accounts.find_one(doc! {
                "owner_uid":owner, "broker_id":broker, "account_id":account
            }, None).await.expect("read isolated account").unwrap();
            assert!(!untouched.contains_key("cost_overrides"));
        }
        let disabled = accounts.update_one(
            doc! { "owner_uid":"owner-a", "broker_id":"binance_usdm", "account_id":"disabled",
                "status": { "$in": ["active", "pending_verification"] } },
            doc! { "$set": { "cost_overrides": mongodb::bson::to_document(&overrides).unwrap() } },
            None,
        ).await.expect("attempt disabled account update");
        assert_eq!(disabled.matched_count, 0);

        database.drop(None).await.expect("drop isolated MongoDB test database");
    }
}
 
#[cfg(test)]
mod tests {
    use super::*;
    use mongodb::{bson::doc, Client};
    use std::time::{SystemTime, UNIX_EPOCH};

    #[tokio::test]
    #[ignore = "requires QOIN_TEST_MONGODB_URI and a disposable integration database"]
    async fn mongo_account_cost_overrides_round_trip_without_cross_owner_or_account_leaks() {
        let uri = std::env::var("QOIN_TEST_MONGODB_URI")
            .expect("QOIN_TEST_MONGODB_URI must point to the disposable MongoDB integration database");
        let client = Client::with_uri_str(&uri).await.expect("connect to integration MongoDB");
        let database = client.default_database().unwrap_or_else(|| client.database("qoin_test"));
        let accounts = database.collection::<mongodb::bson::Document>("broker_accounts");
        let suffix = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos().to_string();
        let owner_a = format!("qoin_cost_owner_a_{suffix}");
        let owner_b = format!("qoin_cost_owner_b_{suffix}");
        let account_a = format!("acct_cost_a_{suffix}");
        let account_b = format!("acct_cost_b_{suffix}");

        accounts.insert_many(vec![
            doc! { "owner_uid": &owner_a, "broker_id": "binance_usdm", "account_id": &account_a, "status": "active" },
            doc! { "owner_uid": &owner_b, "broker_id": "binance_usdm", "account_id": &account_a, "status": "active" },
            doc! { "owner_uid": &owner_a, "broker_id": "binance_usdm", "account_id": &account_b, "status": "active" },
        ], None).await.expect("insert isolated test broker accounts");

        let override_a = ProviderCostOverrides { commission_bps: Some(3.5), ..Default::default() };
        let override_b = ProviderCostOverrides { commission_bps: Some(9.5), ..Default::default() };
        assert!(persist_account_cost_overrides_to_collection(
            &accounts, &owner_a, "binance_usdm", &account_a, &override_a,
        ).await.unwrap());
        assert!(persist_account_cost_overrides_to_collection(
            &accounts, &owner_b, "binance_usdm", &account_a, &override_b,
        ).await.unwrap());

        let loaded_a = load_account_cost_overrides_from_collection(
            &accounts, &owner_a, "binance_usdm", &account_a,
        ).await.unwrap().expect("owner A override");
        let loaded_b = load_account_cost_overrides_from_collection(
            &accounts, &owner_b, "binance_usdm", &account_a,
        ).await.unwrap().expect("owner B override");
        assert_eq!(loaded_a.commission_bps, Some(3.5));
        assert_eq!(loaded_b.commission_bps, Some(9.5));
        assert_eq!(
            load_account_cost_overrides_from_collection(&accounts, &owner_a, "binance_usdm", &account_b)
                .await.unwrap(),
            None,
        );
        assert_eq!(
            load_account_cost_overrides_from_collection(&accounts, &owner_a, "binance_usdm", "missing-account")
                .await.unwrap_err(),
            StatusCode::NOT_FOUND,
        );

        accounts.delete_many(doc! { "owner_uid": { "$in": [&owner_a, &owner_b] } }, None)
            .await.expect("clean up test broker accounts");
    }
}
