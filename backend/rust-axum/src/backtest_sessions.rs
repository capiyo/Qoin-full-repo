use crate::*;
use axum::body::to_bytes;

const MAX_DURATION_MINUTES: i64 = 720;

/// Session scheduling is derived from the configured adaptive-window bounds.
/// It is not a learning duration: each instrument selects its own warm-up.
fn default_session_duration_minutes(maximum_learning_window_minutes: i64) -> i64 {
    maximum_learning_window_minutes.saturating_mul(3).clamp(3, MAX_DURATION_MINUTES)
}

fn minimum_session_duration_minutes(minimum_learning_window_minutes: i64) -> i64 {
    minimum_learning_window_minutes.saturating_mul(3).clamp(3, MAX_DURATION_MINUTES)
}
const CHECKPOINTS: i64 = 6;
const MAX_RESPONSE_BYTES: usize = 12 * 1024 * 1024;
const MAX_BACKTEST_INSTRUMENTS: usize = 50;

/// Normalize an explicitly selected same-provider universe. Legacy scalar
/// symbol/instrument requests remain valid; omitted universes never mean all.
fn normalize_backtest_symbols(request: &mut serde_json::Value) -> Result<Vec<String>, &'static str> {
    let object = request.as_object_mut().ok_or("backtest request must be a JSON object")?;
    let has_symbol = object.contains_key("symbol");
    let has_instrument = object.contains_key("instrument");
    let has_symbols = object.contains_key("symbols");
    let has_instruments = object.contains_key("instruments");
    if (has_symbol as u8 + has_instrument as u8 + has_symbols as u8 + has_instruments as u8) != 1 {
        return Err("provide exactly one of symbol, instrument, symbols or instruments");
    }
    let raw: Vec<String> = if has_symbols || has_instruments {
        let key = if has_symbols { "symbols" } else { "instruments" };
        let values = object.get(key).and_then(serde_json::Value::as_array)
            .ok_or("symbols/instruments must be an array")?;
        if values.is_empty() || values.len() > MAX_BACKTEST_INSTRUMENTS {
            return Err("multi-symbol backtests require between 1 and 50 instruments");
        }
        values.iter().map(|value| value.as_str().map(str::to_owned)
            .ok_or("every backtest instrument must be a string"))
            .collect::<Result<Vec<_>, _>>()?
    } else {
        let key = if has_symbol { "symbol" } else { "instrument" };
        vec![object.get(key).and_then(serde_json::Value::as_str)
            .ok_or("the selected backtest instrument must be a string")?.to_owned()]
    };
    let mut seen = std::collections::HashSet::new();
    let mut symbols = Vec::with_capacity(raw.len());
    for value in raw {
        let symbol = value.trim().to_ascii_uppercase();
        if symbol.is_empty() || symbol.len() > 128
            || symbol.chars().any(char::is_control)
            || !seen.insert(symbol.clone()) {
            return Err("backtest instruments must be non-empty, unique, valid symbols");
        }
        symbols.push(symbol);
    }
    object.remove("symbol");
    object.remove("instrument");
    object.remove("instruments");
    if symbols.len() == 1 {
        object.insert("symbol".to_owned(), serde_json::json!(symbols[0]));
        object.remove("symbols");
    } else {
        object.insert("symbols".to_owned(), serde_json::json!(symbols));
    }
    Ok(symbols)
}

fn phase_snapshot_id(owner_uid: &str, session_id: &str, phase_index: i64, instrument: &str, run_id: &str) -> String {
    format!("{owner_uid}:{session_id}:{phase_index}:{instrument}:{run_id}")
}
fn symbol_checkpoint_id(owner_uid: &str, session_id: &str, checkpoint_index: i64, instrument: &str) -> String {
    format!("{owner_uid}:{session_id}:{checkpoint_index}:{instrument}")
}

fn provider_venue_matches(provider: &str, venue_id: &str) -> bool {
    let provider = provider.trim().to_ascii_lowercase();
    let venue = venue_id.trim().to_ascii_lowercase();
    !provider.is_empty() && (venue == provider || venue.starts_with(&format!("{provider}:")))
}

/// Discover only canonical instruments whose venue namespace belongs to
/// the requested provider. Invalid or cross-provider definitions are ignored;
/// the result is bounded and sorted for deterministic recovery.
async fn discover_backtest_symbols(state: &AppState, provider: &str) -> Result<Vec<String>, String> {
    let provider = provider.trim().to_ascii_lowercase();
    if provider.is_empty() { return Err("provider is required for instrument discovery".to_owned()); }
    let mut cursor = state.market_instrument_definitions.find(
        doc! { "venue_id": { "$regex": format!("^{}(:|$)", regex::escape(&provider)), "$options": "i" } },
        Some(mongodb::options::FindOptions::builder()
            .sort(doc! { "native_symbol": 1 })
            .limit((MAX_BACKTEST_INSTRUMENTS + 1) as i64)
            .build()),
    ).await.map_err(|error| format!("instrument catalogue query failed: {error}"))?;
    let mut symbols = std::collections::BTreeSet::new();
    while let Some(document) = cursor.try_next().await
        .map_err(|error| format!("instrument catalogue cursor failed: {error}"))? {
        let definition: crate::market_instrument::InstrumentDefinition =
            mongodb::bson::from_document(document)
                .map_err(|error| format!("stored instrument definition is invalid: {error}"))?;
        definition.validate().map_err(|error| format!("stored instrument failed validation: {error}"))?;
        if !provider_venue_matches(&provider, &definition.venue_id) { continue; }
        let symbol = definition.native_symbol.trim().to_ascii_uppercase();
        if !symbol.is_empty() { symbols.insert(symbol); }
        if symbols.len() > MAX_BACKTEST_INSTRUMENTS {
            return Err(format!("provider catalogue exceeds the {MAX_BACKTEST_INSTRUMENTS}-instrument backtest limit"));
        }
    }
    Ok(symbols.into_iter().collect())
}

fn historical_provider_supported(provider: &str) -> bool {
    crate::providers::descriptor(provider).is_some_and(|descriptor| descriptor.historical)
}

#[derive(Debug, PartialEq)]
enum StoredSymbolCheckpoint {
    Evaluated(serde_json::Value),
    Failed(String),
}

/// A symbol record is reusable only when its full identity and terminal state
/// are valid. Unknown/pending states are corruption, never implicit failures.
fn decode_stored_symbol_checkpoint(
    stored: &Document,
    owner_uid: &str,
    session_id: &str,
    checkpoint_index: i64,
    symbol: &str,
    provider: &str,
) -> Result<StoredSymbolCheckpoint, String> {
    if stored.get_str("owner_uid").ok() != Some(owner_uid)
        || stored.get_str("session_id").ok() != Some(session_id)
        || stored.get_i64("checkpoint_index").ok() != Some(checkpoint_index)
        || stored.get_str("symbol").ok() != Some(symbol)
        || stored.get_str("provider").ok() != Some(provider)
        || stored.get_str("lease_token").ok().is_none_or(str::is_empty)
    {
        return Err(format!("stored symbol checkpoint identity or fencing token mismatch for {symbol}"));
    }
    match stored.get_str("status").unwrap_or_default() {
        "evaluated" => {
            let result_bson = stored.get("result").cloned()
                .ok_or_else(|| format!("stored symbol checkpoint {symbol} omitted its result"))?;
            let result: serde_json::Value = mongodb::bson::from_bson(result_bson)
                .map_err(|error| format!("stored symbol checkpoint {symbol} is invalid: {error}"))?;
            validate_checkpoint_result(&result)
                .map_err(|error| format!("stored symbol checkpoint {symbol} failed validation: {error}"))?;
            let run_id = result.pointer("/run/run_id").and_then(serde_json::Value::as_str);
            if result.get("symbol").and_then(serde_json::Value::as_str) != Some(symbol)
                || run_id.is_none()
                || stored.get_str("provider_run_id").ok() != run_id
            {
                return Err(format!("stored symbol checkpoint {symbol} result identity does not match its durable record"));
            }
            Ok(StoredSymbolCheckpoint::Evaluated(result))
        }
        "failed" => {
            let reason = stored.get_str("reason").unwrap_or_default().trim();
            if reason.is_empty() {
                return Err(format!("stored failed symbol checkpoint {symbol} has no terminal reason"));
            }
            Ok(StoredSymbolCheckpoint::Failed(reason.to_owned()))
        }
        other => Err(format!("stored symbol checkpoint {symbol} has non-terminal status {other:?}")),
    }
}

fn enforce_five_minute_window(request: &mut serde_json::Value) -> Result<(), &'static str> {
    if request.get("window_minutes").and_then(serde_json::Value::as_i64)
        .is_some_and(|minutes| minutes != 5)
    {
        return Err("autonomous backtests use exactly one five-minute window at a time");
    }
    let object = request.as_object_mut().ok_or("backtest request must be a JSON object")?;
    object.insert("window_minutes".to_owned(), serde_json::json!(5));
    Ok(())
}

#[derive(Debug, Deserialize)]
pub(crate) struct StartBacktestSession {
    provider: String,
    request: serde_json::Value,
    #[serde(default)]
    duration_minutes: Option<i64>,
}

fn session_filter(session_id: &str, owner_uid: &str) -> Document {
    doc! { "session_id": session_id, "owner_uid": owner_uid }
}

pub(crate) async fn start(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(input): Json<StartBacktestSession>,
) -> impl IntoResponse {
    let owner_uid = match handlers::authenticated_owner_uid(&state, &headers).await {
        Ok(uid) => uid,
        Err(status) => return (status, Json(serde_json::json!({"error":"valid Qoin sign-in is required"}))),
    };
    let mut session_request = input.request;
    // Every autonomous Backtest resolves its universe from the provider catalogue.
    // An explicitly selected instrument remains first; the remaining catalogue is
    // appended deterministically, with duplicates removed and the hard cap enforced.
    let explicit_symbols = {
        let has_any = ["symbol", "instrument", "symbols", "instruments"]
            .iter().any(|key| session_request.get(*key).is_some());
        if has_any {
            match normalize_backtest_symbols(&mut session_request) {
                Ok(symbols) => symbols,
                Err(reason) => return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":reason}))),
            }
        } else { Vec::new() }
    };
    let catalogue = match discover_backtest_symbols(&state, &input.provider).await {
        Ok(symbols) if !symbols.is_empty() => symbols,
        Ok(_) => return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({"error":"no eligible historical instruments were discovered for this provider"}))),
        Err(error) => {
            tracing::error!(error=%error, provider=%input.provider, "backtest instrument discovery failed");
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"historical instrument catalogue is unavailable"})));
        }
    };
    let mut universe = Vec::with_capacity(catalogue.len().min(MAX_BACKTEST_INSTRUMENTS));
    let mut seen = std::collections::HashSet::new();
    for symbol in explicit_symbols.into_iter().chain(catalogue.into_iter()) {
        if seen.insert(symbol.clone()) { universe.push(symbol); }
        if universe.len() > MAX_BACKTEST_INSTRUMENTS {
            return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({"error":"provider catalogue exceeds the 50-instrument autonomous Backtest limit"})));
        }
    }
    if let Some(object) = session_request.as_object_mut() {
        object.remove("symbol"); object.remove("instrument"); object.remove("instruments");
        object.remove("discover_symbols");
        object.insert("symbols".to_owned(), serde_json::json!(universe));
    }
    if let Err(reason) = enforce_five_minute_window(&mut session_request) {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":reason})));
    }
    let (minimum_learning_window_minutes, maximum_learning_window_minutes) = crate::learning_window::configured_bounds();
    let minimum_duration_minutes = minimum_session_duration_minutes(minimum_learning_window_minutes);
    let default_duration_minutes = default_session_duration_minutes(maximum_learning_window_minutes);
    let requested_duration_minutes = input.duration_minutes.unwrap_or(default_duration_minutes);
    if !(minimum_duration_minutes..=MAX_DURATION_MINUTES).contains(&requested_duration_minutes) {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({
            "error":format!("duration_minutes must be between {minimum_duration_minutes} and {MAX_DURATION_MINUTES}; this controls session scheduling, not the adaptive learning window")
        })));
    }
    // Saved Settings define evaluation checkpoint scheduling, not learning
    // duration. A derived equal-duration schedule is used without preferences.
    let preferences: Collection<Document> = state.database.collection("trading_preferences");
    let saved_preferences = match preferences.find_one(doc!{"owner_uid":&owner_uid}, None).await {
        Ok(value) => value,
        Err(error) => {
            tracing::error!(error=%error, owner_uid=%owner_uid, "backtest evaluation schedule lookup failed");
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"backtest evaluation schedule is unavailable"})));
        }
    };
    let saved_phase_durations_minutes: Vec<i64> = match saved_preferences.as_ref().and_then(|document| document.get_array("phase_durations_minutes").ok()) {
        Some(values) => {
            let parsed = values.iter().filter_map(|value| value.as_i64()).collect::<Vec<_>>();
            if parsed.len() != values.len() || parsed.is_empty() || parsed.len() > 24
                || parsed.iter().any(|minutes| !(1..=720).contains(minutes))
            {
                return (StatusCode::CONFLICT, Json(serde_json::json!({"error":"Saved evaluation schedule is invalid. Correct it in Settings before starting a backtest."})));
            }
            parsed
        }
        None => vec![requested_duration_minutes],
    };
    // A backtest always evaluates at least three disjoint historical periods.
    // Preserve configured session runtime while expanding one/two saved phases.
    let saved_duration_minutes = saved_phase_durations_minutes.iter().sum::<i64>();
    let saved_phase_durations_ms = saved_phase_durations_minutes.iter()
        .map(|minutes| minutes * 60 * 1_000).collect::<Vec<_>>();
    let phase_durations_ms = ensure_multiple_evaluation_periods(&saved_phase_durations_ms);
    let phase_durations_minutes = phase_durations_ms.iter().map(|duration| duration / 60_000).collect::<Vec<_>>();
    // Each instrument selects its own learning window from prior observations
    // inside each independent period. This duration only schedules checkpoints.
    let duration_minutes = saved_duration_minutes;
    if !(minimum_duration_minutes..=MAX_DURATION_MINUTES).contains(&duration_minutes) {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({
            "error":format!("The total of saved evaluation schedule durations must be between {minimum_duration_minutes} and {MAX_DURATION_MINUTES} minutes.")
        })));
    }
    // These elapsed checkpoints schedule the independent evaluation periods.
    // They are not learning-window durations and never grant execution eligibility.
    let duration_ms = duration_minutes * 60 * 1_000;
    let checkpoint_count = phase_durations_ms.len() as i64;
    let minimum_period_ms = maximum_learning_window_minutes.saturating_mul(60_000)
        .saturating_add(5 * 60_000);
    let minimum_history_ms = minimum_period_ms.saturating_mul(checkpoint_count);
    let checkpoint_interval_ms = phase_durations_ms[0];
    let provider = input.provider.trim().to_ascii_lowercase();
    if !historical_provider_supported(&provider) {
        return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({
            "error":"unsupported historical stream provider"
        })));
    }
    if crate::providers::descriptor(&provider).is_some_and(|descriptor| descriptor.historical_requires_account) {
        let Some(account_id) = session_request.get("account_id").and_then(serde_json::Value::as_str)
            .map(str::trim).filter(|value| !value.is_empty() && value.len() <= 256)
        else {
            return (StatusCode::BAD_REQUEST, Json(serde_json::json!({
                "error":"account_id is required for this historical data provider"
            })));
        };
        let selected = match crate::broker_account_management::account_is_selected_for_purpose(
            &state.database, &owner_uid, "backtest_data", &provider, account_id
        ).await {
            Ok(value) => value,
            Err(error) => {
                tracing::error!(error=%error, owner_uid=%owner_uid, provider=%provider, account_id,
                    "backtest data account selection lookup failed");
                return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                    "error":"backtest data account selection could not be verified"
                })));
            }
        };
        if !selected {
            return (StatusCode::FORBIDDEN, Json(serde_json::json!({
                "error":"Select this verified provider account for the backtest_data purpose before starting the session."
            })));
        }
        match state.broker_accounts.find_one(doc!{
            "owner_uid":&owner_uid,
            "broker_id":&provider,
            "account_id":account_id,
            "status":"active",
            "account_verified":true,
            "provider_account_healthy":true
        }, None).await {
            Ok(Some(_)) => {},
            Ok(None) => return (StatusCode::FORBIDDEN, Json(serde_json::json!({
                "error":"The selected historical data account is no longer active, verified or healthy."
            }))),
            Err(error) => {
                tracing::error!(error=%error, owner_uid=%owner_uid, provider=%provider, account_id,
                    "backtest data account eligibility lookup failed");
                return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                    "error":"backtest data account eligibility could not be verified"
                })));
            }
        }
    }
    let Some(from_ms) = session_request.get("from_ms").and_then(serde_json::Value::as_i64) else {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"request.from_ms is required"})));
    };
    let Some(to_ms) = session_request.get("to_ms").and_then(serde_json::Value::as_i64) else {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"request.to_ms is required"})));
    };
    if from_ms <= 0 || to_ms <= from_ms || to_ms.saturating_sub(from_ms) < 60_000 {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"a valid historical range of at least one minute is required"})));
    }
    if to_ms.saturating_sub(from_ms) < minimum_history_ms {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({
            "error": format!("The historical range must contain at least three independent periods, each with up to {maximum_learning_window_minutes} minutes of causal warm-up plus one five-minute decision window.")
        })));
    }
    // The selected universe is explicit and bounded. Each instrument is replayed
    // serially against its own causal state; no provider request can broaden to all markets.
    let selected_instruments = match normalize_backtest_symbols(&mut session_request) {
        Ok(symbols) => symbols,
        Err(reason) => return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":reason}))),
    };
    // Enforce one active autonomous backtest per owner at the database level.
    // The read below is useful for a friendly response, but alone is racy when
    // two start requests arrive concurrently on different Axum workers.
    let active_owner_index = mongodb::IndexModel::builder()
        .keys(doc! { "active_owner_uid": 1 })
        .options(mongodb::options::IndexOptions::builder()
            .unique(true)
            .partial_filter_expression(doc! { "active_owner_uid": { "$type": "string" } })
            .name("uq_backtest_active_owner".to_owned())
            .build())
        .build();
    if let Err(error) = state.backtest_sessions.create_index(active_owner_index, None).await {
        tracing::error!(error=%error, owner_uid=%owner_uid,
            "active backtest owner uniqueness constraint unavailable");
        return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
            "error":"backtest session concurrency control is unavailable; no session was started"
        })));
    }
    match state.backtest_sessions.find_one(doc!{
        "owner_uid": &owner_uid, "status": {"$in":["queued","running","recovering"]}
    }, None).await {
        Ok(Some(_)) => return (StatusCode::CONFLICT, Json(serde_json::json!({"error":"an autonomous backtest session is already active"}))),
        Err(error) => {
            tracing::error!(error=%error,owner_uid=%owner_uid,"active backtest session lookup failed");
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"backtest session storage unavailable"})));
        }
        Ok(None) => {}
    }
    let session_id = mongodb::bson::oid::ObjectId::new().to_hex();
    let worker_lease_token = mongodb::bson::oid::ObjectId::new().to_hex();
    let now_ms = chrono::Utc::now().timestamp_millis();
    let request_bson = match mongodb::bson::to_bson(&session_request) {
        Ok(value) => value,
        Err(error) => return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":error.to_string()}))),
    };
    let document = doc! {
        "session_id": &session_id, "owner_uid": &owner_uid, "active_owner_uid": &owner_uid, "provider": &provider,
        "request": request_bson, "selected_instruments": &selected_instruments,
        "symbol_cursor": 0_i64,
        "symbol_snapshot_keys": mongodb::bson::Bson::Array(vec![]),
        "from_ms": from_ms, "to_ms": to_ms,
        "status": "queued", "duration_minutes": duration_minutes,
        "duration_ms": duration_ms, "checkpoint_interval_ms": checkpoint_interval_ms,
        "checkpoint_index": 0_i64, "checkpoint_count": checkpoint_count,
        "phase_durations_minutes": &phase_durations_minutes,
        "phase_durations_ms": &phase_durations_ms,
        "started_at_ms": now_ms, "next_checkpoint_at_ms": now_ms + checkpoint_interval_ms,
        "created_at_ms": now_ms, "updated_at_ms": now_ms,
        "checkpoints": mongodb::bson::Bson::Array(vec![]),
        "latest_result": mongodb::bson::Bson::Null, "error": mongodb::bson::Bson::Null,
        "live_orders_submitted": false, "real_account_mutations": false,
        "worker_lease_expires_at_ms": now_ms + 90 * 1_000,
        "worker_lease_token": &worker_lease_token
    };
    if let Err(error) = state.backtest_sessions.insert_one(document, None).await {
        if error.to_string().contains("E11000") || error.to_string().contains("duplicate key") {
            return (StatusCode::CONFLICT, Json(serde_json::json!({"error":"an autonomous backtest session is already active"})));
        }
        tracing::error!(error=%error,session_id=%session_id,"backtest session insert failed");
        return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"backtest session storage unavailable"})));
    }
    let worker_state = state.clone();
    let worker_headers = backtest_worker_headers(&state, &owner_uid);
    let worker_owner = owner_uid.clone();
    let worker_session = session_id.clone();
    let task_key = format!("backtest:{worker_session}");
    let task_supervisor = state.task_supervisor.clone();
    let _started = task_supervisor.spawn(task_key, move |task_cancellation| async move {
        run_session(worker_state, worker_headers, worker_owner, worker_session, provider, session_request, from_ms, to_ms, duration_ms, phase_durations_ms, 0, now_ms, Vec::new(), serde_json::Value::Null, worker_lease_token, task_cancellation).await;
    });
    (StatusCode::ACCEPTED, Json(serde_json::json!({
        "session_id": session_id, "status":"queued", "duration_minutes":duration_minutes,
        "duration_ms":duration_ms, "checkpoint_interval_ms":checkpoint_interval_ms, "checkpoint_count":checkpoint_count,
        "phase_durations_minutes":phase_durations_minutes
    })))
}


