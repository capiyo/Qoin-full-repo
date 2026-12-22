use super::*;
use crate::handlers::{ensure_user_record, execution_token_authorized, qoin_uid_from_headers};

#[derive(Deserialize)]
pub(super) struct BrokerReadinessQuery { brokers: Option<String>, account_id: Option<String>, instrument_id: Option<String> }

pub(super) async fn get_broker_readiness(
    State(s): State<AppState>,
    Query(query): Query<BrokerReadinessQuery>,
    headers: HeaderMap,
) -> impl IntoResponse {
    let owner_uid = match qoin_uid_from_headers(s.identity_verifier.as_ref(), &headers).await {
        Ok(uid) => uid,
        Err(status) => return (status, Json(serde_json::json!({"error":"valid Qoin sign-in is required"}))),
    };
    if let Err(status) = ensure_user_record(&s.users, &owner_uid).await {
        return (status, Json(serde_json::json!({"error":"user account is unavailable"})));
    }
    if query.instrument_id.as_deref().is_some_and(|value| {
        let value = value.trim();
        value.is_empty() || value.len() > 128 || value.chars().any(char::is_control)
    }) {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"invalid instrument_id for broker capability lookup"})));
    }
    let instrument_id = query.instrument_id.as_deref().map(str::trim).filter(|value| !value.is_empty());
    let (wallet_eligible, wallet_balance_kes, wallet_minimum_kes) =
        match crate::payments::live_wallet_eligibility(&s, &owner_uid).await {
            Ok(result) => result,
            Err(status) => return (status, Json(serde_json::json!({"error":"Qoin wallet eligibility is unavailable"}))),
        };

    let catalogue = broker_catalogue::catalogue();
    let catalogue_items = catalogue["items"].as_array().cloned().unwrap_or_default();
    let mut seen_requested = HashSet::new();
    let mut requested = Vec::new();
    for raw_id in query.brokers.unwrap_or_default().split(',') {
        let id = raw_id.trim().to_ascii_lowercase();
        if !id.is_empty() && seen_requested.insert(id.clone()) {
            requested.push(id);
            if requested.len() == 20 { break; }
        }
    }
    let requested_set: HashSet<String> = requested.iter().cloned().collect();
    let mut selected: Vec<serde_json::Value> = requested.iter().map(|id| {
        catalogue_items.iter().find(|item| item["id"].as_str() == Some(id.as_str())).cloned()
            .unwrap_or_else(|| serde_json::json!({"id":id,"known":false,"execution_ready":false,
                "reason":"provider is not in the supported catalogue"}))
    }).collect();

    let configured = s.broker_registry.configured_brokers().unwrap_or_default();
    let configured_set: HashSet<String> = configured.iter().cloned().collect();
    let configured_count = selected.iter().filter(|item| item["id"].as_str()
        .is_some_and(|id| configured_set.contains(id))).count();

    let options = FindOptions::builder().sort(doc!{"updated_at":-1}).limit(100).build();
    let mut account_filter = doc!{"owner_uid":&owner_uid,"status":"active","account_type":"live","account_verified":true,"provider_account_healthy":true};
    if let Some(account_id) = query.account_id.as_deref().map(str::trim).filter(|value| !value.is_empty()) {
        account_filter.insert("account_id", account_id);
    }
    let mut account_cursor = match s.broker_accounts.find(account_filter, Some(options)).await {
        Ok(cursor) => cursor,
        Err(error) => {
            tracing::error!(error=%error, "user broker account readiness lookup failed");
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"broker account readiness unavailable"})));
        }
    };

    // A mapped account is not considered connected merely because a database
    // record exists. Verify the live provider snapshot through the registered
    // adapter and require a fresh, healthy, trade-enabled account response.
    let now_ms = chrono::Utc::now().timestamp_millis();
    let mut connected_account_count = 0usize;
    let mut ready_provider_ids = HashSet::new();
    let mut funded_provider_ids = HashSet::new();
    let mut account_blockers = Vec::new();
    let mut account_capabilities: Vec<serde_json::Value> = Vec::new();
    let mut account_snapshots: Vec<serde_json::Value> = Vec::new();
    loop {
        let account = match account_cursor.try_next().await {
            Ok(Some(account)) => account,
            Ok(None) => break,
            Err(error) => {
                tracing::error!(error=%error, "user broker account readiness cursor failed");
                return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"broker account readiness unavailable"})));
            }
        };
        let broker_id = account.get_str("broker_id").unwrap_or_default().to_ascii_lowercase();
        if !requested_set.contains(&broker_id) { continue; }
        if !account.get_bool("trading_enabled").unwrap_or(false) {
            account_blockers.push(format!("{broker_id}: account trading permission is disabled"));
            continue;
        }
        let account_id = account.get_str("account_id").unwrap_or_default();
        let registered_adapter = match s.broker_registry.resolve(&broker_id) {
            Ok(adapter) => adapter,
            Err(_) => {
                account_blockers.push(format!("{broker_id}: no registered execution adapter"));
                continue;
            }
        };
        if let Err(error) = registered_adapter.authorize_account(
            &owner_uid, account_id, &s.broker_environment, &s.database
        ).await {
            tracing::warn!(broker_id=%broker_id, account_id, error=%error,
                "provider adapter rejected account during readiness");
            account_blockers.push(format!("{broker_id}: provider account authorization failed"));
            continue;
        }
        let adapter = match registered_adapter.account_scoped_adapter(
            &owner_uid, account_id, &s.database
        ).await {
            Ok(Some(adapter)) => adapter,
            Ok(None) => registered_adapter,
            Err(error) => {
                tracing::warn!(broker_id=%broker_id, account_id, error=%error,
                    "owner-scoped provider adapter unavailable during readiness");
                account_blockers.push(format!("{broker_id}: owner-scoped provider credentials are unavailable"));
                continue;
            }
        };
        match adapter.account_snapshot(&owner_uid, account_id).await {
            Ok(snapshot) => {
                let fresh = snapshot.observed_at_ms > 0
                    && snapshot.observed_at_ms <= now_ms
                    && now_ms.saturating_sub(snapshot.observed_at_ms) <= 5_000;
                let identity_matches = snapshot.broker_id.eq_ignore_ascii_case(&broker_id)
                    && snapshot.account_id == account_id;
                if fresh && identity_matches && snapshot.validate().is_ok() {
                    account_snapshots.push(serde_json::json!({
                        "broker_id": snapshot.broker_id,
                        "account_id": snapshot.account_id,
                        "account_currency": snapshot.account_currency,
                        "balance": snapshot.balance.as_ref().map(|value| value.to_string()),
                        "equity": snapshot.equity.to_string(),
                        "available_margin": snapshot.available_margin.to_string(),
                        "gross_exposure": snapshot.gross_exposure.to_string(),
                        "daily_realized_pnl": snapshot.daily_realized_pnl.to_string(),
                        "daily_unrealized_pnl": snapshot.daily_unrealized_pnl.to_string(),
                        "open_positions": snapshot.open_positions,
                        "pending_orders": snapshot.pending_orders,
                        "observed_at_ms": snapshot.observed_at_ms,
                        "account_healthy": snapshot.account_healthy,
                        "trading_enabled": snapshot.trading_enabled
                    }));
                    connected_account_count += 1;
                    ready_provider_ids.insert(broker_id.clone());
                    if let Some(instrument_id) = instrument_id {
                        let capabilities = match adapter.capabilities(&owner_uid, account_id, instrument_id).await {
                            Ok(value) => serde_json::to_value(value).ok(),
                            Err(error) => {
                                tracing::warn!(broker_id=%broker_id, account_id=%account_id,
                                    instrument_id=%instrument_id, error=%error,
                                    "broker instrument capability lookup failed");
                                None
                            }
                        };
                        account_capabilities.push(serde_json::json!({
                            "broker_id": broker_id,
                            "account_id": account_id,
                            "instrument_id": instrument_id,
                            "capabilities": capabilities
                        }));
                    }
                    let funding_transfers = s.database.collection::<Document>("broker_funding_transfers");
                    match funding_transfers.find_one(doc!{
                        "owner_uid":&owner_uid,
                        "broker_id":&broker_id,
                        "account_id":account_id,
                        "source":"qoin_wallet",
                        "status":"confirmed",
                        "broker_balance_verified":true,
                        "reconciled":true
                    }, Some(FindOneOptions::builder().sort(doc!{"confirmed_at":-1}).build())).await {
                        Ok(Some(_)) => { funded_provider_ids.insert(broker_id); }
                        Ok(None) => account_blockers.push(format!(
                            "{broker_id}/{account_id}: Qoin wallet funds have not been transferred to and confirmed in this broker account"
                        )),
                        Err(error) => {
                            tracing::error!(error=%error,owner_uid=%owner_uid,broker_id=%broker_id,
                                account_id=%account_id,"broker funding confirmation lookup failed during readiness");
                            account_blockers.push(format!(
                                "{broker_id}/{account_id}: broker funding confirmation could not be verified"
                            ));
                        }
                    }
                } else {
                    account_blockers.push(format!("{broker_id}: live account snapshot is stale, unhealthy, disabled or mismatched"));
                }
            }
            Err(error) => {
                tracing::warn!(broker_id=%broker_id,account_id=%account_id,error=%error,
                    "broker account readiness snapshot failed");
                account_blockers.push(format!("{broker_id}: provider account could not be verified"));
            }
        }
    }

    let mut execution_ready_count = 0usize;
    for item in &mut selected {
        let id = item["id"].as_str().unwrap_or_default().to_ascii_lowercase();
        let ready = ready_provider_ids.contains(&id);
        let funding_confirmed = funded_provider_ids.contains(&id);
        item["execution_ready"] = serde_json::Value::Bool(ready);
        item["funding_confirmed"] = serde_json::Value::Bool(funding_confirmed);
        item["connected_account_count"] = serde_json::Value::from(
            if ready { 1_u64 } else { 0_u64 }
        );
        if ready { execution_ready_count += 1; }
    }

    let release_approved = std::env::var("QOIN_LIVE_EXECUTION_APPROVED")
        .map(|value| matches!(value.trim().to_ascii_lowercase().as_str(),"1"|"true"|"yes"|"on"))
        .unwrap_or(false);
    let kill_switch_enabled = match s.trading_controls.find_one(doc!{"_id":"execution"},None).await {
        Ok(Some(control)) => control.get_bool("enabled").unwrap_or(false),
        Ok(None) => false,
        Err(error) => {
            tracing::error!(error=%error,"live trading kill-switch lookup failed during readiness");
            false
        }
    };
    let dispatch_enabled = release_approved && kill_switch_enabled;
    let all_selected_ready = !selected.is_empty() && execution_ready_count == selected.len();
    let funding_confirmed_count = selected.iter().filter(|item| item["funding_confirmed"] == true).count();
    let all_selected_funded = !selected.is_empty() && funding_confirmed_count == selected.len();
    let can_submit = all_selected_ready && all_selected_funded && dispatch_enabled && wallet_eligible;
    let mut blockers = Vec::new();
    if selected.is_empty() {
        blockers.push("Select at least one broker before requesting live execution readiness.".to_string());
    }
    if configured.is_empty() {
        blockers.push("No provider-specific execution adapter is registered in this runtime.".to_string());
    }
    if execution_ready_count < selected.len() {
        blockers.extend(account_blockers.clone());
        blockers.push("Every selected provider needs a mapped, owner-authorized, healthy live account with a fresh provider snapshot.".to_string());
    }
    if funding_confirmed_count < selected.len() {
        blockers.extend(account_blockers.into_iter().filter(|item| item.contains("broker account") || item.contains("broker funding")));
        blockers.push("Every selected live broker account needs a provider-confirmed, balance-verified and reconciled Qoin-wallet funding transfer.".to_string());
        blockers.push("A production Qoin-wallet-to-broker funding adapter is not yet available in this deployment; an M-Pesa wallet deposit alone does not fund broker margin.".to_string());
    }
    if !release_approved {
        blockers.push("QOIN_LIVE_EXECUTION_APPROVED is not enabled; provider sandbox conformance and production release approval are still required.".to_string());
    }
    if !kill_switch_enabled {
        blockers.push("The operator trading kill switch is engaged; no live orders can be submitted.".to_string());
    }
    if !wallet_eligible {
        if let Some(minimum) = wallet_minimum_kes {
            blockers.push(format!("Cleared Qoin wallet balance is {wallet_balance_kes} KES; the configured live-trading threshold is {minimum} KES."));
        } else {
            blockers.push("QOIN_LIVE_MIN_WALLET_KES is not configured with a positive threshold; live trading remains locked.".to_string());
        }
    }
    (StatusCode::OK, Json(serde_json::json!({
        "selected_count": selected.len(),
        "execution_ready_count": execution_ready_count,
        "funding_confirmed_count": funding_confirmed_count,
        "connected_account_count": connected_account_count,
        "configured_adapter_count": configured_count,
        "configured_environment_provider_count": s.broker_environment.configured_provider_ids().len(),
        "configured_adapters": configured,
        "can_submit": can_submit,
        "dispatch_enabled": dispatch_enabled,
        "items": selected,
        "account_capabilities": account_capabilities,
        "account_snapshots": account_snapshots,
        "blockers": blockers,
        "message": if can_submit {
            "Selected live broker accounts passed the current account-readiness checks."
        } else {
            "Live order submission is blocked until every account and operator release gate passes."
        }
    })))
}

