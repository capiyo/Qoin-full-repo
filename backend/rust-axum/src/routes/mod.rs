#![allow(unused_imports)]
use super::*;
use crate::handlers::*;

/// Legacy historical backfill is opt-in only. Missing, empty, or unrecognized
/// values must never start a worker.
fn explicitly_enabled(value: Option<&str>) -> bool {
    value
        .map(|value| {
            matches!(
                value.trim().to_ascii_lowercase().as_str(),
                "1" | "true" | "yes" | "on"
            )
        })
        .unwrap_or(false)
}

fn log_legacy_backfill_startup_policy() {
    for variable in [
        "QOIN_BINANCE_HISTORICAL_BACKFILL_ENABLED",
        "QOIN_MT5_HISTORICAL_BACKFILL_ENABLED",
    ] {
        let enabled = explicitly_enabled(env::var(variable).ok().as_deref());
        if enabled {
            tracing::warn!(
                variable,
                "legacy historical backfill explicitly enabled; this worker can write historical market data to MongoDB"
            );
        } else {
            tracing::info!(
                variable,
                "legacy historical backfill refused; worker remains disabled unless explicitly opted in"
            );
        }
    }
}

/// Continuously backfill completed UTC days into the historical-only event log.
/// The existing Rust replay endpoint consumes these exact normalized events;
/// historical rows never enter the live rolling state or trigger live orders.
fn spawn_binance_historical_backfill_worker(internal_addr: String) {
    let enabled = explicitly_enabled(
        env::var("QOIN_BINANCE_HISTORICAL_BACKFILL_ENABLED")
            .ok()
            .as_deref(),
    );
    if !enabled {
        tracing::info!("automatic Binance historical backfill disabled by configuration");
        return;
    }
    let token = env::var("QOIN_LEDGER_MAINTENANCE_TOKEN").unwrap_or_default();
    if token.trim().is_empty() {
        tracing::warn!("automatic historical backfill not started: QOIN_LEDGER_MAINTENANCE_TOKEN is not configured");
        return;
    }
    let symbols = env::var("QOIN_BINANCE_BACKFILL_SYMBOLS")
        .unwrap_or_else(|_| "BTCUSDT,ETHUSDT,SOLUSDT".into())
        .split(',')
        .map(str::trim)
        .filter(|symbol| !symbol.is_empty())
        .map(str::to_ascii_uppercase)
        .collect::<Vec<_>>();
    if symbols.is_empty() {
        tracing::warn!("automatic historical backfill not started: no symbols configured");
        return;
    }
    if symbols.iter().any(|symbol| symbol.len() > 32
        || !symbol.bytes().all(|byte| byte.is_ascii_alphanumeric())) {
        tracing::error!("automatic historical backfill not started: invalid symbol configuration");
        return;
    }
    let days = env::var("QOIN_BINANCE_BACKFILL_DAYS")
        .ok().and_then(|value| value.parse::<i64>().ok()).unwrap_or(1).clamp(1, 7);

    tokio::spawn(async move {
        let client = match reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .user_agent("QoinHistoricalMarketDataWorker/1.0")
            .build() {
            Ok(client) => client,
            Err(error) => {
                tracing::error!(error=%error, "historical market-data worker HTTP client initialization failed");
                return;
            }
        };
        let endpoint = format!("http://{internal_addr}/internal/market-data/backfill/binance-usdm");
        loop {
            let today_start_ms = chrono::Utc::now().date_naive()
                .and_hms_opt(0, 0, 0)
                .expect("midnight is a valid time")
                .and_utc()
                .timestamp_millis();
            // Process oldest configured day first. Stable day-scoped job IDs make
            // every retry idempotent and let the existing lease/cursor resume work.
            for day_offset in (1..=days).rev() {
                let from_ts_ms = today_start_ms.saturating_sub(day_offset * 86_400_000);
                let to_ts_ms = from_ts_ms.saturating_add(86_400_000).saturating_sub(1);
                for symbol in &symbols {
                    let job_id = format!("auto-binance-{}-{}", symbol, from_ts_ms / 86_400_000);
                    let mut completed = false;
                    for attempt in 0..100 {
                        let response = client.post(&endpoint)
                            .header("x-qoin-ledger-maintenance-token", &token)
                            .json(&serde_json::json!({
                                "job_id": job_id,
                                "symbol": symbol,
                                "from_ts_ms": from_ts_ms,
                                "to_ts_ms": to_ts_ms,
                                "page_limit": 1000,
                                "max_pages": 10
                            }))
                            .send().await;
                        match response {
                            Ok(response) => {
                                let status = response.status();
                                let payload = match response.json::<serde_json::Value>().await {
                                    Ok(payload) => payload,
                                    Err(error) => {
                                        tracing::warn!(symbol=%symbol,job_id=%job_id,error=%error,
                                            "historical backfill returned unreadable progress");
                                        break;
                                    }
                                };
                                let job_status = payload.get("job")
                                    .and_then(|job| job.get("status"))
                                    .and_then(serde_json::Value::as_str)
                                    .unwrap_or_default();
                                if status.is_success() && job_status == "complete" {
                                    tracing::info!(symbol=%symbol,job_id=%job_id,
                                        events_inserted=payload["job"]["events_inserted"].as_i64().unwrap_or(0),
                                        "historical market-data day is complete and replayable");
                                    completed = true;
                                    break;
                                }
                                if status == StatusCode::PAYLOAD_TOO_LARGE || job_status == "limit_reached" {
                                    tracing::error!(symbol=%symbol,job_id=%job_id,
                                        "historical backfill reached its hard safety limit; narrow the dataset window");
                                    break;
                                }
                                if status == StatusCode::CONFLICT || (status.is_success() && job_status == "paused") {
                                    if attempt < 99 {
                                        tokio::time::sleep(Duration::from_secs(3)).await;
                                        continue;
                                    }
                                }
                                if status.is_server_error() && attempt < 4 {
                                    tracing::warn!(symbol=%symbol,job_id=%job_id,status=%status,
                                        "historical backfill temporarily unavailable; retrying");
                                    tokio::time::sleep(Duration::from_secs(10)).await;
                                    continue;
                                }
                                tracing::warn!(symbol=%symbol,job_id=%job_id,status=%status,
                                    response=?payload,"historical backfill did not complete");
                                break;
                            }
                            Err(error) => {
                                tracing::warn!(symbol=%symbol,job_id=%job_id,error=%error,
                                    "historical backfill request failed");
                                if attempt < 4 {
                                    tokio::time::sleep(Duration::from_secs(10)).await;
                                    continue;
                                }
                                break;
                            }
                        }
                    }
                    if !completed {
                        tracing::warn!(symbol=%symbol,job_id=%job_id,
                            "historical backfill remains resumable and will be retried on the next worker cycle");
                    }
                    tokio::time::sleep(Duration::from_millis(250)).await;
                }
            }
            tokio::time::sleep(Duration::from_secs(3600)).await;
        }
    });
}

