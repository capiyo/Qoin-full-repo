//! Scanner-owned, server-side simulated trading instances.
//! Instances are independent PaperSession ledgers and never submit broker orders.
use crate::{models::{AppState, MarketEvent}, paper_session::{PaperAccountConfig, PaperSession}, Signal};
use futures_util::TryStreamExt;
use mongodb::bson::{doc, Document};
use mongodb::options::UpdateOptions;
use std::{collections::{BTreeMap, HashSet}, time::Duration};

fn quote_currency(symbol: &str) -> String {
    for quote in ["USDT", "USDC", "BUSD", "USD", "EUR", "GBP", "BTC", "ETH"] {
        if symbol.to_ascii_uppercase().ends_with(quote) { return quote.to_owned(); }
    }
    "USD".to_owned()
}

fn instance_key(owner: &str, venue: &str, symbol: &str) -> String {
    format!("{owner}|{venue}|{symbol}")
}

fn session_key(venue: &str, symbol: &str) -> String {
    format!("scanner:{venue}:{symbol}")
}

async fn restore_active(s: &AppState) -> Result<usize, String> {
    let mut cursor = s.paper_sessions.find(
        doc! {"session_key":{"$regex":"^scanner:"},"active":true,"owner_uid":{"$type":"string"}},
        None,
    ).await.map_err(|e| format!("scanner paper recovery query failed: {e}"))?;
    let mut restored = Vec::new();
    while let Some(mut document) = cursor.try_next().await.map_err(|e| e.to_string())? {
        let owner = document.get_str("owner_uid").map_err(|e| e.to_string())?.to_owned();
        let key = document.get_str("session_key").map_err(|e| e.to_string())?.to_owned();
        document.remove("_id");
        document.remove("owner_uid");
        document.remove("session_key");
        let paper: PaperSession = mongodb::bson::from_document(document)
            .map_err(|e| format!("scanner paper session decode failed: {e}"))?;
        if !paper.is_active() { continue; }
        let suffix = key.trim_start_matches("scanner:");
        let mut parts = suffix.splitn(2, ':');
        let venue = parts.next().unwrap_or_default();
        let symbol = parts.next().unwrap_or_default();
        let cache_key = instance_key(&owner, venue, symbol);
        restored.push((owner, cache_key, paper));
    }
    let count = restored.len();
    for (owner, key, paper) in restored {
        crate::handlers::ensure_poke_worker_leases(s, &owner, &paper).await?;
        s.scanner_paper_sessions.lock().await.insert(key, paper);
    }
    Ok(count)
}

