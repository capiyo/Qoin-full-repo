//! Broker-neutral owner-scoped account verification and lifecycle.
use super::*;
use crate::handlers::{ensure_user_record, qoin_uid_from_headers};
use mongodb::bson::{doc, DateTime};

const MAX_ACCOUNT_SNAPSHOT_AGE_MS: i64 = 5_000;

#[rustfmt::skip]
fn discovery_result_is_owner_linked(
    account: &crate::broker_contract::DiscoveredBrokerAccount,
    broker_id: &str,
    linked_account_ids: &HashSet<String>,
) -> bool {
    account.validate(broker_id).is_ok()
        && linked_account_ids.contains(&account.account_id)
}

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

async fn verify_market_data_only(
    state: &AppState,
    registered: &std::sync::Arc<dyn crate::broker_contract::BrokerAdapter>,
    owner_uid: &str,
    broker_id: &str,
    account_id: &str,
    mapping: &mongodb::bson::Document,
) -> (StatusCode, Json<serde_json::Value>) {
    if let Err(error) = registered.authorize_market_data_account(
        owner_uid, account_id, &state.broker_environment, &state.database,
    ).await {
        tracing::warn!(broker_id, account_id, error=%error,
            "provider market-data-only authorization failed");
        return (StatusCode::FORBIDDEN, Json(serde_json::json!({
            "error":"provider did not authorize market-data access for this owner/account"
        })));
    }
    let adapter = match registered.account_scoped_adapter(owner_uid, account_id, &state.database).await {
        Ok(Some(scoped)) => scoped,
        Ok(None) => registered.clone(),
        Err(error) => {
            tracing::warn!(broker_id, account_id, error=%error,
                "market-data-only owner-scoped adapter unavailable");
            return (StatusCode::FORBIDDEN, Json(serde_json::json!({
                "error":"owner-scoped market-data credentials could not be verified"
            })));
        }
    };
    let symbols = match adapter.discover_instruments(owner_uid, account_id).await {
        Ok(values) => normalize_discovered_instrument_symbols(values),
        Err(error) => {
            tracing::warn!(broker_id, account_id, error=%error,
                "provider market-data-only instrument discovery failed");
            return (StatusCode::BAD_GATEWAY, Json(serde_json::json!({
                "error":"provider market-data authorization succeeded but instrument discovery failed"
            })));
        }
    };
    if symbols.is_empty() {
        return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({
            "error":"provider returned no eligible instruments for market-data access"
        })));
    }
    let now_ms = chrono::Utc::now().timestamp_millis();
    let update = state.broker_accounts.update_one(
        doc! {
            "owner_uid": owner_uid,
            "broker_id": broker_id,
            "account_id": account_id,
            "status": { "$in": ["active", "pending_verification"] }
        },
        market_data_only_account_update(now_ms, symbols.len()),
        None,
    ).await;
    match update {
        Ok(result) if result.matched_count == 1 => (
            StatusCode::OK,
            Json(serde_json::json!({
                "verified":true,
                "verification_scope":"market_data",
                "account_verified":false,
                "trading_enabled":false,
                "broker_id":broker_id,
                "account_id":account_id,
                "account_name":mapping.get_str("account_name").unwrap_or(account_id),
                "status":mapping.get_str("status").unwrap_or("pending_verification"),
                "market_data_instrument_count":symbols.len(),
                "message":"Market-data access verified independently. Trading, funding and withdrawal eligibility remain unverified and disabled until their separate provider checks pass."
            }))
        ),
        Ok(_) => (StatusCode::CONFLICT, Json(serde_json::json!({
            "error":"broker account mapping changed during market-data verification; retry"
        }))),
        Err(error) => {
            tracing::error!(%error, owner_uid, broker_id, account_id,
                "market-data verification state could not be persisted");
            (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                "error":"market-data verification could not be saved"
            })))
        }
    }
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
        tracing::info!(broker_id=%broker_id, account_id=%account_id, error=%error,
            "trading authorization unavailable; attempting independent market-data verification");
        return verify_market_data_only(
            &state, &registered, &owner_uid, &broker_id, account_id, &mapping,
        ).await;
    }

    let adapter = match registered.account_scoped_adapter(&owner_uid, account_id, &state.database).await {
        Ok(Some(scoped)) => scoped,
        Ok(None) => registered.clone(),
        Err(error) => {
            tracing::warn!(broker_id=%broker_id, account_id=%account_id, error=%error,
                "owner-scoped broker adapter could not be created");
            return (StatusCode::FORBIDDEN, Json(serde_json::json!({"error":"owner-scoped broker credentials could not be verified"})));
        }
    };
    let snapshot = match adapter.account_snapshot(&owner_uid, account_id).await {
        Ok(snapshot) => snapshot,
        Err(crate::broker_contract::ContractError::Unsupported(_)) => {
            tracing::info!(broker_id=%broker_id, account_id=%account_id,
                "provider does not expose financial snapshots; verifying market-data scope independently");
            return verify_market_data_only(
                &state, &registered, &owner_uid, &broker_id, account_id, &mapping,
            ).await;
        }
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

fn market_data_only_account_update(now_ms: i64, instrument_count: usize) -> Document {
    doc! {
        "$set": {
            "market_data_verified": true,
            "market_data_verified_at_ms": now_ms,
            "market_data_instrument_count": instrument_count as i64,
            "market_data_catalogue_refreshed_at_ms": now_ms,
            "market_data_verification_source": "owner_scoped_provider_adapter",
            "account_verified": false,
            "provider_account_healthy": false,
            "trading_enabled": false,
            "updated_at": DateTime::now()
        },
        "$unset": {
            "account_verified_at": "",
            "account_verified_at_ms": "",
            "provider_snapshot_observed_at_ms": ""
        }
    }
}

#[cfg(test)]
mod tests {
    use super::snapshot_is_current_and_matches;

    #[test]
    #[rustfmt::skip]
    fn account_discovery_rejects_unlinked_or_cross_provider_results() {
        use super::discovery_result_is_owner_linked;
        use crate::broker_contract::DiscoveredBrokerAccount;
        use std::collections::HashSet;
        let linked = HashSet::from(["account-1".to_owned()]);
        let valid = DiscoveredBrokerAccount {
            broker_id:"alpaca".into(), account_id:"account-1".into(),
            display_name:None, account_currency:Some("USD".into()), environment:"paper".into(),
        };
        assert!(discovery_result_is_owner_linked(&valid,"alpaca",&linked));
        let foreign = DiscoveredBrokerAccount { broker_id:"exness".into(), ..valid.clone() };
        assert!(!discovery_result_is_owner_linked(&foreign,"alpaca",&linked));
        let unlinked = DiscoveredBrokerAccount { account_id:"account-2".into(), ..valid.clone() };
        assert!(!discovery_result_is_owner_linked(&unlinked,"alpaca",&linked));
        let invalid_environment = DiscoveredBrokerAccount { environment:String::new(), ..valid.clone() };
        assert!(!discovery_result_is_owner_linked(&invalid_environment,"alpaca",&linked));
    }

    #[test]
    fn discovered_instrument_symbols_are_normalized_deduplicated_and_bounded() {
        let symbols = super::normalize_discovered_instrument_symbols(vec![
            " eurusd ".into(),
            "EURUSD".into(),
            "btcusdt".into(),
            "".into(),
            "bad\nsymbol".into(),
            "x".repeat(129),
        ]);
        assert_eq!(symbols, vec!["EURUSD", "BTCUSDT"]);

        let oversized = (0..1_001).map(|index| format!("SYMBOL{index}")).collect();
        assert_eq!(super::normalize_discovered_instrument_symbols(oversized).len(), 1_000);
    }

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
    let adapter_bundle_version = env!("CARGO_PKG_VERSION");
    let contract_version = crate::broker_contract::BROKER_CONTRACT_VERSION;
    let idempotency_guaranteed = adapter.supports_idempotency_key();
    let discovery_evidence = state.database.collection::<mongodb::bson::Document>(
        "broker_capability_discovery_evidence"
    );
    let evidence = match discovery_evidence.insert_one(doc! {
        "owner_uid": &owner_uid,
        "broker_id": &broker_id,
        "account_id": account_id,
        "instrument_id": instrument_id,
        "account_environment": mapping.get_str("environment").unwrap_or("unknown"),
        "adapter_id": adapter.broker_id(),
        "adapter_bundle_version": adapter_bundle_version,
        "contract_version": contract_version,
        "discovery_method": "BrokerAdapter::capabilities",
        "source_provenance": "owner-authorized account-scoped runtime adapter",
        "evidence_kind": "capability_discovery_not_conformance",
        "idempotency_guaranteed": idempotency_guaranteed,
        "capabilities": snapshot.clone(),
        "observed_at_ms": now_ms,
        "created_at": DateTime::now()
    }, None).await {
        Ok(value) => value.inserted_id,
        Err(error) => {
            tracing::error!(error=%error, owner_uid=%owner_uid, broker_id=%broker_id,
                account_id, instrument_id, "provider capability discovery evidence persistence failed");
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                "error":"provider capability discovery evidence could not be persisted"
            }))).into_response();
        }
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
            "idempotency_guaranteed": idempotency_guaranteed,
            "adapter_bundle_version": adapter_bundle_version,
            "contract_version": contract_version,
            "discovery_evidence_id": evidence.clone(),
            "discovery_method": "BrokerAdapter::capabilities",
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
        "idempotency_guaranteed":idempotency_guaranteed,
        "adapter_bundle_version":adapter_bundle_version,
        "contract_version":contract_version,
        "discovery_evidence_id":evidence.to_string(),
        "observed_at_ms":now_ms,
        "message":"This is an account-scoped capability discovery snapshot, not conformance certification. Live execution still requires independent, current conformance evidence and all authorization, risk, funding and release gates."
    }))).into_response()
}

