use super::*;
use crate::handlers::{ensure_user_record, execution_token_authorized, qoin_uid_from_headers};

#[derive(Deserialize)]
pub(super) struct BrokerReadinessQuery { brokers: Option<String> }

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

    let requested: Vec<String> = query.brokers.unwrap_or_default().split(',')
        .map(|id| id.trim().to_ascii_lowercase())
        .filter(|id| !id.is_empty()).collect();
    let requested_set: HashSet<String> = requested.iter().cloned().collect();
    let configured = s.broker_registry.configured_brokers().unwrap_or_default();
    let configured_set: HashSet<String> = configured.iter().cloned().collect();
    let mut accounts_by_broker = HashSet::<String>::new();
    let mut connected_account_count = 0usize;
    let mut account_cursor = match s.broker_accounts.find(
        doc!{"owner_uid":&owner_uid,"status":"active","trading_enabled":true}, None
    ).await {
        Ok(cursor) => cursor,
        Err(error) => {
            tracing::error!(error=%error, "user broker account readiness lookup failed");
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"broker account readiness unavailable"})));
        }
    };
    while let Some(account) = match account_cursor.try_next().await {
        Ok(value) => value,
        Err(error) => {
            tracing::error!(error=%error, "user broker account readiness cursor failed");
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"broker account readiness unavailable"})));
        }
    } {
        let broker_id = account.get_str("broker_id").unwrap_or_default().to_ascii_lowercase();
        let account_id = account.get_str("account_id").unwrap_or_default();
        if !broker_id.is_empty() && s.broker_environment.account_authorized(&broker_id, account_id)
            && configured_set.contains(&broker_id) {
            accounts_by_broker.insert(broker_id);
            connected_account_count += 1;
        }
    }

    let kill_switch_enabled = match s.trading_controls.find_one(doc!{"_id":"execution"}, None).await {
        Ok(Some(control)) => control.get_bool("enabled").unwrap_or(false),
        Ok(None) => false,
        Err(error) => {
            tracing::error!(error=%error, "trading kill-switch readiness lookup failed");
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"trading readiness unavailable"})));
        }
    };
    let catalogue = broker_catalogue::catalogue();
    let catalogue_items = catalogue["items"].as_array().cloned().unwrap_or_default();
    let ids: Vec<String> = if requested_set.is_empty() {
        catalogue_items.iter().filter_map(|item| item["id"].as_str().map(str::to_owned)).collect()
    } else {
        requested.iter().cloned().collect()
    };
    let mut seen = HashSet::new();
    let selected: Vec<serde_json::Value> = ids.iter().filter(|id| seen.insert((*id).clone()))
        .map(|id| {
            let mut item = catalogue_items.iter().find(|item| item["id"].as_str() == Some(id.as_str()))
                .cloned().unwrap_or_else(|| serde_json::json!({"id":id,"known":false}));
            let has_adapter = configured_set.contains(id);
            let has_account = accounts_by_broker.contains(id);
            let credentials = s.broker_environment.credentials(id).is_some();
            let ready = has_adapter && has_account && credentials && s.identity_verifier.is_some();
            item["adapter_registered"] = serde_json::json!(has_adapter);
            item["credentials_configured"] = serde_json::json!(credentials);
            item["connected_account_count"] = serde_json::json!(if has_account {1} else {0});
            item["execution_ready"] = serde_json::json!(ready);
            if !ready {
                let reason = if !has_adapter { "No execution adapter is configured for this provider." }
                    else if !credentials { "Provider environment credentials are missing." }
                    else if !has_account { "No active, owner-mapped, trading-enabled account is connected." }
                    else { "Qoin session verification is unavailable." };
                item["reason"] = serde_json::json!(reason);
            }
            item
        }).collect();
    let ready_count = selected.iter().filter(|item| item["execution_ready"] == true).count();
    if !requested_set.is_empty() {
        // Restrict the reported count to the selected providers without changing
        // the owner/account eligibility set used to annotate each provider.
        connected_account_count = connected_account_count.min(
            accounts_by_broker.iter().filter(|id| requested_set.contains(*id)).count()
        );
    }
    let can_submit = kill_switch_enabled && ready_count > 0;
    let mut blockers = Vec::new();
    if !kill_switch_enabled {
        blockers.push("The operator trading kill switch is engaged.".to_string());
    }
    if ready_count == 0 {
        blockers.push("Connect an account that is allowlisted by the deployment and mapped to your Qoin user on a configured provider.".to_string());
    }
    if s.identity_verifier.is_none() {
        blockers.push("QOIN_AUTH_SECRET is not configured; Qoin session verification is unavailable.".into());
    }
    if !configured.is_empty() {
        blockers.push("Each order is still subject to fresh broker quotes, instrument capabilities, margin checks, protective-stop validation, portfolio risk limits and durable reconciliation.".into());
    }
    (StatusCode::OK, Json(serde_json::json!({
        "selected_count": selected.len(),
        "execution_ready_count": ready_count,
        "connected_account_count": connected_account_count,
        "configured_adapter_count": configured.len(),
        "configured_adapters": configured,
        "kill_switch_enabled": kill_switch_enabled,
        "can_submit": can_submit,
        "dispatch_enabled": can_submit,
        "items": selected,
        "blockers": blockers,
        "message": if can_submit { "A configured account is eligible to submit risk-checked orders. Review every order before committing." }
            else { "Live order submission is available when a configured broker account is connected and the operator kill switch is enabled." }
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
    (StatusCode::OK, Json(s.broker_environment.public_status(&s.broker_registry.configured_brokers().unwrap_or_default())))
}


#[derive(Debug, Deserialize)]
fn default_trading_enabled() -> bool { true }

pub(super) struct ProvisionBrokerAccountRequest {
    owner_uid: String,
    broker_id: String,
    account_id: String,
    account_name: String,
    account_type: String,
    base_currency: String,
    #[serde(default = "default_trading_enabled")]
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