async fn reconcile(s: &AppState) -> Result<usize, String> {
    let now = chrono::Utc::now().timestamp_millis();
    let max_age = std::env::var("QOIN_GLOBAL_SCANNER_MAX_EVENT_AGE_MS").ok()
        .and_then(|v| v.parse::<i64>().ok()).unwrap_or(30_000).clamp(1_000, 3_600_000);
    // AppHeader Poke is the authority that enables scanner-born paper trading.
    // Discovery can run independently, but must not create simulated accounts until
    // an authenticated owner has started the global Poke workflow.
    let global_poke_active = s.active_paper_sessions.lock().await.values()
        .any(|paper| paper.is_active());
    let eligibility_filter = if global_poke_active {
        doc! {"node_type":"instrument_scanner","desired_state":"running","market_data_fresh":true,
            "last_event_ts_ms":{"$gte":now.saturating_sub(max_age),"$lte":now.saturating_add(5_000)},
            "latest_signal_decision":{"$in":["BUY","SELL"]}}
    } else {
        doc! {"node_type":"instrument_scanner","scanner_id":"__global_poke_not_active__"}
    };
    let mut cursor = s.database.collection::<Document>("global_market_scanners").find(
        eligibility_filter, None,
    ).await.map_err(|e| format!("scanner paper eligibility query failed: {e}"))?;
    let mut eligible = HashSet::new();
    let mut created = 0usize;
    while let Some(child) = cursor.try_next().await.map_err(|e| e.to_string())? {
        let venue = child.get_str("venue_id").unwrap_or_default().trim().to_ascii_lowercase();
        let symbol = child.get_str("native_symbol").unwrap_or_default().trim().to_ascii_uppercase();
        let scanner_id = child.get_str("scanner_id").unwrap_or_default();
        if venue.is_empty() || symbol.is_empty() || scanner_id.is_empty()
            || venue.len() > 64 || symbol.len() > 64
            || venue.contains(".") || venue.contains("$") || venue.contains("|")
            || symbol.contains(".") || symbol.contains("$") || symbol.contains("|")
            || venue.contains("::") || symbol.contains("::") { continue; }
        let owner = format!("qoin-scanner-{scanner_id}");
        let identity = instance_key(&owner, &venue, &symbol);
        eligible.insert(format!("{}:{}", venue, symbol));
        if s.scanner_paper_sessions.lock().await.contains_key(&identity) { continue; }
        let key = session_key(&venue, &symbol);
        if let Some(mut document) = s.paper_sessions.find_one(
            doc! {"owner_uid":&owner,"session_key":&key}, None,
        ).await.map_err(|e| format!("scanner paper generation lookup failed: {e}"))? {
            if document.get_bool("active").unwrap_or(false) {
                document.remove("_id");
                document.remove("owner_uid");
                document.remove("session_key");
                let paper: PaperSession = mongodb::bson::from_document(document)
                    .map_err(|e| format!("scanner paper recovery decode failed: {e}"))?;
                crate::handlers::ensure_poke_worker_leases(s, &owner, &paper).await?;
                s.scanner_paper_sessions.lock().await.insert(identity, paper);
                continue;
            }
        }
        let config = PaperAccountConfig {
            symbol: symbol.clone(),
            venue: venue.clone(),
            quote_currency: quote_currency(&symbol),
            initial_cash: 10_000.0,
            notional_per_trade: 500.0,
            contract_multiplier: 1.0,
            quantity_step: 0.000001,
            reinvest_profits: true,
            fee_bps: 10.0,
            slippage_bps: 5.0,
            stop_loss_bps: Some(150.0),
            take_profit_bps: Some(300.0),
            trailing_stop_bps: None,
            execution_latency_ms: 0,
            max_order_age_ms: 60_000,
            activity_unit: crate::adaptive_timing::ActivityUnit::Ticks,
            activity_threshold: None,
        };
        let cycle_id = format!("scanner-{now}-{:032x}", rand::random::<u128>());
        let paper = PaperSession::start(cycle_id, &[config])?;
        let mut document = mongodb::bson::to_document(&paper).map_err(|e| e.to_string())?;
        document.insert("owner_uid", &owner);
        document.insert("session_key", &key);
        document.insert("scanner_owned", true);
        document.insert("created_at_ms", now);
        let result = s.paper_sessions.update_one(
            doc! {"owner_uid":&owner,"session_key":&key,"active":{"$ne":true}},
            doc! {"$set":document},
            Some(UpdateOptions::builder().upsert(true).build()),
        ).await;
        if let Err(error) = result {
            if s.paper_sessions.find_one(
                doc! {"owner_uid":&owner,"session_key":&key,"active":true}, None,
            ).await.map_err(|e| e.to_string())?.is_some() { continue; }
            return Err(format!("scanner paper instance birth failed: {error}"));
        }
        crate::handlers::ensure_poke_worker_leases(s, &owner, &paper).await?;
        s.scanner_paper_sessions.lock().await.insert(identity, paper);
        created += 1;
    }

    let mut active = s.paper_sessions.find(
        doc! {"session_key":{"$regex":"^scanner:"},"active":true,"owner_uid":{"$type":"string"}},
        None,
    ).await.map_err(|e| format!("scanner paper retirement query failed: {e}"))?;
    let mut authoritative = HashSet::new();
    while let Some(mut document) = active.try_next().await.map_err(|e| e.to_string())? {
        let owner = document.get_str("owner_uid").unwrap_or_default().to_owned();
        let key = document.get_str("session_key").unwrap_or_default().to_owned();
        let suffix = key.trim_start_matches("scanner:");
        let mut parts = suffix.splitn(2, ':');
        let venue = parts.next().unwrap_or_default();
        let symbol = parts.next().unwrap_or_default();
        let cache_key = instance_key(&owner, venue, symbol);
        if eligible.contains(&format!("{}:{}", venue, symbol)) {
            authoritative.insert(cache_key);
            continue;
        }
        document.remove("_id");
        document.remove("owner_uid");
        document.remove("session_key");
        let mut paper: PaperSession = mongodb::bson::from_document(document)
            .map_err(|e| format!("scanner paper retirement decode failed: {e}"))?;
        let cycle_id = paper.cycle_id_owned();
        paper.stop();
        let mut stopped = mongodb::bson::to_document(&paper).map_err(|e| e.to_string())?;
        stopped.insert("owner_uid", &owner);
        stopped.insert("session_key", &key);
        let result = s.paper_sessions.replace_one(
            doc! {"owner_uid":&owner,"session_key":&key,"cycle_id":cycle_id.clone(),"active":true},
            stopped, None,
        ).await.map_err(|e| format!("scanner paper retirement persistence failed: {e}"))?;
        if result.matched_count == 1 {
            crate::handlers::stop_poke_worker_leases(s, &owner, cycle_id.as_deref()).await?;
        }
    }
    s.scanner_paper_sessions.lock().await.retain(|key, _| authoritative.contains(key));
    let active_sessions = s.scanner_paper_sessions.lock().await.iter()
        .map(|(key, paper)| (key.clone(), paper.clone())).collect::<Vec<_>>();
    for (key, paper) in active_sessions {
        let owner = key.split("|").next().unwrap_or_default();
        crate::handlers::ensure_poke_worker_leases(s, owner, &paper).await?;
    }
    Ok(created)
}