#[derive(serde::Deserialize)]
pub(crate) struct CapabilityQuery {
    instrument_id: String,
}


/// Refresh provider-side inventory for the signed-in owner's already-linked
/// broker connections. This endpoint never accepts an arbitrary owner or account
/// ID and never creates/activates a mapping; verification remains a separate step.
#[rustfmt::skip]
pub(crate) async fn discover(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> impl IntoResponse {
    use futures_util::TryStreamExt;
    let owner_uid = match qoin_uid_from_headers(state.identity_verifier.as_ref(), &headers).await {
        Ok(uid) => uid,
        Err(status) => return (status, Json(serde_json::json!({"error":"valid Qoin sign-in is required"}))),
    };
    if let Err(status) = ensure_user_record(&state.users, &owner_uid).await {
        return (status, Json(serde_json::json!({"error":"user account is unavailable"})));
    }

    let connections = state.database.collection::<mongodb::bson::Document>("broker_connections");
    let mut cursor = match connections.find(doc! {
        "owner_uid": &owner_uid, "status": "active"
    }, None).await {
        Ok(value) => value,
        Err(error) => {
            tracing::error!(error=%error, owner_uid=%owner_uid, "broker linked-connection discovery lookup failed");
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"linked broker connections are unavailable"})));
        }
    };
    let mut linked: HashMap<String, HashSet<String>> = HashMap::new();
    while let Some(connection) = match cursor.try_next().await {
        Ok(value) => value,
        Err(error) => {
            tracing::error!(error=%error, owner_uid=%owner_uid, "broker linked-connection discovery cursor failed");
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"linked broker connections are unavailable"})));
        }
    } {
        let broker_id = connection.get_str("broker_id").unwrap_or_default().trim().to_ascii_lowercase();
        let account_id = connection.get_str("account_id").unwrap_or_default().trim().to_owned();
        if broker_id.is_empty() || account_id.is_empty() || account_id.len() > 256
            || !broker_id.bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte,b'_'|b'-'))
            || account_id.chars().any(char::is_control)
        { continue; }
        linked.entry(broker_id).or_default().insert(account_id);
    }

    let mut items = Vec::new();
    let mut unsupported = Vec::new();
    let mut failed = Vec::new();
    for (broker_id, linked_ids) in linked {
        let adapter = match state.broker_registry.resolve(&broker_id) {
            Ok(value) => value,
            Err(_) => {
                unsupported.push(serde_json::json!({"broker_id":broker_id,"reason":"adapter_not_registered"}));
                continue;
            }
        };
        match tokio::time::timeout(
            std::time::Duration::from_secs(20),
            adapter.discover_accounts(&owner_uid, &state.database),
        ).await {
            Ok(Ok(accounts)) => {
                for account in accounts {
                    if !discovery_result_is_owner_linked(&account, &broker_id, &linked_ids) {
                        tracing::warn!(owner_uid=%owner_uid, broker_id=%broker_id,
                            account_id=%account.account_id, "provider discovery returned invalid or unlinked account; discarded");
                        continue;
                    }
                    items.push(serde_json::json!({
                        "broker_id":account.broker_id,
                        "account_id":account.account_id,
                        "display_name":account.display_name,
                        "account_currency":account.account_currency,
                        "environment":account.environment,
                        "verification_required":true
                    }));
                }
            }
            Ok(Err(crate::broker_contract::ContractError::Unsupported(_))) => {
                unsupported.push(serde_json::json!({"broker_id":broker_id,"reason":"account_discovery_unsupported"}));
            }
            Ok(Err(error)) => {
                tracing::warn!(owner_uid=%owner_uid, broker_id=%broker_id, error=%error,
                    "provider linked-account discovery failed");
                failed.push(serde_json::json!({"broker_id":broker_id,"reason":"provider_discovery_failed"}));
            }
            Err(_) => {
                failed.push(serde_json::json!({"broker_id":broker_id,"reason":"provider_discovery_timeout"}));
            }
        }
    }
    items.sort_by(|left,right| {
        let lb=left.get("broker_id").and_then(serde_json::Value::as_str).unwrap_or_default();
        let rb=right.get("broker_id").and_then(serde_json::Value::as_str).unwrap_or_default();
        let la=left.get("account_id").and_then(serde_json::Value::as_str).unwrap_or_default();
        let ra=right.get("account_id").and_then(serde_json::Value::as_str).unwrap_or_default();
        (lb,la).cmp(&(rb,ra))
    });
    (StatusCode::OK, Json(serde_json::json!({
        "items":items,
        "unsupported":unsupported,
        "failed":failed,
        "message":"Only already-linked accounts owned by this user are inventoried. Verify accounts separately before scanner selection or execution."
    })))
}


