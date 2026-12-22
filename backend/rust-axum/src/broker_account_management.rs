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