#[derive(Debug, Deserialize)]
pub(crate) struct CancelBacktestSession {
    session_id: String,
}

/// Owner-scoped cooperative cancellation; the worker observes this durable flag.
pub(crate) async fn cancel(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(input): Json<CancelBacktestSession>,
) -> impl IntoResponse {
    let owner_uid = match handlers::authenticated_owner_uid(&state, &headers).await {
        Ok(uid) => uid,
        Err(status) => return (status, Json(serde_json::json!({"error":"valid Qoin sign-in is required"}))),
    };
    let session_id = input.session_id.trim();
    if session_id.is_empty() || session_id.len() > 64 {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"valid session_id is required"})));
    }
    let now = chrono::Utc::now().timestamp_millis();
    match state.backtest_sessions.update_one(
        doc!{"session_id":session_id,"owner_uid":&owner_uid,"status":{"$in":["queued","running","recovering"]}},
        doc!{"$set":{"cancel_requested":true,"cancel_requested_at_ms":now,"updated_at_ms":now}},
        None
    ).await {
        Ok(result) if result.matched_count == 1 => {
            let _ = state.task_supervisor.cancel(&format!("backtest:{session_id}"));
            (
                StatusCode::ACCEPTED,
                Json(serde_json::json!({"session_id":session_id,"status":"cancelling","cancel_requested":true}))
            )
        },
        Ok(_) => match state.backtest_sessions.find_one(doc!{"session_id":session_id,"owner_uid":&owner_uid}, None).await {
            Ok(Some(document)) => (StatusCode::CONFLICT, Json(serde_json::json!({
                "session_id":session_id,"status":document.get_str("status").unwrap_or("unknown"),
                "error":"Backtest is no longer active and cannot be cancelled."
            }))),
            Ok(None) => (StatusCode::NOT_FOUND, Json(serde_json::json!({"error":"backtest session not found"}))),
            Err(error) => {
                tracing::error!(error=%error,session_id,"backtest cancellation lookup failed");
                (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"backtest session storage unavailable"})))
            }
        },
        Err(error) => {
            tracing::error!(error=%error,session_id,"backtest cancellation request failed");
            (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"backtest cancellation could not be recorded"})))
        }
    }
}

async fn cancellation_requested(state: &AppState, filter: &Document, lease_token: &str) -> bool {
    matches!(state.backtest_sessions.find_one(doc!{
        "session_id":filter.get_str("session_id").unwrap_or_default(),
        "owner_uid":filter.get_str("owner_uid").unwrap_or_default(),
        "worker_lease_token":lease_token,"cancel_requested":true,
        "status":{"$in":["queued","running","recovering"]}
    },None).await, Ok(Some(_)))
}

async fn finish_cancelled(state: &AppState, filter: &Document, lease_token: &str) {
    let now = chrono::Utc::now().timestamp_millis();
    if let Err(error) = state.backtest_sessions.update_one(doc!{
        "session_id":filter.get_str("session_id").unwrap_or_default(),
        "owner_uid":filter.get_str("owner_uid").unwrap_or_default(),
        "worker_lease_token":lease_token,"cancel_requested":true,
        "status":{"$in":["queued","running","recovering"]}
    },doc!{"$set":{
        "status":"cancelled","active_owner_uid":mongodb::bson::Bson::Null,
        "worker_lease_expires_at_ms":0_i64,"updated_at_ms":now
    }},None).await {
        tracing::error!(error=%error,"cancelled backtest status could not be persisted");
    }
}

async fn wait_for_cancellation(
    state: &AppState,
    filter: &Document,
    lease_token: &str,
    task_cancellation: &mut tokio::sync::watch::Receiver<bool>,
) {
    loop {
        if *task_cancellation.borrow()
            || cancellation_requested(state, filter, lease_token).await
        {
            return;
        }
        tokio::select! {
            _ = task_cancellation.changed() => return,
            _ = tokio::time::sleep(std::time::Duration::from_millis(500)) => {}
        }
    }
}

pub(crate) async fn get_active(
    State(state): State<AppState>, headers: HeaderMap,
) -> impl IntoResponse {
    let owner_uid = match handlers::authenticated_owner_uid(&state, &headers).await {
        Ok(uid) => uid,
        Err(status) => return (status, Json(serde_json::json!({"error":"valid Qoin sign-in is required"}))),
    };
    match state.backtest_sessions.find_one(
        doc!{"owner_uid":&owner_uid,"status":{"$in":["queued","running","recovering"]}},
        Some(mongodb::options::FindOneOptions::builder().sort(doc!{"created_at_ms":-1}).build())
    ).await {
        Ok(Some(mut document)) => {
            document.remove("_id");
            (StatusCode::OK, Json(mongodb::bson::from_document::<serde_json::Value>(document)
                .unwrap_or_else(|_|serde_json::json!({"error":"stored backtest session is invalid"}))))
        }
        Ok(None) => (StatusCode::OK, Json(serde_json::Value::Null)),
        Err(error) => {
            tracing::error!(error=%error,owner_uid=%owner_uid,"active backtest session lookup failed");
            (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"backtest session storage unavailable"})))
        }
    }
}

pub(crate) async fn list(
    State(state): State<AppState>, headers: HeaderMap,
) -> impl IntoResponse {
    let owner_uid = match handlers::authenticated_owner_uid(&state, &headers).await {
        Ok(uid) => uid,
        Err(status) => return (status, Json(serde_json::json!({"error":"valid Qoin sign-in is required"}))),
    };
    let options = mongodb::options::FindOptions::builder()
        .sort(doc!{"created_at_ms": -1})
        .limit(50)
        .build();
    let mut cursor = match state.backtest_sessions.find(doc!{"owner_uid": &owner_uid}, Some(options)).await {
        Ok(cursor) => cursor,
        Err(error) => {
            tracing::error!(error=%error, owner_uid=%owner_uid, "backtest session history lookup failed");
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"backtest session storage unavailable"})));
        }
    };
    let mut items = Vec::new();
    loop {
        match cursor.try_next().await {
            Ok(Some(mut document)) => {
                document.remove("_id");
                match mongodb::bson::from_document::<serde_json::Value>(document) {
                    Ok(value) => items.push(value),
                    Err(error) => tracing::warn!(error=%error, "skipping invalid stored backtest session"),
                }
            }
            Ok(None) => break,
            Err(error) => {
                tracing::error!(error=%error, owner_uid=%owner_uid, "backtest session history cursor failed");
                return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"backtest session history unavailable"})));
            }
        }
    }
    (StatusCode::OK, Json(serde_json::json!({"items":items,"count":items.len()})))
}

pub(crate) async fn get(
    State(state): State<AppState>, headers: HeaderMap, Path(session_id): Path<String>,
) -> impl IntoResponse {
    let owner_uid = match handlers::authenticated_owner_uid(&state, &headers).await {
        Ok(uid) => uid,
        Err(status) => return (status, Json(serde_json::json!({"error":"valid Qoin sign-in is required"}))),
    };
    match state.backtest_sessions.find_one(session_filter(&session_id, &owner_uid), None).await {
        Ok(Some(mut document)) => {
            document.remove("_id");
            (StatusCode::OK, Json(mongodb::bson::from_document::<serde_json::Value>(document)
                .unwrap_or_else(|_|serde_json::json!({"error":"stored backtest session is invalid"}))))
        }
        Ok(None) => (StatusCode::NOT_FOUND, Json(serde_json::json!({"error":"backtest session not found"}))),
        Err(error) => {
            tracing::error!(error=%error,session_id=%session_id,"backtest session read failed");
            (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"backtest session storage unavailable"})))
        }
    }
}

fn historical_provider_status_is_retryable(status: StatusCode) -> bool {
    status == StatusCode::TOO_MANY_REQUESTS
        || status.is_server_error()
        || status == StatusCode::REQUEST_TIMEOUT
        || status.as_u16() == 425
}

async fn ensure_backtest_worker_lease(
    state: &AppState, session_id: &str, owner_uid: &str, lease_token: &str,
) -> Result<(), String> {
    let now=chrono::Utc::now().timestamp_millis();
    let active=state.backtest_sessions.find_one(doc!{
        "session_id":session_id,"owner_uid":owner_uid,"worker_lease_token":lease_token,
        "worker_lease_expires_at_ms":{"$gt":now},
        "status":{"$in":["queued","running","recovering"]},"cancel_requested":{"$ne":true}
    },None).await.map_err(|error|format!("backtest worker lease verification failed: {error}"))?;
    if active.is_none() { return Err("backtest worker lease expired or was cancelled".to_owned()); }
    Ok(())
}

async fn persist_failed_symbol_checkpoint(
    collection: &Collection<Document>, id: &str, owner_uid: &str, session_id: &str,
    checkpoint_index: i64, symbol: &str, provider: &str, lease_token: &str, reason: &str,
) -> Result<(), String> {
    let document = doc! {
        "_id":id,"owner_uid":owner_uid,"session_id":session_id,
        "checkpoint_index":checkpoint_index,"symbol":symbol,"provider":provider,
        "status":"failed","reason":reason,"lease_token":lease_token,
        "created_at_ms":chrono::Utc::now().timestamp_millis()
    };
    collection.update_one(doc!{"_id":id},doc!{"$setOnInsert":document},
        Some(mongodb::options::UpdateOptions::builder().upsert(true).build())).await
        .map_err(|error|format!("failed symbol checkpoint persistence failed: {error}"))?;
    Ok(())
}

fn symbol_checkpoint_commit_is_recorded(
    session: &Document,
    checkpoint_id: &str,
    record_lease_token: &str,
) -> bool {
    session.get_array("symbol_checkpoint_commits").ok().is_some_and(|entries| {
        entries.iter().any(|entry| entry.as_document().is_some_and(|marker| {
            marker.get_str("checkpoint_id").ok() == Some(checkpoint_id)
                && marker.get_str("lease_token").ok() == Some(record_lease_token)
        }))
    })
}