#[derive(Debug, Clone, Deserialize)]
pub(crate) struct PurposeAccountSelectionInput {
    pub purpose: String,
    #[serde(default)]
    pub accounts: Vec<PurposeAccountRef>,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct PurposeAccountRef {
    pub broker_id: String,
    pub account_id: String,
}

fn valid_account_selection_purpose(purpose: &str) -> bool {
    matches!(
        purpose,
        "market_data" | "backtest_data" | "live_trading"
            | "funding" | "withdrawal" | "portfolio_reporting"
    )
}

fn purpose_requires_live_account(purpose: &str) -> bool {
    matches!(purpose, "live_trading" | "funding" | "withdrawal")
}

fn purpose_requires_trading_enabled(purpose: &str) -> bool {
    purpose == "live_trading"
}

fn purpose_account_eligibility_filter(
    owner_uid: &str, broker_id: &str, account_id: &str, purpose: &str,
) -> mongodb::bson::Document {
    let mut filter = doc! {
        "owner_uid": owner_uid,
        "broker_id": broker_id,
        "account_id": account_id,
    };
    if purpose == "market_data" {
        // Read-only market data can be authorized independently of a financial
        // account snapshot or dealing permission. Existing fully verified
        // accounts remain eligible for backward compatibility.
        filter.insert("$or", vec![
            doc! {
                "market_data_verified": true,
                "status": { "$in": ["active", "pending_verification"] }
            },
            doc! {
                "status": "active",
                "account_verified": true,
                "provider_account_healthy": true
            }
        ]);
    } else {
        filter.insert("status", "active");
        filter.insert("account_verified", true);
        filter.insert("provider_account_healthy", true);
    }
    if purpose_requires_live_account(purpose) {
        filter.insert("account_type", "live");
    }
    if purpose_requires_trading_enabled(purpose) {
        filter.insert("trading_enabled", true);
    }
    filter
}

/// Changing a protected account scope increments the scanner generation even
/// when the scanner is already stopping or appears idle. Any in-flight worker
/// holding the previous generation loses authority at its next pre-dispatch
/// or pre-submit lease check.
fn scanner_account_scope_fence_update(now_ms: i64) -> mongodb::bson::Document {
    doc! {
        "$set": {
            "desired_state": "stopped",
            "status": "stop_requested",
            "scanner_worker": "stop_requested",
            "execution_enabled": false,
            "execution_mode": "disabled",
            "active_opportunities": 0,
            "updated_at_ms": now_ms,
            "last_error": "Live trading or market-data account selection changed; restart scanner to acquire the new verified scope."
        },
        "$inc": { "generation": 1_i64 }
    }
}

fn validate_purpose_account_refs(accounts: &[PurposeAccountRef]) -> Result<(), &'static str> {
    if accounts.len() > 50 {
        return Err("A purpose may select at most 50 broker accounts.");
    }
    let mut unique = HashSet::new();
    for account in accounts {
        let broker_id = account.broker_id.trim().to_ascii_lowercase();
        let account_id = account.account_id.trim();
        if broker_id.is_empty()
            || broker_id.len() > 64
            || !broker_id.bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'_' | b'-'))
            || account_id.is_empty()
            || account_id.len() > 256
            || account_id.chars().any(char::is_control)
            || !unique.insert((broker_id, account_id.to_owned()))
        {
            return Err("Each selection must contain a unique valid broker_id and account_id.");
        }
    }
    Ok(())
}