pub(super) async fn get_broker_configuration(State(s): State<AppState>, headers: HeaderMap) -> impl IntoResponse {
    let owner_uid = match qoin_uid_from_headers(s.identity_verifier.as_ref(), &headers).await {
        Ok(uid) => uid,
        Err(status) => return (status, Json(serde_json::json!({"error":"valid Qoin sign-in is required"}))),
    };
    if let Err(status) = ensure_user_record(&s.users, &owner_uid).await {
        return (status, Json(serde_json::json!({"error":"user account is unavailable"})));
    }
    let configured = s.broker_registry.configured_brokers().unwrap_or_default();
    let mut status = s.broker_environment.public_status(&configured);
    let release_approved = std::env::var("QOIN_LIVE_EXECUTION_APPROVED")
        .map(|value| matches!(value.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on"))
        .unwrap_or(false);
    let operator_enabled = s.trading_controls.find_one(
        doc! { "_id": "execution" }, None
    ).await.ok().flatten().and_then(|control| control.get_bool("enabled").ok()).unwrap_or(false);
    status["live_execution_capability"] = serde_json::Value::Bool(true);
    status["execution_enabled"] = serde_json::Value::Bool(
        release_approved && operator_enabled && !configured.is_empty()
    );
    status["configured_adapters"] = serde_json::json!(configured);
    (StatusCode::OK, Json(status))
}


#[derive(Debug, Deserialize)]
pub(super) struct ProvisionBrokerAccountRequest {
    owner_uid: String,
    broker_id: String,
    account_id: String,
    account_name: String,
    account_type: String,
    base_currency: String,
    #[serde(default)]
    trading_enabled: bool,
}

pub(super) async fn provision_broker_account(
    State(s): State<AppState>,
    headers: HeaderMap,
    Json(request): Json<ProvisionBrokerAccountRequest>,
) -> impl IntoResponse {
    if !execution_token_authorized(&headers) {
        return (StatusCode::UNAUTHORIZED, Json(serde_json::json!({"error":"operator authorization required"})));
    }
    let owner_uid = request.owner_uid.trim();
    let broker_id = request.broker_id.trim().to_ascii_lowercase();
    let account_id = request.account_id.trim();
    let account_name = request.account_name.trim();
    let account_type = request.account_type.trim().to_ascii_lowercase();
    let base_currency = request.base_currency.trim().to_ascii_uppercase();
    if owner_uid.is_empty() || owner_uid.len() > 128
        || broker_id.is_empty() || broker_id.len() > 64
        || !broker_id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
        || account_id.is_empty() || account_id.len() > 256
        || account_name.is_empty() || account_name.len() > 80
        || !matches!(account_type.as_str(), "live" | "demo")
        || base_currency.len() < 3 || base_currency.len() > 12
        || !base_currency.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
    {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"invalid broker account provisioning fields"})));
    }
    if !s.broker_environment.account_authorized(&broker_id, account_id) {
        return (StatusCode::FORBIDDEN, Json(serde_json::json!({"error":"broker subaccount is not present in backend environment allowlist"})));
    }
    match s.users.find_one(doc!{"_id":owner_uid,"status":"active"}, None).await {
        Ok(Some(_)) => {},
        Ok(None) => return (StatusCode::NOT_FOUND, Json(serde_json::json!({"error":"target user must sign in to Qoin before account provisioning"}))),
        Err(error) => {
            tracing::error!(error=%error, "target user lookup failed during broker account provisioning");
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"target user lookup unavailable"})));
        }
    }
    let now = mongodb::bson::DateTime::now();
    let account = doc!{
        "owner_uid":owner_uid,"broker_id":&broker_id,"account_id":account_id,
        "account_name":account_name,"account_type":&account_type,"base_currency":&base_currency,
        "status":"active","trading_enabled":request.trading_enabled,
        "created_at":now,"updated_at":now
    };
    match s.broker_accounts.insert_one(account, None).await {
        Ok(_) => (StatusCode::CREATED, Json(serde_json::json!({
            "owner_uid":owner_uid,"broker_id":broker_id,"account_id":account_id,
            "account_name":account_name,"account_type":account_type,"base_currency":base_currency,
            "status":"active","trading_enabled":request.trading_enabled
        }))),
        Err(error) if error.to_string().contains("E11000") => {
            (StatusCode::CONFLICT, Json(serde_json::json!({"error":"broker subaccount is already assigned to a Qoin user"})))
        }
        Err(error) => {
            tracing::error!(error=%error, "broker account provisioning failed");
            (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"broker account provisioning unavailable"})))
        }
    }
}