/// Result counters for one completed MT5 historical range, including any
/// recursively split sub-ranges required by the bridge's 5,000-row ceiling.
#[derive(Default)]
struct Mt5BackfillStats {
    provider_ticks: u64,
    events_inserted: u64,
    duplicate_events: u64,
    invalid_events: u64,
    range_splits: u64,
}

async fn import_mt5_backfill_range(
    client: &reqwest::Client,
    endpoint: &str,
    token: &str,
    broker_id: &str,
    account_id: &str,
    symbol: &str,
    from_ts_ms: i64,
    to_ts_ms: i64,
    tick_limit: usize,
    depth: u8,
) -> Result<Mt5BackfillStats, String> {
    let response = client.post(endpoint)
        .header("x-qoin-ledger-maintenance-token", token)
        .json(&serde_json::json!({
            "broker_id": broker_id,
            "account_id": account_id,
            "symbol": symbol,
            "from_ts_ms": from_ts_ms,
            "to_ts_ms": to_ts_ms,
            "limit": tick_limit
        }))
        .send().await.map_err(|error| error.to_string())?;
    let status = response.status();
    let body = response.text().await.map_err(|error| error.to_string())?;
    if !status.is_success() {
        let detail = serde_json::from_str::<serde_json::Value>(&body)
            .ok().and_then(|value| value.get("detail").and_then(serde_json::Value::as_str).map(str::to_owned))
            .unwrap_or_else(|| body.clone());
        let can_split = detail.to_ascii_lowercase().contains("split the time range")
            || detail.to_ascii_lowercase().contains("exceeds the requested row limit");
        if can_split && depth < 24 && to_ts_ms.saturating_sub(from_ts_ms) > 1 {
            let midpoint = from_ts_ms + (to_ts_ms - from_ts_ms) / 2;
            let mut left = Box::pin(import_mt5_backfill_range(
                client, endpoint, token, broker_id, account_id, symbol,
                from_ts_ms, midpoint, tick_limit, depth + 1,
            )).await?;
            let right = Box::pin(import_mt5_backfill_range(
                client, endpoint, token, broker_id, account_id, symbol,
                midpoint + 1, to_ts_ms, tick_limit, depth + 1,
            )).await?;
            left.provider_ticks += right.provider_ticks;
            left.events_inserted += right.events_inserted;
            left.duplicate_events += right.duplicate_events;
            left.invalid_events += right.invalid_events;
            left.range_splits += right.range_splits + 1;
            return Ok(left);
        }
        return Err(format!("HTTP {status}: {detail}"));
    }
    let payload = serde_json::from_str::<serde_json::Value>(&body)
        .map_err(|error| format!("invalid MT5 backfill JSON: {error}"))?;
    Ok(Mt5BackfillStats {
        provider_ticks: payload.get("provider_ticks").and_then(serde_json::Value::as_u64).unwrap_or(0),
        events_inserted: payload.get("events_inserted").and_then(serde_json::Value::as_u64).unwrap_or(0),
        duplicate_events: payload.get("duplicate_events").and_then(serde_json::Value::as_u64).unwrap_or(0),
        invalid_events: payload.get("invalid_ticks_or_events").and_then(serde_json::Value::as_u64).unwrap_or(0),
        range_splits: 0,
    })
}

/// Import completed UTC days from the four MT5 bridge providers into the
/// historical-only event collection. Targets are explicit because broker
/// symbols and account allowlists are account-specific. Format:
/// broker:account_id:symbol;broker:account_id:symbol
/// Overfull ranges are recursively bisected by millisecond so the bridge's
/// bounded tick response can be imported without silently truncating history.
fn spawn_mt5_historical_backfill_worker(internal_addr: String) {
    let enabled = explicitly_enabled(
        env::var("QOIN_MT5_HISTORICAL_BACKFILL_ENABLED")
            .ok()
            .as_deref(),
    );
    if !enabled {
        tracing::info!("automatic MT5 historical backfill disabled by configuration");
        return;
    }
    let token = env::var("QOIN_LEDGER_MAINTENANCE_TOKEN").unwrap_or_default();
    if token.trim().is_empty() {
        tracing::warn!("automatic MT5 historical backfill not started: maintenance token is missing");
        return;
    }
    let raw_targets = env::var("QOIN_MT5_BACKFILL_TARGETS").unwrap_or_default();
    let mut targets = Vec::<(String, String, String)>::new();
    for raw in raw_targets.split(';').map(str::trim).filter(|value| !value.is_empty()) {
        let fields = raw.split(':').map(str::trim).collect::<Vec<_>>();
        if fields.len() != 3
            || !matches!(fields[0].to_ascii_lowercase().as_str(), "fxpesa" | "hfm" | "xm" | "fxtm")
            || fields[1].is_empty() || fields[1].len() > 64
            || fields[2].is_empty() || fields[2].len() > 32
            || !fields[2].bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
        {
            tracing::error!(target=%raw, "invalid MT5 backfill target; expected broker:account_id:symbol");
            return;
        }
        targets.push((fields[0].to_ascii_lowercase(), fields[1].to_owned(), fields[2].to_owned()));
    }
    if targets.is_empty() {
        tracing::warn!("automatic MT5 historical backfill not started: QOIN_MT5_BACKFILL_TARGETS is empty");
        return;
    }
    let days = env::var("QOIN_MT5_BACKFILL_DAYS").ok()
        .and_then(|value| value.parse::<i64>().ok()).unwrap_or(1).clamp(1, 7);
    let tick_limit = env::var("QOIN_MT5_BACKFILL_TICK_LIMIT").ok()
        .and_then(|value| value.parse::<usize>().ok()).unwrap_or(5000).clamp(1, 5000);
    let max_gap_ms = env::var("QOIN_MT5_BACKFILL_MAX_GAP_MS").ok()
        .and_then(|value| value.parse::<i64>().ok()).unwrap_or(60_000).clamp(1, 86_400_000);

    tokio::spawn(async move {
        let client = match reqwest::Client::builder()
            .timeout(Duration::from_secs(45))
            .user_agent("QoinHistoricalMarketDataWorker/1.0")
            .build() {
            Ok(client) => client,
            Err(error) => {
                tracing::error!(error=%error, "MT5 historical worker HTTP client initialization failed");
                return;
            }
        };
        let backfill_endpoint = format!("http://{internal_addr}/internal/market-data/backfill/mt5-ticks");
        let manifest_endpoint = format!("http://{internal_addr}/internal/datasets");
        loop {
            let today_start_ms = chrono::Utc::now().date_naive()
                .and_hms_opt(0, 0, 0).expect("midnight is valid")
                .and_utc().timestamp_millis();
            for day_offset in (1..=days).rev() {
                let from_ts_ms = today_start_ms.saturating_sub(day_offset * 86_400_000);
                let to_ts_ms = from_ts_ms.saturating_add(86_400_000).saturating_sub(1);
                for (broker_id, account_id, provider_symbol) in &targets {
                    let engine_symbol = format!("{}_{}", provider_symbol.to_ascii_uppercase(), broker_id.to_ascii_uppercase());
                    let stats = match import_mt5_backfill_range(
                        &client, &backfill_endpoint, &token, broker_id, account_id,
                        provider_symbol, from_ts_ms, to_ts_ms, tick_limit, 0,
                    ).await {
                        Ok(value) => value,
                        Err(error) => {
                            tracing::warn!(broker_id=%broker_id,symbol=%provider_symbol,error=%error,
                                "MT5 historical day import incomplete; no dataset manifest will be created");
                            continue;
                        }
                    };
                    if stats.invalid_events > 0 {
                        tracing::warn!(broker_id=%broker_id,symbol=%provider_symbol,
                            invalid_events=stats.invalid_events,
                            "MT5 provider returned invalid rows; data imported so far remains historical-only but no quality manifest will be created");
                        continue;
                    }
                    let manifest = client.post(&manifest_endpoint)
                        .header("x-qoin-ledger-maintenance-token", &token)
                        .json(&serde_json::json!({
                            "symbol": engine_symbol,
                            "venue": broker_id,
                            "from_ts_ms": from_ts_ms,
                            "to_ts_ms": to_ts_ms,
                            "max_gap_ms": max_gap_ms
                        }))
                        .send().await;
                    match manifest {
                        Ok(response) if response.status().is_success() => {
                            let manifest_value = response.json::<serde_json::Value>().await.unwrap_or_default();
                            tracing::info!(broker_id=%broker_id,symbol=%provider_symbol,from_ts_ms,
                                provider_ticks=stats.provider_ticks,events_inserted=stats.events_inserted,
                                duplicate_events=stats.duplicate_events,invalid_events=stats.invalid_events,
                                range_splits=stats.range_splits,
                                dataset_version=?manifest_value.get("dataset_version"),
                                quality_status=?manifest_value.get("quality_status"),
                                "MT5 historical dataset snapshot recorded");
                        }
                        Ok(response) => tracing::warn!(broker_id=%broker_id,symbol=%provider_symbol,status=%response.status(),
                            "MT5 historical data imported but dataset manifest creation failed"),
                        Err(error) => tracing::warn!(broker_id=%broker_id,symbol=%provider_symbol,error=%error,
                            "MT5 historical data imported but manifest request failed"),
                    }
                }
            }
            tokio::time::sleep(Duration::from_secs(6 * 60 * 60)).await;
        }
    });
}