/// Read independent account selections. A selection for one purpose is never
/// reused as the selection for another purpose.
pub(crate) async fn get_purpose_account_selections(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> impl IntoResponse {
    let owner_uid = match qoin_uid_from_headers(state.identity_verifier.as_ref(), &headers).await {
        Ok(uid) => uid,
        Err(status) => return (status, Json(serde_json::json!({"error":"valid Qoin sign-in is required"}))),
    };
    let selections = state.database.collection::<mongodb::bson::Document>("broker_account_purpose_selections");
    match selections.find(doc!{"owner_uid":&owner_uid}, None).await {
        Ok(mut cursor) => {
            let mut items = Vec::new();
            loop {
                match cursor.try_next().await {
                    Ok(Some(mut document)) => {
                        document.remove("_id");
                        document.remove("owner_uid");
                        items.push(serde_json::to_value(document).unwrap_or_default());
                    }
                    Ok(None) => break,
                    Err(error) => {
                        tracing::error!(error=%error, owner_uid=%owner_uid, "purpose account selection cursor failed");
                        return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"account selections are unavailable"})));
                    }
                }
            }
            (StatusCode::OK, Json(serde_json::json!({"items":items})))
        }
        Err(error) => {
            tracing::error!(error=%error, owner_uid=%owner_uid, "purpose account selections lookup failed");
            (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"account selections are unavailable"})))
        }
    }
}