#[derive(Debug, Deserialize)]
pub(super) struct BrokerQuoteQuery {
    account_id: String,
    instrument_id: String,
}

/// Provider-neutral, account-scoped quote used by live order review for Forex,
/// derivatives and stocks. The adapter owns provider-specific symbol translation.
pub(super) async fn get_broker_quote(
    State(s): State<AppState>,
    Path(broker_id): Path<String>,
    Query(query): Query<BrokerQuoteQuery>,
    headers: HeaderMap,
) -> impl IntoResponse {
    let owner_uid = match qoin_uid_from_headers(s.identity_verifier.as_ref(), &headers).await {
        Ok(uid) => uid,
        Err(status) => return (status, Json(serde_json::json!({"error":"valid Qoin sign-in is required"}))),
    };
    if let Err(status) = ensure_user_record(&s.users, &owner_uid).await {
        return (status, Json(serde_json::json!({"error":"user account is unavailable"})));
    }
    let broker_id = broker_id.trim().to_ascii_lowercase();
    let account_id = query.account_id.trim();
    let instrument_id = query.instrument_id.trim();
    if broker_id.is_empty() || broker_id.len() > 64
        || account_id.is_empty() || account_id.len() > 256
        || instrument_id.is_empty() || instrument_id.len() > 128
    {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"broker, account and instrument are required"})));
    }
    // Quote ingestion is authorized by the dedicated market_data account
    // purpose, never by live-trading preferences or trading_enabled.
    let selected_for_market_data = match crate::broker_account_management::account_is_selected_for_purpose(
        &s.database, &owner_uid, "market_data", &broker_id, account_id
    ).await {
        Ok(selected) => selected,
        Err(error) => {
            tracing::error!(error=%error, owner_uid=%owner_uid, broker_id, account_id,
                "market data account selection could not be revalidated");
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                "error":"market data account selection could not be revalidated",
                "quote_ready":false
            })));
        }
    };
    if !selected_for_market_data {
        return (StatusCode::FORBIDDEN, Json(serde_json::json!({
            "error":"broker account is not selected for the market_data purpose",
            "quote_ready":false
        })));
    }
    match s.broker_accounts.find_one(doc! {
        "owner_uid":&owner_uid,"broker_id":&broker_id,"account_id":account_id,
        "status":"active","account_verified":true,"provider_account_healthy":true
    }, None).await {
        Ok(Some(_)) => {},
        Ok(None) => return (StatusCode::FORBIDDEN, Json(serde_json::json!({"error":"selected live broker account is not mapped and enabled for this user"}))),
        Err(error) => {
            tracing::error!(error=%error, broker_id=%broker_id, "live quote account ownership lookup failed");
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"broker account could not be verified"})));
        }
    }
    let registered_adapter = match s.broker_registry.resolve(&broker_id) {
        Ok(adapter) => adapter,
        Err(error) => return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":error.to_string()}))),
    };
    if let Err(error) = registered_adapter.authorize_account(
        &owner_uid, account_id, &s.broker_environment, &s.database
    ).await {
        tracing::warn!(broker_id=%broker_id, account_id, error=%error,
            "provider adapter rejected live quote account authorization");
        return (StatusCode::FORBIDDEN, Json(serde_json::json!({"error":"broker account authorization failed","quote_ready":false})));
    }
    let adapter = match registered_adapter.account_scoped_adapter(
        &owner_uid, account_id, &s.database
    ).await {
        Ok(Some(adapter)) => adapter,
        Ok(None) => registered_adapter,
        Err(error) => {
            tracing::warn!(broker_id=%broker_id, account_id, error=%error,
                "owner-scoped adapter unavailable before live quote");
            return (StatusCode::FORBIDDEN, Json(serde_json::json!({"error":"owner-scoped broker credentials are unavailable","quote_ready":false})));
        }
    };
    match adapter.latest_quote(&owner_uid, account_id, instrument_id).await {
        Ok(quote) => {
            let now_ms = chrono::Utc::now().timestamp_millis();
            let identity_matches = quote.broker_id.eq_ignore_ascii_case(&broker_id)
                && quote.account_id == account_id && quote.instrument_id == instrument_id;
            let fresh = quote.observed_at_ms > 0 && quote.observed_at_ms <= now_ms
                && now_ms.saturating_sub(quote.observed_at_ms) <= 5_000;
            if !identity_matches || !fresh || quote.spread_bps().is_err() {
                return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                    "error":"provider quote is stale, invalid or does not match the selected account/instrument",
                    "quote_ready":false
                })));
            }
            // Feed the selected provider's fresh live quote into the same
            // state-paced event path used by all live decisions. The browser
            // never writes market events directly or receives the ingestion token.
            let ingestion_token = env::var("QOIN_LEDGER_MAINTENANCE_TOKEN").unwrap_or_default();
            if ingestion_token.len() < 32 {
                return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                    "error":"state-paced live market ingestion is not configured; no executable live signal can be produced",
                    "quote_ready":false,
                    "state_paced_ingested":false
                })));
            }
            let symbol = crate::live_execution::canonical_symbol(instrument_id);
            let bid = match quote.bid.to_string().parse::<f64>() {
                Ok(value) if value.is_finite() && value > 0.0 => value,
                _ => return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                    "error":"provider bid could not be represented safely for state-paced ingestion",
                    "quote_ready":false,
                    "state_paced_ingested":false
                }))),
            };
            let ask = match quote.ask.to_string().parse::<f64>() {
                Ok(value) if value.is_finite() && value >= bid => value,
                _ => return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                    "error":"provider ask could not be represented safely for state-paced ingestion",
                    "quote_ready":false,
                    "state_paced_ingested":false
                }))),
            };
            let event = crate::models::MarketEvent {
                event_id:format!("broker-quote:{}:{}", broker_id, quote.observed_at_ms),
                venue:broker_id.clone(),
                symbol,
                event_type:"book".into(),
                ts_ms:quote.observed_at_ms,
                price:Some(bid / 2.0 + ask / 2.0),
                size:None,
                side:None,
                bid:Some(bid),
                ask:Some(ask),
                bid_size:None,
                ask_size:None,
                funding_rate:None,
                open_interest:None,
                liquidation_side:None,
            };
            let mut ingestion_headers = HeaderMap::new();
            let ingestion_header_value = match ingestion_token.parse::<axum::http::HeaderValue>() {
                Ok(value) => value,
                Err(_) => return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                    "error":"state-paced live market ingestion token is invalid",
                    "quote_ready":false,
                    "state_paced_ingested":false
                }))),
            };
            ingestion_headers.insert("x-qoin-ledger-maintenance-token", ingestion_header_value);
            let ingestion_response = crate::handlers::ingest(
                State(s.clone()), ingestion_headers, Json(event)
            ).await.into_response();
            if !ingestion_response.status().is_success() {
                tracing::warn!(broker_id=%broker_id,account_id=%account_id,instrument_id=%instrument_id,
                    status=%ingestion_response.status(),"live broker quote could not enter the state-paced engine");
                return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                    "error":"fresh broker quote could not be admitted to the state-paced live engine",
                    "quote_ready":false,
                    "state_paced_ingested":false
                })));
            }
            (StatusCode::OK, Json(serde_json::json!({
                "quote":quote,
                "spread_bps":quote.spread_bps().ok(),
                "quote_age_ms":now_ms.saturating_sub(quote.observed_at_ms),
                "quote_ready":true,
                "state_paced_ingested":true
            })))
        }
        Err(error) => {
            tracing::warn!(broker_id=%broker_id,account_id=%account_id,instrument_id=%instrument_id,error=%error,
                "provider-neutral live quote lookup failed");
            (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                "error":"selected broker could not provide a fresh quote for this instrument",
                "quote_ready":false
            })))
        }
    }
}
