//! Broker-neutral owner-scoped account verification and lifecycle.
use super::*;
use crate::handlers::{ensure_user_record, qoin_uid_from_headers};
use mongodb::bson::{doc, DateTime};

const MAX_ACCOUNT_SNAPSHOT_AGE_MS: i64 = 5_000;

fn snapshot_is_current_and_matches(
    broker_id: &str,
    account_id: &str,
    observed_at_ms: i64,
    now_ms: i64,
) -> bool {
    observed_at_ms > 0
        && observed_at_ms <= now_ms
        && now_ms.saturating_sub(observed_at_ms) <= MAX_ACCOUNT_SNAPSHOT_AGE_MS
        && !broker_id.trim().is_empty()
        && !account_id.trim().is_empty()
}

pub(crate) async fn verify(
    State(state): State<AppState>,
    Path((raw_broker_id, raw_account_id)): Path<(String, String)>,
    headers: HeaderMap,
) -> impl IntoResponse {
    let owner_uid = match qoin_uid_from_headers(state.identity_verifier.as_ref(), &headers).await {
        Ok(uid) => uid,
        Err(status) => return (status, Json(serde_json::json!({"error":"valid Qoin sign-in is required"}))),
    };
    if let Err(status) = ensure_user_record(&state.users, &owner_uid).await {
        return (status, Json(serde_json::json!({"error":"user account is unavailable"})));
    }

    let broker_id = raw_broker_id.trim().to_ascii_lowercase();
    let account_id = raw_account_id.trim();
    if broker_id.is_empty()
        || broker_id.len() > 64
        || !broker_id.bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'_' | b'-'))
        || account_id.is_empty()
        || account_id.len() > 256
        || account_id.chars().any(char::is_control)
    {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"invalid broker or account identifier"})));
    }

    let mapping = match state.broker_accounts.find_one(doc!{
        "owner_uid": &owner_uid,
        "broker_id": &broker_id,
        "account_id": account_id,
        "status": {"$in":["active","pending_verification"]}
    }, None).await {
        Ok(Some(mapping)) => mapping,
        Ok(None) => return (StatusCode::NOT_FOUND, Json(serde_json::json!({"error":"broker account is not linked to this user or is not eligible for verification"}))),
        Err(error) => {
            tracing::error!(error=%error, owner_uid=%owner_uid, broker_id=%broker_id, "broker account mapping lookup failed");
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"broker account mapping is unavailable"})));
        }
    };

    let registered = match state.broker_registry.resolve(&broker_id) {
        Ok(adapter) => adapter,
        Err(error) => return (StatusCode::NOT_IMPLEMENTED, Json(serde_json::json!({
            "error":"this provider has no registered account-verification adapter",
            "broker_id":broker_id,
            "detail":error.to_string()
        }))),
    };
    if let Err(error) = registered.authorize_account(
        &owner_uid, account_id, &state.broker_environment, &state.database
    ).await {
        tracing::warn!(broker_id=%broker_id, account_id=%account_id, error=%error,
            "provider rejected broker account verification");
        return (StatusCode::FORBIDDEN, Json(serde_json::json!({"error":"provider authorization for this owner/account could not be verified"})));
    }

    let adapter = match registered.account_scoped_adapter(&owner_uid, account_id, &state.database).await {
        Ok(Some(scoped)) => scoped,
        Ok(None) => registered,
        Err(error) => {
            tracing::warn!(broker_id=%broker_id, account_id=%account_id, error=%error,
                "owner-scoped broker adapter could not be created");
            return (StatusCode::FORBIDDEN, Json(serde_json::json!({"error":"owner-scoped broker credentials could not be verified"})));
        }
    };
    let snapshot = match adapter.account_snapshot(&owner_uid, account_id).await {
        Ok(snapshot) => snapshot,
        Err(error) => {
            tracing::warn!(broker_id=%broker_id, account_id=%account_id, error=%error,
                "broker account snapshot verification failed");
            return (StatusCode::BAD_GATEWAY, Json(serde_json::json!({"error":"provider account verification failed"})));
        }
    };

    let now_ms = chrono::Utc::now().timestamp_millis();
    if !snapshot.broker_id.eq_ignore_ascii_case(&broker_id)
        || snapshot.account_id != account_id
        || !snapshot_is_current_and_matches(&snapshot.broker_id, &snapshot.account_id, snapshot.observed_at_ms, now_ms)
    {
        return (StatusCode::CONFLICT, Json(serde_json::json!({
            "error":"provider returned a stale or mismatched account snapshot",
            "verified":false
        })));
    }
    if let Err(error) = snapshot.validate() {
        tracing::warn!(broker_id=%broker_id, account_id=%account_id, error=%error,
            "provider account snapshot failed validation");
        return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({
            "error":"provider account is unhealthy or its financial snapshot is invalid",
            "verified":false
        })));
    }

    let update = state.broker_accounts.update_one(
        doc!{
            "owner_uid":&owner_uid,
            "broker_id":&broker_id,
            "account_id":account_id,
            "status":{"$in":["active","pending_verification"]}
        },
        doc!{"$set":{
            "status":"active",
            "account_verified":true,
            "account_verified_at":DateTime::now(),
            "account_verified_at_ms":now_ms,
            "provider_snapshot_observed_at_ms":snapshot.observed_at_ms,
            "provider_account_healthy":snapshot.account_healthy,
            "trading_enabled":snapshot.trading_enabled,
            "base_currency":&snapshot.account_currency,
            "updated_at":DateTime::now()
        }},
        None,
    ).await;
    match update {
        Ok(result) if result.matched_count == 1 => (
            StatusCode::OK,
            Json(serde_json::json!({
                "verified":true,
                "broker_id":broker_id,
                "account_id":account_id,
                "account_name":mapping.get_str("account_name").unwrap_or(account_id),
                "account_type":mapping.get_str("account_type").unwrap_or("unknown"),
                "status":"active",
                "trading_enabled":snapshot.trading_enabled,
                "account_currency":snapshot.account_currency,
                "balance":snapshot.balance.map(|value|value.to_string()),
                "equity":snapshot.equity.to_string(),
                "available_margin":snapshot.available_margin.to_string(),
                "gross_exposure":snapshot.gross_exposure.to_string(),
                "open_positions":snapshot.open_positions,
                "pending_orders":snapshot.pending_orders,
                "observed_at_ms":snapshot.observed_at_ms,
                "message":if snapshot.trading_enabled {
                    "Provider account verified. Trading eligibility is enabled, but live execution still requires funding, risk and release gates."
                } else {
                    "Provider account verified for connection. Provider reports trading disabled; live execution remains unavailable."
                }
            }))
        ),
        Ok(_) => (StatusCode::CONFLICT, Json(serde_json::json!({"error":"broker account mapping changed during verification; retry"}))),
        Err(error) => {
            tracing::error!(error=%error, owner_uid=%owner_uid, broker_id=%broker_id, account_id=%account_id,
                "verified broker account state could not be persisted");
            (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"verified broker account state could not be saved"})))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::snapshot_is_current_and_matches;

    #[test]
    fn account_verification_requires_a_fresh_non_future_provider_snapshot() {
        assert!(snapshot_is_current_and_matches("provider", "account", 9_999, 10_000));
        assert!(!snapshot_is_current_and_matches("provider", "account", 4_999, 10_000));
        assert!(!snapshot_is_current_and_matches("provider", "account", 10_001, 10_000));
        assert!(!snapshot_is_current_and_matches("", "account", 10_000, 10_000));
        assert!(!snapshot_is_current_and_matches("provider", "", 10_000, 10_000));
    }
}