/// Save a purpose-specific account set only after checking every exact
/// owner/broker/account mapping. Live trading has stricter live/trading gates.
pub(crate) async fn put_purpose_account_selection(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(input): Json<PurposeAccountSelectionInput>,
) -> impl IntoResponse {
    let owner_uid = match qoin_uid_from_headers(state.identity_verifier.as_ref(), &headers).await {
        Ok(uid) => uid,
        Err(status) => return (status, Json(serde_json::json!({"error":"valid Qoin sign-in is required"}))),
    };
    let purpose = input.purpose.trim().to_ascii_lowercase();
    if !valid_account_selection_purpose(&purpose) {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({
            "error":"purpose must be market_data, backtest_data, live_trading, funding, withdrawal or portfolio_reporting"
        })));
    }
    if let Err(message) = validate_purpose_account_refs(&input.accounts) {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":message})));
    }

    let mut selected = Vec::with_capacity(input.accounts.len());
    for requested in &input.accounts {
        let broker_id = requested.broker_id.trim().to_ascii_lowercase();
        let account_id = requested.account_id.trim();
        let filter = purpose_account_eligibility_filter(
            &owner_uid, &broker_id, account_id, &purpose,
        );
        let account = match state.broker_accounts.find_one(filter, None).await {
            Ok(Some(account)) => account,
            Ok(None) => return (StatusCode::FORBIDDEN, Json(serde_json::json!({
                "error":"Every selected account must satisfy this purpose's owner-scoped verification requirements; live trading additionally requires a fully verified live trading-enabled account.",
                "broker_id":broker_id,
                "account_id":account_id,
                "purpose":purpose
            }))),
            Err(error) => {
                tracing::error!(error=%error, owner_uid=%owner_uid, broker_id=%broker_id, account_id, "purpose account selection validation failed");
                return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"selected account eligibility could not be verified"})));
            }
        };
        selected.push(doc!{
            "broker_id":broker_id,
            "account_id":account_id,
            "account_name":account.get_str("account_name").unwrap_or(account_id),
            "environment":account.get_str("environment").unwrap_or("unknown")
        });
    }

    let now_ms = chrono::Utc::now().timestamp_millis();
    if matches!(purpose.as_str(), "live_trading" | "market_data") {
        // Changing live execution or market-data account scope invalidates the
        // active scanner generation. Stop first so no worker continues with stale scope.
        let controls = state.database.collection::<mongodb::bson::Document>("scanner_controls");
        if let Err(error) = controls.update_one(
            doc!{"owner_uid":&owner_uid},
            scanner_account_scope_fence_update(now_ms),
            None,
        ).await {
            tracing::error!(error=%error, owner_uid=%owner_uid, "scanner could not be fenced before live account selection change");
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                "error":"live account selection was not changed because the running scanner could not be safely stopped"
            })));
        }
    }
    let selections = state.database.collection::<mongodb::bson::Document>("broker_account_purpose_selections");
    let update = selections.update_one(
        doc!{"owner_uid":&owner_uid,"purpose":&purpose},
        doc!{"$set":{
            "accounts":selected.clone(),
            "configured":!selected.is_empty(),
            "updated_at_ms":now_ms
        },"$setOnInsert":{"owner_uid":&owner_uid,"purpose":&purpose,"created_at_ms":now_ms}},
        Some(mongodb::options::UpdateOptions::builder().upsert(true).build())
    ).await;
    match update {
        Ok(_) => (
            StatusCode::OK,
            Json(serde_json::json!({
                "purpose":purpose,
                "accounts":selected,
                "configured":!selected.is_empty(),
                "updated_at_ms":now_ms,
                "message":"Account selection saved for this purpose only. Other purpose selections are unchanged."
            }))
        ),
        Err(error) => {
            tracing::error!(error=%error, owner_uid=%owner_uid, purpose=%purpose, "purpose account selection persistence failed");
            (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"account selection could not be saved"})))
        }
    }
}