pub(crate) async fn process_market_event(
    s: &AppState,
    event: &MarketEvent,
    signal: &Signal,
    owned_worker_keys: &[crate::instrument_workers::InstrumentWorkerKey],
    completed_worker_keys: &[(crate::instrument_workers::InstrumentWorkerKey, crate::instrument_workers::ProviderActivityResult)],
    adaptive_decisions: &BTreeMap<String, crate::adaptive_mechanics::AdaptiveMechanicsDecision>,
) -> Result<(), String> {
    let matching = {
        let sessions = s.scanner_paper_sessions.lock().await;
        sessions.iter().filter_map(|(key, paper)| {
            if !paper.is_active() || paper.is_paused() { return None; }
            let owner = key.split("|").next()?.to_owned();
            let owns = paper.instrument_worker_keys(&owner).iter().any(|worker|
                worker.broker.eq_ignore_ascii_case(&event.venue)
                    && worker.instrument.eq_ignore_ascii_case(&event.symbol)
                    && owned_worker_keys.contains(worker));
            owns.then(|| (key.clone(), owner, paper.clone()))
        }).collect::<Vec<_>>()
    };
    for (key, owner, mut paper) in matching {
        let worker_keys = paper.instrument_worker_keys(&owner);
        let adaptive = adaptive_decisions.get(&key).cloned()
            .or_else(|| paper.adaptive_decision_for_event(event));
        // Generate timing evidence only from the scanner session's own
        // validated decision and the exact provider activity bar closed now.
        // The virtual worker scores it only after a later completed bar.
        let timing_draft = adaptive.as_ref().and_then(|decision| {
            worker_keys.iter().find_map(|worker_key| {
                let completed = completed_worker_keys.iter().find(|(completed_key, result)|
                    completed_key == worker_key
                        && result.bar_completed
                        && result.closed_at_ms == event.ts_ms
                )?;
                paper.poke_timing_prediction_draft(
                    event, decision, completed.1.bar_sequence,
                ).map(|draft| (worker_key.clone(), draft))
            })
        });
        let Some((decision, trade)) = paper.process_event_with_adaptive_decision(
            event, signal, &s.signal_strategy_version, adaptive.as_ref(),
        ) else { continue; };
        crate::handlers::persist_poke_decision_once(s, &owner, &decision).await?;
        if let Some(trade) = trade.as_ref() {
            crate::handlers::persist_poke_trade_once(s, &owner, trade).await?;
        }
        let suffix = key.splitn(2, "|").nth(1).unwrap_or_default();
        let mut parts = suffix.splitn(2, "|");
        let venue = parts.next().unwrap_or_default();
        let symbol = parts.next().unwrap_or_default();
        let persisted_key = session_key(venue, symbol);
        let mut document = mongodb::bson::to_document(&paper).map_err(|e| e.to_string())?;
        document.insert("owner_uid", &owner);
        document.insert("session_key", &persisted_key);
        let cycle_id = document.get("cycle_id").cloned().unwrap_or(mongodb::bson::Bson::Null);
        let result = s.paper_sessions.replace_one(
            doc! {"owner_uid":&owner,"session_key":&persisted_key,"cycle_id":cycle_id,"active":true,"paused":false},
            document, None,
        ).await.map_err(|e| format!("scanner paper event checkpoint failed: {e}"))?;
        if result.matched_count != 1 {
            return Err("scanner paper event was fenced by pause, stop, or replacement".to_owned());
        }
        // The scanner-owned paper ledger is durable before the prediction is
        // attached to its exact virtual worker, preventing a prediction from
        // surviving without its corresponding simulated decision checkpoint.
        if let Some((worker_key, draft)) = timing_draft {
            match s.instrument_workers.record_mechanics_timing_draft(&worker_key, draft).await {
                Ok(true) => {}
                Ok(false) => tracing::debug!(
                    owner=%worker_key.owner, broker=%worker_key.broker,
                    account=%worker_key.account, instrument=%worker_key.instrument,
                    "scanner Poke timing prediction was not attached to its exact completed activity bar"
                ),
                Err(error) => tracing::warn!(
                    owner=%worker_key.owner, broker=%worker_key.broker,
                    account=%worker_key.account, instrument=%worker_key.instrument,
                    %error, "scanner Poke timing prediction checkpoint failed"
                ),
            }
        }
        let mut sessions = s.scanner_paper_sessions.lock().await;
        if let Some(current) = sessions.get(&key) {
            if current.cycle_id_owned() != paper.cycle_id_owned()
                || !current.is_active() || current.persisted_state_is_newer_than(&paper) { continue; }
        }
        sessions.insert(key, paper);
    }
    Ok(())
}

pub(crate) fn spawn_supervisor(s: AppState) {
    tokio::spawn(async move {
        match restore_active(&s).await {
            Ok(restored) => tracing::info!(restored,"scanner-owned paper instances restored"),
            Err(error) => tracing::error!(%error,"scanner paper startup recovery failed"),
        }
        loop {
            match reconcile(&s).await {
                Ok(created) if created > 0 => tracing::info!(created,"scanner-born paper instances started"),
                Ok(_) => {}
                Err(error) => tracing::warn!(%error,"scanner paper supervisor reconciliation failed"),
            }
            tokio::time::sleep(Duration::from_secs(3)).await;
        }
    });
}