/// Resolve capabilities for one already-verified owner/account/instrument tuple.
/// Capability snapshots are evidence, not permission: dispatch rechecks the live
/// account, provider permissions, risk gates and release controls independently.
pub(crate) async fn capabilities(
    State(state): State<AppState>,
    Path((raw_broker_id, raw_account_id)): Path<(String, String)>,
    Query(query): Query<CapabilityQuery>,
    headers: HeaderMap,
) -> axum::response::Response {
    let owner_uid = match qoin_uid_from_headers(state.identity_verifier.as_ref(), &headers).await {
        Ok(uid) => uid,
        Err(status) => return (status, Json(serde_json::json!({"error":"valid Qoin sign-in is required"}))).into_response(),
    };
    let broker_id = raw_broker_id.trim().to_ascii_lowercase();
    let account_id = raw_account_id.trim();
    let instrument_id = query.instrument_id.trim();
    if broker_id.is_empty() || broker_id.len() > 64
        || !broker_id.bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'_' | b'-'))
        || account_id.is_empty() || account_id.len() > 256
        || account_id.chars().any(char::is_control)
        || instrument_id.is_empty() || instrument_id.len() > 128
        || instrument_id.chars().any(char::is_control)
    {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"valid broker, account and instrument identifiers are required"}))).into_response();
    }

    let mapping = match state.broker_accounts.find_one(doc! {
        "owner_uid": &owner_uid,
        "broker_id": &broker_id,
        "account_id": account_id,
        "status": "active",
        "account_verified": true,
        "provider_account_healthy": true
    }, None).await {
        Ok(Some(value)) => value,
        Ok(None) => return (StatusCode::FORBIDDEN, Json(serde_json::json!({"error":"a verified, healthy account owned by this user is required"}))).into_response(),
        Err(error) => {
            tracing::error!(error=%error, owner_uid=%owner_uid, broker_id=%broker_id, account_id,
                "broker account capability ownership lookup failed");
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"broker account state is unavailable"}))).into_response();
        }
    };
    let registered = match state.broker_registry.resolve(&broker_id) {
        Ok(adapter) => adapter,
        Err(error) => return (StatusCode::NOT_IMPLEMENTED, Json(serde_json::json!({
            "error":"provider adapter is not configured",
            "detail":error.to_string()
        }))).into_response(),
    };
    if let Err(error) = registered.authorize_account(
        &owner_uid, account_id, &state.broker_environment, &state.database
    ).await {
        tracing::warn!(broker_id=%broker_id, account_id, error=%error,
            "provider denied capability lookup for owner account");
        return (StatusCode::FORBIDDEN, Json(serde_json::json!({"error":"provider account authorization failed"}))).into_response();
    }
    let adapter = match registered.account_scoped_adapter(&owner_uid, account_id, &state.database).await {
        Ok(Some(value)) => value,
        Ok(None) => registered,
        Err(error) => return (StatusCode::FORBIDDEN, Json(serde_json::json!({
            "error":"owner-scoped provider credentials are unavailable",
            "detail":error.to_string()
        }))).into_response(),
    };
    let capabilities = match adapter.capabilities(&owner_uid, account_id, instrument_id).await {
        Ok(value) => value,
        Err(crate::broker_contract::ContractError::Unsupported(message)) => {
            return (StatusCode::NOT_IMPLEMENTED, Json(serde_json::json!({
                "error":"provider does not expose verified capabilities for this instrument",
                "detail":message
            }))).into_response();
        }
        Err(error) => {
            tracing::warn!(broker_id=%broker_id, account_id, instrument_id, error=%error,
                "provider capability lookup failed");
            return (StatusCode::BAD_GATEWAY, Json(serde_json::json!({"error":"provider capability lookup failed"}))).into_response();
        }
    };
    let now_ms = chrono::Utc::now().timestamp_millis();
    let snapshot = match mongodb::bson::to_document(&capabilities) {
        Ok(value) => value,
        Err(_) => return (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({"error":"provider capabilities could not be normalized"}))).into_response(),
    };
    let snapshots = state.database.collection::<mongodb::bson::Document>("broker_capability_snapshots");
    if let Err(error) = snapshots.update_one(
        doc! {
            "owner_uid": &owner_uid,
            "broker_id": &broker_id,
            "account_id": account_id,
            "instrument_id": instrument_id
        },
        doc! {"$set": {
            "owner_uid": &owner_uid,
            "broker_id": &broker_id,
            "account_id": account_id,
            "instrument_id": instrument_id,
            "account_environment": mapping.get_str("environment").unwrap_or("unknown"),
            "capabilities": snapshot,
            "observed_at_ms": now_ms,
            "updated_at": DateTime::now()
        }},
        Some(mongodb::options::UpdateOptions::builder().upsert(true).build()),
    ).await {
        tracing::warn!(error=%error, owner_uid=%owner_uid, broker_id=%broker_id, account_id,
            instrument_id, "broker capability snapshot persistence failed");
        return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"provider capabilities could not be saved"}))).into_response();
    }
    (StatusCode::OK, Json(serde_json::json!({
        "broker_id":broker_id,
        "account_id":account_id,
        "instrument_id":instrument_id,
        "capabilities":capabilities,
        "observed_at_ms":now_ms,
        "message":"Capabilities describe provider support for this account and instrument. Live execution still requires independent authorization, risk, funding and release checks."
    }))).into_response()
}

#[derive(serde::Deserialize)]
pub(crate) struct CapabilityQuery {
    instrument_id: String,
}