#[cfg(test)]
mod purpose_account_selection_tests {
    use super::{scanner_account_scope_fence_update, valid_account_selection_purpose, validate_purpose_account_refs, PurposeAccountRef};

    #[test]
    fn account_scope_change_always_increments_generation_and_disables_dispatch() {
        let update = scanner_account_scope_fence_update(1234);
        assert_eq!(
            update.get_document("$inc").unwrap().get_i64("generation").unwrap(),
            1
        );
        let set = update.get_document("$set").unwrap();
        assert_eq!(set.get_str("desired_state").unwrap(), "stopped");
        assert_eq!(set.get_bool("execution_enabled").unwrap(), false);
        assert_eq!(set.get_str("execution_mode").unwrap(), "disabled");
        assert_eq!(set.get_i64("updated_at_ms").unwrap(), 1234);
    }

    #[test]
    fn purpose_names_are_explicit_and_independent() {
        for purpose in [
            "market_data", "backtest_data", "live_trading",
            "funding", "withdrawal", "portfolio_reporting",
        ] {
            assert!(valid_account_selection_purpose(purpose));
        }
        for purpose in ["backtest", "trading", "default", "reporting", "market", "exness", ""] {
            assert!(!valid_account_selection_purpose(purpose));
        }
    }

    #[test]
    fn account_type_and_trading_permissions_are_purpose_specific() {
        for purpose in ["live_trading", "funding", "withdrawal"] {
            assert!(super::purpose_requires_live_account(purpose));
        }
        for purpose in ["market_data", "backtest_data", "portfolio_reporting"] {
            assert!(!super::purpose_requires_live_account(purpose));
        }
        assert!(super::purpose_requires_trading_enabled("live_trading"));
        for purpose in ["market_data", "backtest_data", "funding", "withdrawal", "portfolio_reporting"] {
            assert!(!super::purpose_requires_trading_enabled(purpose));
        }
    }

    #[test]
    fn selection_rejects_duplicate_or_malformed_account_keys() {
        let valid = PurposeAccountRef { broker_id:"alpaca".into(), account_id:"account-1".into() };
        assert!(validate_purpose_account_refs(&[valid.clone()]).is_ok());
        assert!(validate_purpose_account_refs(&[valid.clone(), valid]).is_err());
        assert!(validate_purpose_account_refs(&[PurposeAccountRef { broker_id:"".into(), account_id:"a".into() }]).is_err());
        assert!(validate_purpose_account_refs(&[PurposeAccountRef { broker_id:"alpaca".into(), account_id:"bad\naccount".into() }]).is_err());
    }