async fn persist_symbol_cursor(
    state: &AppState, session_id: &str, owner_uid: &str, lease_token: &str,
    checkpoint_id: &str, record_lease_token: &str,
    checkpoint_index: i64, instrument_index: usize, symbol: &str, total: usize,
) -> Result<(), String> {
    let result=state.backtest_sessions.update_one(
        doc!{"session_id":session_id,"owner_uid":owner_uid,"worker_lease_token":lease_token,
            "worker_lease_expires_at_ms":{"$gt":chrono::Utc::now().timestamp_millis()},
            "status":{"$in":["queued","running","recovering"]},
            "cancel_requested":{"$ne":true}},
        doc!{
            "$set":{
                "current_checkpoint_index":checkpoint_index,
                "symbol_cursor":(instrument_index+1) as i64,
                "completed_symbol_count":(instrument_index+1) as i64,
                "current_instrument":symbol,
                "current_instrument_index":instrument_index as i64,
                "instrument_count":total as i64,
                "instrument_progress_updated_at_ms":chrono::Utc::now().timestamp_millis()
            },
            "$addToSet":{
                "symbol_checkpoint_commits":{
                    "checkpoint_id":checkpoint_id,
                    "lease_token":record_lease_token
                }
            }
        },None).await.map_err(|error|format!("symbol cursor/commit marker persistence failed: {error}"))?;
    if result.matched_count!=1 { return Err("backtest worker lost its lease after symbol checkpoint".to_owned()); }
    Ok(())
}

async fn run_provider(
    state: AppState, headers: HeaderMap, provider: &str, request: serde_json::Value,
    session_id: &str, owner_uid: &str, checkpoint_index: i64, lease_token: &str,
) -> Result<serde_json::Value, String> {
    let symbols = request.get("symbols").and_then(serde_json::Value::as_array)
        .map(|values| values.iter().filter_map(serde_json::Value::as_str).map(str::to_owned).collect::<Vec<_>>())
        .unwrap_or_else(|| request.get("symbol").or_else(|| request.get("instrument"))
            .and_then(serde_json::Value::as_str).map(|symbol| vec![symbol.to_owned()]).unwrap_or_default());
    if symbols.is_empty() || symbols.len() > MAX_BACKTEST_INSTRUMENTS {
        return Err("backtest session has no valid bounded instrument universe".to_owned());
    }
    let mut results = Vec::with_capacity(symbols.len());
    // Per-symbol records are the recovery source of truth. A checkpoint is
    // only advanced after every symbol has a durable result or failure record.
    let symbol_checkpoints = state.database.collection::<Document>("backtest_symbol_checkpoints");
    let session_record = state.backtest_sessions.find_one(doc!{
        "session_id":session_id,"owner_uid":owner_uid,"worker_lease_token":lease_token,
        "worker_lease_expires_at_ms":{"$gt":chrono::Utc::now().timestamp_millis()},
        "status":{"$in":["queued","running","recovering"]},"cancel_requested":{"$ne":true}
    },None).await.map_err(|error|format!("symbol commit ledger lookup failed: {error}"))?
        .ok_or_else(||"backtest worker lost its lease before symbol replay".to_owned())?;
    let reset_cursor = state.backtest_sessions.update_one(
        doc! { "session_id":session_id,"owner_uid":owner_uid,"worker_lease_token":lease_token,
            "worker_lease_expires_at_ms":{"$gt":chrono::Utc::now().timestamp_millis()},
            "status":{"$in":["queued","running","recovering"]},"cancel_requested":{"$ne":true} },
        doc! { "$set": {
            "current_checkpoint_index":checkpoint_index,
            "symbol_cursor":0_i64,
            "completed_symbol_count":0_i64,
            "instrument_count":symbols.len() as i64
        }},None
    ).await.map_err(|error|format!("symbol cursor initialization failed: {error}"))?;
    if reset_cursor.matched_count!=1 {
        return Err("backtest worker lost its lease before symbol replay".to_owned());
    }
    // Deliberately serial: each symbol gets an independent replay for this
    // disjoint period and a fresh causal learner. A bad symbol is recorded
    // and does not hide later instruments or later periods.
    for (instrument_index, symbol) in symbols.iter().enumerate() {
        let symbol_checkpoint_id = symbol_checkpoint_id(owner_uid, session_id, checkpoint_index, symbol);
        let mut stored = symbol_checkpoints.find_one(doc! { "_id": &symbol_checkpoint_id }, None)
            .await.map_err(|error| format!("symbol checkpoint lookup failed: {error}"))?;
        if let Some(record) = stored.as_ref() {
            let record_token = record.get_str("lease_token").unwrap_or_default();
            if !symbol_checkpoint_commit_is_recorded(&session_record, &symbol_checkpoint_id, record_token) {
                // A result written by a worker that lost its lease before the
                // session-side commit marker is uncommitted and must be replayed.
                symbol_checkpoints.delete_one(doc!{
                    "_id":&symbol_checkpoint_id,"lease_token":record_token
                },None).await.map_err(|error|format!("uncommitted symbol checkpoint cleanup failed: {error}"))?;
                stored = None;
            }
        }
        if let Some(stored) = stored {
            let stored_lease_token = stored.get_str("lease_token").unwrap_or_default().to_owned();
            match decode_stored_symbol_checkpoint(
                &stored, owner_uid, session_id, checkpoint_index, symbol, provider,
            )? {
                StoredSymbolCheckpoint::Evaluated(stored_result) => {
                    if symbols.len() == 1 {
                        persist_symbol_cursor(&state,session_id,owner_uid,lease_token,&symbol_checkpoint_id,
                            &stored_lease_token,checkpoint_index,instrument_index,symbol,symbols.len()).await?;
                        return Ok(stored_result);
                    }
                    results.push(serde_json::json!({
                        "symbol":symbol,"status":"evaluated","result":compact_instrument_result(&stored_result)
                    }));
                }
                StoredSymbolCheckpoint::Failed(reason) => {
                    results.push(serde_json::json!({
                        "symbol":symbol,"status":"failed","reason":reason
                    }));
                }
            }
            persist_symbol_cursor(&state,session_id,owner_uid,lease_token,&symbol_checkpoint_id,
                &stored_lease_token,checkpoint_index,instrument_index,symbol,symbols.len()).await?;
            continue;
        }
        let progress_update = state.backtest_sessions.update_one(
            doc! {
                "session_id": session_id,
                "owner_uid": owner_uid,
                "worker_lease_token": lease_token,
                "worker_lease_expires_at_ms": { "$gt": chrono::Utc::now().timestamp_millis() },
                "status": { "$in": ["queued", "running", "recovering"] },
                "cancel_requested": { "$ne": true }
            },
            doc! { "$set": {
                "current_checkpoint_index": checkpoint_index,
                "current_instrument": symbol,
                "current_instrument_index": instrument_index as i64,
                "instrument_count": symbols.len() as i64,
                "instrument_progress_updated_at_ms": chrono::Utc::now().timestamp_millis()
            }},
            None,
        ).await.map_err(|error| format!("instrument progress persistence failed: {error}"))?;
        if progress_update.matched_count != 1 {
            return Err("backtest worker lost its lease or cancellation was requested".to_owned());
        }
        let mut instrument_request = request.clone();
        if let Some(object) = instrument_request.as_object_mut() {
            object.remove("symbols");
            object.remove("instruments");
            object.remove("instrument");
            object.insert("symbol".to_owned(), serde_json::json!(symbol));
        }
        let response = crate::providers::dispatch_backtest_provider(
            state.clone(), headers.clone(), provider, instrument_request,
        ).await;
        let status = response.status();
        let bytes = match to_bytes(response.into_body(), MAX_RESPONSE_BYTES).await {
            Ok(bytes) => bytes,
            Err(error) => {
                // Body-read failures are transport failures. Return to the
                // session retry/backoff loop instead of permanently marking
                // this instrument as having invalid historical data.
                return Err(format!("{symbol}: provider response read failed: {error}"));
            }
        };
        let value: serde_json::Value = match serde_json::from_slice(&bytes) {
            Ok(value) => value,
            Err(error) => {
                let reason = format!("provider returned invalid JSON ({status}): {error}");
                ensure_backtest_worker_lease(&state,session_id,owner_uid,lease_token).await?;
                persist_failed_symbol_checkpoint(&symbol_checkpoints,&symbol_checkpoint_id,owner_uid,session_id,checkpoint_index,symbol,provider,lease_token,&reason).await?;
                results.push(serde_json::json!({"symbol":symbol,"status":"failed","reason":reason}));
                persist_symbol_cursor(&state,session_id,owner_uid,lease_token,&symbol_checkpoint_id,lease_token,
                    checkpoint_index,instrument_index,symbol,symbols.len()).await?;
                continue;
            }
        };
        if !status.is_success() {
            if historical_provider_status_is_retryable(status) {
                return Err(format!("{symbol}: transient historical provider response {status}: {}",
                    value.get("error").and_then(serde_json::Value::as_str).unwrap_or("provider temporarily unavailable")));
            }
            let reason = value.get("error").and_then(serde_json::Value::as_str).unwrap_or("provider replay failed");
            ensure_backtest_worker_lease(&state,session_id,owner_uid,lease_token).await?;
            persist_failed_symbol_checkpoint(&symbol_checkpoints,&symbol_checkpoint_id,owner_uid,session_id,checkpoint_index,symbol,provider,lease_token,reason).await?;
            results.push(serde_json::json!({"symbol":symbol,"status":"failed","reason":reason}));
            persist_symbol_cursor(&state,session_id,owner_uid,lease_token,&symbol_checkpoint_id,lease_token,
                checkpoint_index,instrument_index,symbol,symbols.len()).await?;
            continue;
        }
        if let Err(error) = validate_checkpoint_result(&value) {
            ensure_backtest_worker_lease(&state,session_id,owner_uid,lease_token).await?;
            persist_failed_symbol_checkpoint(&symbol_checkpoints,&symbol_checkpoint_id,owner_uid,session_id,checkpoint_index,symbol,provider,lease_token,&error).await?;
            results.push(serde_json::json!({"symbol":symbol,"status":"failed","reason":error}));
            persist_symbol_cursor(&state,session_id,owner_uid,lease_token,&symbol_checkpoint_id,lease_token,
                checkpoint_index,instrument_index,symbol,symbols.len()).await?;
            continue;
        }
        ensure_backtest_worker_lease(&state,session_id,owner_uid,lease_token).await?;
        let mut single = value;
        if let Some(object) = single.as_object_mut() {
            object.entry("symbol").or_insert_with(|| serde_json::json!(symbol));
        }
        let compact = compact_result(&single);
        let result_bson = mongodb::bson::to_bson(&compact)
            .map_err(|error| format!("symbol checkpoint serialization failed: {error}"))?;
        let checkpoint_document = doc! {
            "_id": &symbol_checkpoint_id,
            "owner_uid": owner_uid,
            "session_id": session_id,
            "checkpoint_index": checkpoint_index,
            "symbol": symbol,
            "provider": provider,
            "lease_token": lease_token,
            "status": "evaluated",
            "result": result_bson.clone(),
            "provider_run_id": compact.pointer("/run/run_id").and_then(serde_json::Value::as_str).unwrap_or_default(),
            "created_at_ms": chrono::Utc::now().timestamp_millis()
        };
        symbol_checkpoints.update_one(
            doc! { "_id": &symbol_checkpoint_id },
            doc! { "$setOnInsert": checkpoint_document },
            Some(mongodb::options::UpdateOptions::builder().upsert(true).build()),
        ).await.map_err(|error| format!("symbol checkpoint persistence failed: {error}"))?;
        let verified = symbol_checkpoints.find_one(doc! { "_id": &symbol_checkpoint_id }, None).await
            .map_err(|error| format!("symbol checkpoint verification failed: {error}"))?
            .ok_or_else(|| "symbol checkpoint disappeared after insert".to_owned())?;
        if verified.get("result") != Some(&result_bson)
            || verified.get_str("owner_uid").ok() != Some(owner_uid)
            || verified.get_str("session_id").ok() != Some(session_id)
            || verified.get_i64("checkpoint_index").ok() != Some(checkpoint_index)
            || verified.get_str("symbol").ok() != Some(symbol.as_str())
            || verified.get_str("provider").ok() != Some(provider)
            || verified.get_str("provider_run_id").ok() != Some(compact.pointer("/run/run_id").and_then(serde_json::Value::as_str).unwrap_or_default())
            || verified.get_str("lease_token").ok() != Some(lease_token) {
            return Err(format!("symbol checkpoint {symbol} conflicts with a prior run"));
        }
        persist_symbol_cursor(&state,session_id,owner_uid,lease_token,&symbol_checkpoint_id,lease_token,
            checkpoint_index,instrument_index,symbol,symbols.len()).await?;
        if symbols.len() == 1 { return Ok(compact); }
        results.push(serde_json::json!({
            "symbol":symbol,"status":"evaluated","result":compact_instrument_result(&compact)
        }));
    }
    if symbols.len() == 1 {
        let failure = results.into_iter().next().unwrap_or_else(|| serde_json::json!({
            "symbol":symbols[0],"status":"failed","reason":"provider replay returned no result"
        }));
        return Ok(serde_json::json!({
            "symbol":symbols[0],"run":{"run_id":format!("failed:{}",symbols[0]),
                "from_ms":request.get("from_ms"),"to_ms":request.get("to_ms")},
            "events_processed":0,"windows_processed":0,"valid_windows":0,
            "instrument_count":1,"instrument_tested":1,"instrument_passed":0,"instrument_failed":1,
            "instrument_results":[failure],"adaptive_learning_snapshots":[],
            "execution":{"mode":"simulated_only","orders_submitted":false,"fills_total":0,
                "trade_count":0,"net_pnl":0.0,"fees_paid":0.0,"slippage_paid":0.0,
                "initial_capital":0.0,"final_equity":0.0,"net_return_pct":0.0,"max_drawdown_pct":0.0}
        }));
    }
    let successful = results.iter().filter(|entry|
        entry.get("status").and_then(serde_json::Value::as_str) == Some("evaluated")
    ).collect::<Vec<_>>();
    let first = successful.first().and_then(|entry| entry.get("result")).cloned();
    let mut aggregate = first.unwrap_or_else(|| serde_json::json!({
        "symbol":symbols[0],
        "run":{"run_id":format!("multi:{}",symbols.join(",")),
            "from_ms":request.get("from_ms"),"to_ms":request.get("to_ms")},
        "events_processed":0,"windows_processed":0,"valid_windows":0,
        "execution":{"mode":"simulated_only","orders_submitted":false,"fills_total":0,
            "trade_count":0,"net_pnl":0.0,"fees_paid":0.0,"slippage_paid":0.0,
            "initial_capital":0.0,"final_equity":0.0,"net_return_pct":0.0,"max_drawdown_pct":0.0}
    }));
    let successful_results = results.iter().filter_map(|entry| entry.get("result")).collect::<Vec<_>>();
    let sum_u64 = |pointer: &str| successful_results.iter().filter_map(|result|
        result.pointer(pointer).and_then(serde_json::Value::as_u64)
    ).sum::<u64>();
    let sum_f64 = |pointer: &str| successful_results.iter().filter_map(|result|
        result.pointer(pointer).and_then(serde_json::Value::as_f64)
    ).sum::<f64>();
    aggregate["run"]["run_id"] = serde_json::json!(format!("multi:{}", symbols.join(",")));
    aggregate["events_processed"] = serde_json::json!(sum_u64("/events_processed"));
    aggregate["windows_processed"] = serde_json::json!(sum_u64("/windows_processed"));
    aggregate["valid_windows"] = serde_json::json!(sum_u64("/valid_windows"));
    aggregate["instrument_count"] = serde_json::json!(symbols.len());
    aggregate["instrument_tested"] = serde_json::json!(results.len());
    aggregate["instrument_passed"] = serde_json::json!(successful.len());
    aggregate["instrument_failed"] = serde_json::json!(results.len() - successful.len());
    aggregate["instrument_results"] = serde_json::Value::Array(results.clone());
    aggregate["adaptive_learning_snapshots"] = serde_json::Value::Array(results.iter().filter_map(|entry| {
        Some(serde_json::json!({
            "symbol": entry.get("symbol")?,
            "snapshot": entry.pointer("/result/adaptive_learning_snapshot")?
        }))
    }).collect());
    for metric in ["fills_total", "trade_count"] {
        aggregate["execution"][metric] = serde_json::json!(sum_u64(&format!("/execution/{metric}")));
    }
    for metric in ["net_pnl", "fees_paid", "slippage_paid", "final_equity", "initial_capital"] {
        aggregate["execution"][metric] = serde_json::json!(sum_f64(&format!("/execution/{metric}")));
    }
    let max_drawdown = successful_results.iter().filter_map(|result|
        result.pointer("/execution/max_drawdown_pct").and_then(serde_json::Value::as_f64)
    ).fold(0.0_f64, f64::max);
    aggregate["execution"]["max_drawdown_pct"] = serde_json::json!(max_drawdown);
    aggregate["execution"]["orders_submitted"] = serde_json::Value::Bool(false);
    aggregate["execution"]["mode"] = serde_json::json!("simulated_only");
    let initial = aggregate.pointer("/execution/initial_capital").and_then(serde_json::Value::as_f64).unwrap_or(0.0);
    let final_equity = aggregate.pointer("/execution/final_equity").and_then(serde_json::Value::as_f64).unwrap_or(0.0);
    aggregate["execution"]["net_return_pct"] = serde_json::json!(
        if initial > 0.0 { (final_equity / initial - 1.0) * 100.0 } else { 0.0 }
    );
    aggregate["execution"]["net_pnl"] = serde_json::json!(sum_f64("/execution/net_pnl"));
    Ok(aggregate)
}