pub(crate) async fn run(){
    tracing_subscriber::fmt().with_env_filter(env::var("RUST_LOG").unwrap_or_else(|_|"info".into())).init();
    let state_paced_config = crate::state_paced::StatePacedConfig::from_env()
        .expect("Qoin state-paced configuration must be valid");
    let mut signal_config = EngineConfig::default();
    if let Ok(value) = env::var("QOIN_SIGNAL_THRESHOLD") { signal_config.signal_threshold = value.parse().expect("QOIN_SIGNAL_THRESHOLD must be numeric"); }
    if let Ok(value) = env::var("QOIN_INPUT_CLIP") { signal_config.input_clip = value.parse().expect("QOIN_INPUT_CLIP must be numeric"); }
    if let Ok(value) = env::var("QOIN_MAX_SPREAD_BPS") { signal_config.max_spread_bps = value.parse().expect("QOIN_MAX_SPREAD_BPS must be numeric"); }
    if let Ok(value) = env::var("QOIN_MAX_SPREAD_AGE_MS") { signal_config.max_spread_age_ms = value.parse().expect("QOIN_MAX_SPREAD_AGE_MS must be an integer"); }
    if let Ok(value) = env::var("QOIN_TOP_K") { signal_config.top_k = value.parse().expect("QOIN_TOP_K must be an integer"); }
    if let Ok(value) = env::var("QOIN_MIN_ALIGNMENT") { signal_config.min_alignment = value.parse().expect("QOIN_MIN_ALIGNMENT must be numeric"); }
    if let Ok(value) = env::var("QOIN_MAX_ANGLE_RADIANS") { signal_config.max_angle_radians = value.parse().expect("QOIN_MAX_ANGLE_RADIANS must be numeric"); }
    let signal_strategy_version = env::var("QOIN_STRATEGY_VERSION").or_else(|_| env::var("QOIN_CONFIG_VERSION")).unwrap_or_else(|_| "baseline-v2".into());
    decide_signal(ForceObservation { ofi: 0.0, liquidity: 0.0, volatility: 0.0, funding: 0.0,
        open_interest_change: 0.0, liquidation_pressure: 0.0, basis: 0.0, spread_bps: Some(0.0), spread_age_ms: Some(0) },
        &signal_config, false).expect("Qoin signal engine configuration must be valid");

    let uri=env::var("QOIN_MONGODB_URI").unwrap_or_else(|_|"mongodb://127.0.0.1:27017".into());
    let client=Client::with_uri_str(&uri).await.expect("connect to MongoDB");
    let db=client.database(&env::var("QOIN_MONGODB_DATABASE").unwrap_or_else(|_|"qoin".into()));
    db.run_command(doc!{"ping":1},None).await.expect("MongoDB ping");
    let events:Collection<Document>=db.collection("market_events");
    let dataset_manifests:Collection<Document>=db.collection("market_dataset_manifests");
    let research_experiments:Collection<Document>=db.collection("research_experiments");
    let market_backfill_jobs:Collection<Document>=db.collection("market_backfill_jobs");
    let backtest_jobs:Collection<Document>=db.collection("backtest_jobs");
    let backtest_runs:Collection<Document>=db.collection("backtest_runs");
    backtest_runs.create_index(mongodb::IndexModel::builder().keys(doc!{"run_id":1})
        .options(IndexOptions::builder().unique(true).build()).build(),None).await
        .expect("state-paced backtest run idempotency index");
    backtest_runs.create_index(mongodb::IndexModel::builder().keys(doc!{"created_at_ms":-1}).build(),None).await
        .expect("state-paced backtest run history index");
    if explicitly_enabled(env::var("QOIN_LEGACY_BACKTEST_JOBS_ENABLED").ok().as_deref()) {
        backtest_jobs.create_index(mongodb::IndexModel::builder().keys(doc!{"owner_uid":1,"job_id":1}).options(IndexOptions::builder().unique(true).build()).build(),None).await.expect("backtest job owner index");
        backtest_jobs.update_many(doc!{"status":{"$in":["queued","running","paused","stop_requested"]}},doc!{"$set":{"status":"interrupted","error":"server restarted before this replay completed","updated_at":mongodb::bson::DateTime::now()}},None).await.expect("recover interrupted backtest jobs");
    } else {
        tracing::info!("legacy backtest_jobs collection is disabled by default; Phase 7 will retire this pipeline");
    }
    let set_ledger_records:Collection<Document>=db.collection("set_relation_ledger");
    let relationship_ledger:Collection<Document>=db.collection("relationship_ledger_events");
    let states:Collection<Document>=db.collection("market_states");
    let decisions:Collection<Document>=db.collection("trade_decisions");
    let state_paced_decisions:Collection<Document>=db.collection("decisions");
    let session_checkpoints:Collection<Document>=db.collection("session_checkpoints");
    let positions:Collection<Document>=db.collection("positions");
    let strategies:Collection<Document>=db.collection("edge_strategy");
    let orders:Collection<Document>=db.collection("live_orders");
    let trading_controls:Collection<Document>=db.collection("trading_controls");
    let users:Collection<Document>=db.collection("qoin_users");
    let notifications:Collection<Document>=db.collection("notifications");
    let market_vectors:Collection<Document>=db.collection("market_vectors");
    let algorithm_selections:Collection<Document>=db.collection("user_algorithm_selections");
    let operating_cycles:Collection<Document>=db.collection("operating_cycles");
    let paper_sessions:Collection<Document>=db.collection("paper_sessions");
    let paper_session_runs:Collection<Document>=db.collection("paper_session_runs");
    let paper_session_decisions:Collection<Document>=db.collection("paper_session_decisions");
    let paper_session_trades:Collection<Document>=db.collection("paper_session_trades");
    let investment_plans:Collection<Document>=db.collection("user_investment_plans");
    let broker_accounts:Collection<Document>=db.collection("broker_accounts");
    let broker_environment = Arc::new(broker_env::BrokerEnvironment::from_env()
        .expect("QOIN_BROKER_* environment configuration must be valid"));
    algorithm_selections.create_index(mongodb::IndexModel::builder()
        .keys(doc!{"owner_uid":1,"symbol":1}).options(IndexOptions::builder().unique(true).build()).build(),None).await
        .expect("one algorithm selection per user and instrument");
    algorithm_selections.create_index(mongodb::IndexModel::builder()
        .keys(doc!{"owner_uid":1,"updated_at":-1}).build(),None).await
        .expect("algorithm selection owner index");
    notifications.create_index(mongodb::IndexModel::builder().keys(doc!{"user_id":1,"created_at":-1}).build(),None).await.expect("user notification history index");
    if explicitly_enabled(env::var("QOIN_LEGACY_MARKET_VECTOR_STORE_ENABLED").ok().as_deref()) {
        market_vectors.create_index(mongodb::IndexModel::builder().keys(doc!{"vector_id":1})
            .options(IndexOptions::builder().unique(true).build()).build(),None).await.expect("market vector idempotency index");
        market_vectors.create_index(mongodb::IndexModel::builder().keys(doc!{"venue":1,"symbol":1,"event_time_cutoff_ms":-1}).build(),None).await.expect("venue scoped market vector history index");
        market_vectors.create_index(mongodb::IndexModel::builder()
            .keys(doc!{"venue":1,"symbol":1,"event_time_cutoff_ms":1,"available_at_ms":1,"vector_id":1})
            .build(),None).await.expect("deterministic adaptive vector replay order index");
    } else {
        tracing::info!("legacy market_vectors store indexes are disabled by default");
    }
    notifications.create_index(mongodb::IndexModel::builder().keys(doc!{"user_id":1,"event_id":1})
        .options(IndexOptions::builder().unique(true).partial_filter_expression(doc!{"event_id":{"$type":"string"}}).build()).build(),None)
        .await.expect("per-user notification event idempotency index");
    broker_accounts.create_index(mongodb::IndexModel::builder()
        .keys(doc!{"owner_uid":1,"broker_id":1,"account_id":1}).build(),None).await
        .expect("broker account owner index");
    broker_accounts.create_index(mongodb::IndexModel::builder()
        .keys(doc!{"broker_id":1,"account_id":1})
        .options(IndexOptions::builder().unique(true).build()).build(),None).await
        .expect("broker subaccount must map to only one Qoin user");
    trading_controls.update_one(doc!{"_id":"execution"},
        doc!{"$setOnInsert":{"enabled":false,
            "updated_at":mongodb::bson::DateTime::now()}},
        UpdateOptions::builder().upsert(true).build()).await.expect("initialize trading kill switch");
    orders.create_index(mongodb::IndexModel::builder().keys(doc!{"client_order_id":1})
        .options(IndexOptions::builder().unique(true).build()).build(),None).await
        .expect("durable live order idempotency index");
    orders.create_index(mongodb::IndexModel::builder()
        .keys(doc!{"owner_uid":1,"updated_at":-1}).build(),None).await
        .expect("owner-scoped order history index");
    let historical_backfill_enabled =
        explicitly_enabled(env::var("QOIN_BINANCE_HISTORICAL_BACKFILL_ENABLED").ok().as_deref())
        || explicitly_enabled(env::var("QOIN_MT5_HISTORICAL_BACKFILL_ENABLED").ok().as_deref());
    let legacy_market_data_enabled = historical_backfill_enabled
        || explicitly_enabled(env::var("QOIN_LEGACY_BACKTEST_JOBS_ENABLED").ok().as_deref())
        || explicitly_enabled(env::var("QOIN_SET_RELATION_LEDGER_WRITES_ENABLED").ok().as_deref())
        || explicitly_enabled(env::var("QOIN_LEGACY_MARKET_DATA_READS_ENABLED").ok().as_deref());
    if explicitly_enabled(env::var("QOIN_DATASET_MANIFEST_WRITES_ENABLED").ok().as_deref()) {
        dataset_manifests.create_index(mongodb::IndexModel::builder()
            .keys(doc!{"dataset_version":1})
            .options(IndexOptions::builder().unique(true).build()).build(),None).await
            .expect("immutable dataset version index");
    } else {
        tracing::info!("market_dataset_manifests indexes are disabled by default");
    }
    if explicitly_enabled(env::var("QOIN_RESEARCH_EXPERIMENT_PERSISTENCE_ENABLED").ok().as_deref()) {
        research_experiments.create_index(mongodb::IndexModel::builder()
            .keys(doc!{"experiment_id":1})
            .options(IndexOptions::builder().unique(true).build()).build(),None)
            .await.expect("immutable research experiment idempotency index");
        research_experiments.create_index(mongodb::IndexModel::builder()
            .keys(doc!{"owner_uid":1,"created_at":-1}).build(),None)
            .await.expect("owner-scoped research Archive index");
    } else {
        tracing::info!("research_experiments indexes are disabled by default");
    }
    if historical_backfill_enabled {
        market_backfill_jobs.create_index(mongodb::IndexModel::builder().keys(doc!{"job_id":1}).options(IndexOptions::builder().unique(true).build()).build(),None).await.expect("unique market backfill job index");
        market_backfill_jobs.create_index(mongodb::IndexModel::builder().keys(doc!{"status":1,"lease_expires_at_ms":1}).build(),None).await.expect("market backfill lease index");
        events.create_index(mongodb::IndexModel::builder().keys(doc!{"backfill_job_id":1}).build(),None).await.expect("market backfill job event count index");
    } else {
        tracing::info!("market_backfill_jobs and dataset_manifests indexes not created; historical workers are disabled by default");
    }
    if legacy_market_data_enabled {
        events.create_index(mongodb::IndexModel::builder().keys(doc!{"symbol":1,"ts_ms":1,"event_id":1}).build(),None).await.expect("historical replay time index");
    }
    if explicitly_enabled(env::var("QOIN_SET_RELATION_LEDGER_WRITES_ENABLED").ok().as_deref()) {
        events.create_index(mongodb::IndexModel::builder().keys(doc!{"symbol":1,"ts_ms":1,"event_id":1,"venue":1}).build(),None).await.expect("V2 ledger backfill keyset index");
        set_ledger_records.create_index(mongodb::IndexModel::builder().keys(doc!{"symbol":1,"event_time_ms":-1,"record_type":1}).build(),None).await.expect("durable V2 ledger symbol/time index");
        set_ledger_records.create_index(mongodb::IndexModel::builder().keys(doc!{"symbol":1,"record_type":1,"relation_id":1}).build(),None).await.expect("durable V2 relation lookup index");
    } else {
        tracing::info!("set_relation_ledger indexes not created; legacy writes are disabled by default");
    }
    if explicitly_enabled(env::var("QOIN_V2_RELATIONSHIP_LEDGER_WRITES_ENABLED").ok().as_deref()) {
        relationship_ledger.create_index(mongodb::IndexModel::builder().keys(doc!{"event_id":1})
            .options(IndexOptions::builder().unique(true).build()).build(),None).await
            .expect("V2 relationship ledger event idempotency index");
        relationship_ledger.create_index(mongodb::IndexModel::builder().keys(doc!{"recorded_at_ms":-1,"event_id":1}).build(),None).await
            .expect("V2 relationship ledger chronological lookup index");
    } else {
        tracing::info!("relationship_ledger_events indexes not created; legacy V2 writes are disabled by default");
    }
    if legacy_market_data_enabled {
        events.create_index(mongodb::IndexModel::builder().keys(doc!{"venue":1,"symbol":1,"event_id":1})
            .options(IndexOptions::builder().unique(true).build()).build(),None).await.expect("event deduplication index");
        events.create_index(mongodb::IndexModel::builder().keys(doc!{"venue":1,"symbol":1,"received_at_ms":-1})
            .build(),None).await.expect("provider live-ingestion freshness index");
        events.create_index(mongodb::IndexModel::builder().keys(doc!{"venue":1,"symbol":1,"ts_ms":-1}).build(),None).await.expect("venue-scoped multi-horizon query index");
        events.create_index(mongodb::IndexModel::builder()
            .keys(doc!{"historical_only":1,"symbol":1,"venue":1,"ts_ms":1,"event_type":1})
            .build(),None).await.expect("historical provider replay and chart coverage index");
    } else {
        tracing::info!("legacy market_events indexes are disabled by default");
    }
    if explicitly_enabled(env::var("QOIN_LEGACY_MARKET_STATE_STORE_ENABLED").ok().as_deref()) {
        states.create_index(mongodb::IndexModel::builder().keys(doc!{"symbol":1,"stored_at":-1}).build(),None).await.expect("state lookup index");
        states.create_index(mongodb::IndexModel::builder().keys(doc!{"stored_at":-1}).build(),None).await.expect("latest state recovery index");
    } else {
        tracing::info!("legacy market_states indexes are disabled by default");
    }
    state_paced_decisions.create_index(mongodb::IndexModel::builder()
        .keys(doc!{"decision_id":1})
        .options(IndexOptions::builder().unique(true).build()).build(),None).await
        .expect("state-paced decision idempotency index");
    state_paced_decisions.create_index(mongodb::IndexModel::builder()
        .keys(doc!{"session_id":1,"window_end_ms":-1}).build(),None).await
        .expect("state-paced session decision lookup index");
    state_paced_decisions.create_index(mongodb::IndexModel::builder()
        .keys(doc!{"symbol":1,"venue":1,"window_end_ms":-1}).build(),None).await
        .expect("state-paced symbol decision history index");
    session_checkpoints.create_index(mongodb::IndexModel::builder()
        .keys(doc!{"session_id":1})
        .options(IndexOptions::builder().unique(true).build()).build(),None).await
        .expect("one state-paced checkpoint per active session");
    session_checkpoints.create_index(mongodb::IndexModel::builder()
        .keys(doc!{"expires_at":1})
        .options(IndexOptions::builder().expire_after(Duration::from_secs(0)).build()).build(),None).await
        .expect("state-paced checkpoint TTL safety net");
    positions.create_index(mongodb::IndexModel::builder()
        .keys(doc!{"position_id":1})
        .options(IndexOptions::builder().unique(true).build()).build(),None).await
        .expect("state-paced position idempotency index");
    positions.create_index(mongodb::IndexModel::builder()
        .keys(doc!{"session_id":1})
        .options(IndexOptions::builder().unique(true)
            .partial_filter_expression(doc!{"status":"open"}).build()).build(),None).await
        .expect("one open state-paced position per session");
    positions.create_index(mongodb::IndexModel::builder()
        .keys(doc!{"session_id":1,"status":1,"closed_at_ms":-1}).build(),None).await
        .expect("state-paced daily realized PnL lookup index");
    decisions.create_index(mongodb::IndexModel::builder().keys(doc!{"symbol":1,"stored_at":-1}).build(),None).await.expect("decision lookup index");
    decisions.create_index(mongodb::IndexModel::builder().keys(doc!{"venue":1,"symbol":1,"strategy_key":1,"stored_at":-1}).build(),None).await.expect("venue scoped vector history index");
    if explicitly_enabled(env::var("QOIN_LEGACY_MARKET_STATE_STORE_ENABLED").ok().as_deref()) {
        states.create_index(mongodb::IndexModel::builder().keys(doc!{"last_event_venue":1,"symbol":1,"stored_at":-1}).build(),None).await.expect("venue scoped state history index");
    }
    decisions.create_index(mongodb::IndexModel::builder().keys(doc!{"symbol":1,"input_event.event_ts_ms":-1}).build(),None).await.expect("historical source-event vector lookup index");
    strategies.create_index(mongodb::IndexModel::builder().keys(doc!{"strategy_key":1})
        .options(IndexOptions::builder().unique(true).build()).build(),None).await.expect("strategy key index");
    let baseline=EdgeStrategy::baseline();
    let active=match strategies.find_one(doc!{"strategy_key":STRATEGY_KEY},None).await.expect("load edge strategy map"){
        Some(doc)=>match mongodb::bson::from_document::<EdgeStrategy>(doc){Ok(v)=>{v.validate().expect("stored edge strategy must validate");v},
            Err(e)=>panic!("stored edge strategy map is invalid: {e}")},
        None=>{
            let d=mongodb::bson::to_document(&baseline).expect("serialize baseline strategy map");
            strategies.insert_one(d,None).await.expect("seed baseline edge strategy map");
            baseline
        }
    };
    tracing::info!(strategy_key=%active.strategy_key,version=%active.version,"loaded legacy edge-map compatibility settings; active decisions use qoin-vector-engine");
    let restored_state_paced_sessions = crate::state_paced::load_active_session_checkpoints(&session_checkpoints, &state_paced_decisions, &positions)
        .await.expect("recover state-paced session checkpoints before accepting events");
    tracing::info!(restored_sessions=restored_state_paced_sessions.len(),
        "recovered active state-paced sessions from compact MongoDB checkpoints");
    // The compact checkpoint is now the sole source of live rolling state.
    // Raw market_events are not read to rebuild runtime memory.
    let restored_memory: HashMap<String, SymbolState> = restored_state_paced_sessions.values()
        .map(|session| (
            venue_state_key(&session.venue, &session.symbol),
            session.rolling_state.clone(),
        ))
        .collect();
    let replayed_events: u64 = 0;
    let skipped_events: u64 = 0;
    tracing::info!(restored_symbols=restored_memory.len(),
        restored_sessions=restored_state_paced_sessions.len(),
        "restored live market state from compact session checkpoints");
    operating_cycles.create_index(mongodb::IndexModel::builder().keys(doc!{"owner_uid":1,"cycle_id":1}).options(IndexOptions::builder().unique(true).build()).build(),None).await.expect("per-user operating cycle index");
    paper_sessions.create_index(mongodb::IndexModel::builder().keys(doc!{"owner_uid":1,"session_key":1}).options(IndexOptions::builder().unique(true).build()).build(),None).await.expect("per-user paper session state index");
    if explicitly_enabled(env::var("QOIN_LEGACY_PAPER_SESSION_ARCHIVE_READS_ENABLED").ok().as_deref()) {
        paper_session_runs.create_index(mongodb::IndexModel::builder()
            .keys(doc!{"owner_uid":1,"cycle_id":1})
            .options(IndexOptions::builder().unique(true).build()).build(),None).await
            .expect("legacy per-user paper session archive index");
        paper_session_decisions.create_index(mongodb::IndexModel::builder()
            .keys(doc!{"owner_uid":1,"cycle_id":1,"venue":1,"symbol":1,"event_id":1})
            .options(IndexOptions::builder().unique(true).build()).build(),None).await
            .expect("legacy per-user paper Mirror event index");
        paper_session_trades.create_index(mongodb::IndexModel::builder()
            .keys(doc!{"owner_uid":1,"cycle_id":1,"venue":1,"symbol":1,"exit_ts_ms":1})
            .build(),None).await.expect("legacy per-user paper trade history index");
    } else {
        tracing::info!("legacy paper session archive indexes are disabled by default; detailed archives remain local");
    }
    investment_plans.create_index(mongodb::IndexModel::builder().keys(doc!{"owner_uid":1}).options(IndexOptions::builder().unique(true).build()).build(),None).await.expect("per-user investment plan index");
    let email_codes: Collection<Document> = db.collection("email_verification_codes");
    email_codes.create_index(mongodb::IndexModel::builder().keys(doc!{"expires_at":1}).options(IndexOptions::builder().expire_after(Duration::from_secs(0)).build()).build(),None).await.expect("email verification code expiry index");
    email_codes.create_index(mongodb::IndexModel::builder().keys(doc!{"email":1}).options(IndexOptions::builder().unique(true).build()).build(),None).await.expect("one active email verification code per address");
    let auth_secret = env::var("QOIN_AUTH_SECRET").unwrap_or_default();
    let legacy_verifier = if auth_secret.len() >= 32 { Some(qoin_identity::QoinIdentityVerifier::new(auth_secret.clone()).expect("valid QOIN_AUTH_SECRET")) } else { None };
    let firebase_project_id = env::var("FIREBASE_PROJECT_ID").or_else(|_| env::var("QOIN_FIREBASE_PROJECT_ID")).unwrap_or_default();
    let firebase_verifier = if firebase_project_id.trim().is_empty() { None } else {
        Some(qoin_identity::FirebaseIdentityVerifier::new(firebase_project_id, reqwest::Client::new()).expect("valid Firebase project ID"))
    };
    let identity_verifier = if legacy_verifier.is_some() || firebase_verifier.is_some() {
        Some(qoin_identity::IdentityVerifier::new(firebase_verifier, legacy_verifier))
    } else { None };
    let auth_email_api_key = env::var("QOIN_RESEND_API_KEY").unwrap_or_default();
    let auth_email_from = env::var("QOIN_AUTH_EMAIL_FROM").unwrap_or_default();
    let http_client = reqwest::Client::builder().timeout(Duration::from_secs(12)).build().expect("Qoin HTTP client");
    // Synthetic broker adapters remain isolated to tests and are never registered by the live app.
    let broker_registry = broker_contract::BrokerRegistry::default();
    for broker_id in ["hfm", "xm", "fxpesa", "fxtm"] {
        if let Some(credentials) = broker_environment.credentials(broker_id) {
            if credentials.api_token().is_some() && credentials.base_url().is_some() {
                broker_registry.register(Arc::new(crate::broker_mt5_bridge::Mt5BridgeAdapter::new(broker_id, broker_environment.clone())))
                    .expect("MT5 bridge adapter registration must be unique");
            }
        }
    }
    // Exness uses its native signed Trader API for live market positions.
    // Credentials alone register the adapter, but fresh streamed quotes,
    // account checks, the release gate and the operator kill switch remain mandatory.
    if let Some(credentials) = broker_environment.credentials("exness") {
        if credentials.api_key().is_some() && credentials.api_secret().is_some()
            && credentials.base_url().is_some() {
            broker_registry.register(Arc::new(crate::exness_broker_adapter::ExnessBrokerAdapter::new(
                broker_environment.clone()
            ))).expect("Exness broker adapter registration must be unique");
        }
    }
    let (stream, _) = broadcast::channel(4096);
    let state=AppState{
        stream, database: db.clone(), events,dataset_manifests,market_backfill_jobs,backtest_jobs,backtest_runs,backtest_job_controls:Arc::new(Mutex::new(HashMap::new())),set_ledger_records,relationship_ledger,states,decisions,state_paced_decisions,session_checkpoints,positions,state_paced_sessions:Arc::new(RwLock::new(restored_state_paced_sessions)),state_paced_config,strategies,orders,trading_controls,
        users, notifications, market_vectors, algorithm_selections, broker_accounts,
        broker_registry,
        broker_environment: broker_environment.clone(),
        identity_verifier, auth_secret, auth_email_api_key, auth_email_from, http_client,
        memory:Arc::new(RwLock::new(restored_memory)),
        adaptive_memory:Arc::new(RwLock::new(HashMap::new())),
        symbol_ingest_locks:Arc::new((0..64).map(|_| tokio::sync::Mutex::new(())).collect()),
        active_strategy:Arc::new(RwLock::new(active)),
        signal_config,
        signal_strategy_version,
        recovery_replayed_events: replayed_events,
        recovery_skipped_events: skipped_events,
        operating_cycles, paper_sessions, paper_session_runs, paper_session_decisions, paper_session_trades, investment_plans,
        active_cycles: Arc::new(Mutex::new(HashMap::new())),
        active_paper_sessions: Arc::new(Mutex::new(HashMap::new())),
    };
    payments::initialize(&state).await.expect("Qoin payment indexes must be ready");
    payments::spawn_reconciliation_worker(state.clone());
    let app=Router::new().route("/health",get(health))
        .route("/auth/request-code",post(qoin_auth::request_code))
        .route("/auth/verify-code",post(qoin_auth::verify_code))
        .route("/auth/me",get(qoin_auth::me))
        .route("/payments/deposit",post(payments::deposit))
        .route("/payments/withdraw",post(payments::withdraw))
        .route("/payments/balance",get(payments::balance))
        .route("/payments/transactions",get(payments::transactions))
        .route("/payments/callback/stk",post(payments::stk_callback))
        .route("/payments/callback/b2c/result",post(payments::b2c_result))
        .route("/payments/callback/b2c/timeout",post(payments::b2c_timeout))
        .route("/internal/brokers",get(broker_catalogue::get_brokers)).route("/v1/signal",post(evaluate_signal))
        .route("/internal/users/me",get(get_qoin_me))
        .route("/internal/me/preferences",get(get_qoin_user_preferences).put(update_qoin_user_preferences))
        .route("/internal/me/algorithm-selections",get(get_algorithm_selections).post(put_algorithm_selection))
        .route("/internal/me/algorithm-decision",get(get_algorithm_decision))
        .route("/internal/broker-accounts",get(get_broker_accounts))
        .route("/internal/trading/readiness",get(broker_env_api::get_broker_readiness))
        .route("/internal/brokers/configuration",get(broker_env_api::get_broker_configuration))
        .route("/internal/brokers/exness/connection",get(exness_api::get_connection))
        .route("/internal/brokers/exness/instrument",get(exness_api::get_instrument_conditions))
        .route("/internal/brokers/exness/quote",get(exness_api::get_latest_quote))
        .route("/internal/brokers/exness/candles",get(exness_api::get_candles))
        .route("/internal/brokers/mt5/connection",get(broker_mt5_bridge::get_mt5_connection))
        .route("/internal/brokers/mt5/instruments",get(broker_mt5_bridge::get_mt5_instruments))
        .route("/internal/brokers/mt5/candles",get(broker_mt5_bridge::get_mt5_candles))
        .route("/internal/notifications",get(notifications::list))
        .route("/internal/derivatives/price",post(derivatives_api::price))
        .route("/internal/forex/route-preview",get(forex_routing::preview))
        .route("/internal/mechanics/3d/simulate",post(mechanics_3d_api::simulate))
        .route("/internal/market-vector",get(market_vector_api::get_latest))
        .route("/internal/market-vector/history",get(market_vector_api::get_history))
        .route("/internal/notifications/unread-summary",get(notifications::unread_summary))
        .route("/internal/notifications/record",post(notifications::record_client_event))
        .route("/internal/notifications/mark-read",post(notifications::mark_read))
        .route("/internal/notifications/preferences",get(notifications::get_preferences).post(notifications::update_preferences))
        .route("/internal/notifications/send",post(notifications::send_internal))
        .route("/internal/admin/broker-accounts",post(broker_env_api::provision_broker_account))
        .route("/internal/orders",post(submit_live_order))
        .route("/internal/orders/:client_order_id/reconcile",get(reconcile_live_order))
        .route("/internal/trading/kill-switch",post(set_trading_enabled))
        .route("/internal/stream",get(stream_ws)).route("/internal/events",get(get_events).post(ingest))
        .route("/internal/state",get(get_state)).route("/internal/vector",get(get_vector))
        .route("/internal/vector/history",get(get_vector_history))
        .route("/internal/set-ledger",get(get_set_ledger))
        .route("/internal/set-ledger/reconstruct",get(reconstruct_set_ledger))
        .route("/internal/set-ledger/backfill",post(backfill_set_ledger))
         .route("/internal/set-ledger/corrections",get(list_set_ledger_corrections).post(propose_set_ledger_correction))
        .route("/internal/set-ledger/integrity",get(audit_set_ledger))
        .route("/internal/v2/relationships",get(v2_relationships::list_relationship_events).post(v2_relationships::append_relationship_event))
        .route("/internal/v2/relationships/discover",post(v2_relationships::discover_relationships))
        .route("/internal/datasets",get(list_dataset_manifests).post(create_dataset_manifest))
        .route("/internal/market-data/providers/health",get(get_market_provider_health))
        .route("/internal/market-data/backfill/binance-usdm",post(backfill_binance_usdm_aggregate_trades))
        .route("/internal/market-data/backfill/mt5-ticks",post(backfill_mt5_ticks))
        .route("/internal/market-data/backfill/binance-derivatives",post(backfill_binance_derivatives))
        .route("/internal/market-data/coverage",get(get_market_data_coverage))
        .route("/internal/market-data/candles",get(get_market_data_candles))
        .route("/internal/market-data/backfill/:job_id",get(get_market_backfill_job))
        .route("/internal/backtest/jobs",post(backtest_jobs::start))
        .route("/internal/backtest/jobs/:job_id",get(backtest_jobs::get))
        .route("/internal/backtest/jobs/:job_id/pause",post(backtest_jobs::pause))
        .route("/internal/backtest/jobs/:job_id/resume",post(backtest_jobs::resume))
        .route("/internal/backtest/jobs/:job_id/stop",post(backtest_jobs::stop))
        .route("/internal/backtest",get(run_backtest))
        .route("/internal/backtest/walk-forward",get(run_walk_forward_backtest))
        .route("/internal/backtest/state-paced/synthetic",post(run_synthetic_state_paced_backtest))
        .route("/internal/research/experiments",get(list_research_experiments).post(persist_research_experiment)
            .layer(axum::extract::DefaultBodyLimit::max(12 * 1024 * 1024)))
        .route("/internal/research/experiments/user",post(persist_user_research_experiment)
            .layer(axum::extract::DefaultBodyLimit::max(12 * 1024 * 1024)))
        .route("/internal/research/portfolio",post(evaluate_portfolio_research))
        .route("/internal/market-data/import/exness-ticks",post(import_exness_historical_ticks))
        .route("/internal/instruments",get(get_instruments))
        .route("/internal/stocks/instruments",get(get_stock_instruments))
        .route("/internal/news",get(get_news)).route("/internal/calendar",get(get_calendar))
        .route("/internal/strategy",get(get_strategy).put(put_strategy))
        .route("/internal/algorithms",get(algorithm_catalogue::get_algorithms))
        .route("/internal/operating-cycle",get(get_operating_cycle).put(configure_operating_cycle))
        .route("/internal/operating-cycle/start",post(start_operating_cycle))
        .route("/internal/operating-cycle/stop",post(stop_operating_cycle))
        .route("/internal/paper-session",get(get_paper_session))
        .route("/internal/paper-session/history",get(get_paper_session_history))
        .route("/internal/paper-session/runs",get(get_paper_session_runs))
        .route("/internal/investment-plan",get(get_investment_plan).put(put_investment_plan))
        .route("/internal/market-horizons",get(get_market_horizons))
        .route("/internal/multi-horizon",post(evaluate_multi_horizon_inputs))
        .with_state(state).layer(TraceLayer::new_for_http());
    let addr=env::var("QOIN_AXUM_ADDR").unwrap_or_else(|_|"127.0.0.1:8081".into());
    // Bind address may be 0.0.0.0 inside a container; provider callbacks must
    // connect through a concrete local interface instead of the wildcard address.
    let internal_addr=env::var("QOIN_AXUM_INTERNAL_ADDR").unwrap_or_else(|_|"127.0.0.1:8081".into());
    log_legacy_backfill_startup_policy();
    spawn_binance_historical_backfill_worker(internal_addr.clone());
    spawn_mt5_historical_backfill_worker(internal_addr.clone());
    let binance_enabled=stream_enabled("QOIN_BINANCE_STREAM_ENABLED", true);
    if binance_enabled {
        let symbols=env::var("QOIN_BINANCE_STREAM_SYMBOLS").unwrap_or_else(|_|"BTCUSDT,ETHUSDT,SOLUSDT,BNBUSDT,XRPUSDT,DOGEUSDT,AVAXUSDT".into())
            .split(',').map(str::trim).filter(|v|!v.is_empty()).map(|v|v.to_ascii_uppercase()).collect::<Vec<_>>();
        let adapter_addr=internal_addr.clone();
        let open_interest_addr=internal_addr.clone();
        let open_interest_symbols=symbols.clone();
        tokio::spawn(async move{spawn_binance_stream(adapter_addr,symbols).await;});
        tokio::spawn(async move{spawn_binance_open_interest(open_interest_addr,open_interest_symbols).await;});
    } else { tracing::info!("Binance public market stream disabled by configuration"); }
    // MT5 bridge quotes are polled only for explicitly configured symbols.
    if stream_enabled("QOIN_MT5_STREAM_ENABLED", false) {
        let adapter_addr = internal_addr.clone();
        let environment = broker_environment.clone();
        tokio::spawn(async move { spawn_mt5_stream(adapter_addr, environment).await; });
    } else {
        tracing::info!("MT5 bridge market stream disabled by configuration");
    }
    // Exness account-specific ticks use the native signed Trader API. Opt in only
    // after API credentials, account allowlist and gateway DNS host are configured.
    if stream_enabled("QOIN_EXNESS_STREAM_ENABLED", false) {
        let adapter_addr = internal_addr.clone();
        let environment = broker_environment.clone();
        tokio::spawn(async move { spawn_exness_stream(adapter_addr, environment).await; });
    } else {
        tracing::info!("Exness account-scoped market stream disabled by configuration");
    }
    // Public read-only market data is enabled by default; set the flag to false to opt out.
    let kraken_enabled=stream_enabled("QOIN_KRAKEN_STREAM_ENABLED", true);
    if kraken_enabled {
        let symbols=env::var("QOIN_KRAKEN_STREAM_SYMBOLS").unwrap_or_else(|_|"BTC/USD,ETH/USD,SOL/USD".into())
            .split(',').map(str::trim).filter(|v|!v.is_empty()).map(str::to_owned).collect::<Vec<_>>();
        let adapter_addr=internal_addr.clone();
        tokio::spawn(async move { spawn_kraken_stream(adapter_addr,symbols).await; });
    } else {
        tracing::info!("Kraken Spot public market stream disabled by configuration");
    }
    // Public read-only market data is enabled by default; set the flag to false to opt out.
    let coinbase_enabled=stream_enabled("QOIN_COINBASE_STREAM_ENABLED", true);
    if coinbase_enabled {
        let products=env::var("QOIN_COINBASE_STREAM_PRODUCTS").unwrap_or_else(|_|"BTC-USD,ETH-USD,SOL-USD".into())
            .split(',').map(str::trim).filter(|v|!v.is_empty()).map(str::to_owned).collect::<Vec<_>>();
        let adapter_addr=internal_addr.clone();
        tokio::spawn(async move { spawn_coinbase_stream(adapter_addr,products).await; });
    } else {
        tracing::info!("Coinbase public market stream disabled by configuration");
    }
    if let Ok(token) = env::var("FINNHUB_API_KEY") {
      if !token.trim().is_empty() {
        let symbols=env::var("QOIN_FINNHUB_STREAM_SYMBOLS").unwrap_or_else(|_|"AAPL,MSFT,NVDA,AMZN,GOOGL,META,TSLA,OANDA:EUR_USD,OANDA:GBP_USD,OANDA:USD_JPY,OANDA:AUD_USD,OANDA:SPX500_USD,OANDA:NAS100_USD,OANDA:US30_USD,OANDA:DE30_EUR,OANDA:XAU_USD,OANDA:XAG_USD,OANDA:WTICO_USD,OANDA:BCO_USD,OANDA:NATGAS_USD".into())
            .split(',').map(str::trim).filter(|v|!v.is_empty()).map(str::to_owned).collect::<Vec<_>>();
        let adapter_addr=internal_addr.clone();
        tokio::spawn(async move { spawn_finnhub_stream(adapter_addr,token,symbols).await; });
      } else { tracing::info!("Finnhub market stream disabled: FINNHUB_API_KEY is empty"); }
    } else {
        tracing::info!("Finnhub market stream disabled: FINNHUB_API_KEY is not configured");
    }
    let listener=tokio::net::TcpListener::bind(&addr).await.expect("bind Axum listener");
    tracing::info!("Qoin Axum research engine listening on {addr}; live dispatch remains release-gated");
    axum::serve(listener,app).await.expect("Axum server failed");
}


#[cfg(test)]
mod historical_backfill_gate_tests {
    use super::explicitly_enabled;

    #[test]
    fn historical_backfill_requires_an_explicit_truthy_value() {
        for value in [
            None,
            Some(""),
            Some("0"),
            Some("false"),
            Some("off"),
            Some("enabled"),
        ] {
            assert!(!explicitly_enabled(value), "unexpectedly enabled for {value:?}");
        }
    }

    #[test]
    fn historical_backfill_accepts_only_documented_truthy_values() {
        for value in [Some("1"), Some("true"), Some("YES"), Some(" On ")] {
            assert!(explicitly_enabled(value), "did not enable for {value:?}");
        }
    }
}