    #[test]
    fn empty_selection_is_a_valid_explicit_clear() {
        assert!(validate_purpose_account_refs(&[]).is_ok());
    }
}

fn purpose_account_selection_filter(
    owner_uid: &str,
    purpose: &str,
    broker_id: &str,
    account_id: &str,
) -> mongodb::bson::Document {
    doc!{
        "owner_uid":owner_uid,
        "purpose":purpose,
        "configured":true,
        "accounts":{"$elemMatch":{"broker_id":broker_id,"account_id":account_id}}
    }
}

/// Check the durable owner-scoped selection for a single financial/trading purpose.
/// This is intentionally a fresh MongoDB read at operation time, not a UI/cache check.
pub(crate) async fn account_is_selected_for_purpose(
    database: &mongodb::Database,
    owner_uid: &str,
    purpose: &str,
    broker_id: &str,
    account_id: &str,
) -> Result<bool, mongodb::error::Error> {
    let selections = database.collection::<mongodb::bson::Document>("broker_account_purpose_selections");
    Ok(selections.find_one(
        purpose_account_selection_filter(owner_uid, purpose, broker_id, account_id), None
    ).await?.is_some())
}

#[cfg(test)]
mod purpose_account_selection_filter_tests {
    use super::{market_data_only_account_update, purpose_account_eligibility_filter, purpose_account_selection_filter};

    #[test]
    fn market_data_selection_accepts_independent_read_only_verification() {
        let filter = purpose_account_eligibility_filter("owner-a", "ig", "acct-1", "market_data");
        assert_eq!(filter.get_str("owner_uid").unwrap(), "owner-a");
        assert!(!filter.contains_key("account_verified"));
        assert!(!filter.contains_key("trading_enabled"));
        let alternatives = filter.get_array("$or").unwrap();
        assert_eq!(alternatives.len(), 2);
        assert_eq!(alternatives[0].as_document().unwrap().get_bool("market_data_verified").unwrap(), true);
        assert_eq!(alternatives[1].as_document().unwrap().get_bool("account_verified").unwrap(), true);
    }

    #[test]
    fn live_trading_selection_keeps_full_financial_and_live_gates() {
        let filter = purpose_account_eligibility_filter("owner-a", "ig", "acct-1", "live_trading");
        assert_eq!(filter.get_str("status").unwrap(), "active");
        assert_eq!(filter.get_bool("account_verified").unwrap(), true);
        assert_eq!(filter.get_bool("provider_account_healthy").unwrap(), true);
        assert_eq!(filter.get_str("account_type").unwrap(), "live");
        assert_eq!(filter.get_bool("trading_enabled").unwrap(), true);
    }

    #[test]
    fn read_only_market_data_verification_revokes_stale_live_authority() {
        let update = market_data_only_account_update(1_700_000_000_000, 12);
        let set = update.get_document("$set").unwrap();
        assert_eq!(set.get_bool("market_data_verified").unwrap(), true);
        assert_eq!(set.get_bool("account_verified").unwrap(), false);
        assert_eq!(set.get_bool("provider_account_healthy").unwrap(), false);
        assert_eq!(set.get_bool("trading_enabled").unwrap(), false);
        assert_eq!(set.get_i64("market_data_instrument_count").unwrap(), 12);
        let unset = update.get_document("$unset").unwrap();
        assert!(unset.contains_key("account_verified_at"));
        assert!(unset.contains_key("provider_snapshot_observed_at_ms"));
    }

    #[test]
    fn purpose_selection_filter_is_owner_purpose_and_exact_subaccount_scoped() {
        let filter = purpose_account_selection_filter("owner-a", "funding", "alpaca", "acct-1");
        assert_eq!(filter.get_str("owner_uid").unwrap(), "owner-a");
        assert_eq!(filter.get_str("purpose").unwrap(), "funding");
        assert!(filter.get_bool("configured").unwrap());
        let account = filter.get_document("accounts").unwrap()
            .get_document("$elemMatch").unwrap();
        assert_eq!(account.get_str("broker_id").unwrap(), "alpaca");
        assert_eq!(account.get_str("account_id").unwrap(), "acct-1");
        assert_ne!(filter.get_str("purpose").unwrap(), "withdrawal");
    }
}