/// Legacy validator retained for historical full-prefix checkpoint compatibility.
/// Independent-period replay uses validate_independent_period_schema instead;
/// learner weights and observation counts are never carried between periods.
fn validate_replayed_checkpoint_continuity(
    previous: &serde_json::Value,
    current: &serde_json::Value,
) -> Result<bool, String> {
    let previous_fingerprint = previous.get("schema_fingerprint")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| "previous learner checkpoint has no schema fingerprint".to_owned())?;
    let current_fingerprint = current.get("schema_fingerprint")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| "replayed learner checkpoint has no schema fingerprint".to_owned())?;
    if previous_fingerprint != current_fingerprint {
        return Ok(false);
    }
    let previous_keys = previous.get("variable_keys").and_then(serde_json::Value::as_array)
        .ok_or_else(|| "previous learner checkpoint has no variable keys".to_owned())?;
    let current_keys = current.get("variable_keys").and_then(serde_json::Value::as_array)
        .ok_or_else(|| "replayed learner checkpoint has no variable keys".to_owned())?;
    let previous_observations = previous.get("observations").and_then(serde_json::Value::as_u64)
        .ok_or_else(|| "previous learner checkpoint has no observation count".to_owned())?;
    let current_observations = current.get("observations").and_then(serde_json::Value::as_u64)
        .ok_or_else(|| "replayed learner checkpoint has no observation count".to_owned())?;
    let previous_counts = previous.get("pair_counts").and_then(serde_json::Value::as_array)
        .ok_or_else(|| "previous learner checkpoint has no pair counts".to_owned())?;
    let current_counts = current.get("pair_counts").and_then(serde_json::Value::as_array)
        .ok_or_else(|| "replayed learner checkpoint has no pair counts".to_owned())?;
    if previous_keys != current_keys || current_observations < previous_observations
        || previous_counts.len() != current_counts.len()
        || previous_counts.iter().zip(current_counts).any(|(before, after)| {
            before.as_u64().zip(after.as_u64()).is_none_or(|(before, after)| after < before)
        })
    {
        return Err("replayed learner checkpoint discarded prior same-schema evidence".to_owned());
    }

    // Edge lifecycle is part of the learned state, not disposable presentation
    // metadata. A same-schema replay must retain the active edge generation or
    // explicitly supersede it with a later generation.
    let previous_edge = previous.get("edge_lifecycle").filter(|value| !value.is_null());
    let current_edge = current.get("edge_lifecycle").filter(|value| !value.is_null());
    match (previous_edge, current_edge) {
        (Some(_), None) => {
            return Err("replayed learner checkpoint discarded prior edge lifecycle state".to_owned());
        }
        (Some(before), Some(after)) => {
            let previous_id = before.get("edge_id").and_then(serde_json::Value::as_str)
                .ok_or_else(|| "previous edge checkpoint has no identity".to_owned())?;
            let current_id = after.get("edge_id").and_then(serde_json::Value::as_str)
                .ok_or_else(|| "replayed edge checkpoint has no identity".to_owned())?;
            let previous_generation = before.get("generation").and_then(serde_json::Value::as_u64)
                .ok_or_else(|| "previous edge checkpoint has no generation".to_owned())?;
            let current_generation = after.get("generation").and_then(serde_json::Value::as_u64)
                .ok_or_else(|| "replayed edge checkpoint has no generation".to_owned())?;
            let previous_event = before.get("last_event_time_ms").and_then(serde_json::Value::as_i64)
                .ok_or_else(|| "previous edge checkpoint has no event time".to_owned())?;
            let current_event = after.get("last_event_time_ms").and_then(serde_json::Value::as_i64)
                .ok_or_else(|| "replayed edge checkpoint has no event time".to_owned())?;
            if current_event < previous_event {
                return Err("replayed edge checkpoint moved backwards in event time".to_owned());
            }
            if previous_id == current_id {
                if previous_generation != current_generation {
                    return Err("replayed edge checkpoint changed generation without changing identity".to_owned());
                }
                let previous_scales = before.get("scales").and_then(serde_json::Value::as_array)
                    .ok_or_else(|| "previous edge checkpoint has no scale learners".to_owned())?;
                let current_scales = after.get("scales").and_then(serde_json::Value::as_array)
                    .ok_or_else(|| "replayed edge checkpoint has no scale learners".to_owned())?;
                if previous_scales.len() != current_scales.len() {
                    return Err("replayed edge checkpoint changed scale learner dimensions".to_owned());
                }
                for old_scale in previous_scales {
                    let name = old_scale.get("name").and_then(serde_json::Value::as_str)
                        .ok_or_else(|| "previous edge scale has no name".to_owned())?;
                    let new_scale = current_scales.iter().find(|scale|
                        scale.get("name").and_then(serde_json::Value::as_str) == Some(name))
                        .ok_or_else(|| "replayed edge checkpoint lost a scale learner".to_owned())?;
                    let old_observations = old_scale.get("observations").and_then(serde_json::Value::as_u64)
                        .ok_or_else(|| "previous edge scale has no observation count".to_owned())?;
                    let new_observations = new_scale.get("observations").and_then(serde_json::Value::as_u64)
                        .ok_or_else(|| "replayed edge scale has no observation count".to_owned())?;
                    let old_gap_discount = old_scale.get("gap_confidence_multiplier").and_then(serde_json::Value::as_f64)
                        .unwrap_or(1.0);
                    let new_gap_discount = new_scale.get("gap_confidence_multiplier").and_then(serde_json::Value::as_f64)
                        .unwrap_or(1.0);
                    if new_observations < old_observations || new_gap_discount > old_gap_discount {
                        return Err("replayed edge checkpoint discarded scale evidence or restored gap confidence".to_owned());
                    }
                }
            } else {
                let previous_terminal = matches!(
                    before.get("lifecycle_status").and_then(serde_json::Value::as_str),
                    Some("EXPIRED" | "INVALIDATED")
                );
                let explicitly_supersedes = after.get("supersedes_edge_id")
                    .and_then(serde_json::Value::as_str) == Some(previous_id);
                if current_generation <= previous_generation
                    || (!previous_terminal && !explicitly_supersedes)
                {
                    return Err("replayed edge checkpoint replaced an edge without a later superseding generation".to_owned());
                }
            }
        }
        (None, _) => {}
    }
    Ok(true)
}

/// Compare each independently persisted learner phase with the previous
/// successful phase. Relationship matrices are never averaged or overwritten:
/// every phase remains available for audit and walk-forward validation.
fn compare_phase_weight_snapshots(
    checkpoints: &[serde_json::Value],
    current_snapshot: Option<&serde_json::Value>,
) -> serde_json::Value {
    let mut phases = checkpoints.iter()
        .filter(|item| item.get("status").and_then(serde_json::Value::as_str) == Some("evaluated"))
        .filter_map(|item| item.get("learning_snapshot").filter(|value| value.is_object()))
        .collect::<Vec<_>>();
    if let Some(snapshot) = current_snapshot.filter(|value| value.is_object()) {
        phases.push(snapshot);
    }

    let mut comparisons = Vec::new();
    let mut all_stable = phases.len() >= 2;
    let mut minimum_sample_coverage: f64 = 1.0;
    // Compare every phase pair, not just the latest phase against its
    // immediate predecessor, so slow cumulative drift cannot be hidden.
    for left_index in 0..phases.len() {
      for right_index in (left_index + 1)..phases.len() {
        let left = phases[left_index];
        let right = phases[right_index];
        let same_schema = left.get("schema_fingerprint") == right.get("schema_fingerprint");
        let left_matrix = left.get("learned_relationship_weights").and_then(serde_json::Value::as_array);
        let right_matrix = right.get("learned_relationship_weights").and_then(serde_json::Value::as_array);
        let left_counts = left.get("pair_counts").and_then(serde_json::Value::as_array);
        let right_counts = right.get("pair_counts").and_then(serde_json::Value::as_array);
        let mut absolute_deltas = Vec::new();
        let mut attention_deltas = Vec::new();
        let mut supported_pairs = 0usize;
        let mut total_pairs = 0usize;
        if same_schema {
            if let (Some(a), Some(b), Some(ac), Some(bc)) = (left_matrix, right_matrix, left_counts, right_counts) {
                if a.len() == b.len() && ac.len() == bc.len() {
                    for row in 0..a.len() {
                        let (Some(ar), Some(br)) = (a[row].as_array(), b[row].as_array()) else { continue };
                        if ar.len() != br.len() { continue; }
                        for col in 0..ar.len() {
                            total_pairs += 1;
                            let count_a = ac.get(row * ar.len() + col).and_then(serde_json::Value::as_u64).unwrap_or(0);
                            let count_b = bc.get(row * ar.len() + col).and_then(serde_json::Value::as_u64).unwrap_or(0);
                            if count_a >= 2 && count_b >= 2 {
                                supported_pairs += 1;
                                if let (Some(x), Some(y)) = (ar[col].as_f64(), br[col].as_f64()) {
                                    if x.is_finite() && y.is_finite() {
                                        absolute_deltas.push((x-y).abs());
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        if same_schema {
            let left_attention = left.get("latest_attention_weights").and_then(serde_json::Value::as_array);
            let right_attention = right.get("latest_attention_weights").and_then(serde_json::Value::as_array);
            if let (Some(a), Some(b)) = (left_attention, right_attention) {
                if a.len() == b.len() {
                    for row in 0..a.len() {
                        let (Some(ar), Some(br)) = (a[row].as_array(), b[row].as_array()) else { continue };
                        if ar.len() != br.len() { continue; }
                        for col in 0..ar.len() {
                            if let (Some(x), Some(y)) = (ar[col].as_f64(), br[col].as_f64()) {
                                if x.is_finite() && y.is_finite() { attention_deltas.push((x-y).abs()); }
                            }
                        }
                    }
                }
            }
        }
        let sample_coverage = if total_pairs == 0 { 0.0 } else { supported_pairs as f64 / total_pairs as f64 };
        minimum_sample_coverage = minimum_sample_coverage.min(sample_coverage);
        let mean_absolute_drift = if absolute_deltas.is_empty() { 1.0 }
            else { absolute_deltas.iter().sum::<f64>() / absolute_deltas.len() as f64 };
        let max_absolute_drift = absolute_deltas.iter().copied().fold(0.0_f64, f64::max);
        let mean_attention_drift = if attention_deltas.is_empty() { 1.0 }
            else { attention_deltas.iter().sum::<f64>() / attention_deltas.len() as f64 };
        let stable = same_schema && sample_coverage >= 0.80
            && mean_absolute_drift <= 0.15 && mean_attention_drift <= 0.15;
        all_stable &= stable;
        comparisons.push(serde_json::json!({
            "from_phase": left_index + 1,
            "to_phase": right_index + 1,
            "same_schema": same_schema,
            "compared_relationships": absolute_deltas.len(),
            "sample_coverage": sample_coverage,
            "mean_absolute_relationship_drift": mean_absolute_drift,
            "max_absolute_relationship_drift": max_absolute_drift,
            "compared_attention_weights": attention_deltas.len(),
            "mean_absolute_attention_drift": mean_attention_drift,
            "stable": stable
        }));
      }
    }
    serde_json::json!({
        "comparison_version": 1,
        "phase_count": phases.len(),
        "comparisons": comparisons,
        "minimum_sample_coverage": if phases.len() < 2 { 0.0 } else { minimum_sample_coverage },
        "weights_stable": all_stable,
        // Stability is necessary, not sufficient. This session does not provide
        // an untouched holdout set or independent approval to promote weights.
        "live_promotion": "blocked_until_independent_out_of_sample_validation"
    })
}

/// Persist every phase as its own insert-once MongoDB document. The
/// deterministic _id makes recovery/retries idempotent and prevents a later
/// phase from overwriting an earlier phase's learner weights.
async fn persist_phase_weight_snapshot_once(
    collection: &mongodb::Collection<Document>,
    owner_uid: &str,
    session_id: &str,
    instrument: &str,
    phase_index: i64,
    run_id: &str,
    snapshot: &serde_json::Value,
) -> Result<(), String> {
    if owner_uid.trim().is_empty() || session_id.trim().is_empty()
        || instrument.trim().is_empty() || phase_index <= 0 || run_id.trim().is_empty() || !snapshot.is_object()
    {
        return Err("phase weight persistence identity or snapshot is invalid".to_owned());
    }
    // Include run identity in the idempotency key: a recovered phase may
    // legitimately be replayed under a new provider run id, while duplicate
    // retries of that exact symbol/phase/run remain insert-once.
    let id = phase_snapshot_id(owner_uid, session_id, phase_index, instrument, run_id);
    let snapshot_bson = mongodb::bson::to_bson(snapshot)
        .map_err(|error| format!("phase weight snapshot serialization failed: {error}"))?;
    let filter = doc! { "_id": &id };
    let insert = doc! {
        "_id": &id,
        "owner_uid": owner_uid,
        "session_id": session_id,
        "phase_index": phase_index,
        "checkpoint_index": phase_index,
        "instrument": instrument,
        "run_id": run_id,
        "learning_snapshot": snapshot_bson.clone(),
        "created_at_ms": chrono::Utc::now().timestamp_millis()
    };
    collection.update_one(
        filter.clone(),
        doc! { "$setOnInsert": insert },
        Some(mongodb::options::UpdateOptions::builder().upsert(true).build()),
    ).await.map_err(|error| format!("phase weight snapshot insert failed: {error}"))?;
    let stored = collection.find_one(filter, None).await
        .map_err(|error| format!("phase weight snapshot verification failed: {error}"))?
        .ok_or_else(|| "phase weight snapshot disappeared after persistence".to_owned())?;
    if stored.get("learning_snapshot") != Some(&snapshot_bson)
        || stored.get_str("owner_uid").ok() != Some(owner_uid)
        || stored.get_str("session_id").ok() != Some(session_id)
        || stored.get_i64("phase_index").ok() != Some(phase_index)
        || stored.get_str("instrument").ok() != Some(instrument)
        || stored.get_str("run_id").ok() != Some(run_id)
    {
        return Err(format!("phase {phase_index} conflicts with an earlier persisted learner snapshot"));
    }
    Ok(())
}

/// Build the single terminal context that binds every persisted phase to
/// the final replay result. Full learner matrices remain in the ordered
/// checkpoints and the insert-once backtest_phase_weights collection; this
/// summary points to those durable phase records without duplicating them.
fn build_final_session_context(
    session_id: &str,
    checkpoints: &[serde_json::Value],
    latest_result: &serde_json::Value,
    phase_comparison: &serde_json::Value,
) -> serde_json::Value {
    let phases = checkpoints.iter().filter_map(|phase| {
        let index = phase.get("index")?.as_i64()?;
        let instrument_phase_weights = phase.get("instrument_snapshots")
            .and_then(serde_json::Value::as_array).into_iter().flatten()
            .filter_map(|entry| {
                let symbol = entry.get("symbol")?.as_str()?;
                Some(serde_json::json!({
                    "symbol": symbol,
                    "learning_snapshot_persisted": entry.get("snapshot").is_some_and(serde_json::Value::is_object),
                    "phase_weight_record": format!("{session_id}:{symbol}:{index}")
                }))
            }).collect::<Vec<_>>();
        Some(serde_json::json!({
            "phase_index": index,
            "status": phase.get("status").cloned().unwrap_or(serde_json::Value::Null),
            "run_id": phase.get("run_id").cloned().unwrap_or(serde_json::Value::Null),
            "historical_from_ms": phase.get("historical_from_ms").cloned().unwrap_or(serde_json::Value::Null),
            "historical_to_ms": phase.get("historical_to_ms").cloned().unwrap_or(serde_json::Value::Null),
            "learning_snapshot_persisted": phase.get("learning_snapshot").is_some_and(serde_json::Value::is_object),
            "instrument_phase_weights": instrument_phase_weights,
            "instrument_weight_comparison": phase.get("instrument_weight_comparison").cloned().unwrap_or(serde_json::Value::Null),
            "instrument_results": phase.get("instrument_results").cloned().unwrap_or(serde_json::Value::Null),
            "phase_weight_record": format!("{session_id}:{index}")
        }))
    }).collect::<Vec<_>>();
    let expected = checkpoints.len();
    let all_phases_evaluated = expected > 0
        && phases.len() == expected
        && checkpoints.iter().all(|phase| phase.get("status").and_then(serde_json::Value::as_str) == Some("evaluated"))
        && checkpoints.iter().all(|phase| phase.get("learning_snapshot").is_some_and(serde_json::Value::is_object));
    let execution = latest_result.get("execution").cloned().unwrap_or(serde_json::Value::Null);
    serde_json::json!({
        "context_version": 1,
        "session_id": session_id,
        "phase_count": expected,
        "evaluation_period_count": expected,
        "all_phases_evaluated": all_phases_evaluated,
        "all_periods_evaluated": all_phases_evaluated,
        "phases": phases,
        "periods": phases,
        "final_historical_range": {
            "from_ms": checkpoints.first().and_then(|period| period.get("historical_from_ms")).cloned()
                .or_else(|| latest_result.pointer("/run/from_ms").cloned()).unwrap_or(serde_json::Value::Null),
            "to_ms": checkpoints.last().and_then(|period| period.get("historical_to_ms")).cloned()
                .or_else(|| latest_result.pointer("/run/to_ms").cloned()).unwrap_or(serde_json::Value::Null)
        },
        "final_metrics": {
            "events_processed": latest_result.get("events_processed").cloned().unwrap_or(serde_json::Value::Null),
            "windows_processed": latest_result.get("windows_processed").cloned().unwrap_or(serde_json::Value::Null),
            "valid_windows": latest_result.get("valid_windows").cloned().unwrap_or(serde_json::Value::Null),
            "execution": execution
        },
        "phase_weight_comparison": phase_comparison,
        "promotion": {
            "status": "blocked_pending_independent_out_of_sample_validation_and_explicit_authorization",
            "live_trading_authorized": false,
            "real_orders_submitted": false
        }
    })
}

/// Compare learner evolution independently for every instrument. A symbol's
/// phase history must never be compared with another symbol's feature schema.
fn compare_instrument_phase_weight_snapshots(
    checkpoints: &[serde_json::Value],
    current: &[serde_json::Value],
) -> serde_json::Value {
    let mut symbols = std::collections::BTreeSet::new();
    for checkpoint in checkpoints {
        if let Some(entries) = checkpoint.get("instrument_snapshots").and_then(serde_json::Value::as_array) {
            for entry in entries {
                if let Some(symbol) = entry.get("symbol").and_then(serde_json::Value::as_str) {
                    symbols.insert(symbol.to_owned());
                }
            }
        }
    }
    for entry in current {
        if let Some(symbol) = entry.get("symbol").and_then(serde_json::Value::as_str) {
            symbols.insert(symbol.to_owned());
        }
    }
    let mut output = serde_json::Map::new();
    for symbol in symbols {
        let mut phases = Vec::new();
        for checkpoint in checkpoints.iter().filter(|item|
            item.get("status").and_then(serde_json::Value::as_str) == Some("evaluated"))
        {
            let snapshot = checkpoint.get("instrument_snapshots")
                .and_then(serde_json::Value::as_array)
                .into_iter().flatten()
                .find(|entry| entry.get("symbol").and_then(serde_json::Value::as_str) == Some(symbol.as_str()))
                .and_then(|entry| entry.get("snapshot").filter(|value| value.is_object()));
            if let Some(snapshot) = snapshot {
                phases.push(serde_json::json!({"status":"evaluated","learning_snapshot":snapshot}));
            }
        }
        if let Some(snapshot) = current.iter()
            .find(|entry| entry.get("symbol").and_then(serde_json::Value::as_str) == Some(symbol.as_str()))
            .and_then(|entry| entry.get("snapshot").filter(|value| value.is_object()))
        {
            phases.push(serde_json::json!({"status":"evaluated","learning_snapshot":snapshot}));
        }
        output.insert(symbol, compare_phase_weight_snapshots(&phases, None));
    }
    serde_json::Value::Object(output)
}

/// Persist a bounded per-instrument summary rather than copying every
/// decision/frame/fill array into the aggregate multi-symbol MongoDB document.
fn compact_instrument_result(value: &serde_json::Value) -> serde_json::Value {
    let mut result = serde_json::json!({
        "symbol": value.get("symbol"),
        "run": value.get("run"),
        "events_processed": value.get("events_processed"),
        "windows_processed": value.get("windows_processed"),
        "valid_windows": value.get("valid_windows"),
        "adaptive_learning_snapshot": value.get("adaptive_learning_snapshot"),
        "decisions": value.get("decisions"),
        "execution": {
            "mode": value.pointer("/execution/mode"),
            "orders_submitted": value.pointer("/execution/orders_submitted"),
            "fills_total": value.pointer("/execution/fills_total"),
            "trade_count": value.pointer("/execution/trade_count"),
            "fills": value.pointer("/execution/fills"),
            "net_pnl": value.pointer("/execution/net_pnl"),
            "initial_capital": value.pointer("/execution/initial_capital"),
            "final_equity": value.pointer("/execution/final_equity"),
            "net_return_pct": value.pointer("/execution/net_return_pct"),
            "max_drawdown_pct": value.pointer("/execution/max_drawdown_pct"),
            "fees_paid": value.pointer("/execution/fees_paid"),
            "slippage_paid": value.pointer("/execution/slippage_paid")
        }
    });
    if let Some(decisions) = result.get_mut("decisions").and_then(serde_json::Value::as_array_mut) {
        if decisions.len() > 100 { *decisions = decisions.split_off(decisions.len() - 100); }
    }
    if let Some(fills) = result.pointer_mut("/execution/fills").and_then(serde_json::Value::as_array_mut) {
        if fills.len() > 500 { *fills = fills.split_off(fills.len() - 500); }
    }
    result
}

fn compact_result(value: &serde_json::Value) -> serde_json::Value {
    let mut result = value.clone();
    if let Some(object) = result.as_object_mut() {
        if let Some(decisions) = object.get_mut("decisions").and_then(serde_json::Value::as_array_mut) {
            if decisions.len() > 100 { *decisions = decisions.split_off(decisions.len()-100); }
        }
        if let Some(execution) = object.get_mut("execution").and_then(serde_json::Value::as_object_mut) {
            if let Some(fills) = execution.get_mut("fills").and_then(serde_json::Value::as_array_mut) {
                if fills.len() > 500 { *fills = fills.split_off(fills.len()-500); }
            }
            if let Some(curve) = execution.get_mut("equity_curve").and_then(serde_json::Value::as_array_mut) {
                if curve.len() > 500 { *curve = curve.split_off(curve.len()-500); }
            }
        }
        // Multi-instrument result payloads keep each symbol's own fills and
        // equity curve. Apply the same bounded retention recursively rather
        // than compacting only the first symbol's compatibility summary.
        if let Some(instruments) = object.get_mut("instrument_results").and_then(serde_json::Value::as_array_mut) {
            for instrument in instruments {
                if let Some(child) = instrument.get_mut("result") {
                    *child = compact_result(child);
                }
            }
        }
    }
    result
}

fn phase_elapsed_ms(phase_durations_ms: &[i64], completed_phases: usize) -> i64 {
    phase_durations_ms.iter().take(completed_phases).sum()
}

/// Normalize the saved session schedule into exactly three deterministic,
/// disjoint evaluation periods while preserving the total elapsed duration.
fn ensure_multiple_evaluation_periods(durations_ms: &[i64]) -> Vec<i64> {
    let total = durations_ms.iter().copied().sum::<i64>();
    let base = total / 3;
    let remainder = total % 3;
    (0..3).map(|index| base + if (index as i64) < remainder { 1 } else { 0 }).collect()
}

/// Partition the requested historical range into half-open, non-overlapping
/// periods. Every period is replayed independently from a fresh learner state.
fn evaluation_period_bounds(from_ms: i64, to_ms: i64, index: usize, count: usize) -> Option<(i64, i64)> {
    if from_ms <= 0 || to_ms <= from_ms || count < 3 || index >= count { return None; }
    let span = (to_ms - from_ms) as i128;
    let start = from_ms as i128 + span * index as i128 / count as i128;
    let end = from_ms as i128 + span * (index + 1) as i128 / count as i128;
    (end > start).then_some((start as i64, end as i64))
}

/// Periods intentionally restart their learner. Only the canonical schema must
/// remain compatible; observation counts and weights are not carried forward.
fn validate_independent_period_schema(previous: &serde_json::Value, current: &serde_json::Value) -> Result<bool, String> {
    let previous_fingerprint = previous.get("schema_fingerprint").and_then(serde_json::Value::as_str)
        .ok_or_else(|| "previous period snapshot omitted its schema fingerprint".to_owned())?;
    let current_fingerprint = current.get("schema_fingerprint").and_then(serde_json::Value::as_str)
        .ok_or_else(|| "current period snapshot omitted its schema fingerprint".to_owned())?;
    let previous_keys = previous.get("variable_keys").and_then(serde_json::Value::as_array)
        .ok_or_else(|| "previous period snapshot omitted its variable keys".to_owned())?;
    let current_keys = current.get("variable_keys").and_then(serde_json::Value::as_array)
        .ok_or_else(|| "current period snapshot omitted its variable keys".to_owned())?;
    Ok(previous_fingerprint == current_fingerprint && previous_keys == current_keys)
}

struct SessionLeaseHeartbeat(tokio::task::JoinHandle<()>);
impl Drop for SessionLeaseHeartbeat {
    fn drop(&mut self) { self.0.abort(); }
}

#[allow(clippy::too_many_arguments)]
async fn run_session(
    state: AppState, headers: HeaderMap, owner_uid: String, session_id: String,
    provider: String, request: serde_json::Value, from_ms: i64, to_ms: i64,
    duration_ms: i64, phase_durations_ms: Vec<i64>,
    completed_checkpoint: i64, started_at_ms: i64,
    mut checkpoints: Vec<serde_json::Value>, mut latest_result: serde_json::Value,
    worker_lease_token: String,
    mut task_cancellation: tokio::sync::watch::Receiver<bool>,
) {
    let filter = session_filter(&session_id, &owner_uid);
    let heartbeat_state = state.clone();
    let heartbeat_filter = filter.clone();
    let heartbeat_lease_token = worker_lease_token.clone();
    let _lease_heartbeat = SessionLeaseHeartbeat(tokio::spawn(async move {
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(30)).await;
            let now = chrono::Utc::now().timestamp_millis();
            match heartbeat_state.backtest_sessions.update_one(
                doc!{ "session_id": heartbeat_filter.get_str("session_id").unwrap_or_default(),
                      "owner_uid": heartbeat_filter.get_str("owner_uid").unwrap_or_default(),
                      "status":{"$in":["queued","running","recovering"]},
                      "worker_lease_token": &heartbeat_lease_token },
                doc!{"$set":{"worker_lease_expires_at_ms":now+90*1_000,"updated_at_ms":now}},None
            ).await {
                Ok(result) if result.matched_count == 1 => {}
                Ok(_) => {
                    tracing::warn!("autonomous backtest worker lost its lease; stopping stale worker");
                    break;
                }
                Err(error) => tracing::error!(error=%error,"autonomous backtest session lease heartbeat failed"),
            }
        }
    }));
    let started = started_at_ms;
    let claimed = state.backtest_sessions.update_one(
        doc! { "session_id": &session_id, "owner_uid": &owner_uid,
               "worker_lease_token": &worker_lease_token,
               "status": { "$in": ["queued", "running", "recovering"] } },
        doc!{"$set":{
            "status":"running","started_at_ms":started,"updated_at_ms":chrono::Utc::now().timestamp_millis(),
            "worker_instance":std::env::var("RENDER_INSTANCE_ID").unwrap_or_else(|_|"single-instance".into())
        }},None
    ).await;
    if !matches!(claimed, Ok(ref result) if result.matched_count == 1) {
        tracing::warn!(session_id=%session_id, "autonomous backtest worker could not confirm its lease; exiting");
        return;
    }
    if cancellation_requested(&state, &filter, &worker_lease_token).await {
        finish_cancelled(&state, &filter, &worker_lease_token).await;
        return;
    }
    let checkpoint_count = phase_durations_ms.len() as i64;
    for checkpoint in (completed_checkpoint + 1)..=checkpoint_count {
        let elapsed_at_checkpoint = phase_elapsed_ms(&phase_durations_ms, checkpoint as usize);
        let due = started.saturating_add(elapsed_at_checkpoint);
        let now = chrono::Utc::now().timestamp_millis();
        if due > now {
            tokio::select! {
                _ = tokio::time::sleep(std::time::Duration::from_millis((due-now) as u64)) => {},
                _ = wait_for_cancellation(&state, &filter, &worker_lease_token, &mut task_cancellation) => {
                    finish_cancelled(&state, &filter, &worker_lease_token).await;
                    return;
                }
            }
        }
        if cancellation_requested(&state, &filter, &worker_lease_token).await {
            finish_cancelled(&state, &filter, &worker_lease_token).await;
            return;
        }
        let Some((period_from_ms, period_to_ms)) = evaluation_period_bounds(
            from_ms, to_ms, (checkpoint - 1) as usize, checkpoint_count as usize,
        ) else {
            tracing::error!(session_id=%session_id, checkpoint, "invalid deterministic evaluation-period boundary");
            return;
        };
        // Each period is a disjoint out-of-sample slice and starts a fresh replay
        // learner. Its own prior events alone determine its adaptive warm-up;
        // no observation, outcome, or learner weight from a later period leaks in.
        // Provider adapters treat their to_ms bound as inclusive. Keep the
        // persisted period half-open and subtract one millisecond at the API edge
        // so an event exactly on the next period boundary is never counted twice.
        let Some(provider_to_ms) = period_to_ms.checked_sub(1) else {
            tracing::error!(session_id=%session_id, checkpoint, "evaluation period end cannot be represented as an inclusive provider bound");
            return;
        };
        let mut checkpoint_request = request.clone();
        if let Some(object) = checkpoint_request.as_object_mut() {
            object.insert("from_ms".into(), serde_json::json!(period_from_ms));
            object.insert("to_ms".into(), serde_json::json!(provider_to_ms));
            object.insert("evaluation_period_index".into(), serde_json::json!(checkpoint));
            object.insert("evaluation_period_count".into(), serde_json::json!(checkpoint_count));
            object.insert("evaluation_period_from_ms".into(), serde_json::json!(period_from_ms));
            object.insert("evaluation_period_to_ms".into(), serde_json::json!(period_to_ms));
        }
        let mut checkpoint_headers = headers.clone();
        if checkpoint == checkpoint_count {
            checkpoint_headers.insert("x-qoin-backtest-persist-fills", axum::http::HeaderValue::from_static("true"));
        }
        // Retry transient provider/network failures without advancing the durable
        // checkpoint. A failed HTTP replay is not evidence of "no trading edge".
        let mut attempt = Err("provider replay was not attempted".to_owned());
        for retry in 0..3 {
            let provider_future = run_provider(state.clone(),checkpoint_headers.clone(),&provider,checkpoint_request.clone(),&session_id,&owner_uid,checkpoint,&worker_lease_token);
            tokio::pin!(provider_future);
            attempt = tokio::select! {
                result = &mut provider_future => result,
                _ = wait_for_cancellation(&state, &filter, &worker_lease_token, &mut task_cancellation) => {
                    finish_cancelled(&state, &filter, &worker_lease_token).await;
                    return;
                }
            };
            if attempt.is_ok() { break; }
            if retry < 2 {
                tokio::select! {
                    _ = tokio::time::sleep(std::time::Duration::from_secs(2_u64.pow(retry))) => {},
                    _ = wait_for_cancellation(&state, &filter, &worker_lease_token, &mut task_cancellation) => {
                        finish_cancelled(&state, &filter, &worker_lease_token).await;
                        return;
                    }
                }
            }
        }
        // A provider response can win the same poll interval as a cancel request.
        // Re-check before making that response a durable checkpoint.
        if cancellation_requested(&state, &filter, &worker_lease_token).await {
            finish_cancelled(&state, &filter, &worker_lease_token).await;
            return;
        }
        let completed_at = chrono::Utc::now().timestamp_millis();
        match attempt {
            Ok(value) => {
                let result = compact_result(&value);
                let run_id = value.pointer("/run/run_id").and_then(serde_json::Value::as_str).unwrap_or_default();
                let events = value.get("events_processed").and_then(serde_json::Value::as_u64).unwrap_or(0);
                let windows = value.get("windows_processed").and_then(serde_json::Value::as_u64).unwrap_or(0);
                let valid_windows = value.get("valid_windows").and_then(serde_json::Value::as_u64).unwrap_or(0);
                let fills = value.pointer("/execution/fills_total").and_then(serde_json::Value::as_u64).unwrap_or(0);
                let pnl = value.pointer("/execution/net_pnl").and_then(serde_json::Value::as_f64).unwrap_or(0.0);
                let learning_snapshot = value.get("adaptive_learning_snapshot").cloned();
                let period_instrument_results = value.get("instrument_results").cloned().unwrap_or_else(|| serde_json::Value::Array(vec![]));
                let instrument_snapshots = value.get("adaptive_learning_snapshots")
                    .and_then(serde_json::Value::as_array).cloned().unwrap_or_else(|| {
                        vec![serde_json::json!({
                            "symbol": value.get("symbol").cloned().unwrap_or(serde_json::Value::Null),
                            "snapshot": learning_snapshot.clone().unwrap_or(serde_json::Value::Null)
                        })]
                    });
                for entry in &instrument_snapshots {
                    let instrument = entry.get("symbol").and_then(serde_json::Value::as_str).unwrap_or_default();
                    let current_snapshot = entry.get("snapshot").filter(|value| value.is_object());
                    let Some(current_snapshot) = current_snapshot else { continue; };
                    let previous_snapshot = checkpoints.iter().rev()
                        .filter(|item| item.get("status").and_then(serde_json::Value::as_str) == Some("evaluated"))
                        .flat_map(|item| item.get("instrument_snapshots").and_then(serde_json::Value::as_array)
                            .into_iter().flatten())
                        .find(|previous| previous.get("symbol").and_then(serde_json::Value::as_str) == Some(instrument))
                        .and_then(|previous| previous.get("snapshot").filter(|value| value.is_object()));
                    if let Some(previous_snapshot) = previous_snapshot {
                        match validate_independent_period_schema(previous_snapshot, current_snapshot) {
                            Ok(true) => {}
                            Ok(false) => tracing::warn!(session_id=%session_id, checkpoint, instrument,
                                "backtest instrument schema changed; starting a new schema-scoped learner"),
                            Err(error) => {
                                tracing::error!(error=%error, session_id=%session_id, checkpoint, instrument,
                                    "backtest replay failed to recover instrument learner evidence");
                                let _ = state.backtest_sessions.update_one(
                                    filter.clone(),
                                    doc! { "$set": {
                                        "status":"failed", "error":&error,
                                        "active_owner_uid":mongodb::bson::Bson::Null,
                                        "worker_lease_expires_at_ms":0_i64,
                                        "updated_at_ms":completed_at
                                    } }, None
                                ).await;
                                return;
                            }
                        }
                    }
                    let instrument_run_id = value.get("instrument_results")
                        .and_then(serde_json::Value::as_array)
                        .and_then(|items| items.iter().find(|item|
                            item.get("symbol").and_then(serde_json::Value::as_str) == Some(instrument)))
                        .and_then(|item| item.pointer("/result/run/run_id"))
                        .and_then(serde_json::Value::as_str).unwrap_or(run_id);
                    let phase_collection = state.database.collection::<Document>("backtest_phase_weights");
                    if let Err(error) = persist_phase_weight_snapshot_once(
                        &phase_collection, &owner_uid, &session_id, instrument, checkpoint, instrument_run_id, current_snapshot,
                    ).await {
                        tracing::error!(error=%error, session_id=%session_id, checkpoint, instrument,
                            "per-instrument phase learner snapshot could not be durably persisted");
                        let _ = state.backtest_sessions.update_one(
                            filter.clone(),
                            doc! { "$set": {
                                "status":"failed", "error":&error,
                                "active_owner_uid":mongodb::bson::Bson::Null,
                                "worker_lease_expires_at_ms":0_i64,
                                "updated_at_ms":completed_at
                            } }, None
                        ).await;
                        return;
                    }
                }
                let weight_comparison = compare_phase_weight_snapshots(&checkpoints, learning_snapshot.as_ref());
                let instrument_weight_comparison = compare_instrument_phase_weight_snapshots(&checkpoints, &instrument_snapshots);
                checkpoints.push(serde_json::json!({
                    "index":checkpoint,"period_index":checkpoint,"at_ms":completed_at,
                    "historical_from_ms":period_from_ms,"historical_to_ms":period_to_ms,
                    "status":"evaluated","run_id":run_id,"events_processed":events,
                    "windows_processed":windows,"valid_windows":valid_windows,
                    "simulated_fills":fills,"net_pnl":pnl,
                    "learning_snapshot":learning_snapshot,
                    "instrument_snapshots":instrument_snapshots,
                    "instrument_results":period_instrument_results,
                    "weight_comparison":weight_comparison,
                    "instrument_weight_comparison":instrument_weight_comparison
                }));
                latest_result = result;
            }
            Err(error) => {
                checkpoints.push(serde_json::json!({
                    "index":checkpoint,"period_index":checkpoint,"at_ms":completed_at,
                    "historical_from_ms":period_from_ms,"historical_to_ms":period_to_ms,
                    "status":"failed","attempts":3,"error":error
                }));
                let checkpoint_bson = mongodb::bson::to_bson(&checkpoints)
                    .unwrap_or(mongodb::bson::Bson::Array(vec![]));
                let result_bson = mongodb::bson::to_bson(&latest_result)
                    .unwrap_or(mongodb::bson::Bson::Null);
                if let Err(persist_error) = state.backtest_sessions.update_one(
                    doc! { "session_id": &session_id, "owner_uid": &owner_uid,
                           "worker_lease_token": &worker_lease_token,
                           "status": { "$in": ["queued", "running", "recovering"] } },
                    doc! { "$set": {
                        "status":"failed",
                        "error": &error,
                        "checkpoint_index": checkpoint - 1,
                        "checkpoints": checkpoint_bson,
                        "latest_result": result_bson,
                        "active_owner_uid": mongodb::bson::Bson::Null,
                        "worker_lease_expires_at_ms": 0_i64,
                        "updated_at_ms": completed_at
                    } }, None
                ).await {
                    tracing::error!(error=%persist_error, session_id=%session_id, checkpoint,
                        "failed backtest checkpoint could not be persisted");
                }
                return;
            }
        }
        let checkpoint_bson = mongodb::bson::to_bson(&checkpoints).unwrap_or(mongodb::bson::Bson::Array(vec![]));
        let result_bson = mongodb::bson::to_bson(&latest_result).unwrap_or(mongodb::bson::Bson::Null);
        let phase_comparison = compare_phase_weight_snapshots(&checkpoints, None);
        let phase_comparison_bson = mongodb::bson::to_bson(&phase_comparison)
            .unwrap_or(mongodb::bson::Bson::Null);
        let final_context = if checkpoint == checkpoint_count {
            Some(build_final_session_context(&session_id, &checkpoints, &latest_result, &phase_comparison))
        } else {
            None
        };
        let final_context_bson = final_context.as_ref()
            .and_then(|value| mongodb::bson::to_bson(value).ok())
            .unwrap_or(mongodb::bson::Bson::Null);
        let update = state.backtest_sessions.update_one(
            doc! { "session_id": &session_id, "owner_uid": &owner_uid,
                   "worker_lease_token": &worker_lease_token,
                   "cancel_requested": { "$ne": true },
                   "status": { "$in": ["queued", "running", "recovering"] } },
            doc!{"$set":{
            "checkpoint_index":checkpoint,
            "symbol_cursor":0_i64,
            "symbol_snapshot_keys":mongodb::bson::Bson::Array(
                checkpoints.last().and_then(|item| item.get("instrument_snapshots"))
                    .and_then(serde_json::Value::as_array).into_iter().flatten().filter_map(|entry| {
                    let symbol = entry.get("symbol").and_then(serde_json::Value::as_str)?;
                    Some(mongodb::bson::Bson::String(format!("{session_id}:{checkpoint}:{symbol}")))
                }).collect()
            ),
            "next_checkpoint_at_ms":if checkpoint<checkpoint_count { started.saturating_add(elapsed_at_checkpoint + phase_durations_ms[checkpoint as usize]) } else { started+duration_ms },
            "checkpoints":checkpoint_bson,"latest_result":result_bson,"updated_at_ms":completed_at,
            "phase_weight_comparison":phase_comparison_bson,
            "final_context":final_context_bson,
            "final_context_version":if checkpoint==checkpoint_count {1_i64} else {0_i64},
            "status":if checkpoint==checkpoint_count {"completed"} else {"running"},
            "active_owner_uid":if checkpoint==checkpoint_count {mongodb::bson::Bson::Null} else {mongodb::bson::Bson::String(owner_uid.clone())},
            "worker_lease_expires_at_ms":completed_at+90*1_000
        }},None).await;
        match update {
            Ok(result) if result.matched_count == 1 => {}
            Ok(_) => {
                if cancellation_requested(&state, &filter, &worker_lease_token).await {
                    finish_cancelled(&state, &filter, &worker_lease_token).await;
                } else {
                    tracing::warn!(session_id=%session_id, checkpoint, "autonomous backtest worker lost its lease before checkpoint persistence");
                }
                return;
            }
            Err(error) => {
                tracing::error!(error=%error,session_id=%session_id,checkpoint,"backtest session checkpoint persistence failed");
                return;
            }
        }
    }
    if latest_result.is_null() {
        let _ = state.backtest_sessions.update_one(
            doc! { "session_id": &session_id, "owner_uid": &owner_uid,
                   "worker_lease_token": &worker_lease_token },
            doc!{"$set":{
            "status":"failed","error":"no checkpoint produced a valid provider replay",
            "active_owner_uid":mongodb::bson::Bson::Null,
            "updated_at_ms":chrono::Utc::now().timestamp_millis(),
            "worker_lease_expires_at_ms":0_i64
        }},None).await;
    }
}


fn backtest_worker_headers(state: &AppState, owner_uid: &str) -> HeaderMap {
    let mut headers = HeaderMap::new();
    if let Ok(value) = state.auth_secret.parse() { headers.insert("x-qoin-backtest-worker", value); }
    if let Ok(value) = owner_uid.parse() { headers.insert("x-qoin-backtest-owner", value); }
    headers
}

pub(crate) async fn resume_active_sessions(state: AppState) {
    let now = chrono::Utc::now().timestamp_millis();
    let mut cursor = match state.backtest_sessions.find(doc!{
        "status":{"$in":["queued","running","recovering"]},
        "worker_lease_expires_at_ms":{"$lte":now}
    },None).await {
        Ok(cursor) => cursor,
        Err(error) => { tracing::error!(error=%error,"autonomous backtest session recovery query failed"); return; }
    };
    while let Some(mut document) = match cursor.try_next().await {
        Ok(value) => value,
        Err(error) => { tracing::error!(error=%error,"autonomous backtest session recovery cursor failed"); return; }
    } {
        let session_id=document.get_str("session_id").unwrap_or_default().to_owned();
        let owner_uid=document.get_str("owner_uid").unwrap_or_default().to_owned();
        let provider=document.get_str("provider").unwrap_or_default().to_owned();
        let from_ms=document.get_i64("from_ms").unwrap_or_default();
        let to_ms=document.get_i64("to_ms").unwrap_or_default();
        let completed=document.get_i64("checkpoint_index").unwrap_or_default();
        let duration_ms=document.get_i64("duration_ms").unwrap_or_else(|_| default_session_duration_minutes(crate::learning_window::configured_bounds().1)*60*1_000);
        let checkpoint_count=document.get_i64("checkpoint_count").unwrap_or(CHECKPOINTS);
        let phase_durations_ms=document.get_array("phase_durations_ms").ok()
            .map(|values| values.iter().filter_map(|value| value.as_i64()).collect::<Vec<_>>())
            .filter(|values| values.len() == checkpoint_count as usize && !values.is_empty())
            .unwrap_or_else(|| {
                let base = duration_ms / CHECKPOINTS;
                let mut values = vec![base; CHECKPOINTS as usize];
                if let Some(last) = values.last_mut() { *last = duration_ms - base * (CHECKPOINTS - 1); }
                values
            });
        let started=document.get_i64("started_at_ms").unwrap_or(now);
        let request=match document.remove("request").and_then(|value|mongodb::bson::from_bson::<serde_json::Value>(value).ok()) {
            Some(value)=>value,None=>{tracing::error!(session_id,"persisted backtest session request is invalid");continue;}
        };
        // Recovery validates the persisted universe against the canonical session
        // field before replay. A corrupt or changed symbol list must never silently
        // resume as a different market selection.
        let mut normalized_recovery_request = request.clone();
        let recovered_symbols = match normalize_backtest_symbols(&mut normalized_recovery_request) {
            Ok(symbols) => symbols,
            Err(error) => { tracing::error!(session_id, error, "persisted backtest symbol universe is invalid"); continue; }
        };
        let stored_symbols = document.get_array("selected_instruments").ok()
            .map(|values| values.iter().filter_map(|value| value.as_str().map(str::to_owned)).collect::<Vec<_>>());
        if stored_symbols.as_ref().is_some_and(|stored| stored != &recovered_symbols) {
            tracing::error!(session_id, "persisted backtest symbol universe does not match its request");
            continue;
        }
        let checkpoints=document.remove("checkpoints")
            .and_then(|value|mongodb::bson::from_bson::<Vec<serde_json::Value>>(value).ok())
            .unwrap_or_default();
        let latest_result=document.remove("latest_result")
            .and_then(|value|mongodb::bson::from_bson::<serde_json::Value>(value).ok())
            .unwrap_or(serde_json::Value::Null);
        if session_id.is_empty() || owner_uid.is_empty() || !(3..=24).contains(&checkpoint_count)
            || phase_durations_ms.len() != checkpoint_count as usize
            || phase_durations_ms.iter().any(|duration| *duration <= 0)
            || phase_durations_ms.iter().sum::<i64>() != duration_ms
            || !(0..=checkpoint_count).contains(&completed)
            || !(minimum_session_duration_minutes(crate::learning_window::configured_bounds().0)*60*1_000..=MAX_DURATION_MINUTES*60*1_000).contains(&duration_ms)
            || from_ms<=0 || to_ms<=from_ms || !historical_provider_supported(&provider)
            || recovered_symbols.is_empty() || recovered_symbols.len() > MAX_BACKTEST_INSTRUMENTS {
            tracing::error!(session_id,"persisted backtest session cannot be resumed due to invalid identity or request");
            continue;
        }
        // Checkpoints are committed atomically only after all selected symbols
        // finish. A non-zero cursor therefore denotes a legacy/interrupted
        // partial-symbol record and is reset to a full deterministic replay of
        // that checkpoint rather than risking a skipped instrument.
        let _persisted_symbol_cursor = document.get_i64("symbol_cursor").unwrap_or(0);
        let lease_until=now+90*1_000;
        let worker_lease_token = mongodb::bson::oid::ObjectId::new().to_hex();
        let claim=state.backtest_sessions.update_one(doc!{
            "session_id":&session_id,"owner_uid":&owner_uid,
            "status":{"$in":["queued","running","recovering"]},
            "worker_lease_expires_at_ms":{"$lte":now}
        },doc!{"$set":{
            "status":"recovering","worker_lease_expires_at_ms":lease_until,
            "worker_lease_token": &worker_lease_token,"updated_at_ms":now
        }},None).await;
        match claim {
            Ok(result) if result.modified_count==1 => {
                let worker_state=state.clone();
                let worker_headers=backtest_worker_headers(&state,&owner_uid);
                let task_key = format!("backtest:{session_id}");
                let task_supervisor = state.task_supervisor.clone();
                let _started = task_supervisor.spawn(task_key, move |task_cancellation| async move {
                    run_session(worker_state,worker_headers,owner_uid,session_id,provider,request,from_ms,to_ms,duration_ms,phase_durations_ms,completed,started,checkpoints,latest_result,worker_lease_token,task_cancellation).await;
                });
            }
            Ok(_) => {}
            Err(error) => tracing::error!(error=%error,session_id,"autonomous backtest recovery lease claim failed"),
        }
    }
}

pub(crate) fn spawn_recovery_worker(state: AppState) {
    let task_supervisor = state.task_supervisor.clone();
    let _started = task_supervisor.spawn("backtest-recovery", move |mut cancellation| async move {
        loop {
            if *cancellation.borrow() { break; }
            resume_active_sessions(state.clone()).await;
            tokio::select! {
                _ = cancellation.changed() => break,
                _ = tokio::time::sleep(std::time::Duration::from_secs(30)) => {}
            }
        }
    });
}


/// Validate the provider contract before a checkpoint can become durable success.
/// A successful HTTP response with no usable evaluation windows is not a backtest.
fn validate_checkpoint_result(value: &serde_json::Value) -> Result<(), String> {
    let run_id = value.pointer("/run/run_id").and_then(serde_json::Value::as_str)
        .filter(|id| !id.trim().is_empty());
    let events_processed = value.get("events_processed").and_then(serde_json::Value::as_u64);
    let windows_processed = value.get("windows_processed").and_then(serde_json::Value::as_u64);
    let valid_windows = value.get("valid_windows").and_then(serde_json::Value::as_u64);
    let execution = value.get("execution").and_then(serde_json::Value::as_object);
    let simulated_only = execution.and_then(|item| item.get("mode"))
        .and_then(serde_json::Value::as_str) == Some("simulated_only");
    let orders_submitted = execution.and_then(|item| item.get("orders_submitted"))
        .and_then(serde_json::Value::as_bool);
    let finite_metric = |name: &str| execution.and_then(|item| item.get(name))
        .and_then(serde_json::Value::as_f64).is_some_and(f64::is_finite);
    let learning_snapshot = value.get("adaptive_learning_snapshot").and_then(serde_json::Value::as_object);
    let snapshot_valid = learning_snapshot.is_some_and(|snapshot| {
        let keys = snapshot.get("variable_keys").and_then(serde_json::Value::as_array);
        let matrix = snapshot.get("learned_relationship_weights").and_then(serde_json::Value::as_array);
        let attention = snapshot.get("latest_attention_weights").and_then(serde_json::Value::as_array);
        let counts = snapshot.get("pair_counts").and_then(serde_json::Value::as_array);
        let means = snapshot.get("pair_means_left").and_then(serde_json::Value::as_array);
        let means_right = snapshot.get("pair_means_right").and_then(serde_json::Value::as_array);
        let co_moment = snapshot.get("co_moment").and_then(serde_json::Value::as_array);
        let n = keys.map(Vec::len).unwrap_or(0);
        n > 0 && n <= 128
            && matrix.is_some_and(|rows| rows.len() == n && rows.iter().all(|row| {
                row.as_array().is_some_and(|values| values.len() == n && values.iter().all(|v| {
                    v.as_f64().is_some_and(f64::is_finite)
                }))
            }))
            && attention.is_some_and(|rows| rows.len() == n && rows.iter().all(|row| {
                row.as_array().is_some_and(|values| values.len() == n && values.iter().all(|v| v.as_f64().is_some_and(f64::is_finite)))
            }))
            && counts.is_some_and(|values| values.len() == n*n)
            && means.is_some_and(|values| values.len() == n*n && values.iter().all(|v| v.as_f64().is_some_and(f64::is_finite)))
            && means_right.is_some_and(|values| values.len() == n*n && values.iter().all(|v| v.as_f64().is_some_and(f64::is_finite)))
            && co_moment.is_some_and(|values| values.len() == n*n && values.iter().all(|v| v.as_f64().is_some_and(f64::is_finite)))
            && snapshot.get("snapshot_version").and_then(serde_json::Value::as_u64) == Some(1)
            && snapshot.get("schema_fingerprint").and_then(serde_json::Value::as_str).is_some_and(|v| !v.is_empty())
            && snapshot.get("observations").and_then(serde_json::Value::as_u64).is_some()
    });
    let fills_total = execution.and_then(|item| item.get("fills_total"))
        .and_then(serde_json::Value::as_u64);
    let trade_count = execution.and_then(|item| item.get("trade_count"))
        .and_then(serde_json::Value::as_u64);
    // Backtest results are an evidence boundary, not merely a display payload.
    // Reject any provider response that claims it touched a live session, a real
    // account, or a broker dispatch path, even if its execution mode says paper.
    let forbidden_side_effect = [
        "live_session_mutated",
        "real_account_mutations",
        "broker_dispatch_attempted",
        "live_orders_submitted",
    ].iter().any(|key| value.get(*key).and_then(serde_json::Value::as_bool) == Some(true))
        || execution.is_some_and(|item| {
            ["live_session_mutated", "real_account_mutations", "broker_dispatch_attempted", "orders_submitted"]
                .iter().any(|key| item.get(*key).and_then(serde_json::Value::as_bool) == Some(true))
        });

    if forbidden_side_effect || run_id.is_none() || events_processed.is_none_or(|count| count == 0)
        || windows_processed.is_none_or(|count| count == 0)
        || valid_windows.is_none_or(|count| count == 0)
        || valid_windows.zip(windows_processed).is_some_and(|(valid, total)| valid > total)
        || !simulated_only || orders_submitted != Some(false)
        || fills_total.is_none() || trade_count.is_none() || !snapshot_valid
        || ![
            "net_pnl",
            "final_equity",
            "net_return_pct",
            "max_drawdown_pct",
            "fees_paid",
            "slippage_paid",
        ]
        .iter()
        .all(|metric| finite_metric(metric))
    {
        return Err("provider returned an incomplete or unsafe backtest result; checkpoint was not accepted".to_owned());
    }
    Ok(())
}

#[cfg(test)]
mod checkpoint_result_tests {
    use super::{symbol_checkpoint_id, phase_snapshot_id, provider_venue_matches, default_session_duration_minutes, minimum_session_duration_minutes, enforce_five_minute_window, normalize_backtest_symbols, ensure_multiple_evaluation_periods, evaluation_period_bounds, validate_independent_period_schema, MAX_BACKTEST_INSTRUMENTS};
    use axum::http::StatusCode;
    use serde_json::json;

    #[test]
    fn session_schedule_bounds_follow_configured_learning_window_not_a_fixed_hour() {
        assert_eq!(minimum_session_duration_minutes(5), 15);
        assert_eq!(default_session_duration_minutes(15), 45);
        assert_eq!(minimum_session_duration_minutes(9), 27);
        assert_eq!(default_session_duration_minutes(24), 72);
        assert_eq!(default_session_duration_minutes(720), 720);
    }

    #[test]
    fn historical_provider_rate_limits_and_server_failures_are_retried() {
        assert!(super::historical_provider_status_is_retryable(StatusCode::TOO_MANY_REQUESTS));
        assert!(super::historical_provider_status_is_retryable(StatusCode::INTERNAL_SERVER_ERROR));
        assert!(super::historical_provider_status_is_retryable(StatusCode::REQUEST_TIMEOUT));
        assert!(super::historical_provider_status_is_retryable(StatusCode::from_u16(425).unwrap()));
        assert!(!super::historical_provider_status_is_retryable(StatusCode::NOT_FOUND));
        assert!(!super::historical_provider_status_is_retryable(StatusCode::BAD_REQUEST));
    }

    #[test]
    fn autonomous_backtests_enforce_five_minute_windows() {
        let mut defaulted = json!({"symbol":"EURUSD"});
        assert!(enforce_five_minute_window(&mut defaulted).is_ok());
        assert_eq!(defaulted["window_minutes"], 5);

        let mut explicit_five = json!({"symbol":"EURUSD","window_minutes":5});
        assert!(enforce_five_minute_window(&mut explicit_five).is_ok());

        let mut wrong_window = json!({"symbol":"EURUSD","window_minutes":15});
        assert!(enforce_five_minute_window(&mut wrong_window).is_err());
    }

    #[test]
    fn multi_symbol_universe_is_bounded_normalized_and_unique() {
        let mut request = json!({"symbols":[" aapl ", "BTCUSDT"]});
        let symbols = normalize_backtest_symbols(&mut request).unwrap();
        assert_eq!(symbols, vec!["AAPL", "BTCUSDT"]);
        assert_eq!(request["symbols"], json!(["AAPL", "BTCUSDT"]));

        let mut duplicate = json!({"symbols":["EURUSD", "eurusd"]});
        assert!(normalize_backtest_symbols(&mut duplicate).is_err());
        let mut empty = json!({"symbols":[]});
        assert!(normalize_backtest_symbols(&mut empty).is_err());
        let mut too_many = json!({"symbols":(0..=MAX_BACKTEST_INSTRUMENTS).map(|i| format!("S{i}")).collect::<Vec<_>>()});
        assert!(normalize_backtest_symbols(&mut too_many).is_err());
        let mut ambiguous = json!({"symbol":"EURUSD","symbols":["GBPUSD"]});
        assert!(normalize_backtest_symbols(&mut ambiguous).is_err());
    }

    #[test]
    fn multi_symbol_learning_comparisons_keep_each_instrument_history_separate() {
        let snapshot = |fingerprint: &str| json!({
            "schema_fingerprint":fingerprint,
            "variable_keys":["flow"],
            "observations":4,
            "pair_counts":[4],
            "learned_relationship_weights":[[0.2]],
            "latest_attention_weights":[[0.3]],
            "edge_lifecycle":null
        });
        let checkpoints = vec![json!({
            "status":"evaluated",
            "instrument_snapshots":[
                {"symbol":"EURUSD","snapshot":snapshot("fx-schema")},
                {"symbol":"BTCUSDT","snapshot":snapshot("crypto-schema")}
            ]
        })];
        let current = vec![
            json!({"symbol":"EURUSD","snapshot":snapshot("fx-schema")}),
            json!({"symbol":"BTCUSDT","snapshot":snapshot("crypto-schema")})
        ];
        let comparisons = super::compare_instrument_phase_weight_snapshots(&checkpoints, &current);
        assert_eq!(comparisons["EURUSD"]["phase_count"], 2);
        assert_eq!(comparisons["BTCUSDT"]["phase_count"], 2);
        assert_eq!(comparisons["EURUSD"]["comparisons"][0]["same_schema"], true);
        assert_eq!(comparisons["BTCUSDT"]["comparisons"][0]["same_schema"], true);
        assert_eq!(comparisons.as_object().unwrap().len(), 2);
    }

    #[test]
    fn compact_instrument_archive_retains_trade_list_and_recent_decisions() {
        let fills = (0..501).map(|index| json!({"fill_id":index,"ts_ms":index})).collect::<Vec<_>>();
        let decisions = (0..120).map(|index| json!({"decision_event_id":index})).collect::<Vec<_>>();
        let input = json!({
            "symbol":"EURUSD",
            "run":{"run_id":"fixture-run"},
            "decisions":decisions,
            "execution":{"fills":fills,"fills_total":501,"trade_count":250}
        });
        let compact = super::compact_instrument_result(&input);
        assert_eq!(compact["execution"]["fills"].as_array().unwrap().len(), 500);
        assert_eq!(compact["decisions"].as_array().unwrap().len(), 100);
        assert_eq!(compact["symbol"], "EURUSD");
        assert_eq!(compact["run"]["run_id"], "fixture-run");
        assert_eq!(compact["execution"]["trade_count"], 250);
    }

    #[test]
    fn compact_multi_symbol_results_retain_bounded_trade_lists_per_instrument() {
        let fills = (0..501).map(|index| json!({"fill_id":index})).collect::<Vec<_>>();
        let input = json!({
            "instrument_results":[
                {"symbol":"EURUSD","result":{"execution":{"fills":fills}}},
                {"symbol":"BTCUSDT","result":{"execution":{"fills":fills}}}
            ]
        });
        let compact = super::compact_result(&input);
        assert_eq!(compact["instrument_results"][0]["result"]["execution"]["fills"].as_array().unwrap().len(), 500);
        assert_eq!(compact["instrument_results"][1]["result"]["execution"]["fills"].as_array().unwrap().len(), 500);
    }

    #[test]
    fn symbol_checkpoint_identity_is_unique_per_owner_session_phase_and_instrument() {
        let first = symbol_checkpoint_id("owner", "session", 1, "EURUSD");
        assert_eq!(first, symbol_checkpoint_id("owner", "session", 1, "EURUSD"));
        assert_ne!(first, symbol_checkpoint_id("owner-2", "session", 1, "EURUSD"));
        assert_ne!(first, symbol_checkpoint_id("owner", "session-2", 1, "EURUSD"));
        assert_ne!(first, symbol_checkpoint_id("owner", "session", 2, "EURUSD"));
        assert_ne!(first, symbol_checkpoint_id("owner", "session", 1, "BTCUSDT"));
    }

    #[test]
    fn phase_snapshot_identity_is_unique_per_symbol_phase_and_run() {
        let first = phase_snapshot_id("owner", "session", 1, "EURUSD", "run-a");
        assert_eq!(first, phase_snapshot_id("owner", "session", 1, "EURUSD", "run-a"));
        assert_ne!(first, phase_snapshot_id("owner", "session", 1, "BTCUSDT", "run-a"));
        assert_ne!(first, phase_snapshot_id("owner", "session", 2, "EURUSD", "run-a"));
        assert_ne!(first, phase_snapshot_id("owner", "session", 1, "EURUSD", "run-b"));
    }

    #[test]
    fn discovery_venue_match_is_provider_scoped() {
        assert!(provider_venue_matches("binance_usdm", "BINANCE_USDM:PERPETUAL"));
        assert!(provider_venue_matches("alpaca", "alpaca"));
        assert!(!provider_venue_matches("alpaca", "binance_spot:spot"));
        assert!(!provider_venue_matches("", "alpaca"));
    }

    #[test]
    fn multi_symbol_normalization_is_bounded_unique_and_deterministic() {
        let mut request = json!({"symbols":["eurusd","BTCUSDT"]});
        assert_eq!(normalize_backtest_symbols(&mut request).unwrap(), vec!["EURUSD","BTCUSDT"]);
        let mut too_many = json!({"symbols":(0..51).map(|n| format!("S{n}")).collect::<Vec<_>>()});
        assert!(normalize_backtest_symbols(&mut too_many).is_err());
        let mut duplicate = json!({"symbols":["EURUSD","eurusd"]});
        assert!(normalize_backtest_symbols(&mut duplicate).is_err());
    }

    #[test]
    fn explicit_catalogue_discovery_is_not_mixed_with_user_symbols() {
        let mut request = json!({"discover_symbols":true,"symbols":["EURUSD"]});
        assert!(normalize_backtest_symbols(&mut request).is_err());
    }

    #[test]
    fn legacy_single_symbol_requests_remain_compatible() {
        let mut request = json!({"instrument":"eurusd"});
        assert_eq!(normalize_backtest_symbols(&mut request).unwrap(), vec!["EURUSD"]);
        assert_eq!(request["symbol"], "EURUSD");
        assert!(request.get("instrument").is_none());
    }

    use super::{build_final_session_context, compare_phase_weight_snapshots, historical_provider_supported, phase_elapsed_ms, validate_checkpoint_result, validate_replayed_checkpoint_continuity};


    fn valid_result() -> serde_json::Value {
        json!({
            "run":{"run_id":"replay-1"},
            "events_processed":100,
            "windows_processed":10,
            "valid_windows":8,
            "adaptive_learning_snapshot":{
                "snapshot_version":1,
                "schema_fingerprint":"fixture-schema",
                "variable_keys":["flow"],
                "observations":8,
                "pair_counts":[8],
                "pair_means_left":[0.2],
                "pair_means_right":[0.2],
                "co_moment":[1.0],
                "learned_relationship_weights":[[1.0]],
                "latest_attention_weights":[[1.0]],
                "edge_lifecycle":null
            },
            "execution":{
                "mode":"simulated_only",
                "orders_submitted":false,
                "fills_total":3,
                "trade_count":2,
                "fees_paid":0.25,
                "slippage_paid":0.1,
                "net_pnl":12.5,
                "final_equity":1012.5,
                "net_return_pct":1.25,
                "max_drawdown_pct":0.5
            }
        })
    }

    #[test]
    fn backtest_rejects_any_live_or_real_account_side_effect_evidence() {
        for (path, key) in [
            ("root", "live_session_mutated"),
            ("root", "real_account_mutations"),
            ("root", "broker_dispatch_attempted"),
            ("root", "live_orders_submitted"),
            ("execution", "orders_submitted"),
            ("execution", "broker_dispatch_attempted"),
            ("execution", "real_account_mutations"),
        ] {
            let mut result = valid_result();
            if path == "root" { result[key] = json!(true); } else { result[path][key] = json!(true); }
            assert!(validate_checkpoint_result(&result).is_err(), "accepted forbidden evidence: {path}.{key}");
        }
    }

    #[test]
    fn resumed_full_prefix_replay_preserves_same_schema_evidence() {
        let previous = valid_result()["adaptive_learning_snapshot"].clone();
        let mut current = previous.clone();
        current["observations"] = json!(12);
        current["pair_counts"] = json!([12]);
        assert_eq!(validate_replayed_checkpoint_continuity(&previous, &current), Ok(true));
        current["observations"] = json!(7);
        assert!(validate_replayed_checkpoint_continuity(&previous, &current).is_err());
    }

    #[test]
    fn resumed_full_prefix_replay_preserves_edge_identity_and_gap_discount() {
        let previous = json!({
            "schema_fingerprint":"fixture-schema",
            "variable_keys":["flow"],
            "observations":8,
            "pair_counts":[8],
            "edge_lifecycle":{
                "edge_id":"edge-1","generation":1,"last_event_time_ms":300000,
                "scales":[{"name":"short","observations":4,"gap_confidence_multiplier":0.5}]
            }
        });
        let mut current = previous.clone();
        current["observations"] = json!(12);
        current["pair_counts"] = json!([12]);
        current["edge_lifecycle"]["last_event_time_ms"] = json!(900000);
        current["edge_lifecycle"]["scales"][0]["observations"] = json!(6);
        assert_eq!(validate_replayed_checkpoint_continuity(&previous, &current), Ok(true));
        current["edge_lifecycle"]["scales"][0]["gap_confidence_multiplier"] = json!(1.0);
        assert!(validate_replayed_checkpoint_continuity(&previous, &current).is_err());
    }

    #[test]
    fn resumed_full_prefix_replay_allows_a_new_generation_after_terminal_edge() {
        let previous = json!({
            "schema_fingerprint":"fixture-schema","variable_keys":["flow"],
            "observations":8,"pair_counts":[8],
            "edge_lifecycle":{
                "edge_id":"edge-1","generation":1,"last_event_time_ms":300000,
                "lifecycle_status":"EXPIRED",
                "scales":[{"name":"short","observations":4,"gap_confidence_multiplier":0.5}]
            }
        });
        let mut current = previous.clone();
        current["observations"] = json!(12);
        current["pair_counts"] = json!([12]);
        current["edge_lifecycle"]["edge_id"] = json!("edge-2");
        current["edge_lifecycle"]["generation"] = json!(2);
        current["edge_lifecycle"]["last_event_time_ms"] = json!(900000);
        current["edge_lifecycle"]["lifecycle_status"] = json!("DETECTED");
        current["edge_lifecycle"]["supersedes_edge_id"] = serde_json::Value::Null;
        assert_eq!(validate_replayed_checkpoint_continuity(&previous, &current), Ok(true));
    }

    #[test]
    fn resumed_full_prefix_replay_rejects_discarded_edge_state() {
        let mut previous = valid_result()["adaptive_learning_snapshot"].clone();
        previous["edge_lifecycle"] = json!({
            "edge_id":"edge-1","generation":1,"last_event_time_ms":300000,
            "scales":[{"name":"short","observations":4,"gap_confidence_multiplier":1.0}]
        });
        let mut current = previous.clone();
        current["observations"] = json!(12);
        current["pair_counts"] = json!([12]);
        current["edge_lifecycle"] = serde_json::Value::Null;
        assert!(validate_replayed_checkpoint_continuity(&previous, &current).is_err());
    }

    #[test]
    fn independent_periods_allow_fresh_learning_but_reject_schema_drift_as_carryover() {
        let previous = json!({"schema_fingerprint":"schema-a","variable_keys":["flow"],"observations":500});
        let fresh = json!({"schema_fingerprint":"schema-a","variable_keys":["flow"],"observations":2});
        assert_eq!(validate_independent_period_schema(&previous,&fresh),Ok(true));
        let changed = json!({"schema_fingerprint":"schema-b","variable_keys":["flow"],"observations":1});
        assert_eq!(validate_independent_period_schema(&previous,&changed),Ok(false));
    }

    #[test]
    fn changed_schema_fingerprint_is_an_explicit_backtest_cold_start() {
        let previous = valid_result()["adaptive_learning_snapshot"].clone();
        let mut current = previous.clone();
        current["schema_fingerprint"] = json!("new-schema");
        current["observations"] = json!(1);
        current["pair_counts"] = json!([1]);
        assert_eq!(validate_replayed_checkpoint_continuity(&previous, &current), Ok(false));
    }

    #[test]
    fn historical_provider_allowlist_excludes_terminal_and_execution_adapters() {
        assert!(historical_provider_supported("binance_usdm"));
        assert!(historical_provider_supported("binance_spot"));
        assert!(historical_provider_supported("binance_coinm"));
        assert!(historical_provider_supported("exness"));
        assert!(historical_provider_supported("alpaca"));
        assert!(!historical_provider_supported("ctrader"));
        assert!(!historical_provider_supported("ig"));
        assert!(!historical_provider_supported("oanda"));
    }

    #[test]
    fn evaluation_periods_are_three_or_more_disjoint_and_cover_the_range_exactly() {
        let periods = (0..3).map(|index| evaluation_period_bounds(1_000, 10_000, index, 3).unwrap()).collect::<Vec<_>>();
        assert_eq!(periods[0].0, 1_000);
        assert_eq!(periods[0].1, periods[1].0);
        assert_eq!(periods[1].1, periods[2].0);
        assert_eq!(periods[2].1, 10_000);
        // Provider to_ms is inclusive, so adjacent calls stop one millisecond
        // before the next period's inclusive from_ms boundary.
        assert!(periods[0].1 - 1 < periods[1].0);
        assert!(periods[1].1 - 1 < periods[2].0);
        assert!(evaluation_period_bounds(1_000, 10_000, 0, 2).is_none());
        assert_eq!(ensure_multiple_evaluation_periods(&[60_000]), vec![20_000; 3]);
        assert_eq!(ensure_multiple_evaluation_periods(&[30_000, 30_000]), vec![20_000; 3]);
        assert_eq!(ensure_multiple_evaluation_periods(&[10_000, 20_000, 30_000, 40_000]), vec![33_334, 33_333, 33_333]);
    }

    #[test]
    fn accepts_complete_simulated_result() {
        assert!(validate_checkpoint_result(&valid_result()).is_ok());
    }

    #[test]
    fn rejects_real_executor_and_missing_execution_costs() {
        let mut real_executor = valid_result();
        real_executor["execution"]["mode"] = json!("live");
        assert!(validate_checkpoint_result(&real_executor).is_err());

        let mut real_order = valid_result();
        real_order["execution"]["orders_submitted"] = json!(true);
        assert!(validate_checkpoint_result(&real_order).is_err());

        let mut missing_fees = valid_result();
        missing_fees["execution"]["fees_paid"] = serde_json::Value::Null;
        assert!(validate_checkpoint_result(&missing_fees).is_err());

        let mut missing_slippage = valid_result();
        missing_slippage["execution"]["slippage_paid"] = serde_json::Value::Null;
        assert!(validate_checkpoint_result(&missing_slippage).is_err());
    }

    #[test]
    fn final_context_binds_every_phase_and_keeps_live_promotion_blocked() {
        let snapshot = phase_snapshot("same", serde_json::json!([[1.0,0.2],[0.2,1.0]]));
        let checkpoints = vec![
            json!({"index":1,"status":"evaluated","run_id":"phase-1","historical_to_ms":1000,"learning_snapshot":snapshot}),
            json!({"index":2,"status":"evaluated","run_id":"phase-2","historical_to_ms":2000,"learning_snapshot":snapshot})
        ];
        let result = valid_result();
        let comparison = compare_phase_weight_snapshots(&checkpoints, None);
        let context = build_final_session_context("session-test", &checkpoints, &result, &comparison);
        assert_eq!(context["phase_count"], 2);
        assert_eq!(context["all_phases_evaluated"], true);
        assert_eq!(context["phases"][0]["phase_weight_record"], "session-test:1");
        assert_eq!(context["phases"][1]["phase_weight_record"], "session-test:2");
        assert_eq!(context["promotion"]["live_trading_authorized"], false);
        assert_eq!(context["promotion"]["real_orders_submitted"], false);
    }

    #[test]
    fn final_context_does_not_mark_incomplete_phases_as_evaluated() {
        let checkpoints = vec![
            json!({"index":1,"status":"evaluated","learning_snapshot":phase_snapshot("same", json!([[1.0]]))}),
            json!({"index":2,"status":"failed"})
        ];
        let context = build_final_session_context("session-test", &checkpoints, &valid_result(), &json!({}));
        assert_eq!(context["all_phases_evaluated"], false);
    }


    fn phase_snapshot(fingerprint: &str, weights: serde_json::Value) -> serde_json::Value {
        serde_json::json!({
            "schema_fingerprint":fingerprint,
            "learned_relationship_weights":weights,
            "latest_attention_weights":weights,
            "pair_counts":[10,10,10,10]
        })
    }

    #[test]
    fn phase_comparison_keeps_snapshots_independent_and_detects_stability() {
        let checkpoints = vec![serde_json::json!({
            "status":"evaluated",
            "learning_snapshot":phase_snapshot("same", serde_json::json!([[1.0,0.2],[0.2,1.0]]))
        })];
        let current = phase_snapshot("same", serde_json::json!([[1.0,0.25],[0.25,1.0]]));
        let comparison = compare_phase_weight_snapshots(&checkpoints, Some(&current));
        assert_eq!(comparison["phase_count"], 2);
        assert_eq!(comparison["weights_stable"], true);
        assert_eq!(checkpoints[0]["learning_snapshot"]["learned_relationship_weights"][0][1], 0.2);
        assert_eq!(current["learned_relationship_weights"][0][1], 0.25);
        assert_eq!(comparison["live_promotion"], "blocked_until_independent_out_of_sample_validation");
    }

    #[test]
    fn phase_comparison_rejects_schema_changes_and_unstable_weights() {
        let checkpoints = vec![serde_json::json!({
            "status":"evaluated",
            "learning_snapshot":phase_snapshot("schema-a", serde_json::json!([[1.0,0.0],[0.0,1.0]]))
        })];
        let current = phase_snapshot("schema-b", serde_json::json!([[1.0,0.9],[0.9,1.0]]));
        let comparison = compare_phase_weight_snapshots(&checkpoints, Some(&current));
        assert_eq!(comparison["weights_stable"], false);
    }

    #[test]
    fn rejects_result_without_valid_evaluation_windows() {
        let mut result = valid_result();
        result["valid_windows"] = json!(0);
        assert!(validate_checkpoint_result(&result).is_err());
    }

    #[test]
    fn rejects_more_valid_windows_than_total_windows() {
        let mut result = valid_result();
        result["valid_windows"] = json!(11);
        assert!(validate_checkpoint_result(&result).is_err());
    }

    #[test]
    fn rejects_live_order_or_incomplete_metrics() {
        let mut result = valid_result();
        result["execution"]["orders_submitted"] = json!(true);
        assert!(validate_checkpoint_result(&result).is_err());

        let mut result = valid_result();
        result["execution"].as_object_mut().unwrap().remove("final_equity");
        assert!(validate_checkpoint_result(&result).is_err());
    }

    fn stored_checkpoint(status: &str) -> mongodb::bson::Document {
        let mut result = valid_result();
        result["symbol"] = json!("EURUSD");
        mongodb::bson::doc! {
            "_id":"owner:session:0:EURUSD",
            "owner_uid":"owner",
            "session_id":"session",
            "checkpoint_index":0_i64,
            "symbol":"EURUSD",
            "provider":"exness",
            "lease_token":"lease-1",
            "status":status,
            "reason":"provider rejected historical symbol",
            "provider_run_id":"replay-1",
            "result":mongodb::bson::to_bson(&result).unwrap()
        }
    }

    #[test]
    fn symbol_recovery_accepts_only_identity_matched_terminal_records() {
        let evaluated = stored_checkpoint("evaluated");
        let decoded = super::decode_stored_symbol_checkpoint(
            &evaluated,"owner","session",0,"EURUSD","exness"
        ).unwrap();
        assert!(matches!(decoded,super::StoredSymbolCheckpoint::Evaluated(_)));

        let failed = stored_checkpoint("failed");
        assert_eq!(
            super::decode_stored_symbol_checkpoint(&failed,"owner","session",0,"EURUSD","exness"),
            Ok(super::StoredSymbolCheckpoint::Failed("provider rejected historical symbol".into()))
        );
    }

    #[test]
    fn symbol_recovery_rejects_unknown_status_and_mismatched_fencing_identity() {
        let pending = stored_checkpoint("pending");
        assert!(super::decode_stored_symbol_checkpoint(
            &pending,"owner","session",0,"EURUSD","exness"
        ).is_err());

        let mut stale_lease = stored_checkpoint("evaluated");
        stale_lease.remove("lease_token");
        assert!(super::decode_stored_symbol_checkpoint(
            &stale_lease,"owner","session",0,"EURUSD","exness"
        ).is_err());

        let mut wrong_provider = stored_checkpoint("failed");
        wrong_provider.insert("provider","alpaca");
        assert!(super::decode_stored_symbol_checkpoint(
            &wrong_provider,"owner","session",0,"EURUSD","exness"
        ).is_err());

        let mut wrong_run = stored_checkpoint("evaluated");
        wrong_run.insert("provider_run_id","different-run");
        assert!(super::decode_stored_symbol_checkpoint(
            &wrong_run,"owner","session",0,"EURUSD","exness"
        ).is_err());
    }

    #[test]
    fn symbol_result_is_reusable_only_after_lease_fenced_session_commit_marker() {
        let committed = mongodb::bson::doc! {
            "symbol_checkpoint_commits":[
                {"checkpoint_id":"owner:session:0:EURUSD","lease_token":"lease-1"}
            ]
        };
        assert!(super::symbol_checkpoint_commit_is_recorded(
            &committed,"owner:session:0:EURUSD","lease-1"
        ));
        assert!(!super::symbol_checkpoint_commit_is_recorded(
            &committed,"owner:session:0:EURUSD","stale-lease"
        ));
        assert!(!super::symbol_checkpoint_commit_is_recorded(
            &committed,"owner:session:1:EURUSD","lease-1"
        ));
        assert!(!super::symbol_checkpoint_commit_is_recorded(
            &mongodb::bson::Document::new(),"owner:session:0:EURUSD","lease-1"
        ));
    }
}