#[rustfmt::skip]
fn normalize_discovered_instrument_symbols(symbols: Vec<String>) -> Vec<String> {
    let mut seen = HashSet::new();
    symbols.into_iter()
        .map(|symbol| symbol.trim().to_ascii_uppercase())
        .filter(|symbol| !symbol.is_empty() && symbol.len() <= 128 && !symbol.chars().any(char::is_control))
        .filter(|symbol| seen.insert(symbol.clone()))
        .take(1_000)
        .collect()
}


/// Provider-neutral, owner-scoped instrument discovery for a verified linked account.
#[rustfmt::skip]
pub(crate) async fn discover_instruments(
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

    match account_is_selected_for_purpose(
        &state.database, &owner_uid, "market_data", &broker_id, account_id
    ).await {
        Ok(true) => {}
        Ok(false) => return (StatusCode::FORBIDDEN, Json(serde_json::json!({
            "error":"instrument discovery requires this account to be selected for market_data"
        }))),
        Err(error) => {
            tracing::error!(error=%error, owner_uid=%owner_uid, broker_id=%broker_id, account_id,
                "market_data account selection revalidation failed");
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                "error":"market_data account selection could not be revalidated"
            })));
        },
    }

    match state.broker_accounts.find_one(doc!{
        "owner_uid": &owner_uid,
        "broker_id": &broker_id,
        "account_id": account_id,
        "$or": [
            { "market_data_verified": true, "status": { "$in": ["active", "pending_verification"] } },
            { "status": "active", "account_verified": true, "provider_account_healthy": true }
        ]
    }, None).await {
        Ok(Some(_)) => {}
        Ok(None) => return (StatusCode::FORBIDDEN, Json(serde_json::json!({
            "error":"instrument discovery requires an active, verified and healthy linked account"
        }))),
        Err(error) => {
            tracing::error!(error=%error, owner_uid=%owner_uid, broker_id=%broker_id, "broker instrument account lookup failed");
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"broker account state is unavailable"})));
        }
    }

    let registered = match state.broker_registry.resolve(&broker_id) {
        Ok(adapter) => adapter,
        Err(error) => return (StatusCode::NOT_IMPLEMENTED, Json(serde_json::json!({
            "error":"provider has no registered instrument discovery adapter",
            "broker_id":broker_id,
            "detail":error.to_string()
        }))),
    };
    if let Err(error) = registered.authorize_market_data_account(
        &owner_uid, account_id, &state.broker_environment, &state.database
    ).await {
        tracing::warn!(broker_id=%broker_id, account_id=%account_id, error=%error,
            "provider rejected instrument discovery authorization");
        return (StatusCode::FORBIDDEN, Json(serde_json::json!({"error":"provider authorization for this owner/account could not be verified"})));
    }

    let adapter = match registered.account_scoped_adapter(&owner_uid, account_id, &state.database).await {
        Ok(Some(scoped)) => scoped,
        Ok(None) => registered,
        Err(error) => {
            tracing::warn!(broker_id=%broker_id, account_id=%account_id, error=%error,
                "owner-scoped instrument adapter could not be created");
            return (StatusCode::FORBIDDEN, Json(serde_json::json!({"error":"owner-scoped broker credentials could not be verified"})));
        }
    };

    let symbols = match adapter.discover_instruments(&owner_uid, account_id).await {
        Ok(symbols) => normalize_discovered_instrument_symbols(symbols),
        Err(crate::broker_contract::ContractError::Unsupported(message)) => {
            return (StatusCode::NOT_IMPLEMENTED, Json(serde_json::json!({
                "error":"provider does not support instrument discovery",
                "broker_id":broker_id,
                "detail":message
            })));
        }
        Err(error) => {
            tracing::warn!(broker_id=%broker_id, account_id=%account_id, error=%error,
                "provider instrument discovery failed");
            return (StatusCode::BAD_GATEWAY, Json(serde_json::json!({"error":"provider instrument discovery failed"})));
        }
    };

    let count = symbols.len();
    (
        StatusCode::OK,
        Json(serde_json::json!({
            "broker_id":broker_id,
            "account_id":account_id,
            "instruments":symbols,
            "count":count,
            "message":"Provider-neutral instrument inventory retrieved for the verified linked account."
        }))
    )
}
