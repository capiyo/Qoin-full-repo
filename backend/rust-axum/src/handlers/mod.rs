#![allow(unused_imports)]
use super::*;
use crate::broker_contract::BrokerAdapter;
use rust_decimal::Decimal;

pub(crate) fn venue_state_key(venue:&str,symbol:&str)->String { format!("{}|{}",venue.trim().to_ascii_lowercase(),symbol.trim().to_ascii_uppercase()) }

fn evidence_readiness_from_adaptive_decision(
    decision: Option<&serde_json::Value>,
) -> crate::adaptive_mechanics::EvidenceReadiness {
    decision
        .and_then(|value| value.get("evidence_readiness"))
        .and_then(|value| serde_json::from_value::<crate::adaptive_mechanics::EvidenceReadiness>(value.clone()).ok())
        .unwrap_or_default()
}

fn ensure_evidence_readiness_payload(payload: &mut serde_json::Value) {
    let Some(object) = payload.as_object_mut() else { return };
    let readiness = object.get("evidence_readiness")
        .filter(|value| !value.is_null())
        .cloned()
        .or_else(|| object.get("vector_trace")
            .and_then(|trace| trace.get("evidence_readiness"))
            .filter(|value| !value.is_null())
            .cloned())
        .or_else(|| object.get("vector_trace")
            .and_then(|trace| trace.get("adaptive_mechanics"))
            .and_then(|adaptive| adaptive.get("evidence_readiness"))
            .filter(|value| !value.is_null())
            .cloned())
        .unwrap_or_else(|| serde_json::to_value(
            crate::adaptive_mechanics::EvidenceReadiness::default()
        ).unwrap_or(serde_json::Value::Null));
    object.insert("evidence_readiness".into(), readiness);
}

/// Read the account/instrument commission component from a bounded Mongo cache,
/// refreshing through the exact owner-scoped provider adapter when stale.
/// Accept only an explicit two-leg taker-bps contract or an exact account-currency
/// per-lot-per-side schedule that can be normalized using a fresh instrument spec.
async fn cached_round_trip_commission_bps(
    state: &AppState,
    key: &crate::instrument_workers::InstrumentWorkerKey,
    reference_price: f64,
    now_ms: i64,
) -> Option<f64> {
    const CACHE_MAX_AGE_MS: i64 = 15 * 60 * 1_000;
    const NEGATIVE_CACHE_MAX_AGE_MS: i64 = 60 * 1_000;
    if now_ms <= 0 {
        return None;
    }
    let cache_id = format!(
        "{}:{}|{}:{}|{}:{}|{}:{}",
        key.owner.len(), key.owner, key.broker.len(), key.broker,
        key.account.len(), key.account, key.instrument.len(), key.instrument,
    );
    let collection = state.database.collection::<Document>("broker_commission_schedule_cache");
    let filter = doc! { "_id": &cache_id };
    if let Ok(Some(cached)) = collection.find_one(filter.clone(), None).await {
        let observed_at_ms = cached.get_i64("observed_at_ms").ok()?;
        let available = cached.get_bool("available").ok()?;
        let max_age_ms = if available { CACHE_MAX_AGE_MS } else { NEGATIVE_CACHE_MAX_AGE_MS };
        if observed_at_ms > 0 && observed_at_ms <= now_ms
            && now_ms.saturating_sub(observed_at_ms) <= max_age_ms
        {
            if available {
                let amount = cached.get_f64("round_trip_commission_bps").ok()?;
                return (amount.is_finite() && amount >= 0.0).then_some(amount);
            }
            return None;
        }
    }

    let registered = state.broker_registry.resolve(&key.broker).ok()?;
    let adapter = match registered.account_scoped_adapter(
        &key.owner, &key.account, &state.database,
    ).await {
        Ok(Some(scoped)) => scoped,
        Ok(None) => registered,
        Err(error) => {
            tracing::debug!(owner=%key.owner, broker=%key.broker, account=%key.account,
                instrument=%key.instrument, %error,
                "owner-scoped commission schedule adapter is unavailable");
            return None;
        }
    };
    let schedule = match adapter.commission_schedule(
        &key.owner, &key.account, &key.instrument,
    ).await {
        Ok(value) => value,
        Err(error) => {
            tracing::debug!(owner=%key.owner, broker=%key.broker, account=%key.account,
                instrument=%key.instrument, %error,
                "provider commission schedule lookup is unavailable");
            None
        }
    };
    let (available, amount_bps, observed_at_ms) = match schedule {
        Some(value)
            if value.commission_type == "round_trip_taker_bps"
                && value.currency.eq_ignore_ascii_case("bps")
                && value.amount >= Decimal::ZERO
                && value.amount.to_string().parse::<f64>().ok()
                    .is_some_and(|amount| amount.is_finite() && amount >= 0.0)
                && value.observed_at_ms > 0
                && value.observed_at_ms <= now_ms
                && now_ms.saturating_sub(value.observed_at_ms) <= CACHE_MAX_AGE_MS =>
        {
            match value.amount.to_string().parse::<f64>() {
                Ok(amount) => (true, amount, value.observed_at_ms),
                Err(_) => (false, 0.0, now_ms),
            }
        }
        Some(value)
            if value.commission_type == "per_lot_per_side"
                && value.amount >= Decimal::ZERO
                && reference_price.is_finite()
                && reference_price > 0.0
                && value.observed_at_ms > 0
                && value.observed_at_ms <= now_ms
                && now_ms.saturating_sub(value.observed_at_ms) <= CACHE_MAX_AGE_MS =>
        {
            let account = adapter.account_snapshot(&key.owner, &key.account).await.ok();
            let instrument = adapter.instrument_spec(&key.owner, &key.account, &key.instrument).await.ok();
            let normalized = match (account, instrument) {
                (Some(account), Some(instrument))
                    if account.broker_id.eq_ignore_ascii_case(&key.broker)
                        && account.account_id == key.account
                        && account.account_currency.eq_ignore_ascii_case(&value.currency)
                        && account.observed_at_ms > 0
                        && account.observed_at_ms <= now_ms
                        && now_ms.saturating_sub(account.observed_at_ms) <= CACHE_MAX_AGE_MS
                        && instrument.broker_id.eq_ignore_ascii_case(&key.broker)
                        && instrument.instrument_id == key.instrument
                        && instrument.quantity_unit == crate::broker_contract::QuantityUnit::Lots
                        && instrument.conversion_rate_observed_at_ms > 0
                        && instrument.conversion_rate_observed_at_ms <= now_ms
                        && now_ms.saturating_sub(instrument.conversion_rate_observed_at_ms) <= CACHE_MAX_AGE_MS =>
                {
                    let price = reference_price.to_string().parse::<Decimal>().ok();
                    price.and_then(|price| instrument.notional_in_account_currency(Decimal::ONE, price).ok())
                        .filter(|notional| *notional > Decimal::ZERO)
                        .and_then(|notional| value.amount.checked_mul(Decimal::from(2))
                            .and_then(|round_trip| round_trip.checked_mul(Decimal::from(10_000)))
                            .and_then(|round_trip| round_trip.checked_div(notional)))
                }
                _ => None,
            };
            match normalized {
                Some(amount) if amount >= Decimal::ZERO
                    && amount.to_string().parse::<f64>().ok().is_some_and(f64::is_finite) =>
                {
                    (true, amount.to_string().parse::<f64>().unwrap_or_default(), value.observed_at_ms)
                }
                _ => (false, 0.0, now_ms),
            }
        }
        // Unsupported provider commission units are negatively cached too;
        // otherwise every market event would repeat the same unsupported lookup.
        Some(_) | None => (false, 0.0, now_ms),
    };
    let update = doc! {
        "$set": {
            "owner_uid": &key.owner,
            "broker_id": &key.broker,
            "account_id": &key.account,
            "instrument_id": &key.instrument,
            "available": available,
            "round_trip_taker_bps": amount_bps,
            "observed_at_ms": observed_at_ms,
            "updated_at_ms": now_ms,
        }
    };
    if let Err(error) = collection.update_one(
        filter, update, Some(mongodb::options::UpdateOptions::builder().upsert(true).build()),
    ).await {
        tracing::debug!(owner=%key.owner, broker=%key.broker, account=%key.account,
            instrument=%key.instrument, %error,
            "provider commission schedule cache checkpoint failed");
    }
    available.then_some(amount_bps)
}

/// Cache only compact, provider-reconciled slippage evidence. A negative result
/// is cached briefly so a missing five-fill sample does not trigger a Mongo scan
/// on every market event.
async fn cached_historical_slippage_bps(
    state: &AppState,
    key: &crate::instrument_workers::InstrumentWorkerKey,
    direction: &str,
    now_ms: i64,
) -> Option<f64> {
    const CACHE_MAX_AGE_MS: i64 = 5 * 60 * 1_000;
    if now_ms <= 0 || !matches!(direction, "BUY" | "SELL") {
        return None;
    }
    let cache_id = format!(
        "{}:{}|{}:{}|{}:{}|{}:{}|{}",
        key.owner.len(), key.owner, key.broker.len(), key.broker,
        key.account.len(), key.account, key.instrument.len(), key.instrument, direction,
    );
    let collection = state.database.collection::<Document>("broker_slippage_evidence_cache");
    let filter = doc! { "_id": &cache_id };
    if let Ok(Some(cached)) = collection.find_one(filter.clone(), None).await {
        let observed_at_ms = cached.get_i64("observed_at_ms").ok()?;
        if observed_at_ms > 0 && observed_at_ms <= now_ms
            && now_ms.saturating_sub(observed_at_ms) <= CACHE_MAX_AGE_MS
        {
            if cached.get_bool("available").ok()? {
                let amount = cached.get_f64("slippage_cost_bps").ok()?;
                return (amount.is_finite() && amount >= 0.0).then_some(amount);
            }
            return None;
        }
    }
    let evidence = match crate::routes::load_historical_slippage_evidence(
        &state.orders, &key.owner, &key.broker, &key.account,
        &key.instrument, direction, now_ms,
    ).await {
        Ok(value) => value,
        Err(error) => {
            tracing::debug!(owner=%key.owner, broker=%key.broker, account=%key.account,
                instrument=%key.instrument, direction, %error,
                "historical broker slippage evidence lookup is unavailable");
            None
        }
    };
    let (available, slippage_cost_bps, sample_count, latest_evidence_ts_ms, evidence_ids) =
        match evidence {
            Some(value) if value.slippage_cost_bps.is_finite()
                && value.slippage_cost_bps >= 0.0
                && value.sample_count >= 5
                && value.latest_evidence_ts_ms > 0
                && value.latest_evidence_ts_ms <= now_ms =>
            {
                (true, value.slippage_cost_bps, value.sample_count as i64,
                    value.latest_evidence_ts_ms, value.evidence_ids)
            }
            _ => (false, 0.0, 0_i64, 0_i64, Vec::<String>::new()),
        };
    let evidence_ids = evidence_ids.into_iter().take(100).map(mongodb::bson::Bson::String)
        .collect::<Vec<_>>();
    let update = doc! {
        "$set": {
            "owner_uid": &key.owner,
            "broker_id": &key.broker,
            "account_id": &key.account,
            "instrument_id": &key.instrument,
            "direction": direction,
            "available": available,
            "slippage_cost_bps": slippage_cost_bps,
            "sample_count": sample_count,
            "latest_evidence_ts_ms": latest_evidence_ts_ms,
            "evidence_ids": evidence_ids,
            "observed_at_ms": now_ms,
        }
    };
    if let Err(error) = collection.update_one(
        filter, update, Some(mongodb::options::UpdateOptions::builder().upsert(true).build()),
    ).await {
        tracing::debug!(owner=%key.owner, broker=%key.broker, account=%key.account,
            instrument=%key.instrument, direction, %error,
            "historical broker slippage cache checkpoint failed");
    }
    available.then_some(slippage_cost_bps)
}




pub(crate) fn validate_investment_plan(request: InvestmentPlanRequest) -> Result<InvestmentPlanRequest, String> {
    let goal = request.goal.trim();
    if goal.is_empty() || goal.chars().count() > 80 { return Err("goal must contain between 1 and 80 characters".into()); }
    if !matches!(request.currency.as_str(), "KES" | "USD" | "EUR" | "GBP") { return Err("currency must be one of KES, USD, EUR, or GBP".into()); }
    if request.monthly_contribution_minor == 0 || request.monthly_contribution_minor > 100_000_000_000 { return Err("monthly contribution exceeds the supported limit".into()); }
    if request.target_amount_minor.is_some_and(|amount| amount == 0 || amount > 10_000_000_000_000) { return Err("target amount must be positive and within the supported limit".into()); }
    if !(1..=600).contains(&request.horizon_months) { return Err("investment horizon must be between 1 and 600 months".into()); }
    Ok(InvestmentPlanRequest { goal: goal.to_owned(), ..request })
}





async fn resolve_owner_paper_account_config(
    s: &AppState,
    config: &crate::paper_session::PaperAccountConfig,
) -> Result<crate::paper_session::PaperAccountConfig, String> {
    let venue = config.venue.trim().to_ascii_lowercase();
    let symbol = config.symbol.trim().to_ascii_uppercase();
    if venue.is_empty() || symbol.is_empty() {
        return Err("paper account requires an exact provider and native instrument symbol".to_owned());
    }
    let document = s.database.collection::<Document>("market_instrument_definitions")
        .find_one(doc! {
            "provider_id": &venue,
            "native_symbol": &symbol,
            "catalogue_status": "TRADING",
            "adaptive_mechanics_status": "canonical_definition_validated"
        }, None).await
        .map_err(|error| format!("validated provider instrument metadata lookup failed for {venue}:{symbol}: {error}"))?
        .ok_or_else(|| format!("validated provider instrument metadata is unavailable for {venue}:{symbol}; Poke execution is blocked"))?;
    let definition: crate::market_instrument::InstrumentDefinition =
        mongodb::bson::from_document(document)
            .map_err(|error| format!("provider instrument metadata is malformed for {venue}:{symbol}: {error}"))?;
    definition.validate_tradable_at(chrono::Utc::now().timestamp_millis())
        .map_err(|error| format!("provider instrument metadata is invalid or no longer tradable for {venue}:{symbol}: {error:?}"))?;
    use sha2::Digest;
    let metadata_bytes = serde_json::to_vec(&definition)
        .map_err(|error| format!("provider instrument metadata fingerprint serialization failed for {venue}:{symbol}: {error}"))?;
    let metadata_fingerprint = hex::encode(sha2::Sha256::digest(&metadata_bytes));
    if !definition.venue_id.eq_ignore_ascii_case(&venue)
        || !definition.native_symbol.eq_ignore_ascii_case(&symbol)
        || definition.instrument_id.trim().is_empty()
    {
        return Err(format!("provider instrument metadata identity does not match {venue}:{symbol}"));
    }
    if definition.inverse || definition.contract_value.is_some() {
        return Err(format!("inverse/face-value contract accounting is not supported by the Poke paper ledger for {venue}:{symbol}"));
    }
    let quantity_step = definition.quantity_step.to_string().parse::<f64>()
        .ok().filter(|value| value.is_finite() && *value > 0.0)
        .ok_or_else(|| format!("provider quantity step is invalid for {venue}:{symbol}"))?;
    let contract_multiplier = definition.contract_multiplier.to_string().parse::<f64>()
        .ok().filter(|value| value.is_finite() && *value > 0.0)
        .ok_or_else(|| format!("provider contract multiplier is invalid for {venue}:{symbol}"))?;
    let (activity_unit, activity_threshold) = definition.activity_config()
        .map_err(|error| format!("provider activity metadata is incomplete for {venue}:{symbol}; Poke execution is blocked: {error}"))?;
    let defaults = crate::providers::default_cost_schedule(&venue, &definition.instrument_id, None)
        .ok_or_else(|| format!("provider cost schedule is unavailable for {venue}:{}; Poke execution is blocked", definition.instrument_id))?;
    // Fee and slippage are persistent paper-account settings, not transient
    // run overrides. Preserve account-level provenance in the stored schedule.
    let mut account_cost_overrides = config.cost_overrides.clone();
    // The explicit owner-entered account fields are authoritative on every
    // reconfiguration; a previous stored override must not shadow a new value.
    account_cost_overrides.commission_bps = Some(config.fee_bps);
    account_cost_overrides.slippage_bps = Some(config.slippage_bps);
    let schedule = crate::providers::cost_schedule::resolve_schedule(
        defaults, Some(&account_cost_overrides), None,
    )?;
    if schedule.funding.availability == crate::providers::cost_schedule::CostAvailability::Unavailable {
        return Err(format!("provider financing/funding costs are unavailable for {venue}:{symbol}; Poke execution is blocked"));
    }
    let funding_interval_ms = definition.funding_interval_ms;
    if schedule.funding.availability == crate::providers::cost_schedule::CostAvailability::Available
        && !funding_interval_ms.is_some_and(|interval| interval > 0)
    {
        return Err(format!("provider funding interval is missing for {venue}:{symbol}; Poke execution is blocked"));
    }
    let mut resolved = config.clone();
    resolved.symbol = symbol.clone();
    resolved.venue = venue.clone();
    resolved.quote_currency = definition.quote_currency.to_ascii_uppercase();
    resolved.contract_multiplier = contract_multiplier;
    resolved.quantity_step = quantity_step;
    resolved.activity_unit = activity_unit;
    resolved.activity_threshold = activity_threshold;
    resolved.funding_interval_ms = funding_interval_ms;
    resolved.cost_overrides = account_cost_overrides;
    resolved.fee_bps = schedule.commission.value
        .ok_or_else(|| format!("provider commission schedule has no usable value for {venue}:{symbol}"))?;
    resolved.slippage_bps = schedule.slippage.value
        .ok_or_else(|| format!("provider slippage schedule has no usable value for {venue}:{symbol}"))?;
    resolved.cost_schedule = Some(schedule);
    resolved.provider_metadata_fingerprint = Some(metadata_fingerprint);
    resolved.validate()?;
    Ok(resolved)
}

fn cost_field_matches(
    left: &crate::providers::cost_schedule::CostField,
    right: &crate::providers::cost_schedule::CostField,
) -> bool {
    left.value == right.value
        && left.availability == right.availability
        && left.source == right.source
        && left.source_reference == right.source_reference
        && left.unit == right.unit
        && left.override_level == right.override_level
}

fn funding_schedule_matches(
    saved: &crate::providers::cost_schedule::CostField,
    resolved: &crate::providers::cost_schedule::CostField,
) -> bool {
    // Once an observed provider funding event is applied, the account snapshot
    // legitimately changes from an assumed provider baseline to a run-level
    // published rate. Do not mistake that evolving ledger state for provider
    // metadata drift and fence the worker after its first funding payment.
    let observed_run_rate = saved.availability == crate::providers::cost_schedule::CostAvailability::Available
        && saved.source == Some(crate::providers::cost_schedule::CostSource::Published)
        && saved.override_level == Some(crate::providers::cost_schedule::CostOverrideLevel::Run)
        && saved.source_reference.as_deref().is_some_and(|value| value.starts_with("https://") && value.contains("; provider event "));
    if observed_run_rate {
        resolved.availability == saved.availability
            && resolved.unit == saved.unit
            && resolved.value.is_some_and(|value| value.is_finite())
    } else {
        cost_field_matches(saved, resolved)
    }
}

fn cost_schedules_match(
    left: Option<&crate::providers::cost_schedule::ProviderCostSchedule>,
    right: Option<&crate::providers::cost_schedule::ProviderCostSchedule>,
) -> bool {
    match (left, right) {
        (None, None) => true,
        (Some(left), Some(right)) => {
            left.provider_id == right.provider_id
                && left.instrument_id == right.instrument_id
                && left.account_id == right.account_id
                && cost_field_matches(&left.commission, &right.commission)
                && cost_field_matches(&left.spread, &right.spread)
                && cost_field_matches(&left.slippage, &right.slippage)
                && funding_schedule_matches(&left.funding, &right.funding)
                && cost_field_matches(&left.initial_margin, &right.initial_margin)
                && cost_field_matches(&left.maintenance_margin, &right.maintenance_margin)
                && cost_field_matches(&left.leverage, &right.leverage)
        }
        _ => false,
    }
}

fn paper_account_metadata_matches(
    configured: &crate::paper_session::PaperAccountConfig,
    resolved: &crate::paper_session::PaperAccountConfig,
) -> bool {
    let close = |left: f64, right: f64| {
        left.is_finite() && right.is_finite()
            && (left - right).abs() <= 1e-10 * left.abs().max(right.abs()).max(1.0)
    };
    configured.provider_metadata_fingerprint.is_some()
        && configured.provider_metadata_fingerprint == resolved.provider_metadata_fingerprint
        && configured.quote_currency.eq_ignore_ascii_case(&resolved.quote_currency)
        && close(configured.contract_multiplier, resolved.contract_multiplier)
        && close(configured.quantity_step, resolved.quantity_step)
        && configured.activity_unit == resolved.activity_unit
        && configured.funding_interval_ms == resolved.funding_interval_ms
        && close(configured.fee_bps, resolved.fee_bps)
        && close(configured.slippage_bps, resolved.slippage_bps)
        && configured.cost_overrides == resolved.cost_overrides
        && cost_schedules_match(configured.cost_schedule.as_ref(), resolved.cost_schedule.as_ref())
        && match (configured.activity_threshold, resolved.activity_threshold) {
            (None, None) => true,
            (Some(left), Some(right)) => close(left, right),
            _ => false,
        }
}

pub(crate) async fn ensure_poke_worker_leases(
    s: &AppState, owner_uid: &str, paper: &PaperSession,
) -> Result<usize, String> {
    // Validate every configured instrument before acquiring any worker lease.
    // A missing/stale definition on the final account must not leave earlier
    // instruments running after the owner-level start/resume request fails.
    let mut resolved_workers = Vec::new();
    for key in paper.instrument_worker_keys(owner_uid) {
        let configured = paper.instrument_account_config(&key)
            .ok_or_else(|| format!("Poke paper account configuration is missing for {}", key.instrument))?;
        let resolved = resolve_owner_paper_account_config(s, &configured).await?;
        if !paper_account_metadata_matches(&configured, &resolved) {
            return Err(format!("provider metadata changed for {}:{}; reconfigure this owner's paper account before Poke can resume", key.broker, key.instrument));
        }
        resolved_workers.push((key, resolved.activity_unit, resolved.activity_threshold));
    }

    let mut started = Vec::new();
    for (key, unit, threshold) in resolved_workers {
        match s.instrument_workers.ensure_poke_worker(key.clone(), unit, threshold).await {
            Ok(was_started) => { if was_started { started.push(key); } }
            Err(error) => {
                for key in started { let _ = s.instrument_workers.stop_worker(&key).await; }
                return Err(format!("Poke instrument worker lease could not be established: {error}"));
            }
        }
    }
    Ok(started.len())
}

pub(crate) async fn stop_poke_worker_leases(
    s: &AppState, owner_uid: &str, cycle_id: Option<&str>,
) -> Result<usize, String> {
    let Some(cycle_id) = cycle_id else { return Ok(0); };
    s.instrument_workers.stop_poke_session_workers(owner_uid, cycle_id).await
}

pub(crate) async fn restore_active_poke_sessions(s: &AppState) -> Result<usize, String> {
    let mut sessions_cursor = s.paper_sessions.find(
        doc! {"session_key":"active","active":true,"owner_uid":{"$type":"string"}},
        None,
    ).await.map_err(|error| format!("active Poke session query failed: {error}"))?;
    let mut restored_sessions = HashMap::<String, PaperSession>::new();
    while let Some(mut document) = sessions_cursor.try_next().await
        .map_err(|error| format!("active Poke session cursor failed: {error}"))? {
        let owner_uid = document.get_str("owner_uid")
            .map_err(|error| format!("active Poke session owner is invalid: {error}"))?
            .to_owned();
        document.remove("_id");
        document.remove("owner_uid");
        document.remove("session_key");
        let session = mongodb::bson::from_document::<PaperSession>(document)
            .map_err(|error| format!("active Poke session for owner {owner_uid} is invalid: {error}"))?;
        restored_sessions.insert(owner_uid, session);
    }

    let mut cycles_cursor = s.operating_cycles.find(
        // Include paused and stopped generations so a crash between the
        // independent cycle and paper-session writes cannot resurrect entries.
        doc! {"cycle_id":"active","owner_uid":{"$type":"string"}},
        None,
    ).await.map_err(|error| format!("active Poke operating-cycle query failed: {error}"))?;
    let mut restored_cycles = HashMap::<String, OperatingCycle>::new();
    while let Some(mut document) = cycles_cursor.try_next().await
        .map_err(|error| format!("active Poke operating-cycle cursor failed: {error}"))? {
        let owner_uid = document.get_str("owner_uid")
            .map_err(|error| format!("active Poke operating-cycle owner is invalid: {error}"))?
            .to_owned();
        document.remove("_id");
        document.remove("owner_uid");
        document.remove("cycle_id");
        let cycle = mongodb::bson::from_document::<OperatingCycle>(document)
            .map_err(|error| format!("active Poke operating cycle for owner {owner_uid} is invalid: {error}"))?;
        restored_cycles.insert(owner_uid, cycle);
    }

    let restored_count = restored_sessions.len();
    {
        let mut sessions = s.active_paper_sessions.lock().await;
        for (owner_uid, session) in restored_sessions {
            sessions.entry(owner_uid).or_insert(session);
        }
    }
    {
        let mut cycles = s.active_cycles.lock().await;
        for (owner_uid, cycle) in restored_cycles {
            cycles.entry(owner_uid).or_insert(cycle);
        }
    }
    let active = s.active_paper_sessions.lock().await.iter()
        .map(|(owner_uid, paper)| (owner_uid.clone(), paper.clone()))
        .collect::<Vec<_>>();
    for (owner_uid, paper) in active {
        let cycle_state = s.active_cycles.lock().await.get(&owner_uid)
            .map(|cycle| { let snapshot = cycle.snapshot(); (snapshot.active, snapshot.paused) });
        let cycle_paused = cycle_state.is_some_and(|(_, paused)| paused);
        let cycle_stopped = cycle_state.is_some_and(|(active, paused)| !active && !paused);
        let cycle_running = cycle_state.is_some_and(|(active, paused)| active && !paused);
        let mut effective_paper = paper.clone();
        if (cycle_state.is_none() || cycle_stopped) && effective_paper.is_running() {
            // A missing/stopped supervisor is not permission to resurrect an
            // owner session. Archive without inventing a close fill.
            effective_paper.stop();
            persist_paper_session(s, &owner_uid, &effective_paper).await?;
            s.active_paper_sessions.lock().await.insert(owner_uid.clone(), effective_paper.clone());
        } else if cycle_paused && !effective_paper.is_paused() && effective_paper.is_running() {
            // The operating-cycle record may have committed its pause just
            // before the paper-session checkpoint. Reconcile that authority
            // into the paper ledger before accepting any further entry signal.
            effective_paper.pause();
            persist_paper_session(s, &owner_uid, &effective_paper).await?;
            s.active_paper_sessions.lock().await.insert(owner_uid.clone(), effective_paper.clone());
        } else if cycle_running && effective_paper.is_paused() {
            // Complete a crash-interrupted resume only when the supervisor's
            // durable authority is already active.
            effective_paper.resume();
            persist_paper_session(s, &owner_uid, &effective_paper).await?;
            s.active_paper_sessions.lock().await.insert(owner_uid.clone(), effective_paper.clone());
        }
        if !effective_paper.is_running() {
            stop_poke_worker_leases(s, &owner_uid, effective_paper.cycle_id_owned().as_deref()).await?;
        } else {
            // Paused workers remain leased and heartbeat so reduce-only and
            // protective paper exits can continue on subsequent provider quotes.
            ensure_poke_worker_leases(s, &owner_uid, &effective_paper).await?;
        }
    }
    Ok(restored_count)
}

async fn reconcile_poke_session_cache(s: &AppState) -> Result<(), String> {
    // Match lifecycle handler lock order (cycles, then paper sessions) so a
    // snapshot read cannot race a start/pause/resume/stop mutation.
    let mut local_cycles = s.active_cycles.lock().await;
    let mut local_papers = s.active_paper_sessions.lock().await;
    let mut paper_cursor = s.paper_sessions.find(
        doc! {"session_key": "active"},
        None,
    ).await.map_err(|error| format!("Poke session reconciliation query failed: {error}"))?;
    let mut authoritative_papers = BTreeMap::new();
    while let Some(mut document) = paper_cursor.try_next().await
        .map_err(|error| format!("Poke session reconciliation cursor failed: {error}"))? {
        let owner_uid = document.get_str("owner_uid")
            .map_err(|error| format!("Poke session document has no owner: {error}"))?.to_owned();
        document.remove("_id");
        document.remove("owner_uid");
        document.remove("session_key");
        let paper: PaperSession = mongodb::bson::from_document(document)
            .map_err(|error| format!("Poke session recovery decode failed for {owner_uid}: {error}"))?;
        authoritative_papers.insert(owner_uid, paper);
    }

    let mut cycle_cursor = s.operating_cycles.find(
        doc! {"cycle_id": "active"},
        None,
    ).await.map_err(|error| format!("Poke operating-cycle reconciliation query failed: {error}"))?;
    let mut authoritative_cycles = BTreeMap::new();
    while let Some(mut document) = cycle_cursor.try_next().await
        .map_err(|error| format!("Poke operating-cycle reconciliation cursor failed: {error}"))? {
        let owner_uid = document.get_str("owner_uid")
            .map_err(|error| format!("Poke operating-cycle document has no owner: {error}"))?.to_owned();
        document.remove("_id");
        document.remove("owner_uid");
        document.remove("cycle_id");
        let cycle: OperatingCycle = mongodb::bson::from_document(document)
            .map_err(|error| format!("Poke operating-cycle recovery decode failed for {owner_uid}: {error}"))?;
        authoritative_cycles.insert(owner_uid, cycle);
    }

    let authoritative_paper_owners = authoritative_papers.keys().cloned()
        .collect::<std::collections::BTreeSet<_>>();
    let authoritative_cycle_owners = authoritative_cycles.keys().cloned()
        .collect::<std::collections::BTreeSet<_>>();
    let mut stop_leases = Vec::new();
    let mut pause_sessions = Vec::new();
    let mut stop_sessions = Vec::new();
    let mut resume_sessions = Vec::new();
    {
        for (owner_uid, paper) in authoritative_papers {
            if let Some(previous) = local_papers.get(&owner_uid) {
                let same_generation = previous.cycle_id_owned() == paper.cycle_id_owned();
                let same_lifecycle = previous.is_active() == paper.is_active()
                    && previous.is_paused() == paper.is_paused();
                if same_generation && same_lifecycle && !paper.persisted_state_is_newer_than(previous) {
                    continue;
                }
                if let Some(old_cycle_id) = previous.cycle_id_owned() {
                    // A pause revokes entry authority but deliberately retains
                    // the worker lease for protective exits. Only a generation
                    // change or a stopped session fences the previous actor.
                    if !same_generation || !paper.is_running() {
                        stop_leases.push((owner_uid.clone(), old_cycle_id));
                    }
                }
            }
            local_papers.insert(owner_uid, paper);
        }
        let stale_owners = local_papers.keys()
            .filter(|owner_uid| !authoritative_paper_owners.contains(*owner_uid))
            .cloned().collect::<Vec<_>>();
        for owner_uid in stale_owners {
            if let Some(previous) = local_papers.remove(&owner_uid) {
                if let Some(old_cycle_id) = previous.cycle_id_owned() {
                    stop_leases.push((owner_uid, old_cycle_id));
                }
            }
        }
    }

    {
        for (owner_uid, cycle) in authoritative_cycles {
            let after = cycle.snapshot();
            if after.paused {
                // Synchronize a cycle-first pause into its paper authority.
                // Keep the worker leased: paused accounts still need quotes for
                // protective exits, while PaperSession.pause() blocks entries.
                if let Some(paper) = local_papers.get_mut(&owner_uid) {
                    if paper.is_running() && !paper.is_paused() {
                        paper.pause();
                        pause_sessions.push((owner_uid.clone(), paper.clone()));
                    }
                }
            } else if !after.active {
                if let Some(paper) = local_papers.get_mut(&owner_uid) {
                    if paper.is_running() {
                        paper.stop();
                        stop_sessions.push((owner_uid.clone(), paper.clone()));
                    }
                    if let Some(cycle_id) = paper.cycle_id_owned() {
                        stop_leases.push((owner_uid.clone(), cycle_id));
                    }
                }
            } else if let Some(paper) = local_papers.get_mut(&owner_uid) {
                if paper.is_running() && paper.is_paused() {
                    // Supervisor resume is durable; complete a paper-session
                    // resume interrupted by a process crash.
                    paper.resume();
                    resume_sessions.push((owner_uid.clone(), paper.clone()));
                }
            }
            local_cycles.insert(owner_uid, cycle);
        }
        let stale_owners = local_cycles.keys()
            .filter(|owner_uid| !authoritative_cycle_owners.contains(*owner_uid))
            .cloned().collect::<Vec<_>>();
        for owner_uid in stale_owners { local_cycles.remove(&owner_uid); }
    }
    // A global paper session without its authoritative operating-cycle
    // document is orphaned; stop it rather than resurrecting a supervisor.
    let orphaned_owners = local_papers.keys()
        .filter(|owner_uid| !authoritative_cycle_owners.contains(*owner_uid))
        .cloned().collect::<Vec<_>>();
    for owner_uid in orphaned_owners {
        if let Some(paper) = local_papers.get_mut(&owner_uid) {
            if paper.is_running() {
                paper.stop();
                stop_sessions.push((owner_uid.clone(), paper.clone()));
            }
            if let Some(cycle_id) = paper.cycle_id_owned() {
                stop_leases.push((owner_uid, cycle_id));
            }
        }
    }
    drop(local_papers);
    drop(local_cycles);

    for (owner_uid, paper) in resume_sessions {
        if let Err(error) = persist_paper_session(s, &owner_uid, &paper).await {
            tracing::warn!(error=%error, owner_uid=%owner_uid,
                "cycle-first Poke resume checkpoint will retry during reconciliation");
        }
    }
    for (owner_uid, paper) in pause_sessions {
        if let Err(error) = persist_paper_session(s, &owner_uid, &paper).await {
            tracing::warn!(error=%error, owner_uid=%owner_uid,
                "cycle-first Poke pause checkpoint will retry during reconciliation");
        }
    }
    for (owner_uid, paper) in stop_sessions {
        if let Err(error) = persist_paper_session(s, &owner_uid, &paper).await {
            tracing::warn!(error=%error, owner_uid=%owner_uid,
                "cycle-first Poke stop archive will retry during reconciliation");
        }
    }
    for (owner_uid, cycle_id) in stop_leases {
        if let Err(error) = stop_poke_worker_leases(s, &owner_uid, Some(&cycle_id)).await {
            tracing::warn!(error=%error, owner_uid=%owner_uid, cycle_id=%cycle_id,
                "Poke stale worker cleanup will retry");
        }
    }
    Ok(())
}

pub(crate) fn spawn_poke_worker_reconciler(s: AppState) {
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(15)).await;
            if let Err(error) = reconcile_poke_session_cache(&s).await {
                tracing::warn!(error=%error, "Poke authoritative session reconciliation failed");
                continue;
            }
            if let Err(error) = reconcile_card_poke_session_cache(&s).await {
                tracing::warn!(error=%error, "instrument-card Poke authoritative session reconciliation failed");
                continue;
            }
            let sessions = s.active_paper_sessions.lock().await.iter()
                .map(|(owner_uid, paper)| (owner_uid.clone(), paper.clone()))
                .collect::<Vec<_>>();
            for (owner_uid, paper) in sessions {
                if !paper.is_running() { continue; }
                if let Err(error) = ensure_poke_worker_leases(&s, &owner_uid, &paper).await {
                    tracing::warn!(error=%error, owner_uid=%owner_uid,
                        "Poke worker lease reconciler will retry after the next heartbeat interval");
                }
            }
            let card_sessions = s.card_poke_sessions.lock().await.iter()
                .map(|(key, paper)| (key.clone(), paper.clone())).collect::<Vec<_>>();
            for (key, paper) in card_sessions {
                let owner = key.split('|').next().unwrap_or_default();
                if paper.is_running() {
                    if let Err(error) = ensure_poke_worker_leases(&s, owner, &paper).await {
                        tracing::warn!(error=%error, owner_uid=%owner, cycle_id=?paper.cycle_id_owned(), "instrument-card Poke worker lease reconciliation will retry");
                    }
                } else if let Err(error) = stop_poke_worker_leases(&s, owner, paper.cycle_id_owned().as_deref()).await {
                    tracing::warn!(error=%error, owner_uid=%owner, "inactive instrument-card Poke lease fencing will retry");
                }
            }
        }
    });
}

pub(crate) async fn ensure_paper_state_loaded(s: &AppState, owner_uid: &str) -> Result<(), StatusCode> {
    // Refresh lifecycle generations from MongoDB on every control request.
    // A replica may have started/stopped/paused a cycle after this process booted.
    let persisted_cycle = s.operating_cycles.find_one(
        doc! {"owner_uid": owner_uid, "cycle_id": "active"}, None,
    ).await.map_err(|error| {
        tracing::error!(error=%error, owner_uid=%owner_uid, "operating cycle refresh failed");
        StatusCode::SERVICE_UNAVAILABLE
    })?;
    let persisted_cycle = match persisted_cycle {
        Some(mut document) => {
            document.remove("_id");
            Some(mongodb::bson::from_document::<OperatingCycle>(document).map_err(|error| {
                tracing::error!(error=%error, owner_uid=%owner_uid, "persisted operating cycle is invalid");
                StatusCode::SERVICE_UNAVAILABLE
            })?)
        }
        None => None,
    };
    {
        let mut cycles = s.active_cycles.lock().await;
        let replace = match (cycles.get(owner_uid), persisted_cycle.as_ref()) {
            (None, Some(_)) => true,
            (Some(current), Some(persisted)) => {
                let current = current.snapshot();
                let persisted = persisted.snapshot();
                current.started_at_ms != persisted.started_at_ms
                    || current.active != persisted.active
                    || current.paused != persisted.paused
                    || serde_json::to_value(&current.config).ok()
                        != serde_json::to_value(&persisted.config).ok()
            }
            _ => false,
        };
        if replace {
            cycles.insert(owner_uid.to_owned(), persisted_cycle.clone().unwrap());
        } else if !cycles.contains_key(owner_uid) {
            cycles.insert(owner_uid.to_owned(), OperatingCycle::default());
        }
    }

    let persisted_paper = s.paper_sessions.find_one(
        doc! {"owner_uid": owner_uid, "session_key": "active"}, None,
    ).await.map_err(|error| {
        tracing::error!(error=%error, owner_uid=%owner_uid, "Poke session refresh failed");
        StatusCode::SERVICE_UNAVAILABLE
    })?;
    let persisted_paper = match persisted_paper {
        Some(mut document) => {
            document.remove("_id");
            document.remove("owner_uid");
            document.remove("session_key");
            Some(mongodb::bson::from_document::<PaperSession>(document).map_err(|error| {
                tracing::error!(error=%error, owner_uid=%owner_uid, "persisted Poke session is invalid");
                StatusCode::SERVICE_UNAVAILABLE
            })?)
        }
        None => None,
    };
    {
        let mut sessions = s.active_paper_sessions.lock().await;
        let replace = match (sessions.get(owner_uid), persisted_paper.as_ref()) {
            (None, Some(_)) => true,
            (Some(current), Some(persisted)) => {
                current.cycle_id_owned() != persisted.cycle_id_owned()
                    || current.is_active() != persisted.is_active()
                    || current.is_paused() != persisted.is_paused()
                    || persisted.persisted_state_is_newer_than(current)
            }
            _ => false,
        };
        if replace {
            sessions.insert(owner_uid.to_owned(), persisted_paper.clone().unwrap());
        } else if !sessions.contains_key(owner_uid) {
            sessions.insert(owner_uid.to_owned(), PaperSession::default());
        }
    }
    Ok(())
}

/// Prevent cumulative intermediate replay snapshots from persisting duplicate fills.
pub(crate) fn should_persist_backtest_run(headers: &HeaderMap) -> bool {
    headers.get("x-qoin-backtest-worker").is_none()
        || headers.get("x-qoin-backtest-persist-fills")
            .and_then(|value| value.to_str().ok()) == Some("true")
}

pub(crate) async fn authenticated_owner_uid(s: &AppState, headers: &HeaderMap) -> Result<String, StatusCode> {
    let owner_uid = qoin_uid_from_headers(s.identity_verifier.as_ref(), headers).await?;
    ensure_user_record(&s.users, &owner_uid).await?;
    Ok(owner_uid)
}

pub(crate) async fn authenticated_owner_uid_or_backtest_worker(s: &AppState, headers: &HeaderMap) -> Result<String, StatusCode> {
    let worker_secret = headers.get("x-qoin-backtest-worker").and_then(|value|value.to_str().ok());
    let worker_owner = headers.get("x-qoin-backtest-owner").and_then(|value|value.to_str().ok());
    if !s.auth_secret.is_empty() && worker_secret == Some(s.auth_secret.as_str()) && worker_owner.is_some_and(|value| !value.trim().is_empty() && value.len() <= 128) {
        let owner_uid = worker_owner.unwrap().to_owned();
        ensure_user_record(&s.users, &owner_uid).await?;
        return Ok(owner_uid);
    }
    authenticated_owner_uid(s, headers).await
}

pub(crate) async fn authenticated_cycle_uid(s: &AppState, headers: &HeaderMap) -> Result<String, StatusCode> {
    let owner_uid = authenticated_owner_uid(s, headers).await?;
    ensure_paper_state_loaded(s, &owner_uid).await?;
    Ok(owner_uid)
}
struct PokeLifecycleLockGuard {
    database: mongodb::Database,
    owner_uid: String,
    token: String,
    released: bool,
}
impl PokeLifecycleLockGuard {
    async fn release(mut self) {
        self.released = true;
        let _ = self.database.collection::<mongodb::bson::Document>("poke_lifecycle_leases")
            .update_one(
                mongodb::bson::doc! {"owner_uid": &self.owner_uid, "lease_owner": &self.token},
                mongodb::bson::doc! {"$set": {"lease_expires_at_ms": 0_i64}},
                None,
            ).await;
    }
}
impl Drop for PokeLifecycleLockGuard {
    fn drop(&mut self) {
        if self.released { return; }
        let database = self.database.clone();
        let owner_uid = self.owner_uid.clone();
        let token = self.token.clone();
        tokio::spawn(async move {
            let _ = database.collection::<mongodb::bson::Document>("poke_lifecycle_leases")
                .update_one(
                    mongodb::bson::doc! {"owner_uid": owner_uid, "lease_owner": token},
                    mongodb::bson::doc! {"$set": {"lease_expires_at_ms": 0_i64}},
                    None,
                ).await;
        });
    }
}

async fn acquire_poke_lifecycle_lock(
    s: &AppState, owner_uid: &str,
) -> Result<PokeLifecycleLockGuard, String> {
    use rand::RngCore;
    let collection = s.database.collection::<mongodb::bson::Document>("poke_lifecycle_leases");
    collection.create_index(
        mongodb::IndexModel::builder()
            .keys(mongodb::bson::doc! {"owner_uid": 1})
            .options(mongodb::options::IndexOptions::builder()
                .unique(true).name(Some("uq_poke_lifecycle_owner".to_owned())).build())
            .build(),
        None,
    ).await.map_err(|error| format!("Poke lifecycle lock index failed: {error}"))?;
    let mut nonce = [0_u8; 16];
    rand::rngs::OsRng.fill_bytes(&mut nonce);
    let token = format!("{}:{}", std::process::id(), hex::encode(nonce));
    let now_ms = chrono::Utc::now().timestamp_millis();
    let result = collection.find_one_and_update(
        mongodb::bson::doc! {
            "owner_uid": owner_uid,
            "$or": [
                {"lease_expires_at_ms": {"$lte": now_ms}},
                {"lease_expires_at_ms": {"$exists": false}},
            ],
        },
        mongodb::bson::doc! {"$set": {
            "owner_uid": owner_uid,
            "lease_owner": &token,
            "lease_expires_at_ms": now_ms.saturating_add(120_000_i64),
            "heartbeat_at_ms": now_ms,
        }},
        mongodb::options::FindOneAndUpdateOptions::builder()
            .upsert(true)
            .return_document(mongodb::options::ReturnDocument::After)
            .build(),
    ).await;
    match result {
        Ok(Some(_)) => Ok(PokeLifecycleLockGuard {
            database: s.database.clone(), owner_uid: owner_uid.to_owned(), token, released: false,
        }),
        Ok(None) => Err("Poke lifecycle lock acquisition returned no lease".to_owned()),
        Err(error) if error.to_string().contains("E11000") || error.to_string().contains("duplicate key") =>
            Err("another replica is already changing this Poke lifecycle".to_owned()),
        Err(error) => Err(format!("Poke lifecycle lock acquisition failed: {error}")),
    }
}

pub(crate) async fn persist_operating_cycle(s: &AppState, owner_uid: &str, cycle: &OperatingCycle) -> Result<(), String> {
    let document = mongodb::bson::to_document(cycle).map_err(|error| error.to_string())?;
    let started_at_ms = document.get("started_at_ms").cloned()
        .ok_or_else(|| "Poke cycle lifecycle generation is missing".to_owned())?;
    let active = document.get_bool("active").unwrap_or(false);
    let paused = document.get_bool("paused").unwrap_or(false);
    let existing = s.operating_cycles.find_one(
        doc! {"owner_uid": owner_uid, "cycle_id": "active"},
        Some(FindOneOptions::builder().projection(doc! {"started_at_ms": 1, "active": 1}).build()),
    ).await.map_err(|error| format!("Poke cycle generation lookup failed: {error}"))?;
    if existing.is_none() {
        if active {
            return Err("active Poke cycle has no persisted lifecycle generation".to_owned());
        }
        let mut initial = document.clone();
        initial.insert("owner_uid", owner_uid);
        initial.insert("cycle_id", "active");
        let options = UpdateOptions::builder().upsert(true).build();
        s.operating_cycles.update_one(
            doc! {"owner_uid": owner_uid, "cycle_id": "active"},
            doc! {"$set": initial}, Some(options),
        ).await.map_err(|error| format!("Poke cycle configuration persistence failed: {error}"))?;
        return Ok(());
    }
    if existing.as_ref().is_some_and(|stored| stored.get("started_at_ms") != Some(&started_at_ms)) {
        return Err("Poke cycle lifecycle update was fenced by a different generation".to_owned());
    }
    let mut filter = doc! {
        "owner_uid": owner_uid, "cycle_id": "active", "started_at_ms": &started_at_ms,
    };
    if active {
        filter.insert("$or", mongodb::bson::Bson::Array(vec![
            mongodb::bson::Bson::Document(doc! {"active": true}),
            mongodb::bson::Bson::Document(doc! {"active": false, "paused": true}),
        ]));
    } else if paused {
        // A pause transition is valid only from a currently active cycle;
        // stale pause requests cannot mutate a stopped generation.
        filter.insert("active", true);
    }
    let metadata = doc! {
        "owner_uid": owner_uid, "cycle_id": "active", "started_at_ms": started_at_ms,
        "config": document.get("config").cloned().unwrap_or(mongodb::bson::Bson::Null),
        "active": active, "paused": paused,
    };
    let result = s.operating_cycles.update_one(
        filter, doc! {"$set": metadata}, None,
    ).await.map_err(|error| format!("Poke cycle lifecycle persistence failed: {error}"))?;
    if result.matched_count != 1 {
        return Err("Poke cycle lifecycle was fenced by a stop or generation change".to_owned());
    }
    Ok(())
}

async fn persist_new_operating_cycle(
    s: &AppState, owner_uid: &str, cycle: &OperatingCycle,
) -> Result<(), String> {
    let mut document = mongodb::bson::to_document(cycle).map_err(|error| error.to_string())?;
    document.insert("owner_uid", owner_uid);
    document.insert("cycle_id", "active");
    if !document.get_bool("active").unwrap_or(false) {
        return Err("new Poke cycle must be active".to_owned());
    }
    let existing = s.operating_cycles.find_one(
        doc! {"owner_uid": owner_uid, "cycle_id": "active"},
        Some(FindOneOptions::builder().projection(doc! {"started_at_ms": 1, "active": 1}).build()),
    ).await.map_err(|error| format!("Poke cycle replacement lookup failed: {error}"))?;
    if let Some(stored) = existing {
        if stored.get_bool("active").unwrap_or(false) {
            return Err("another active Poke operating cycle already exists".to_owned());
        }
        let mut filter = doc! {
            "owner_uid": owner_uid, "cycle_id": "active",
            "$or": [{"active": false}, {"active": {"$exists": false}}],
        };
        if let Some(previous_generation) = stored.get("started_at_ms") {
            filter.insert("started_at_ms", previous_generation.clone());
        }
        let result = s.operating_cycles.update_one(
            filter, doc! {"$set": document}, None,
        ).await.map_err(|error| format!("Poke cycle generation replacement failed: {error}"))?;
        if result.matched_count != 1 {
            return Err("Poke operating cycle generation changed before replacement".to_owned());
        }
    } else {
        let options = UpdateOptions::builder().upsert(true).build();
        s.operating_cycles.update_one(
            doc! {"owner_uid": owner_uid, "cycle_id": "active"},
            doc! {"$set": document},
            Some(options),
        ).await.map_err(|error| format!("Poke cycle creation failed: {error}"))?;
    }
    Ok(())
}

async fn persist_operating_cycle_observation(
    s: &AppState, owner_uid: &str, cycle: &OperatingCycle,
) -> Result<(), String> {
    let mut document = mongodb::bson::to_document(cycle)
        .map_err(|error| format!("Poke observation checkpoint serialization failed: {error}"))?;
    let started_at_ms = document.get("started_at_ms").cloned()
        .ok_or_else(|| "Poke observation checkpoint has no lifecycle generation".to_owned())?;
    for field in ["config", "started_at_ms", "active", "paused"] {
        document.remove(field);
    }
    let result = s.operating_cycles.update_one(
        doc! {"owner_uid": owner_uid, "cycle_id": "active",
            "started_at_ms": started_at_ms, "active": true, "paused": false},
        doc! {"$set": document},
        None,
    ).await.map_err(|error| format!("Poke observation checkpoint persistence failed: {error}"))?;
    if result.matched_count != 1 {
        return Err("Poke observation checkpoint was fenced by a lifecycle transition".to_owned());
    }
    Ok(())
}

pub(crate) async fn persist_paper_session(s: &AppState, owner_uid: &str, session: &PaperSession) -> Result<(), String> {
    let mut document = mongodb::bson::to_document(session).map_err(|error| error.to_string())?;
    document.insert("owner_uid", owner_uid);
    document.insert("session_key", "active");
    let cycle_id = document.get("cycle_id").cloned().unwrap_or(mongodb::bson::Bson::Null);
    let session_active = document.get_bool("active").unwrap_or(false);
    let session_paused = document.get_bool("paused").unwrap_or(false);
    let existing = s.paper_sessions.find_one(
        doc! {"owner_uid": owner_uid, "session_key": "active"},
        Some(FindOneOptions::builder().projection(doc! {"cycle_id": 1, "active": 1}).build()),
    ).await.map_err(|error| format!("Poke session generation lookup failed: {error}"))?;
    let same_cycle = existing.as_ref().is_some_and(|stored|
        stored.get("cycle_id") == Some(&cycle_id)
    );
    if !same_cycle {
        return Err("Poke lifecycle update was fenced by a different session generation".to_owned());
    }
    let stored_active = existing.as_ref().and_then(|stored| stored.get_bool("active").ok()).unwrap_or(false);
    if !stored_active {
        if !session_active && !session_paused {
            return Ok(()); // idempotent repeated stop for this exact generation
        }
        return Err("Poke lifecycle update cannot resurrect an inactive session generation".to_owned());
    }
    // Pause persists the latest learner checkpoint while retaining its worker
    // lease for protective exits. Stop releases the lease after archiving state.
    let mut fields = doc! {
        "owner_uid": owner_uid, "session_key": "active",
        "cycle_id": cycle_id.clone(), "active": session_active, "paused": session_paused,
    };
    if session_paused || !session_active {
        let adaptive_fields = [
            "adaptive_schema", "adaptive_learner", "adaptive_edge", "adaptive_edge_history",
            "latest_adaptive_summary", "latest_adaptive_decision_ts_ms", "latest_adaptive_decision_event_id",
            "last_adaptive_checkpoint_ts_ms", "last_adaptive_tick_event_time_ms", "last_adaptive_price",
        ];
        if let Some(accounts) = document.get_document("accounts").ok() {
            for (account_key, account_value) in accounts.iter() {
                if let Some(account) = account_value.as_document() {
                    for field in adaptive_fields {
                        if let Some(value) = account.get(field) {
                            fields.insert(format!("accounts.{account_key}.{field}"), value.clone());
                        }
                    }
                }
            }
        }
    }
    let filter = doc! {
        "owner_uid": owner_uid, "session_key": "active", "cycle_id": &cycle_id, "active": true,
    };
    let result = s.paper_sessions.update_one(
        filter, doc! {"$set": fields}, None,
    ).await.map_err(|error| format!("Poke session lifecycle persistence failed: {error}"))?;
    if result.matched_count != 1 {
        return Err("Poke session lifecycle was fenced by a stop or generation change".to_owned());
    }
    Ok(())
}

/// Replace an inactive session only when starting a genuinely new cycle. This
/// operation is intentionally separate from pause/resume/stop persistence so
/// a stale lifecycle request can never resurrect an older cycle generation.
pub(crate) async fn persist_new_paper_session(
    s: &AppState, owner_uid: &str, session: &PaperSession,
) -> Result<(), String> {
    let mut document = mongodb::bson::to_document(session).map_err(|error| error.to_string())?;
    document.insert("owner_uid", owner_uid);
    document.insert("session_key", "active");
    if !document.get_bool("active").unwrap_or(false) {
        return Err("new Poke session must be active".to_owned());
    }
    let existing = s.paper_sessions.find_one(
        doc! {"owner_uid": owner_uid, "session_key": "active"},
        Some(FindOneOptions::builder().projection(doc! {"cycle_id": 1, "active": 1}).build()),
    ).await.map_err(|error| format!("Poke session replacement lookup failed: {error}"))?;
    if let Some(stored) = existing {
        if stored.get_bool("active").unwrap_or(false) {
            return Err("another active Poke cycle already owns this user session".to_owned());
        }
        let mut filter = doc! {
            "owner_uid": owner_uid, "session_key": "active",
            "$or": [{"active": false}, {"active": {"$exists": false}}],
        };
        if let Some(previous_cycle_id) = stored.get("cycle_id") {
            filter.insert("cycle_id", previous_cycle_id.clone());
        }
        let result = s.paper_sessions.update_one(
            filter, doc! {"$set": document}, None,
        ).await.map_err(|error| format!("Poke session generation replacement failed: {error}"))?;
        if result.matched_count != 1 {
            return Err("Poke session generation changed before replacement".to_owned());
        }
    } else {
        let options = UpdateOptions::builder().upsert(true).build();
        s.paper_sessions.update_one(
            doc! {"owner_uid": owner_uid, "session_key": "active"},
            doc! {"$set": document},
            Some(options),
        ).await.map_err(|error| format!("Poke session creation failed: {error}"))?;
    }
    Ok(())
}

pub(crate) async fn persist_paper_account_checkpoint(
    s: &AppState,
    owner_uid: &str,
    session: &PaperSession,
    event: &MarketEvent,
) -> Result<(), String> {
    let cycle_id = session.cycle_id_owned()
        .ok_or_else(|| "active Poke account checkpoint has no cycle identity".to_owned())?;
    let account_key = format!("{}::{}", event.venue, event.symbol);
    if account_key.contains('.') || account_key.contains('$') {
        return Err("Poke account key is not safe for an atomic MongoDB field path".to_owned());
    }
    let serialized = mongodb::bson::to_document(session)
        .map_err(|error| format!("Poke account checkpoint serialization failed: {error}"))?;
    let account = serialized.get_document("accounts")
        .and_then(|accounts| accounts.get_document(&account_key))
        .map_err(|error| format!("Poke account checkpoint is missing its exact instrument: {error}"))?;
    let adaptive_fields = [
        "adaptive_schema", "adaptive_learner", "adaptive_edge", "adaptive_edge_history",
        "latest_adaptive_summary", "latest_adaptive_decision_ts_ms", "latest_adaptive_decision_event_id",
        "last_adaptive_checkpoint_ts_ms", "last_adaptive_tick_event_time_ms",
        "last_adaptive_price",
    ];
    let mut fields = Document::new();
    for (field, value) in account.iter() {
        if !adaptive_fields.contains(&field.as_str()) {
            fields.insert(format!("accounts.{account_key}.{field}"), value.clone());
        }
    }
    // The owner/cycle predicate fences lifecycle changes; the per-account
    // event watermark additionally serializes replicas. A stale worker cannot
    // overwrite a newer ledger after it has lost a race to another replica.
    let account_path = format!("accounts.{account_key}");
    let timestamp_path = format!("{account_path}.last_event_ts_ms");
    let last_event_id_path = format!("{account_path}.last_event_id");
    let session_paused = session.is_paused();
    let mut missing_watermark = Document::new();
    missing_watermark.insert(timestamp_path.clone(), doc! {"$exists": false});
    let mut older_watermark = Document::new();
    older_watermark.insert(timestamp_path.clone(), doc! {"$lt": event.ts_ms});
    let mut same_timestamp_sibling = Document::new();
    same_timestamp_sibling.insert(timestamp_path, event.ts_ms);
    let mut filter = doc! {"owner_uid": owner_uid, "session_key": "active",
        "cycle_id": &cycle_id, "active": true, "paused": session_paused};
    // Event IDs, not lexical ordering, define idempotency. Distinct provider
    // events at one timestamp must both persist, while any redelivery remains
    // blocked even when later same-time siblings have already advanced the row.
    // Preserve duplicate protection for pre-cursor checkpoints during rollout.
    filter.insert(last_event_id_path, doc! {"$ne": &event.event_id});
    filter.insert("$or", mongodb::bson::Bson::Array(vec![
        mongodb::bson::Bson::Document(missing_watermark),
        mongodb::bson::Bson::Document(older_watermark),
        mongodb::bson::Bson::Document(same_timestamp_sibling),
    ]));
    let mut update = doc! {"$set": fields};
    let result = s.paper_sessions.update_one(filter, update, None).await;
    if matches!(&result, Ok(write) if write.matched_count == 1) {
        return Ok(());
    }

    // A network timeout can make a successful write look ambiguous. Treat an
    // exact already-committed event as success, but never accept a newer or
    // different watermark as evidence that this event's account mutation ran.
    let stored = s.paper_sessions.find_one(
        doc! {"owner_uid": owner_uid, "session_key": "active", "cycle_id": &cycle_id},
        None,
    ).await.map_err(|error| format!("Poke ambiguous checkpoint reconciliation failed: {error}"))?;
    let already_applied = stored.as_ref()
        .and_then(|document| document.get_document("accounts").ok())
        .and_then(|accounts| accounts.get_document(&account_key).ok())
        .is_some_and(|account| {
            account.get_i64("last_event_ts_ms").ok() == Some(event.ts_ms)
                && account.get_str("last_event_id").ok() == Some(event.event_id.as_str())
        });
    if already_applied { return Ok(()); }
    match result {
        Err(write_error) => Err(format!(
            "Poke instrument checkpoint write is ambiguous ({write_error}); exact event was not confirmed"
        )),
        Ok(_) => Err("Poke account checkpoint was fenced by a newer event or revoked session authority".to_owned()),
    }
}
async fn claim_poke_adaptive_event(
    s: &AppState, owner_uid: &str, session_key: &str, cycle_id: &str,
    stage: &str, event: &MarketEvent,
) -> Result<bool, String> {
    // A provider event may require multiple durable effects. Keep each stage's
    // idempotency identity separate so a paper-ledger claim cannot suppress
    // its adaptive-checkpoint claim (or vice versa).
    let identity = doc! {
        "owner_uid":owner_uid,"session_key":session_key,"cycle_id":cycle_id,
        "stage":stage,"venue":&event.venue,"symbol":&event.symbol,"event_id":&event.event_id,
    };
    let mut row = identity.clone();
    row.insert("status","pending");
    row.insert("event_ts_ms",event.ts_ms);
    row.insert("created_at",mongodb::bson::DateTime::now());
    match s.paper_session_adaptive_events.insert_one(row,None).await {
        Ok(_) => Ok(true),
        Err(error) if error.to_string().contains("E11000") => {
            let existing = s.paper_session_adaptive_events.find_one(identity,None).await
                .map_err(|read| format!("Poke adaptive event ledger reconciliation failed: {read}"))?
                .ok_or_else(|| "Poke adaptive event ledger duplicate disappeared".to_owned())?;
            match existing.get_str("status").unwrap_or("pending") {
                "applied" | "skipped" => Ok(false),
                _ => Ok(true),
            }
        }
        Err(error) => Err(format!("Poke adaptive event ledger claim failed: {error}")),
    }
}
async fn finish_poke_adaptive_event(
    s: &AppState, owner_uid: &str, session_key: &str, cycle_id: &str,
    stage: &str, event: &MarketEvent, status: &str,
) -> Result<(), String> {
    s.paper_session_adaptive_events.update_one(
        doc! {"owner_uid":owner_uid,"session_key":session_key,"cycle_id":cycle_id,
            "stage":stage,"venue":&event.venue,"symbol":&event.symbol,"event_id":&event.event_id,"status":"pending"},
        doc! {"$set":{"status":status,"completed_at":mongodb::bson::DateTime::now()}},None,
    ).await.map_err(|error| format!("Poke adaptive event ledger completion failed: {error}"))?;
    Ok(())
}
pub(crate) async fn persist_poke_adaptive_checkpoint(
    s: &AppState,
    owner_uid: &str,
    session: &PaperSession,
    event: &MarketEvent,
) -> Result<(), String> {
    let cycle_id = session.cycle_id_owned()
        .ok_or_else(|| "Poke adaptive checkpoint has no cycle identity".to_owned())?;
    if !claim_poke_adaptive_event(s, owner_uid, "active", &cycle_id, "adaptive_checkpoint", event).await? {
        return Ok(());
    }
    let account_key = format!("{}::{}", event.venue, event.symbol);
    let serialized = mongodb::bson::to_document(session)
        .map_err(|error| format!("Poke adaptive checkpoint serialization failed: {error}"))?;
    let account = serialized.get_document("accounts")
        .and_then(|accounts| accounts.get_document(&account_key))
        .map_err(|error| format!("Poke adaptive checkpoint is missing its exact instrument: {error}"))?;
    let adaptive_fields = [
        "adaptive_schema", "adaptive_learner", "adaptive_edge", "adaptive_edge_history",
        "latest_adaptive_summary", "latest_adaptive_decision",
        "latest_adaptive_decision_ts_ms", "latest_adaptive_decision_event_id",
        "last_adaptive_checkpoint_ts_ms", "last_adaptive_tick_event_time_ms",
        "last_adaptive_price",
    ];
    let mut fields = Document::new();
    for field in adaptive_fields {
        if let Some(value) = account.get(field) {
            fields.insert(format!("accounts.{account_key}.{field}"), value.clone());
        }
    }
    fields.insert(
        format!("accounts.{account_key}.last_adaptive_checkpoint_event_id"),
        event.event_id.clone(),
    );
    let tick_path = format!("accounts.{account_key}.last_adaptive_tick_event_time_ms");
    let checkpoint_path = format!("accounts.{account_key}.last_adaptive_checkpoint_ts_ms");
    let mut missing_tick = Document::new();
    missing_tick.insert(tick_path.clone(), doc! {"$exists": false});
    let mut older_tick = Document::new();
    older_tick.insert(tick_path.clone(), doc! {"$lt": event.ts_ms});
    let mut same_tick_uncheckpointed = Document::new();
    same_tick_uncheckpointed.insert(tick_path, event.ts_ms);
    let mut checkpoint_older = Document::new();
    checkpoint_older.insert(checkpoint_path.clone(), doc! {"$lt": event.ts_ms});
    let mut checkpoint_missing = Document::new();
    checkpoint_missing.insert(checkpoint_path.clone(), doc! {"$exists": false});
    // A checkpoint at this timestamp is already authoritative. Allowing a
    // second same-timestamp writer through this branch lets a stale in-memory
    // learner snapshot replace the first writer's newer state. Event identity
    // is not an ordering relation, so only a strictly older/missing durable
    // checkpoint may be advanced here.
    same_tick_uncheckpointed.insert("$or", mongodb::bson::Bson::Array(vec![
        mongodb::bson::Bson::Document(checkpoint_older),
        mongodb::bson::Bson::Document(checkpoint_missing),
    ]));
    let mut filter = doc! {"owner_uid": owner_uid, "session_key": "active",
        "cycle_id": &cycle_id, "active": true, "paused": {"$ne": true}};
    filter.insert("$or", mongodb::bson::Bson::Array(vec![
        mongodb::bson::Bson::Document(missing_tick),
        mongodb::bson::Bson::Document(older_tick),
        mongodb::bson::Bson::Document(same_tick_uncheckpointed),
    ]));
    let mut update = doc! {"$set": fields};
    let result = s.paper_sessions.update_one(filter, update, None).await;
    if matches!(&result, Ok(write) if write.matched_count == 1) {
        finish_poke_adaptive_event(s, owner_uid, "active", &cycle_id, "adaptive_checkpoint", event, "applied").await?;
        return Ok(());
    }
    // Reconcile an ambiguous retry by exact source identity. A later learner
    // checkpoint is never accepted as proof that this event was persisted.
    let stored = s.paper_sessions.find_one(
        doc! {"owner_uid": owner_uid, "session_key": "active", "cycle_id": &cycle_id},
        None,
    ).await.map_err(|error| format!("Poke adaptive checkpoint reconciliation failed: {error}"))?;
    let already_applied = stored.as_ref()
        .and_then(|document| document.get_document("accounts").ok())
        .and_then(|accounts| accounts.get_document(&account_key).ok())
        .is_some_and(|account| {
            account.get_i64("last_adaptive_checkpoint_ts_ms").ok() == Some(event.ts_ms)
                && ((account.get_str("last_adaptive_checkpoint_event_id").ok()
                    == Some(event.event_id.as_str()))
)
        });
    if already_applied {
        finish_poke_adaptive_event(s, owner_uid, "active", &cycle_id, "adaptive_checkpoint", event, "applied").await?;
        return Ok(());
    }
    if stored.as_ref().and_then(|document| document.get_document("accounts").ok())
        .and_then(|accounts| accounts.get_document(&account_key).ok())
        .and_then(|account| account.get_i64("last_adaptive_checkpoint_ts_ms").ok())
        .is_some_and(|watermark| watermark >= event.ts_ms) {
        finish_poke_adaptive_event(s, owner_uid, "active", &cycle_id, "adaptive_checkpoint", event, "skipped").await?;
    }
    match result {
        Err(write_error) => Err(format!(
            "Poke adaptive checkpoint write is ambiguous ({write_error}); exact tick was not confirmed"
        )),
        Ok(_) => Err("Poke adaptive checkpoint was fenced by a newer tick or revoked session authority".to_owned()),
    }
}

pub(crate) async fn archive_paper_session(
    s: &AppState,
    owner_uid: &str,
    session: &PaperSession,
) -> Result<(), String> {
    let Some(cycle_id) = session.cycle_id() else { return Ok(()); };
    let archived_session = match s.paper_sessions.find_one(
        doc! {"owner_uid": owner_uid, "session_key": "active", "cycle_id": cycle_id},
        None,
    ).await.map_err(|error| format!("Poke archive source lookup failed: {error}"))? {
        Some(mut stored) => {
            stored.remove("_id");
            stored.remove("owner_uid");
            stored.remove("session_key");
            mongodb::bson::from_document::<PaperSession>(stored)
                .map_err(|error| format!("persisted Poke archive source is invalid: {error}"))?
        }
        None => session.clone(),
    };
    let mut document = mongodb::bson::to_document(&archived_session.snapshot())
        .map_err(|error| error.to_string())?;
    document.insert("owner_uid", owner_uid);
    document.insert("cycle_id", cycle_id);
    document.insert("archived_at", mongodb::bson::DateTime::now());
    let filter = doc! {"owner_uid":owner_uid,"cycle_id":cycle_id};
    let update = doc! {"$setOnInsert":document};
    let options = UpdateOptions::builder().upsert(true).build();
    s.paper_session_runs.update_one(filter, update, Some(options)).await
        .map_err(|error| error.to_string())?;
    Ok(())
}

pub(crate) async fn persist_poke_decision_once(
    s: &AppState,
    owner_uid: &str,
    record: &crate::paper_session::PaperMirrorRecord,
) -> Result<(), String> {
    let mut document = mongodb::bson::to_document(record).map_err(|error| error.to_string())?;
    document.insert("owner_uid", owner_uid);
    document.insert("stored_at", mongodb::bson::DateTime::now());
    let filter = doc! {"owner_uid":owner_uid,"cycle_id":&record.cycle_id,"venue":&record.venue,"symbol":&record.symbol,"event_id":&record.event_id};
    let update = doc! {"$setOnInsert":document};
    let options = UpdateOptions::builder().upsert(true).build();
    if let Err(write_error) = s.paper_session_decisions.update_one(filter.clone(), update, Some(options)).await {
        // Duplicate-key races and network timeouts are ambiguous with
        // insert-once writes. Confirm the exact owner/cycle/instrument/event
        // identity before treating the operation as successfully committed.
        match s.paper_session_decisions.find_one(filter, None).await {
            Ok(Some(_)) => return Ok(()),
            Ok(None) => return Err(format!("Poke decision history write failed: {write_error}")),
            Err(read_error) => return Err(format!(
                "Poke decision history write is ambiguous ({write_error}); reconciliation failed: {read_error}"
            )),
        }
    }
    Ok(())
}

pub(crate) async fn persist_poke_trade_once(
    s: &AppState,
    owner_uid: &str,
    record: &crate::paper_session::PaperTradeRecord,
) -> Result<(), String> {
    let mut document = mongodb::bson::to_document(record).map_err(|error| error.to_string())?;
    document.insert("owner_uid", owner_uid);
    document.insert("stored_at", mongodb::bson::DateTime::now());
    let filter = doc! {"owner_uid":owner_uid,"cycle_id":&record.cycle_id,"venue":&record.venue,"symbol":&record.symbol,"exit_event_id":&record.exit_event_id};
    let update = doc! {"$setOnInsert":document};
    let options = UpdateOptions::builder().upsert(true).build();
    if let Err(write_error) = s.paper_session_trades.update_one(filter.clone(), update, Some(options)).await {
        match s.paper_session_trades.find_one(filter, None).await {
            Ok(Some(_)) => return Ok(()),
            Ok(None) => return Err(format!("Poke trade history write failed: {write_error}")),
            Err(read_error) => return Err(format!(
                "Poke trade history write is ambiguous ({write_error}); reconciliation failed: {read_error}"
            )),
        }
    }
    Ok(())
}

pub(crate) async fn get_market_horizons(State(s): State<AppState>, Query(query): Query<MarketHorizonQuery>) -> impl IntoResponse {
    let symbol = query.symbol.unwrap_or_default().trim().to_ascii_uppercase();
    let venue_id = query.venue_id.unwrap_or_default().trim().to_ascii_lowercase();
    if symbol.is_empty() || symbol.len() > 64 {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"symbol must contain 1 to 64 characters"})));
    }
    if venue_id.is_empty() || venue_id.len() > 64 {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"canonical venue_id must contain 1 to 64 characters"})));
    }
    let min_events = query.min_events.unwrap_or(20);
    if !(5..=10_000).contains(&min_events) {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"min_events must be between 5 and 10000"})));
    }
    let decision_ts_ms = chrono::Utc::now().timestamp_millis();
    let cutoff_ts_ms = decision_ts_ms - (Horizon::OneWeek.duration_seconds() as i64 * 1_000);
    let options = FindOptions::builder().sort(doc! {"ts_ms":-1}).limit(50_000).build();
    let filter = doc! {"symbol":&symbol,"venue":&venue_id,"ts_ms":{"$gte":cutoff_ts_ms,"$lte":decision_ts_ms}};
    let cursor = match s.events.find(filter, Some(options)).await {
        Ok(cursor) => cursor,
        Err(error) => {
            tracing::error!(symbol=%symbol,venue_id=%venue_id,error=%error,"multi-horizon event query failed");
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"market event storage unavailable"})));
        }
    };
    let documents: Vec<Document> = match cursor.try_collect().await {
        Ok(documents) => documents,
        Err(error) => {
            tracing::error!(symbol=%symbol,venue_id=%venue_id,error=%error,"multi-horizon event cursor failed");
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"market event retrieval failed"})));
        }
    };
    let event_limit_reached = documents.len() >= 50_000;
    let event_documents = documents.len();
    let events: Vec<HorizonMarketEvent> = documents.into_iter().filter_map(|mut document| {
        document.remove("_id");
        mongodb::bson::from_document(document).ok()
    }).collect();
    let invalid_event_documents = event_documents.saturating_sub(events.len());
    let horizons = [
        Horizon::OneMinute, Horizon::FiveMinutes, Horizon::FifteenMinutes, Horizon::ThirtyMinutes,
        Horizon::OneHour, Horizon::FourHours, Horizon::OneDay, Horizon::OneWeek,
    ];
    let mut observations: Vec<_> = horizons.iter()
        .map(|horizon| aggregate_horizon(&events, *horizon, decision_ts_ms, min_events))
        .collect();
    if event_limit_reached {
        for observation in &mut observations {
            observation.ready = false;
            observation.reasons.push("50,000-event query safety cap reached; signal suppressed because the historical window may be truncated".to_owned());
        }
    }
    if invalid_event_documents > 0 {
        for observation in &mut observations {
            observation.ready = false;
            observation.reasons.push(format!("{invalid_event_documents} stored event documents could not be decoded; signal suppressed"));
        }
    }
    let inputs: Vec<HorizonInput> = observations.iter().filter(|item| item.ready).map(|item| HorizonInput {
        horizon:item.horizon, observation:item.observation, config:EngineConfig::default(),
        strategy_version:s.signal_strategy_version.clone(), has_open_position:false,
    }).collect();
    let signals = if inputs.is_empty() { None } else {
        match evaluate_multi_horizon(&inputs) {
            Ok(result) => Some(result),
            Err(error) => {
                tracing::error!(symbol=%symbol,venue_id=%venue_id,error=%error,"multi-horizon signal evaluation failed");
                return (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({"error":"signal evaluation failed"})));
            }
        }
    };
    (StatusCode::OK, Json(serde_json::json!({
        "symbol":symbol,"venue_id":venue_id,"decision_ts_ms":decision_ts_ms,
        "events_loaded":events.len(),"event_documents":event_documents,
        "invalid_event_documents":invalid_event_documents,"event_limit_reached":event_limit_reached,
        "mode":"research_only","observations":observations,"signals":signals,
        "note":"Each horizon uses its own trailing event window for this exact venue and symbol. Missing trade or order-book evidence prevents a horizon from producing a signal. Missing funding, open interest and basis remain unavailable or neutral; they are never fabricated. Consensus is descriptive research metadata, not an order or allocation."
    })))
}


/// Multi-horizon analysis is an isolated research endpoint. It is not
/// consumed by live state-paced ingestion and cannot authorize broker orders.
pub(crate) async fn evaluate_multi_horizon_inputs(Json(inputs): Json<Vec<HorizonInput>>) -> impl IntoResponse {
    if inputs.is_empty() || inputs.len() > 8 {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"between 1 and 8 unique horizon inputs are required","mode":"research_only","live_decision_authority":false,"orders_authorized":false})));
    }
    match evaluate_multi_horizon(&inputs) {
        Ok(result) => {
            let mut payload=serde_json::to_value(result).unwrap_or_default();
            if let Some(object)=payload.as_object_mut() {
                object.insert("mode".into(),serde_json::json!("research_only"));
                object.insert("live_decision_authority".into(),serde_json::json!(false));
                object.insert("orders_authorized".into(),serde_json::json!(false));
            }
            (StatusCode::OK,Json(payload))
        }
        Err(error) => (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":error.to_string(),"mode":"research_only","live_decision_authority":false,"orders_authorized":false}))),
    }
}

pub(crate) async fn get_operating_cycle(State(s): State<AppState>, headers: HeaderMap) -> impl IntoResponse {
    let owner_uid = match authenticated_cycle_uid(&s, &headers).await { Ok(uid) => uid, Err(status) => return (status, Json(serde_json::json!({"error":"valid Qoin sign-in is required"}))) };
    if let Err(status) = ensure_paper_state_loaded(&s, &owner_uid).await {
        return (status, Json(serde_json::json!({"error":"Poke lifecycle state could not be refreshed from MongoDB"})));
    }
    let cycles = s.active_cycles.lock().await;
    let snapshot = cycles.get(&owner_uid).map(|cycle| cycle.snapshot());
    match snapshot {
        Some(value) => (StatusCode::OK, Json(serde_json::to_value(value).unwrap_or_default())),
        None => (StatusCode::NOT_FOUND, Json(serde_json::json!({"error":"operating cycle unavailable"}))),
    }
}
pub(crate) async fn configure_operating_cycle(State(s): State<AppState>, headers: HeaderMap, Json(config): Json<CycleConfig>) -> impl IntoResponse {
    let owner_uid = match authenticated_cycle_uid(&s, &headers).await { Ok(uid) => uid, Err(status) => return (status, Json(serde_json::json!({"error":"valid Qoin sign-in is required"}))) };
    let _lifecycle_guard = match acquire_poke_lifecycle_lock(&s, &owner_uid).await {
        Ok(guard) => guard,
        Err(error) => {
            tracing::warn!(error=%error, owner_uid=%owner_uid, "Poke configuration was fenced");
            return (StatusCode::CONFLICT, Json(serde_json::json!({"error":"Poke lifecycle is being changed on another replica"})));
        }
    };
    if let Err(status) = ensure_paper_state_loaded(&s, &owner_uid).await {
        return (status, Json(serde_json::json!({"error":"Poke lifecycle state could not be refreshed from MongoDB"})));
    }
    let mut config = config;
    let mut resolved_accounts = Vec::with_capacity(config.paper_accounts.len());
    for account in config.paper_accounts.iter() {
        match resolve_owner_paper_account_config(&s, account).await {
            Ok(resolved) => resolved_accounts.push(resolved),
            Err(message) => return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({"error":message,"execution_blocked":true}))),
        }
    }
    config.paper_accounts = resolved_accounts;
    let mut cycles = s.active_cycles.lock().await;
    let cycle = cycles.entry(owner_uid.clone()).or_default();
    let snapshot = match cycle.configure(config) {
        Ok(value) => value,
        Err(message) => return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":message}))),
    };
    if let Err(error) = persist_operating_cycle(&s, &owner_uid, cycle).await {
        tracing::error!(error=%error, "operating cycle configuration persistence failed");
        return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"cycle persistence failed"})));
    }
    _lifecycle_guard.release().await;
    (StatusCode::OK, Json(serde_json::to_value(snapshot).unwrap_or_default()))
}
pub(crate) async fn start_operating_cycle(State(s): State<AppState>, headers: HeaderMap) -> impl IntoResponse {
    let owner_uid = match authenticated_cycle_uid(&s, &headers).await { Ok(uid) => uid, Err(status) => return (status, Json(serde_json::json!({"error":"valid Qoin sign-in is required"}))) };
    let _lifecycle_guard = match acquire_poke_lifecycle_lock(&s, &owner_uid).await {
        Ok(guard) => guard,
        Err(error) => {
            tracing::warn!(error=%error, owner_uid=%owner_uid, "Poke lifecycle control was fenced");
            return (StatusCode::CONFLICT, Json(serde_json::json!({"error":"Poke lifecycle is being changed on another replica"})));
        }
    };
    if let Err(status) = ensure_paper_state_loaded(&s, &owner_uid).await {
        return (status, Json(serde_json::json!({"error":"Poke lifecycle state could not be refreshed from MongoDB"})));
    }
    let mut cycles = s.active_cycles.lock().await;
    let cycle = cycles.entry(owner_uid.clone()).or_default();
    let current_cycle = cycle.snapshot();
    if current_cycle.active || current_cycle.paused {
        return (StatusCode::CONFLICT, Json(serde_json::json!({"error":"Poke is already active or paused; resume or stop it before starting another session"})));
    }
    let mut config = cycle.snapshot().config;
    let mut resolved_accounts = Vec::with_capacity(config.paper_accounts.len());
    for account in config.paper_accounts.iter() {
        match resolve_owner_paper_account_config(&s, account).await {
            Ok(resolved) => resolved_accounts.push(resolved),
            Err(message) => return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({"error":message,"execution_blocked":true}))),
        }
    }
    config.paper_accounts = resolved_accounts;
    if let Err(message) = cycle.configure(config.clone()) {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":message})));
    }
    let cycle_id = format!("cycle-{}-{:032x}", chrono::Utc::now().timestamp_millis(), rand::random::<u128>());
    let paper = if config.mode == "paper" {
        match PaperSession::start(cycle_id, &config.paper_accounts) {
            Ok(session) => session,
            Err(message) => return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":message}))),
        }
    } else { PaperSession::default() };
    let snapshot = cycle.start();
    if let Err(error) = persist_new_operating_cycle(&s, &owner_uid, cycle).await {
        tracing::error!(error=%error, "operating cycle start persistence failed");
        return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"cycle persistence failed"})));
    }
    drop(cycles);
    let mut sessions = s.active_paper_sessions.lock().await;
    let active_paper = sessions.entry(owner_uid.clone()).or_default();
    let previous_cycle_id = active_paper.cycle_id_owned();
    if active_paper.is_active() || active_paper.is_paused() {
        active_paper.stop();
        if let Err(error) = persist_paper_session(&s, &owner_uid, active_paper).await {
            tracing::error!(error=%error, "previous paper session stop persistence failed");
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"previous paper session could not be archived"})));
        }
        if let Err(error) = archive_paper_session(&s, &owner_uid, active_paper).await {
            tracing::error!(error=%error, "previous paper session archive failed");
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"previous paper session could not be archived"})));
        }
    }
    *active_paper = paper;
    if let Err(error) = persist_new_paper_session(&s, &owner_uid, active_paper).await {
        tracing::error!(error=%error, "paper session start persistence failed");
        return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"paper session persistence failed"})));
    }
    let worker_session = active_paper.clone();
    drop(sessions);
    if let Some(previous_cycle_id) = previous_cycle_id.as_deref() {
        if let Err(error) = stop_poke_worker_leases(&s, &owner_uid, Some(previous_cycle_id)).await {
            tracing::error!(error=%error, owner_uid=%owner_uid, "previous Poke worker lease release failed");
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"previous Poke worker leases could not be released"})));
        }
    }
    if let Err(error) = ensure_poke_worker_leases(&s, &owner_uid, &worker_session).await {
        tracing::error!(error=%error, owner_uid=%owner_uid, "Poke worker lease startup failed; rolling back the persisted cycle");
        let rollback_cycle_id = worker_session.cycle_id_owned();
        let _ = stop_poke_worker_leases(&s, &owner_uid, rollback_cycle_id.as_deref()).await;
        {
            let mut sessions = s.active_paper_sessions.lock().await;
            if let Some(paper) = sessions.get_mut(&owner_uid) {
                paper.stop();
                if let Err(persist_error) = persist_paper_session(&s, &owner_uid, paper).await {
                    tracing::error!(error=%persist_error, owner_uid=%owner_uid, "failed to persist Poke start rollback");
                }
            }
        }
        {
            let mut cycles = s.active_cycles.lock().await;
            if let Some(cycle) = cycles.get_mut(&owner_uid) {
                cycle.stop();
                if let Err(persist_error) = persist_operating_cycle(&s, &owner_uid, cycle).await {
                    tracing::error!(error=%persist_error, owner_uid=%owner_uid, "failed to persist Poke cycle start rollback");
                }
            }
        }
        return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":format!("Poke worker leases could not be established: {error}"),"execution_blocked":true,"lifecycle_rolled_back":true})));
    }
    _lifecycle_guard.release().await;
    (StatusCode::OK, Json(serde_json::to_value(snapshot).unwrap_or_default()))
}
pub(crate) async fn pause_operating_cycle(State(s): State<AppState>, headers: HeaderMap) -> impl IntoResponse {
    let owner_uid = match authenticated_cycle_uid(&s, &headers).await { Ok(uid) => uid, Err(status) => return (status, Json(serde_json::json!({"error":"valid Qoin sign-in is required"}))) };
    let _lifecycle_guard = match acquire_poke_lifecycle_lock(&s, &owner_uid).await {
        Ok(guard) => guard,
        Err(error) => {
            tracing::warn!(error=%error, owner_uid=%owner_uid, "Poke lifecycle control was fenced");
            return (StatusCode::CONFLICT, Json(serde_json::json!({"error":"Poke lifecycle is being changed on another replica"})));
        }
    };
    if let Err(status) = ensure_paper_state_loaded(&s, &owner_uid).await {
        return (status, Json(serde_json::json!({"error":"Poke lifecycle state could not be refreshed from MongoDB"})));
    }
    let mut cycles = s.active_cycles.lock().await;
    let cycle = cycles.entry(owner_uid.clone()).or_default();
    let current = cycle.snapshot();
    if !current.active && !current.paused {
        return (StatusCode::CONFLICT, Json(serde_json::json!({"error":"Poke is not active"})));
    }
    let snapshot = cycle.pause();
    if let Err(error) = persist_operating_cycle(&s, &owner_uid, cycle).await {
        tracing::error!(error=%error, "Poke pause persistence failed");
        return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"Poke pause persistence failed"})));
    }
    drop(cycles);
    let mut sessions = s.active_paper_sessions.lock().await;
    let paper = sessions.entry(owner_uid.clone()).or_default();
    paper.pause();
    if let Err(error) = persist_paper_session(&s, &owner_uid, paper).await {
        tracing::error!(error=%error, "Poke simulated ledger pause persistence failed");
        return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"Poke ledger pause persistence failed"})));
    }
    let paused_session = paper.clone();
    drop(sessions);
    if let Err(error) = ensure_poke_worker_leases(&s, &owner_uid, &paused_session).await {
        tracing::error!(error=%error, owner_uid=%owner_uid,
            "paused Poke worker could not be retained for protective exits");
        return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
            "error":"Poke protective-exit worker could not be retained"
        })));
    }
    // Keep the exact worker lease alive while paused: the learner and new
    // entries are suspended, but provider quotes must still reach protective exits.
    // A true stop, unlike pause, releases the lease after archiving the ledger.
    _lifecycle_guard.release().await;
    (StatusCode::OK, Json(serde_json::to_value(snapshot).unwrap_or_default()))
}

pub(crate) async fn resume_operating_cycle(State(s): State<AppState>, headers: HeaderMap) -> impl IntoResponse {
    let owner_uid = match authenticated_cycle_uid(&s, &headers).await { Ok(uid) => uid, Err(status) => return (status, Json(serde_json::json!({"error":"valid Qoin sign-in is required"}))) };
    let _lifecycle_guard = match acquire_poke_lifecycle_lock(&s, &owner_uid).await {
        Ok(guard) => guard,
        Err(error) => {
            tracing::warn!(error=%error, owner_uid=%owner_uid, "Poke lifecycle control was fenced");
            return (StatusCode::CONFLICT, Json(serde_json::json!({"error":"Poke lifecycle is being changed on another replica"})));
        }
    };
    if let Err(status) = ensure_paper_state_loaded(&s, &owner_uid).await {
        return (status, Json(serde_json::json!({"error":"Poke lifecycle state could not be refreshed from MongoDB"})));
    }
    let mut cycles = s.active_cycles.lock().await;
    let cycle = cycles.entry(owner_uid.clone()).or_default();
    if !cycle.snapshot().paused {
        return (StatusCode::CONFLICT, Json(serde_json::json!({"error":"Poke is not paused"})));
    }
    let snapshot = cycle.resume();
    if let Err(error) = persist_operating_cycle(&s, &owner_uid, cycle).await {
        tracing::error!(error=%error, "Poke resume persistence failed");
        return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"Poke resume persistence failed"})));
    }
    drop(cycles);
    let mut sessions = s.active_paper_sessions.lock().await;
    let paper = sessions.entry(owner_uid.clone()).or_default();
    paper.resume();
    if let Err(error) = persist_paper_session(&s, &owner_uid, paper).await {
        tracing::error!(error=%error, "Poke simulated ledger resume persistence failed");
        return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"Poke ledger resume persistence failed"})));
    }
    let worker_session = paper.clone();
    drop(sessions);
    if let Err(error) = ensure_poke_worker_leases(&s, &owner_uid, &worker_session).await {
        tracing::error!(error=%error, owner_uid=%owner_uid, "Poke worker lease resume failed; restoring paused state");
        let rollback_cycle_id = worker_session.cycle_id_owned();
        let _ = stop_poke_worker_leases(&s, &owner_uid, rollback_cycle_id.as_deref()).await;
        {
            let mut sessions = s.active_paper_sessions.lock().await;
            if let Some(paper) = sessions.get_mut(&owner_uid) {
                paper.pause();
                if let Err(persist_error) = persist_paper_session(&s, &owner_uid, paper).await {
                    tracing::error!(error=%persist_error, owner_uid=%owner_uid, "failed to persist Poke resume rollback");
                }
            }
        }
        {
            let mut cycles = s.active_cycles.lock().await;
            if let Some(cycle) = cycles.get_mut(&owner_uid) {
                cycle.pause();
                if let Err(persist_error) = persist_operating_cycle(&s, &owner_uid, cycle).await {
                    tracing::error!(error=%persist_error, owner_uid=%owner_uid, "failed to persist Poke cycle resume rollback");
                }
            }
        }
        return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":format!("Poke worker leases could not be resumed: {error}"),"execution_blocked":true,"lifecycle_rolled_back":true})));
    }
    _lifecycle_guard.release().await;
    (StatusCode::OK, Json(serde_json::to_value(snapshot).unwrap_or_default()))
}

pub(crate) async fn stop_operating_cycle(State(s): State<AppState>, headers: HeaderMap) -> impl IntoResponse {
    let owner_uid = match authenticated_cycle_uid(&s, &headers).await { Ok(uid) => uid, Err(status) => return (status, Json(serde_json::json!({"error":"valid Qoin sign-in is required"}))) };
    let _lifecycle_guard = match acquire_poke_lifecycle_lock(&s, &owner_uid).await {
        Ok(guard) => guard,
        Err(error) => {
            tracing::warn!(error=%error, owner_uid=%owner_uid, "Poke lifecycle control was fenced");
            return (StatusCode::CONFLICT, Json(serde_json::json!({"error":"Poke lifecycle is being changed on another replica"})));
        }
    };
    if let Err(status) = ensure_paper_state_loaded(&s, &owner_uid).await {
        return (status, Json(serde_json::json!({"error":"Poke lifecycle state could not be refreshed from MongoDB"})));
    }
    let mut cycles = s.active_cycles.lock().await;
    let cycle = cycles.entry(owner_uid.clone()).or_default();
    let snapshot = cycle.stop();
    if let Err(error) = persist_operating_cycle(&s, &owner_uid, cycle).await {
        tracing::error!(error=%error, "operating cycle stop persistence failed");
        return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"cycle persistence failed"})));
    }
    drop(cycles);
    let mut sessions = s.active_paper_sessions.lock().await;
    let paper = sessions.entry(owner_uid.clone()).or_default();
    let stopped_cycle_id = paper.cycle_id_owned();
    paper.stop();
    if let Err(error) = persist_paper_session(&s, &owner_uid, paper).await {
        tracing::error!(error=%error, "paper session stop persistence failed");
        return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"paper session persistence failed"})));
    }
    if let Err(error) = archive_paper_session(&s, &owner_uid, paper).await {
        tracing::error!(error=%error, "paper session archive persistence failed");
        return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"paper session archive persistence failed"})));
    }
    drop(sessions);
    if let Some(cycle_id) = stopped_cycle_id.as_deref() {
        if let Err(error) = stop_poke_worker_leases(&s, &owner_uid, Some(cycle_id)).await {
            tracing::error!(error=%error, owner_uid=%owner_uid, "Poke worker lease release failed");
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"Poke worker leases could not be released"})));
        }
    }
    _lifecycle_guard.release().await;
    (StatusCode::OK, Json(serde_json::to_value(snapshot).unwrap_or_default()))
}
pub(crate) async fn get_paper_session(State(s): State<AppState>, headers: HeaderMap) -> impl IntoResponse {
    let owner_uid = match authenticated_cycle_uid(&s, &headers).await { Ok(uid) => uid, Err(status) => return (status, Json(serde_json::json!({"error":"valid Qoin sign-in is required"}))) };
    match s.paper_sessions.find_one(
        doc! {"owner_uid": &owner_uid, "session_key": "active"},
        None,
    ).await {
        Ok(Some(mut document)) => {
            document.remove("_id");
            document.remove("owner_uid");
            document.remove("session_key");
            match mongodb::bson::from_document::<PaperSession>(document) {
                Ok(session) => (StatusCode::OK, Json(serde_json::to_value(session.snapshot()).unwrap_or_default())),
                Err(error) => {
                    tracing::error!(error=%error, owner_uid=%owner_uid, "persisted Poke snapshot could not be decoded");
                    (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"Poke session snapshot is invalid"})))
                }
            }
        }
        // An authenticated owner may not have started Poke yet. Return the
        // canonical empty snapshot so web/mobile can hydrate configuration and
        // render the idle state before the first session exists.
        Ok(None) => (
            StatusCode::OK,
            Json(serde_json::to_value(PaperSession::default().snapshot()).unwrap_or_default()),
        ),
        Err(error) => {
            tracing::error!(error=%error, owner_uid=%owner_uid, "persisted Poke snapshot lookup failed");
            (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"Poke session snapshot unavailable"})))
        }
    }
}
pub(crate) async fn get_paper_session_history(Query(query): Query<PaperHistoryQuery>, State(s): State<AppState>, headers: HeaderMap) -> impl IntoResponse {
    let owner_uid = match authenticated_cycle_uid(&s, &headers).await { Ok(uid) => uid, Err(status) => return (status, Json(serde_json::json!({"error":"valid Qoin sign-in is required"}))) };
    let mut filter = doc! {"owner_uid":&owner_uid};
    if let Some(cycle_id) = query.cycle_id { filter.insert("cycle_id", cycle_id); }
    if let Some(symbol) = query.symbol { filter.insert("symbol", symbol); }
    let limit = query.limit.unwrap_or(50).clamp(1, 200);
    let mut decisions_cursor = match s.paper_session_decisions.find(filter.clone(), Some(FindOptions::builder().sort(doc! {"ts_ms":-1}).limit(limit).build())).await {
        Ok(cursor) => cursor,
        Err(error) => { tracing::error!(error=%error, "paper Mirror history query failed"); return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"paper Mirror history unavailable"}))); }
    };
    let mut decisions = Vec::new();
    loop { match decisions_cursor.try_next().await {
        Ok(Some(mut document)) => { document.remove("_id"); document.remove("stored_at"); document.remove("owner_uid"); decisions.push(document); }
        Ok(None) => break,
        Err(_) => return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"paper Mirror history read interrupted"}))),
    }}
    let mut trades_cursor = match s.paper_session_trades.find(filter, Some(FindOptions::builder().sort(doc! {"exit_ts_ms":-1}).limit(limit).build())).await {
        Ok(cursor) => cursor,
        Err(error) => { tracing::error!(error=%error, "paper trade history query failed"); return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"paper trade history unavailable"}))); }
    };
    let mut trades = Vec::new();
    loop { match trades_cursor.try_next().await {
        Ok(Some(mut document)) => { document.remove("_id"); document.remove("stored_at"); document.remove("owner_uid"); trades.push(document); }
        Ok(None) => break,
        Err(_) => return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"paper trade history read interrupted"}))),
    }}
    (StatusCode::OK, Json(serde_json::json!({"decisions":decisions,"trades":trades})))
}
pub(crate) async fn get_paper_session_runs(Query(query): Query<PaperRunsQuery>, State(s): State<AppState>, headers: HeaderMap) -> impl IntoResponse {
    let owner_uid = match authenticated_cycle_uid(&s, &headers).await { Ok(uid) => uid, Err(status) => return (status, Json(serde_json::json!({"error":"valid Qoin sign-in is required"}))) };
    let limit = query.limit.unwrap_or(20).clamp(1, 100);
    let mut cursor = match s.paper_session_runs.find(doc! {"owner_uid":&owner_uid}, Some(FindOptions::builder().sort(doc! {"archived_at":-1}).limit(limit).build())).await {
        Ok(cursor) => cursor,
        Err(error) => { tracing::error!(error=%error, "paper session archive query failed"); return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"paper session archives unavailable"}))); }
    };
    let mut runs = Vec::new();
    loop { match cursor.try_next().await {
        Ok(Some(mut document)) => { document.remove("_id"); document.remove("owner_uid"); runs.push(document); }
        Ok(None) => break,
        Err(_) => return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"paper session archive read interrupted"}))),
    }}
    (StatusCode::OK, Json(serde_json::json!({"runs":runs})))
}


pub(crate) async fn get_investment_plan(State(s): State<AppState>, headers: HeaderMap) -> impl IntoResponse {
    let owner_uid = match authenticated_owner_uid(&s, &headers).await { Ok(uid) => uid, Err(status) => return (status, Json(serde_json::json!({"error":"valid Qoin sign-in is required"}))) };
    match s.investment_plans.find_one(doc! {"owner_uid":&owner_uid}, None).await {
        Ok(Some(mut document)) => {
            document.remove("_id"); document.remove("owner_uid");
            match mongodb::bson::from_document::<InvestmentPlan>(document) {
                Ok(plan) => (StatusCode::OK, Json(serde_json::to_value(Some(plan)).unwrap_or_default())),
                Err(error) => { tracing::error!(error=%error, owner_uid=%owner_uid, "investment plan document invalid"); (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"investment plan data unavailable"}))) }
            }
        }
        Ok(None) => (StatusCode::OK, Json(serde_json::Value::Null)),
        Err(error) => { tracing::error!(error=%error, owner_uid=%owner_uid, "investment plan read failed"); (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"investment plan storage unavailable"}))) }
    }
}
pub(crate) async fn put_investment_plan(State(s): State<AppState>, headers: HeaderMap, Json(request): Json<InvestmentPlanRequest>) -> impl IntoResponse {
    let owner_uid = match authenticated_owner_uid(&s, &headers).await { Ok(uid) => uid, Err(status) => return (status, Json(serde_json::json!({"error":"valid Qoin sign-in is required"}))) };
    let request = match validate_investment_plan(request) {
        Ok(value) => value,
        Err(message) => return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":message}))),
    };
    let updated_at = chrono::Utc::now().to_rfc3339();
    let document = doc! {
        "owner_uid": &owner_uid, "goal": &request.goal, "currency": &request.currency,
        "monthly_contribution_minor": request.monthly_contribution_minor as i64,
        "target_amount_minor": request.target_amount_minor.map(|value| value as i64),
        "horizon_months": i32::from(request.horizon_months), "updated_at": &updated_at,
    };
    let options = UpdateOptions::builder().upsert(true).build();
    if let Err(error) = s.investment_plans.update_one(doc! {"owner_uid":&owner_uid}, doc! {"$set":document}, Some(options)).await {
        tracing::error!(error=%error, owner_uid=%owner_uid, "investment plan write failed");
        return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"investment plan storage unavailable"})));
    }
    let plan = InvestmentPlan { goal:request.goal, currency:request.currency, monthly_contribution_minor:request.monthly_contribution_minor, target_amount_minor:request.target_amount_minor, horizon_months:request.horizon_months, updated_at:Some(updated_at) };
    (StatusCode::OK, Json(serde_json::to_value(plan).unwrap_or_default()))
}

pub(crate) fn parse_env_bool(value: Option<&str>, default: bool) -> bool {
    match value.map(str::trim).filter(|value| !value.is_empty()) {
        Some(value) => !matches!(value.to_ascii_lowercase().as_str(), "false" | "0" | "off" | "no"),
        None => default,
    }
}
pub(crate) fn stream_enabled(name: &str, default: bool) -> bool {
    parse_env_bool(env::var(name).ok().as_deref(), default)
}

pub(crate) fn live_execution_release_approved() -> bool {
    // Live execution must be explicitly enabled in the deployment secret store.
    // Missing variables and an unspecified trading mode are always non-live.
    let approved = stream_enabled("QOIN_LIVE_EXECUTION_APPROVED", false);
    let confirmed = stream_enabled("QOIN_LIVE_TRADING_CONFIRM", false);
    let mode = env::var("QOIN_TRADING_MODE").unwrap_or_else(|_| "paper".to_owned());
    approved && confirmed && mode.trim().eq_ignore_ascii_case("live")
}

pub(crate) fn valid_number(value: Option<f64>) -> bool { value.map(f64::is_finite).unwrap_or(true) }
pub(crate) fn validate_event(e: &MarketEvent) -> Result<(), String> {
    if e.event_id.trim().is_empty() || e.venue.trim().is_empty() || e.symbol.trim().is_empty() {
        return Err("event_id, venue, and symbol are required".into());
    }
    if e.event_id.len() > 256 || e.venue.len() > 64 || e.symbol.len() > 96 {
        return Err("event_id, venue, or symbol exceeds its maximum length".into());
    }
    if !matches!(e.event_type.as_str(), "trade" | "tick" | "book" | "funding" | "mark_price" | "open_interest" | "liquidation") {
        return Err("event_type must be trade, tick, book, funding, mark_price, open_interest, or liquidation".into());
    }
    if e.side.as_deref().is_some_and(|side| !matches!(side, "buy" | "sell")) {
        return Err("side must be buy or sell when supplied".into());
    }
    if e.liquidation_side.as_deref().is_some_and(|side| !matches!(side, "long" | "short")) {
        return Err("liquidation_side must be long or short when supplied".into());
    }
    if e.ts_ms <= 0 { return Err("ts_ms must be a positive Unix timestamp in milliseconds".into()); }
    for (name, value) in [("price",e.price),("size",e.size),("bid",e.bid),("ask",e.ask),
        ("bid_size",e.bid_size),("ask_size",e.ask_size),("funding_rate",e.funding_rate),("open_interest",e.open_interest)] {
        if !valid_number(value) { return Err(format!("{name} must be finite")); }
    }
    if let (Some(bid),Some(ask))=(e.bid,e.ask) {
        if bid < 0.0 || ask < bid { return Err("book prices must be non-negative and ask >= bid".into()); }
    }
    if [e.price,e.size,e.bid,e.ask,e.bid_size,e.ask_size,e.open_interest].into_iter().flatten().any(|v| v < 0.0) {
        return Err("prices, sizes, and open interest must be non-negative".into());
    }
    Ok(())
}
pub(crate) fn event_follows_state(event: &MarketEvent, previous: &SymbolState) -> bool {
    let previous_key=(
        previous.last_event_ts_ms.unwrap_or(0),
        previous.last_event_id.as_deref().unwrap_or(""),
        previous.last_event_venue.as_deref().unwrap_or(""),
    );
    let incoming_key=(event.ts_ms,event.event_id.as_str(),event.venue.as_str());
    incoming_key > previous_key
}

pub(crate) fn apply(state: &mut SymbolState, event: &MarketEvent) {
    // Exponential half-life keeps flow and liquidation pressure local in time.
    if let Some(previous_ts) = state.last_event_ts_ms {
        let elapsed_ms = event.ts_ms.saturating_sub(previous_ts) as f64;
        let decay = (-std::f64::consts::LN_2 * elapsed_ms / 60_000.0).exp();
        state.signed_flow *= decay;
        state.classified_trade_size *= decay;
        state.total_trade_size *= decay;
        state.total_trade_quote_volume *= decay;
        state.signed_quote_flow *= decay;
        state.liquidation_pressure *= decay;
        let oi_decay = (-std::f64::consts::LN_2 * elapsed_ms / 300_000.0).exp();
        state.open_interest_change *= oi_decay;
    }
    state.venue = event.venue.clone();
    state.symbol = event.symbol.clone();
    if event.event_type == "trade" {
        state.last_trade_ts_ms = Some(event.ts_ms);
    }
    // Trade prices, book midpoints and completed bar closes are valid
    // return/volatility observations. None of them fabricate trade count or flow.
    if matches!(event.event_type.as_str(), "trade" | "book" | "bar") {
        if let Some(price) = event.price.filter(|v| *v > 0.0) {
            if let Some(previous) = state.last_price.filter(|p| *p > 0.0) {
                let log_return = (price / previous).ln();
                if log_return.is_finite() {
                    let minute_bucket = event.ts_ms.div_euclid(60_000);
                    if let Some((last_ts, last_return)) = state.recent_return_observations.back_mut() {
                        if last_ts.div_euclid(60_000) == minute_bucket {
                            *last_return += log_return;
                            *last_ts = event.ts_ms;
                        } else {
                            state.recent_return_observations.push_back((event.ts_ms, log_return));
                        }
                    } else {
                        state.recent_return_observations.push_back((event.ts_ms, log_return));
                    }
                    while state.recent_return_observations.len() > 1_440 {
                        state.recent_return_observations.pop_front();
                    }
                }
                state.ewma_abs_return = 0.94 * state.ewma_abs_return + 0.06 * log_return.abs();
            }
            state.last_price_ts_ms = Some(event.ts_ms);
            state.last_price = Some(price);
            state.basis_bps = state.mark_price.filter(|mark| *mark > 0.0)
                .map(|mark| (mark - price) / price * 10_000.0);
        }
    }
    if event.event_type == "mark_price" {
        if let Some(mark) = event.price.filter(|value| *value > 0.0) {
            state.mark_price = Some(mark);
            state.basis_bps = state.last_price.filter(|last| *last > 0.0)
                .map(|last| (mark - last) / last * 10_000.0);
        }
    }
    if let (Some(bid),Some(ask))=(event.bid,event.ask) {
        let mid=(bid+ask)/2.0;
        state.spread_bps=if mid>0.0 {Some((ask-bid)/mid*10_000.0)} else {None};
        state.last_book_ts_ms=Some(event.ts_ms);
        state.best_bid=Some(bid);
        state.best_ask=Some(ask);
        state.bid_depth_size=event.bid_size;
        state.ask_depth_size=event.ask_size;
        state.liquidity_imbalance = match (event.bid_size,event.ask_size) {
            (Some(bs),Some(as_)) if bs+as_>0.0 => { state.liquidity_available=true; (bs-as_)/(bs+as_) },
            _ => { state.liquidity_available=false; 0.0 },
        };
    }
    match event.event_type.as_str() {
        "trade" => {
            let size = event.size.filter(|value| value.is_finite() && *value > 0.0).unwrap_or(0.0);
            let price = event.price.filter(|value| value.is_finite() && *value > 0.0).unwrap_or(0.0);
            let quote_volume = price * size;
            if size > 0.0 {
                match event.side.as_deref() {
                    Some("buy") => {
                        state.signed_flow += size;
                        state.signed_quote_flow += quote_volume;
                        state.classified_trade_size += size;
                        state.last_signed_trade_ts_ms = Some(event.ts_ms);
                    }
                    Some("sell") => {
                        state.signed_flow -= size;
                        state.signed_quote_flow -= quote_volume;
                        state.classified_trade_size += size;
                        state.last_signed_trade_ts_ms = Some(event.ts_ms);
                    }
                    _ => {}
                }
            }
            state.total_trade_size += size;
            state.total_trade_quote_volume += quote_volume;
            state.trade_count = state.trade_count.saturating_add(1);
            state.event_intensity += 1.0;
        }
        "liquidation" => {
            if matches!(event.liquidation_side.as_deref(), Some("long" | "short")) {
                state.liquidation_events += 1;
                state.event_intensity += 2.0;
                state.last_liquidation_side = event.liquidation_side.clone();
                state.last_liquidation_ts_ms = Some(event.ts_ms);
                match event.liquidation_side.as_deref() {
                    Some("long") => state.liquidation_pressure -= 1.0,
                    Some("short") => state.liquidation_pressure += 1.0,
                    _ => {}
                }
            }
        }
        "funding" | "mark_price" => {
            if let Some(rate) = event.funding_rate.filter(|value| value.is_finite()) {
                state.funding_rate = Some(rate);
                state.last_funding_ts_ms = Some(event.ts_ms);
            }
        }
        "open_interest" => if let Some(current) = event.open_interest.filter(|value| value.is_finite() && *value > 0.0) {
            if let Some(previous) = state.open_interest.filter(|value| *value > 0.0) {
                state.open_interest_change = ((current - previous) / previous).clamp(-3.0, 3.0);
                state.last_open_interest_change_ts_ms = Some(event.ts_ms);
            }
            state.open_interest = Some(current);
        },
        "book" => {}, _ => {}
    }
    state.event_count+=1;
    state.last_event_ts_ms=Some(event.ts_ms);
    state.last_event_id=Some(event.event_id.clone());
    state.last_event_venue=Some(event.venue.clone());
    if state.classified_trade_size > 0.0
        && state.last_signed_trade_ts_ms.is_some_and(|last_trade| event.ts_ms.saturating_sub(last_trade) <= 60_000)
    {
        state.order_flow_imbalance = (state.signed_flow / state.classified_trade_size).clamp(-1.0, 1.0);
    } else {
        state.order_flow_imbalance = 0.0;
    }
    state.state_quality=((state.event_count as f64/100.0).sqrt()).min(1.0);
}
pub(crate) fn constant_time_token_match(expected: &[u8], supplied: &[u8]) -> bool {
    if expected.len() != supplied.len() { return false; }
    expected.iter().zip(supplied).fold(0u8, |difference, (a, b)| difference | (a ^ b)) == 0
}

fn market_ingestion_token_is_valid(value: Option<&str>) -> bool {
    value.is_some_and(|token| token.len() >= 32 && !token.trim().is_empty())
}

pub(crate) fn market_ingestion_token_configured() -> bool {
    market_ingestion_token_is_valid(env::var("QOIN_LEDGER_MAINTENANCE_TOKEN").ok().as_deref())
}

pub(crate) fn execution_token_authorized(headers: &HeaderMap) -> bool {
    let expected = match env::var("QOIN_EXECUTION_TOKEN") {
        Ok(token) if !token.trim().is_empty() => token,
        _ => return false,
    };
    let supplied = headers.get("x-qoin-execution-token").and_then(|value| value.to_str().ok()).unwrap_or("");
    constant_time_token_match(expected.as_bytes(), supplied.as_bytes())
}

pub(crate) fn ledger_maintenance_token_authorized(headers: &HeaderMap) -> bool {
    let expected = match env::var("QOIN_LEDGER_MAINTENANCE_TOKEN") {
        Ok(token) if token.len() >= 32 && !token.trim().is_empty() => token,
        _ => return false,
    };
    let supplied = headers.get("x-qoin-ledger-maintenance-token")
        .and_then(|value| value.to_str().ok()).unwrap_or("");
    constant_time_token_match(expected.as_bytes(), supplied.as_bytes())
}



fn kill_switch_env_override_engaged() -> bool {
    std::env::var("QOIN_LIVE_KILL_SWITCH_ENGAGED")
        .map(|value| matches!(value.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on"))
        .unwrap_or(false)
}

async fn read_owner_kill_switch_state(s: &AppState, owner_uid: &str) -> Result<serde_json::Value, String> {
    let global = s.trading_controls.find_one(doc! { "_id": "execution" }, None).await
        .map_err(|error| format!("global kill-switch lookup failed: {error}"))?;
    let controls: Collection<Document> = s.database.collection("owner_trading_controls");
    let owner = controls.find_one(doc! { "owner_uid": owner_uid }, None).await
        .map_err(|error| format!("owner kill-switch lookup failed: {error}"))?;
    let global_enabled = global.as_ref().and_then(|value| value.get_bool("enabled").ok()).unwrap_or(false);
    let owner_enabled = owner.as_ref().and_then(|value| value.get_bool("enabled").ok()).unwrap_or(true);
    let env_override = kill_switch_env_override_engaged();
    Ok(serde_json::json!({
        "engaged": env_override || !global_enabled || !owner_enabled,
        "global": { "enabled": global_enabled, "engaged": !global_enabled },
        "owner": { "enabled": owner_enabled, "engaged": !owner_enabled },
        "environment_override_engaged": env_override
    }))
}

pub(crate) async fn get_owner_trading_kill_switch(State(s): State<AppState>, headers: HeaderMap) -> impl IntoResponse {
    let owner_uid = match authenticated_owner_uid(&s, &headers).await {
        Ok(uid) => uid,
        Err(status) => return (status, Json(serde_json::json!({"error":"valid sign-in is required"}))),
    };
    match read_owner_kill_switch_state(&s, &owner_uid).await {
        Ok(value) => (StatusCode::OK, Json(value)),
        Err(error) => {
            tracing::error!(owner_uid=%owner_uid, error=%error, "kill-switch state read failed");
            (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"kill-switch state unavailable"})))
        }
    }
}

async fn update_owner_trading_kill_switch(s: &AppState, owner_uid: &str, enabled: bool) -> Result<serde_json::Value, String> {
    let controls: Collection<Document> = s.database.collection("owner_trading_controls");
    controls.update_one(doc! { "owner_uid": owner_uid },
        doc! { "$set": { "owner_uid": owner_uid, "enabled": enabled, "updated_at": mongodb::bson::DateTime::now() } },
        UpdateOptions::builder().upsert(true).build()).await
        .map_err(|error| format!("owner kill-switch update failed: {error}"))?;
    read_owner_kill_switch_state(s, owner_uid).await
}

pub(crate) async fn engage_owner_trading_kill_switch(State(s): State<AppState>, headers: HeaderMap) -> impl IntoResponse {
    let owner_uid = match authenticated_owner_uid(&s, &headers).await {
        Ok(uid) => uid,
        Err(status) => return (status, Json(serde_json::json!({"error":"valid sign-in is required"}))),
    };
    match update_owner_trading_kill_switch(&s, &owner_uid, false).await {
        Ok(value) => (StatusCode::OK, Json(value)),
        Err(error) => {
            tracing::error!(owner_uid=%owner_uid, error=%error, "owner kill switch engage failed");
            (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"owner kill switch could not be engaged"})))
        }
    }
}

pub(crate) async fn release_owner_trading_kill_switch(State(s): State<AppState>, headers: HeaderMap) -> impl IntoResponse {
    let owner_uid = match authenticated_owner_uid(&s, &headers).await {
        Ok(uid) => uid,
        Err(status) => return (status, Json(serde_json::json!({"error":"valid sign-in is required"}))),
    };
    match update_owner_trading_kill_switch(&s, &owner_uid, true).await {
        Ok(value) => (StatusCode::OK, Json(value)),
        Err(error) => {
            tracing::error!(owner_uid=%owner_uid, error=%error, "owner kill switch release failed");
            (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"owner kill switch could not be released"})))
        }
    }
}

pub(crate) async fn get_global_trading_kill_switch(State(s): State<AppState>, headers: HeaderMap) -> impl IntoResponse {
    if let Err(status) = authenticated_owner_uid(&s, &headers).await {
        return (status, Json(serde_json::json!({"error":"valid sign-in is required"})));
    }
    match s.trading_controls.find_one(doc! { "_id": "execution" }, None).await {
        Ok(control) => {
            let enabled = control.as_ref().and_then(|value| value.get_bool("enabled").ok()).unwrap_or(false);
            let env_override = kill_switch_env_override_engaged();
            (StatusCode::OK, Json(serde_json::json!({"enabled":enabled,"engaged":!enabled || env_override,"environment_override_engaged":env_override})))
        }
        Err(error) => {
            tracing::error!(error=%error, "global kill-switch read failed");
            (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"global kill-switch state unavailable"})))
        }
    }
}

async fn set_global_trading_kill_switch(s: &AppState, headers: &HeaderMap, enabled: bool) -> Result<serde_json::Value, StatusCode> {
    if !execution_token_authorized(headers) { return Err(StatusCode::UNAUTHORIZED); }
    s.trading_controls.update_one(doc! { "_id": "execution" },
        doc! { "$set": { "enabled": enabled, "updated_at": mongodb::bson::DateTime::now() } },
        UpdateOptions::builder().upsert(true).build()).await.map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    let env_override = kill_switch_env_override_engaged();
    Ok(serde_json::json!({"enabled":enabled,"engaged":!enabled || env_override,"environment_override_engaged":env_override}))
}

pub(crate) async fn engage_global_trading_kill_switch(State(s): State<AppState>, headers: HeaderMap) -> impl IntoResponse {
    match set_global_trading_kill_switch(&s, &headers, false).await {
        Ok(value) => (StatusCode::OK, Json(value)),
        Err(status) => (status, Json(serde_json::json!({"error":"global kill switch could not be engaged"}))),
    }
}

pub(crate) async fn release_global_trading_kill_switch(State(s): State<AppState>, headers: HeaderMap) -> impl IntoResponse {
    match set_global_trading_kill_switch(&s, &headers, true).await {
        Ok(value) => (StatusCode::OK, Json(value)),
        Err(status) => (status, Json(serde_json::json!({"error":"global kill switch could not be released"}))),
    }
}

pub(crate) async fn set_trading_enabled(
    State(s): State<AppState>,
    headers: HeaderMap,
    Json(request): Json<TradingControlRequest>,
) -> impl IntoResponse {
    if !execution_token_authorized(&headers) {
        return (StatusCode::UNAUTHORIZED, Json(serde_json::json!({"error":"unauthorized"})));
    }
    let update = doc!{"$set":{"enabled":request.enabled,"updated_at":mongodb::bson::DateTime::now()}};
    match s.trading_controls.update_one(doc!{"_id":"execution"}, update,
        UpdateOptions::builder().upsert(true).build()).await {
        Ok(_) => (StatusCode::OK, Json(serde_json::json!({
            "execution_enabled":request.enabled,
            "message":if request.enabled{"operator enabled order submission"}else{"kill switch engaged; new orders blocked"}
        }))),
        Err(error) => {
            tracing::error!(error=%error, "could not update trading kill switch");
            (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"trading control store unavailable"})))
        }
    }
}


pub(crate) async fn qoin_uid_from_headers(
    verifier: Option<&qoin_identity::IdentityVerifier>,
    headers: &HeaderMap,
) -> Result<String, StatusCode> {
    let verifier = verifier.ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
    let authorization = headers.get(axum::http::header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .ok_or(StatusCode::UNAUTHORIZED)?;
    let token = authorization.strip_prefix("Bearer ").ok_or(StatusCode::UNAUTHORIZED)?;
    verifier.verify_token(token).await.map(|identity| identity.owner_uid).map_err(|error| {
        tracing::warn!(reason=%error, "Firebase/Qoin identity verification rejected an authenticated request");
        StatusCode::UNAUTHORIZED
    })
}


pub(crate) async fn ensure_user_record(users: &Collection<Document>, owner_uid: &str) -> Result<(), StatusCode> {
    let options = UpdateOptions::builder().upsert(true).build();
    users.update_one(
        doc!{"_id": owner_uid},
        doc!{"$setOnInsert": {"status":"active","created_at":mongodb::bson::DateTime::now(),"updated_at":mongodb::bson::DateTime::now()}},
        Some(options)
    ).await.map_err(|error| {
        tracing::error!(error=%error, "Qoin user record initialization failed");
        StatusCode::SERVICE_UNAVAILABLE
    })?;
    let user = users.find_one(doc!{"_id": owner_uid}, None).await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?.ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
    if user.get_str("status").unwrap_or("active") != "active" { return Err(StatusCode::FORBIDDEN); }
    Ok(())
}

pub(crate) async fn get_qoin_me(State(s): State<AppState>, headers: HeaderMap) -> impl IntoResponse {
    let owner_uid = match qoin_uid_from_headers(s.identity_verifier.as_ref(), &headers).await {
        Ok(uid) => uid, Err(status) => return (status, Json(serde_json::json!({"error":"valid Qoin sign-in is required"}))),
    };
    if let Err(status) = ensure_user_record(&s.users, &owner_uid).await {
        return (status, Json(serde_json::json!({"error":"user account is unavailable"})));
    }
    let user = match s.users.find_one(doc!{"_id":&owner_uid}, None).await {
        Ok(Some(user)) => user,
        _ => return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"user record unavailable"}))),
    };
    (StatusCode::OK, Json(serde_json::json!({
        "uid":owner_uid,"status":user.get_str("status").unwrap_or("active"),
        "created_at":user.get_datetime("created_at").ok().map(|value|value.to_string())
    })))
}

pub(crate) fn default_algorithm_selection(symbol: &str) -> StoredAlgorithmSelection {
    StoredAlgorithmSelection { symbol: symbol.into(), algorithm_id: "qoin-vector-baseline".into(), version: "edge-map-v1".into(), selected_at_ms: 0 }
}
pub(crate) async fn get_algorithm_selections(State(s): State<AppState>, headers: HeaderMap, Query(query): Query<SymbolQuery>) -> impl IntoResponse {
    let owner_uid = match qoin_uid_from_headers(s.identity_verifier.as_ref(), &headers).await {
        Ok(uid) => uid, Err(status) => return (status, Json(serde_json::json!({"error":"valid Qoin sign-in is required"}))),
    };
    if let Err(status) = ensure_user_record(&s.users, &owner_uid).await {
        return (status, Json(serde_json::json!({"error":"user account is unavailable"})));
    }
    let mut filter = doc!{"owner_uid": &owner_uid};
    if let Some(symbol) = query.symbol.as_deref() {
        if symbol.trim().is_empty() || symbol.len() > 96 { return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"invalid instrument symbol"}))); }
        filter.insert("symbol", symbol);
    }
    let mut cursor = match s.algorithm_selections.find(filter, None).await {
        Ok(cursor) => cursor,
        Err(error) => { tracing::error!(error=%error, "algorithm selection lookup failed"); return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"algorithm selections unavailable"}))); }
    };
    let mut items = Vec::new();
    loop {
        match cursor.try_next().await {
            Ok(Some(document)) => items.push(serde_json::json!({
                "symbol":document.get_str("symbol").unwrap_or_default(),
                "algorithm_id":document.get_str("algorithm_id").unwrap_or("qoin-vector-baseline"),
                "version":document.get_str("version").unwrap_or("edge-map-v1"),
                "selected_at_ms":document.get_i64("selected_at_ms").unwrap_or(0)
            })),
            Ok(None) => break,
            Err(error) => { tracing::error!(error=%error, "algorithm selection cursor failed"); return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"algorithm selections unavailable"}))); }
        }
    }
    (StatusCode::OK, Json(serde_json::json!({"items":items})))
}
pub(crate) async fn put_algorithm_selection(State(s): State<AppState>, headers: HeaderMap, Json(request): Json<AlgorithmSelectionRequest>) -> impl IntoResponse {
    let owner_uid = match qoin_uid_from_headers(s.identity_verifier.as_ref(), &headers).await {
        Ok(uid) => uid, Err(status) => return (status, Json(serde_json::json!({"error":"valid Qoin sign-in is required"}))),
    };
    if let Err(status) = ensure_user_record(&s.users, &owner_uid).await {
        return (status, Json(serde_json::json!({"error":"user account is unavailable"})));
    }
    let symbol=request.symbol.trim().to_ascii_uppercase();
    let algorithm_id=request.algorithm_id.trim();
    let version=request.version.trim();
    if symbol.is_empty() || symbol.len()>96 || algorithm_id.is_empty() || algorithm_id.len()>96 || version.is_empty() || version.len()>64 {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"symbol, algorithm ID and version are required and must be within their limits"})));
    }
    let manifest=algorithm_catalogue::registered_algorithms().into_iter()
        .find(|item|item.algorithm_id==algorithm_id && item.version==version && item.status==algorithm_catalogue::AlgorithmStatus::Active);
    let Some(manifest)=manifest else {
        return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({"error":"algorithm ID/version is not currently selectable"})));
    };
    let now=chrono::Utc::now().timestamp_millis();
    let selection=doc!{"owner_uid":&owner_uid,"symbol":&symbol,"algorithm_id":manifest.algorithm_id,"version":manifest.version,
        "selected_at_ms":now,"updated_at":mongodb::bson::DateTime::now()};
    let options=UpdateOptions::builder().upsert(true).build();
    if let Err(error)=s.algorithm_selections.update_one(doc!{"owner_uid":&owner_uid,"symbol":&symbol},
        doc!{"$set":selection,"$setOnInsert":{"created_at":mongodb::bson::DateTime::now()}},Some(options)).await {
        tracing::error!(error=%error,owner_uid=%owner_uid,symbol=%symbol,"algorithm selection persistence failed");
        return (StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"algorithm selection could not be saved"})));
    }
    (StatusCode::OK,Json(serde_json::json!({"symbol":symbol,"algorithm_id":manifest.algorithm_id,"version":manifest.version,"selected_at_ms":now,"persisted":true})))
}
fn state_paced_live_decision_payload(mut payload: serde_json::Value) -> serde_json::Value {
    if let Some(object) = payload.as_object_mut() {
        let input_model_version = object.get("model_version").cloned();
        if let Some(version) = input_model_version {
            object.insert("input_model_version".into(), version);
        }
        let input_strategy_version = object.get("strategy_version").cloned();
        if let Some(version) = input_strategy_version {
            object.insert("input_strategy_version".into(), version);
        }
        object.insert(
            "model_version".into(),
            serde_json::json!(crate::state_paced::DEFAULT_MODEL_VERSION),
        );
        object.insert(
            "strategy_version".into(),
            serde_json::json!(crate::state_paced::DEFAULT_MODEL_VERSION),
        );
        object.insert("state_paced_authoritative".into(), serde_json::json!(false));
        object.insert("decision_authority".into(), serde_json::json!("shared_market_diagnostic"));
        object.insert("research_only".into(), serde_json::json!(false));
        object.insert("live_decision_authority".into(), serde_json::json!(false));
        object.insert("execution_authorized".into(), serde_json::json!(false));
        object.insert("orders_authorized".into(), serde_json::json!(false));
        object.insert("broker_order_submitted".into(), serde_json::json!(false));
    }
    payload
}

fn state_paced_decision_payload(
    mut document: Document,
    selected_algorithm_id: &str,
    selected_algorithm_version: &str,
) -> Result<serde_json::Value, String> {
    document.remove("_id");
    let mut payload = mongodb::bson::from_document::<serde_json::Value>(document)
        .map_err(|error| format!("state-paced decision decoding failed: {error}"))?;
    ensure_evidence_readiness_payload(&mut payload);
    let object = payload.as_object_mut()
        .ok_or_else(|| "state-paced decision payload is not an object".to_owned())?;

    // Persisted state-paced records carry the exact vector-engine Signal.
    // Promote only calculation fields required by the shared web/mobile 3D renderer;
    // never allow the embedded signal's BUY/SELL action to overwrite a CLOSE/WAIT
    // decision that was produced by position management or a risk gate.
    if let Some(trace) = object.get("vector_trace").and_then(serde_json::Value::as_object).cloned() {
        for key in [
            "feature_names", "raw_inputs", "features", "attention", "attend", "pulse",
            "attended_features", "feature_trace", "decision_vector", "magnitude",
            "interaction_contribution", "alignment", "active_force_count", "diagnostics",
            "config_fingerprint", "reject_reason", "rationale",
        ] {
            if let Some(value) = trace.get(key) {
                object.entry(key.to_owned()).or_insert_with(|| value.clone());
            }
        }
    }

    let decision_label = object.get("decision")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("WAIT")
        .to_ascii_uppercase();
    let normalized_decision = if decision_label.starts_with("CLOSE") {
        "CLOSE"
    } else if matches!(decision_label.as_str(), "BUY" | "SELL" | "WAIT") {
        decision_label.as_str()
    } else {
        "WAIT"
    };
    let risk_results = object.get("risk_results").cloned().unwrap_or(serde_json::Value::Null);
    let daily_loss_source_missing = risk_results.get("daily_realized_loss_bps_available")
        .and_then(serde_json::Value::as_bool) == Some(false);
    let reason = if daily_loss_source_missing && normalized_decision == "WAIT" {
        "Entry is blocked because the authoritative daily realized-loss source is unavailable; no broker order was submitted."
    } else if decision_label.starts_with("CLOSE_HARD_RISK") {
        "The state-paced position was closed by its hard-risk gate; no broker order was submitted."
    } else if decision_label.starts_with("CLOSE") {
        "The state-paced position exit was recorded; no broker order was submitted."
    } else if normalized_decision == "WAIT" {
        "The completed state-paced window did not produce an executable entry."
    } else {
        "Authoritative state-paced window decision. Execution remains separately gated; no broker order was submitted."
    };

    let score = object.get("entry_trace")
        .and_then(|value| value.get("entry_score")).cloned()
        .unwrap_or(serde_json::Value::Null);
    object.insert("decision_label".into(), serde_json::json!(decision_label.clone()));
    object.insert("decision".into(), serde_json::json!(normalized_decision));
    object.insert("action".into(), serde_json::json!(normalized_decision.to_ascii_lowercase()));
    object.insert("reason".into(), serde_json::json!(reason));
    object.insert("score".into(), score);
    if let Some(angle) = object.get("trigger_angle").and_then(serde_json::Value::as_f64) {
        object.insert("angle_radians".into(), serde_json::json!(angle));
        object.insert("angle_degrees".into(), serde_json::json!(angle.to_degrees()));
    }
    let model_version = object.get("model_version").cloned()
        .unwrap_or_else(|| serde_json::json!("qoin-state-paced-v1"));
    object.insert("strategy_version".into(), model_version);
    object.insert("selected_algorithm_id".into(), serde_json::json!(selected_algorithm_id));
    object.insert("selected_algorithm_version".into(), serde_json::json!(selected_algorithm_version));
    object.insert("state_paced_authoritative".into(), serde_json::json!(false));
    object.insert("decision_authority".into(), serde_json::json!("shared_market_diagnostic"));
    object.insert("research_only".into(), serde_json::json!(false));
    object.insert("live_decision_authority".into(), serde_json::json!(false));
    object.insert("execution_authorized".into(), serde_json::json!(false));
    object.insert("orders_authorized".into(), serde_json::json!(false));
    object.insert("broker_order_submitted".into(), serde_json::json!(false));
    Ok(payload)
}

#[derive(Debug, Deserialize)]
pub(crate) struct AlgorithmDecisionQuery {
    pub symbol: Option<String>,
    pub venue: Option<String>,
    pub decision_id: Option<String>,
}

fn authoritative_state_paced_decision_filter(
    symbol: &str,
    venue: Option<&str>,
    decision_id: Option<&str>,
) -> Document {
    // Shared market-engine record: execution ownership is stored per attempt.
    let mut filter = doc! {
        "symbol": symbol,
        "strategy_key": "qoin-vector-baseline",
        "model_version": crate::state_paced::DEFAULT_MODEL_VERSION
    };
    if let Some(venue) = venue.filter(|value| !value.trim().is_empty()) {
        filter.insert("venue", venue);
    }
    if let Some(decision_id) = decision_id {
        filter.insert("decision_id", decision_id);
    }
    filter
}

fn owner_executed_state_paced_decision_filter(
    mut filter: Document,
    owner_uid: &str,
) -> Document {
    filter.insert("execution_attempts.owner_uid", owner_uid);
    filter
}

pub(crate) fn owner_execution_key(owner_uid: &str) -> String {
    hex::encode(owner_uid.as_bytes())
}

fn owner_execution_recency_sort(owner_uid: &str) -> Document {
    let mut sort = Document::new();
    sort.insert(format!("owner_execution_updated_at_ms.{}", owner_execution_key(owner_uid)), -1);
    sort.insert("window_end_ms", -1);
    sort
}

fn account_mechanics_record_payload(
    record: &Document,
    owner_uid: &str,
) -> Result<serde_json::Value, String> {
    let document = record.get_document("decision")
        .map_err(|_| "account Mechanics decision payload is missing".to_owned())?;
    let mut payload = mongodb::bson::from_document::<serde_json::Value>(document.clone())
        .map_err(|error| format!("account Mechanics decision decode failed: {error}"))?;
    if let Some(object) = payload.as_object_mut() {
        object.insert("owner_uid".into(), serde_json::json!(owner_uid));
        object.insert("broker_id".into(), serde_json::json!(record.get_str("broker_id").unwrap_or_default()));
        object.insert("account_id".into(), serde_json::json!(record.get_str("account_id").unwrap_or_default()));
        object.insert("instrument_id".into(), serde_json::json!(record.get_str("instrument_id").unwrap_or_default()));
        object.insert("decision_record_id".into(), serde_json::json!(record.get_str("_id").unwrap_or_default()));
        object.insert("decision_id".into(), serde_json::json!(record.get_str("_id").unwrap_or_default()));
        object.insert("event_time_ms".into(), serde_json::json!(record.get_i64("event_time_ms").unwrap_or_default()));
        object.insert("schema_fingerprint".into(), serde_json::json!(record.get_str("schema_fingerprint").unwrap_or_default()));
        object.insert("edge_lifecycle".into(), mongodb::bson::from_bson::<serde_json::Value>(
            record.get("edge_lifecycle").cloned().unwrap_or(mongodb::bson::Bson::Null),
        ).unwrap_or(serde_json::Value::Null));
        object.insert("edge_execution_eligible".into(),
            serde_json::json!(record.get_bool("edge_execution_eligible").unwrap_or(false)));
        object.insert("hierarchy_workflow_id".into(),
            serde_json::json!(record.get_str("hierarchy_workflow_id").unwrap_or_default()));
        object.insert("decision_authority".into(), serde_json::json!("account_adaptive_mechanics"));
        object.insert("live_decision_authority".into(), serde_json::json!(true));
        object.insert("execution_authorized".into(), serde_json::json!(false));
        object.insert("orders_authorized".into(), serde_json::json!(false));
    }
    Ok(payload)
}

fn canonical_account_instrument_regex(instrument_id: &str) -> Option<String> {
    let canonical = crate::live_execution::canonical_symbol(instrument_id);
    if canonical.is_empty() { return None; }
    let body = canonical.chars().map(|character| character.to_string())
        .collect::<Vec<_>>().join("[^A-Za-z0-9]*");
    Some(format!("^(?:[^:]+:)?{body}$"))
}

async fn owner_account_mechanics_decisions(
    state: &AppState,
    owner_uid: &str,
    instrument_id: &str,
    venue_id: Option<&str>,
) -> Result<serde_json::Value, String> {
    let collection = state.database.collection::<Document>("account_live_mechanics_decisions");
    let Some(instrument_pattern) = canonical_account_instrument_regex(instrument_id) else {
        return Ok(serde_json::json!({}));
    };
    let mut filter = doc! {
        "owner_uid": owner_uid,
        "decision_source": "completed_window",
        "instrument_id": { "$regex": instrument_pattern, "$options": "i" },
    };
    if let Some(venue) = venue_id.filter(|value| !value.trim().is_empty()) {
        filter.insert("venue_id", venue);
    }
    let mut cursor = collection.find(
        filter,
        Some(FindOptions::builder().sort(doc! { "event_time_ms": -1_i32 }).limit(100).build()),
    ).await.map_err(|error| format!("account Mechanics decision query failed: {error}"))?;
    let mut decisions = BTreeMap::<String, serde_json::Value>::new();
    while let Some(record) = cursor.try_next().await.map_err(|error|
        format!("account Mechanics decision cursor failed: {error}"))? {
        let workflow_id = record.get_str("hierarchy_workflow_id").unwrap_or_default();
        if workflow_id.is_empty() || decisions.contains_key(workflow_id) {
            continue;
        }
        let payload = account_mechanics_record_payload(&record, owner_uid)?;
        decisions.insert(workflow_id.to_owned(), payload);
    }
    serde_json::to_value(decisions).map_err(|error| format!("account Mechanics decision map serialization failed: {error}"))
}

pub(crate) async fn get_algorithm_decision(
    State(s): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<AlgorithmDecisionQuery>,
) -> impl IntoResponse {
    let owner_uid = match qoin_uid_from_headers(s.identity_verifier.as_ref(), &headers).await {
        Ok(uid) => uid,
        Err(status) => return (status, Json(serde_json::json!({"error":"valid Qoin sign-in is required"}))),
    };
    let symbol = query.symbol.unwrap_or_else(|| "BTCUSDT".into()).trim().to_ascii_uppercase();
    if symbol.is_empty() || symbol.len() > 96 {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"invalid instrument symbol"})));
    }
    if query.decision_id.as_ref().is_some_and(|id| id.trim().is_empty() || id.len() > 128) {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"invalid decision_id"})));
    }
    let mut selection = match s.algorithm_selections.find_one(
        doc! {"owner_uid": &owner_uid, "symbol": &symbol}, None
    ).await {
        Ok(Some(d)) => StoredAlgorithmSelection {
            symbol: symbol.clone(),
            algorithm_id: d.get_str("algorithm_id").unwrap_or("qoin-vector-baseline").into(),
            version: d.get_str("version").unwrap_or("edge-map-v1").into(),
            selected_at_ms: d.get_i64("selected_at_ms").unwrap_or(0),
        },
        Ok(None) => default_algorithm_selection(&symbol),
        Err(error) => {
            tracing::error!(error=%error, "algorithm selection read failed");
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"algorithm selection unavailable"})));
        }
    };
    if selection.algorithm_id == "qoin-flow-momentum" {
        selection = default_algorithm_selection(&symbol);
    }
    if selection.algorithm_id == "qoin-vector-baseline" {
        if selection.version != "edge-map-v1" {
            return (StatusCode::CONFLICT, Json(serde_json::json!({
                "error":"the pinned V1 vector algorithm version is no longer active",
                "current_version":"edge-map-v1"
            })));
        }
        // The scanner and live Mechanics read the same shared immutable
        // state_paced_decisions record. A caller may pin decision_id to prevent
        // a newer scanner window from silently replacing the vector on screen.
        let filter = authoritative_state_paced_decision_filter(
            &symbol,
            query.venue.as_deref(),
            query.decision_id.as_deref(),
        );
        // The shared state-paced record is a market diagnostic only.
        let decision_lookup = s.state_paced_decisions.find_one(
            filter,
            FindOneOptions::builder().sort(doc! {"window_end_ms": -1, "created_at_ms": -1}).build()
        ).await;
        return match decision_lookup {
            Ok(Some(document)) => {
                let authoritative_id = document.get_str("decision_id").unwrap_or_default().to_owned();
                let authoritative_venue = document.get_str("venue").unwrap_or_default().to_owned();
                match state_paced_decision_payload(document, &selection.algorithm_id, &selection.version) {
                    Ok(mut value) => {
                        if let Some(object) = value.as_object_mut() {
                            object.insert("decision_id".into(), serde_json::json!(authoritative_id));
                        }
                        let venue_id = authoritative_venue.as_str();
                        // The shared market diagnostic may come from another
                        // venue; it must never filter the owner's independent
                        // account decisions or hide the selected account's edge.
                        match owner_account_mechanics_decisions(
                            &s, &owner_uid, &crate::live_execution::canonical_symbol(&symbol), None,
                        ).await {
                            Ok(account_decisions) => {
                                if let Some(object) = value.as_object_mut() {
                                    object.insert("account_adaptive_decisions".into(), account_decisions);
                                }
                            }
                            Err(error) => tracing::warn!(error=%error, owner_uid=%owner_uid,
                                symbol=%symbol, venue=%venue_id,
                                "account Mechanics decision map unavailable in GET response"),
                        }
                        (StatusCode::OK, Json(value))
                    }
                    Err(error) => {
                        tracing::warn!(error=%error, symbol=%symbol, owner_uid=%owner_uid,
                            "shared market diagnostic decode failed; retaining account Mechanics decisions");
                        match owner_account_mechanics_decisions(
                            &s, &owner_uid, &crate::live_execution::canonical_symbol(&symbol), None,
                        ).await {
                            Ok(account_decisions) => (StatusCode::OK, Json(serde_json::json!({
                                "symbol":symbol, "venue":query.venue, "decision_id":serde_json::Value::Null,
                                "strategy_key":"qoin-vector-baseline", "model_version":"qoin-state-paced-v1",
                                "selected_algorithm_id":selection.algorithm_id,
                                "selected_algorithm_version":selection.version, "decision":"WAIT", "action":"wait",
                                "reason":"Shared market diagnostic could not be decoded; account Mechanics decisions remain independently available.",
                                "state_paced_authoritative":false, "decision_authority":"shared_market_diagnostic",
                                "account_adaptive_decisions":account_decisions,
                                "research_only":false, "live_decision_authority":false,
                                "execution_authorized":false, "orders_authorized":false
                            }))),
                            Err(account_error) => {
                                tracing::error!(error=%account_error, owner_uid=%owner_uid,
                                    "account Mechanics decision lookup failed after shared diagnostic decode error");
                                (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                                    "error":"account Mechanics decision storage unavailable"
                                })))
                            }
                        }
                    }
                }
            }
            Ok(None) if query.decision_id.is_some() => {
                let account_decisions = s.database.collection::<Document>("account_live_mechanics_decisions");
                let mut account_filter = doc! {
                    "_id": query.decision_id.as_deref().unwrap_or_default(),
                    "owner_uid": &owner_uid,
                    "instrument_id": { "$regex": canonical_account_instrument_regex(&symbol).unwrap_or_default(), "$options": "i" },
                    "decision_source": "completed_window",
                };
                if let Some(venue) = query.venue.as_deref().filter(|value| !value.trim().is_empty()) {
                    account_filter.insert("venue_id", venue);
                }
                match account_decisions.find_one(account_filter, None).await {
                    Ok(Some(record)) => match account_mechanics_record_payload(&record, &owner_uid) {
                        Ok(mut value) => {
                            if let Some(object) = value.as_object_mut() {
                                object.insert("decision_authority".into(), serde_json::json!("account_adaptive_mechanics"));
                                object.insert("live_decision_authority".into(), serde_json::json!(true));
                                object.insert("execution_authorized".into(), serde_json::json!(false));
                                object.insert("orders_authorized".into(), serde_json::json!(false));
                            }
                            (StatusCode::OK, Json(value))
                        }
                        Err(error) => (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({"error":error}))),
                    },
                    Ok(None) => (StatusCode::NOT_FOUND, Json(serde_json::json!({
                        "error":"the requested account or market decision was not found for this owner",
                        "decision_id":query.decision_id
                    }))),
                    Err(error) => {
                        tracing::error!(error=%error, owner_uid=%owner_uid,
                            decision_id=?query.decision_id, "account decision lookup failed");
                        (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                            "error":"account decision storage unavailable"
                        })))
                    }
                }
            }
            Ok(None) => {
                let account_decisions = match owner_account_mechanics_decisions(
                    &s, &owner_uid, &crate::live_execution::canonical_symbol(&symbol), query.venue.as_deref(),
                ).await {
                    Ok(value) => value,
                    Err(error) => {
                        tracing::warn!(error=%error, owner_uid=%owner_uid, symbol=%symbol,
                            "account Mechanics decision map unavailable in empty market response");
                        serde_json::json!({})
                    }
                };
                (StatusCode::OK, Json(serde_json::json!({
                    "symbol":symbol, "venue":query.venue, "decision_id":serde_json::Value::Null,
                    "strategy_key":"qoin-vector-baseline", "model_version":"qoin-state-paced-v1",
                    "selected_algorithm_id":selection.algorithm_id,
                    "selected_algorithm_version":selection.version, "decision":"WAIT", "action":"wait",
                    "reason":"No shared market diagnostic window is available; account decisions are shown independently.",
                    "state_paced_authoritative":false, "decision_authority":"shared_market_diagnostic",
                    "account_adaptive_decisions":account_decisions,
                    "research_only":false, "live_decision_authority":false,
                    "execution_authorized":false, "orders_authorized":false
                })))
            },
            Err(error) => {
                tracing::warn!(error=%error, owner_uid=%owner_uid, symbol=%symbol,
                    "shared market diagnostic unavailable; resolving account Mechanics decisions independently");
                match owner_account_mechanics_decisions(
                    &s, &owner_uid, &crate::live_execution::canonical_symbol(&symbol), query.venue.as_deref(),
                ).await {
                    Ok(account_decisions) => (StatusCode::OK, Json(serde_json::json!({
                        "symbol":symbol, "venue":query.venue, "decision_id":serde_json::Value::Null,
                        "strategy_key":"qoin-vector-baseline", "model_version":"qoin-state-paced-v1",
                        "selected_algorithm_id":selection.algorithm_id,
                        "selected_algorithm_version":selection.version, "decision":"WAIT", "action":"wait",
                        "reason":"Shared market diagnostic is unavailable; account Mechanics decisions remain independently available.",
                        "state_paced_authoritative":false, "decision_authority":"shared_market_diagnostic",
                        "account_adaptive_decisions":account_decisions,
                        "research_only":false, "live_decision_authority":false,
                        "execution_authorized":false, "orders_authorized":false
                    }))),
                    Err(account_error) => {
                        tracing::error!(error=%account_error, owner_uid=%owner_uid, symbol=%symbol,
                            "account Mechanics decision lookup also failed");
                        (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                            "error":"account Mechanics decision storage unavailable"
                        })))
                    }
                }
            }
        };
    }
    if selection.algorithm_id == "qoin-measure-ledger-v2" && selection.version == "measure-ledger-v2" {
        return (StatusCode::GONE, Json(serde_json::json!({
            "error":"qoin-measure-ledger-v2 is disabled until it is connected to a live bounded memory source",
            "algorithm_id":selection.algorithm_id,
            "suggested_algorithm_id":"qoin-vector-baseline",
            "reason":"the legacy raw market-event writer is retired"
        })));
    }
    (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({"error":"selected algorithm is not executable"})))
}

fn decision_execution_attempt_owned_by(attempt: &Document, owner_uid: &str) -> bool {
    attempt.get_str("owner_uid").ok() == Some(owner_uid)
}

fn decision_execution_attempt_view(attempt: &Document) -> serde_json::Value {
    let string = |key: &str| attempt.get_str(key).ok().map(str::to_owned);
    let timestamp = |key: &str| attempt.get_i64(key).ok();
    serde_json::json!({
        "owner_uid": string("owner_uid"),
        "account_id": string("account_id"),
        "provider": string("broker_id"),
        "instrument_id": string("instrument_id"),
        "account_mechanics_decision_id": string("account_mechanics_decision_id"),
        "adaptive_edge_id": string("adaptive_edge_id"),
        "adaptive_edge_generation": timestamp("adaptive_edge_generation"),
        "adaptive_edge_direction": string("adaptive_edge_direction"),
        "account_risk_plan_id": string("account_risk_plan_id"),
        "status": string("status"),
        "skip_reason": string("skip_reason"),
        "client_order_id": string("client_order_id"),
        "broker_order_id": string("broker_order_id"),
        "fill_price": string("fill_price"),
        "fill_quantity": string("fill_quantity"),
        "fees": string("fees"),
        "fees_currency": string("fees_currency"),
        "realized_pnl": string("realized_pnl"),
        "dispatched_at_ms": timestamp("dispatched_at_ms"),
        "acknowledged_at_ms": timestamp("acknowledged_at_ms"),
        "fill_time_ms": timestamp("fill_time_ms"),
        "updated_at_ms": timestamp("updated_at_ms")
    })
}

pub(crate) async fn get_decision_execution_attempts(
    State(s): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<AlgorithmDecisionQuery>,
) -> impl IntoResponse {
    let owner_uid = match qoin_uid_from_headers(s.identity_verifier.as_ref(), &headers).await {
        Ok(uid) => uid,
        Err(status) => return (status, Json(serde_json::json!({"error":"valid Qoin sign-in is required"}))),
    };
    let decision_id = query.decision_id.unwrap_or_default();
    if decision_id.trim().is_empty() || decision_id.len() > 128 {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"valid decision_id is required"})));
    }
    let projection = Some(FindOneOptions::builder()
        .projection(doc! {"_id":0,"execution_attempts":1}).build());
    let record = match s.state_paced_decisions.find_one(
        doc! {"decision_id": &decision_id}, projection.clone(),
    ).await {
        Ok(Some(record)) => record,
        Ok(None) => {
            let account_decisions = s.database.collection::<Document>("account_live_mechanics_decisions");
            match account_decisions.find_one(
                doc! {"_id": &decision_id, "owner_uid": &owner_uid}, projection,
            ).await {
                Ok(Some(record)) => record,
                Ok(None) => return (StatusCode::NOT_FOUND, Json(serde_json::json!({
                    "error":"account or market decision not found for this owner",
                    "decision_id":decision_id
                }))),
                Err(error) => {
                    tracing::error!(error=%error, owner_uid=%owner_uid, decision_id=%decision_id,
                        "account decision execution-attempt lookup failed");
                    return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                        "error":"account decision execution attempts unavailable"
                    })));
                }
            }
        }
        Err(error) => {
            tracing::error!(error=%error, owner_uid=%owner_uid, decision_id=%decision_id,
                "decision execution-attempt lookup failed");
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"decision execution attempts unavailable"})));
        }
    };
    let attempts = record.get_array("execution_attempts").ok()
        .into_iter().flatten()
        .filter_map(|value| value.as_document())
        .filter(|attempt| decision_execution_attempt_owned_by(attempt, &owner_uid))
        .map(decision_execution_attempt_view)
        .collect::<Vec<_>>();
    let count = attempts.len();
    (StatusCode::OK, Json(serde_json::json!({
        "decision_id":decision_id,
        "items":attempts,
        "count":count
    })))
}

#[cfg(test)]
mod decision_execution_attempt_view_tests {
    use super::decision_execution_attempt_view;
    use mongodb::bson::doc;

    #[test]
    fn live_mechanics_decision_lookup_pins_the_same_symbol_venue_and_decision_id() {
        let filter = super::authoritative_state_paced_decision_filter(
            "BTCUSDT", Some("binance_usdm"), Some("decision-42"),
        );
        assert_eq!(filter.get_str("symbol").unwrap(), "BTCUSDT");
        assert_eq!(filter.get_str("venue").unwrap(), "binance_usdm");
        assert_eq!(filter.get_str("strategy_key").unwrap(), "qoin-vector-baseline");
        assert_eq!(filter.get_str("model_version").unwrap(), crate::state_paced::DEFAULT_MODEL_VERSION);
        assert_eq!(filter.get_str("decision_id").unwrap(), "decision-42");
    }

    #[test]
    fn default_mechanics_decision_prefers_an_owner_execution_attempt() {
        let base = super::authoritative_state_paced_decision_filter(
            "BTCUSDT", Some("binance_usdm"), None,
        );
        let filter = super::owner_executed_state_paced_decision_filter(base, "owner-a");
        assert_eq!(filter.get_str("symbol").unwrap(), "BTCUSDT");
        assert_eq!(filter.get_str("execution_attempts.owner_uid").unwrap(), "owner-a");
    }

    #[test]
    fn live_mechanics_sorts_by_the_authenticated_owners_execution_timestamp() {
        let sort = super::owner_execution_recency_sort("owner-a");
        assert_eq!(sort.get_i32(format!("owner_execution_updated_at_ms.{}", super::owner_execution_key("owner-a"))).unwrap(), -1);
        assert_eq!(sort.get_i32("window_end_ms").unwrap(), -1);
    }

    #[test]
    fn execution_attempt_record_lookup_uses_exact_shared_decision_identity() {
        let filter = doc! { "decision_id": "decision-1" };
        assert_eq!(filter.get_str("decision_id").unwrap(), "decision-1");
    }

    #[test]
    fn execution_attempt_projection_is_filtered_to_the_authenticated_owner() {
        let owner = "owner-a";
        let own = doc! { "owner_uid": "owner-a", "account_id": "account-1" };
        let other = doc! { "owner_uid": "owner-b", "account_id": "account-2" };
        assert!(super::decision_execution_attempt_owned_by(&own, owner));
        assert!(!super::decision_execution_attempt_owned_by(&other, owner));
    }

    #[test]
    fn execution_attempt_projection_exposes_economics_but_never_credentials() {
        let source = doc! {
            "owner_uid":"owner-a", "account_id":"account-a", "broker_id":"binance_usdm",
            "status":"filled", "skip_reason":mongodb::bson::Bson::Null,
            "client_order_id":"client-1", "broker_order_id":"broker-1",
            "fill_price":"100.25", "fill_quantity":"2", "fees":"0.04",
            "fees_currency":"USDT", "realized_pnl":"3.5",
            "dispatched_at_ms":10_i64, "acknowledged_at_ms":11_i64,
            "fill_time_ms":12_i64, "updated_at_ms":13_i64,
            "api_key":"must-not-leak", "secret":"must-not-leak"
        };
        let view = decision_execution_attempt_view(&source);
        assert_eq!(view["provider"], "binance_usdm");
        assert_eq!(view["fill_price"], "100.25");
        assert_eq!(view["realized_pnl"], "3.5");
        assert!(view.get("api_key").is_none());
        assert!(view.get("secret").is_none());
        assert!(view.get("owner_uid").is_none());
    }
}

pub(crate) async fn get_broker_accounts(State(s): State<AppState>, headers: HeaderMap) -> impl IntoResponse {
    let owner_uid = match qoin_uid_from_headers(s.identity_verifier.as_ref(), &headers).await {
        Ok(uid) => uid, Err(status) => return (status, Json(serde_json::json!({"error":"valid Qoin sign-in is required"}))),
    };
    if let Err(status) = ensure_user_record(&s.users, &owner_uid).await {
        return (status, Json(serde_json::json!({"error":"user account is unavailable"})));
    }
    let preferences: Collection<Document> = s.database.collection("trading_preferences");
    let selected_preferences = match preferences.find_one(doc!{"owner_uid":&owner_uid}, None).await {
        Ok(value) => value,
        Err(error) => {
            tracing::error!(error=%error, owner_uid=%owner_uid, "selected broker account lookup failed");
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"broker account selection is unavailable"})));
        }
    };
    let selected_account_ids: HashSet<String> = selected_preferences
        .and_then(|document| document.get_array("selected_account_ids").ok().cloned())
        .unwrap_or_default()
        .into_iter()
        .filter_map(|value| value.as_str().map(str::to_owned))
        .collect();
    let options = FindOptions::builder().sort(doc!{"updated_at":-1}).limit(250).build();
    let mut cursor = match s.broker_accounts.find(doc!{"owner_uid":&owner_uid},Some(options)).await {
        Ok(cursor) => cursor,
        Err(_) => return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"broker accounts unavailable"}))),
    };
    let mut items = Vec::new();
    loop {
        match cursor.try_next().await {
            Ok(Some(document)) => {
                let broker_id = document.get_str("broker_id").unwrap_or_default();
                let account_id = document.get_str("account_id").unwrap_or_default();
                let account_key = format!("{broker_id}:{account_id}");
                items.push(serde_json::json!({
                    "account_id":account_id,
                    "broker_id":broker_id,
                    "account_name":document.get_str("account_name").unwrap_or_default(),
                    "account_type":document.get_str("account_type").unwrap_or("unknown"),
                    "base_currency":document.get_str("base_currency").unwrap_or_default(),
                    "status":document.get_str("status").unwrap_or("unknown"),
                    "trading_enabled":document.get_bool("trading_enabled").unwrap_or(false),
                    "account_verified":document.get_bool("account_verified").unwrap_or(false),
                    "account_verified_at_ms":document.get_i64("account_verified_at_ms").ok(),
                    "market_data_verified":document.get_bool("market_data_verified").unwrap_or(false),
                    "market_data_verified_at_ms":document.get_i64("market_data_verified_at_ms").ok(),
                    "market_data_instrument_count":document.get_i64("market_data_instrument_count").ok(),
                    "provider_account_healthy":document.get_bool("provider_account_healthy").unwrap_or(false),
                    "oauth_authorized":document.get_bool("oauth_authorized").unwrap_or(false),
                    "source":document.get_str("source").unwrap_or("unknown"),
                    "selected_for_scanner":selected_account_ids.contains(&account_key)
                }));
            },
            Ok(None) => break,
            Err(_) => return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"broker accounts unavailable"}))),
        }
    }
    (StatusCode::OK, Json(serde_json::json!({"items":items})))
}

fn broker_receipt_ledger_status(status: &str) -> &'static str {
    match status.trim().to_ascii_lowercase().as_str() {
        "accepted" | "open" | "working" | "pending" => "accepted",
        "partially_filled" => "partially_filled",
        "filled" => "filled",
        "cancel_requested" => "cancel_pending",
        "cancelled" | "canceled" | "expired" => "cancelled",
        "rejected" => "rejected",
        "failed" => "failed",
        "confirmed" => "confirmed",
        _ => "reconciled_unknown",
    }
}

fn broker_receipt_lifecycle(
    receipt: &broker_contract::BrokerOrderReceipt,
    requested_quantity: rust_decimal::Decimal,
) -> Result<Option<crate::execution_lifecycle::OrderLifecycle>, String> {
    let status = receipt.status.trim().to_ascii_lowercase();
    let event = match status.as_str() {
        "accepted" | "open" | "working" | "pending" | "partially_filled" => {
            crate::execution_lifecycle::BrokerEvent::Accepted {
                broker_order_id: receipt.broker_order_id.clone(),
            }
        }
        "rejected" => crate::execution_lifecycle::BrokerEvent::Rejected {
            reason_code: receipt.raw_status.as_deref().filter(|value| !value.trim().is_empty())
                .unwrap_or("broker_rejected").to_owned(),
        },
        "failed" => crate::execution_lifecycle::BrokerEvent::Failed {
            reason_code: receipt.raw_status.as_deref().filter(|value| !value.trim().is_empty())
                .unwrap_or("broker_failed").to_owned(),
        },
        // A status label alone is not a fill report. Never invent quantities,
        // prices, fees, or a position transition from a terminal status string.
        _ => return Ok(None),
    };
    let mut lifecycle = crate::execution_lifecycle::OrderLifecycle::new(
        receipt.client_order_id.clone(),
        requested_quantity,
    ).map_err(|error| format!("order lifecycle initialization failed: {error:?}"))?;
    lifecycle.apply(event)
        .map_err(|error| format!("broker receipt lifecycle transition failed: {error:?}"))?;
    Ok(Some(lifecycle))
}

fn apply_broker_execution_reports(
    existing: Option<crate::execution_lifecycle::OrderLifecycle>,
    receipt: &broker_contract::BrokerOrderReceipt,
    requested_quantity: rust_decimal::Decimal,
    reports: &[broker_contract::BrokerExecutionReport],
) -> Result<Option<crate::execution_lifecycle::OrderLifecycle>, String> {
    let mut lifecycle = match existing {
        Some(value) => value,
        None if !reports.is_empty()
            && matches!(receipt.status.trim().to_ascii_lowercase().as_str(), "rejected" | "failed") =>
        {
            // A terminal reject/failure may apply to the unfilled remainder of
            // an order that already executed partially. Start from Accepted so
            // authoritative fills can be replayed before interpreting the
            // terminal remainder status.
            let mut value = crate::execution_lifecycle::OrderLifecycle::new(
                receipt.client_order_id.clone(), requested_quantity,
            ).map_err(|error| format!("order lifecycle initialization failed: {error:?}"))?;
            value.apply(crate::execution_lifecycle::BrokerEvent::Accepted {
                broker_order_id: receipt.broker_order_id.clone(),
            }).map_err(|error| format!("broker acceptance transition failed: {error:?}"))?;
            value
        }
        None => match broker_receipt_lifecycle(receipt, requested_quantity)? {
            Some(value) => value,
            None if !receipt.broker_order_id.trim().is_empty() => {
                let mut value = crate::execution_lifecycle::OrderLifecycle::new(
                    receipt.client_order_id.clone(), requested_quantity,
                ).map_err(|error| format!("order lifecycle initialization failed: {error:?}"))?;
                value.apply(crate::execution_lifecycle::BrokerEvent::Accepted {
                    broker_order_id: receipt.broker_order_id.clone(),
                }).map_err(|error| format!("broker acceptance transition failed: {error:?}"))?;
                value
            }
            None => return Ok(None),
        },
    };
    let broker_status = receipt.status.trim().to_ascii_lowercase();
    if matches!(broker_status.as_str(), "filled" | "partially_filled")
        && reports.is_empty()
        && lifecycle.filled_quantity < requested_quantity
    {
        return Err("broker reports a fill but supplied no authoritative execution details".into());
    }
    let mut ordered = reports.iter().collect::<Vec<_>>();
    ordered.sort_by_key(|report| (report.event_time_ms, report.execution_id.clone()));
    for report in ordered {
        if !report.broker_id.eq_ignore_ascii_case(&receipt.broker_id)
            || report.account_id != receipt.account_id
            || report.broker_order_id != receipt.broker_order_id
            || report.execution_id.trim().is_empty()
            || report.event_time_ms <= 0
            || report.cumulative_quantity <= rust_decimal::Decimal::ZERO
            || report.cumulative_quantity > requested_quantity
        {
            return Err("broker execution report identity, timestamp or cumulative quantity is invalid".into());
        }
        let applied = lifecycle.apply_execution(
            report.execution_id.clone(),
            report.last_fill_quantity,
            report.last_fill_price,
            report.cumulative_quantity == requested_quantity,
            report.fee_amount,
            report.fee_currency.as_deref(),
        ).map_err(|error| format!("broker execution lifecycle transition failed: {error:?}"))?;
        if applied && lifecycle.filled_quantity != report.cumulative_quantity {
            return Err("broker execution cumulative quantity does not match the durable lifecycle".into());
        }
    }
    match broker_status.as_str() {
        "cancel_requested" if lifecycle.status != crate::execution_lifecycle::OrderStatus::CancelPending => {
            lifecycle.apply(crate::execution_lifecycle::BrokerEvent::CancelRequested)
                .map_err(|error| format!("broker cancellation transition failed: {error:?}"))?;
        }
        "cancelled" | "canceled" | "expired"
            if lifecycle.status != crate::execution_lifecycle::OrderStatus::Cancelled =>
        {
            lifecycle.apply(crate::execution_lifecycle::BrokerEvent::Cancelled)
                .map_err(|error| format!("broker cancellation transition failed: {error:?}"))?;
        }
        "rejected" if lifecycle.filled_quantity == rust_decimal::Decimal::ZERO
            && lifecycle.status != crate::execution_lifecycle::OrderStatus::Rejected =>
        {
            lifecycle.apply(crate::execution_lifecycle::BrokerEvent::Rejected {
                reason_code: receipt.raw_status.as_deref().filter(|value| !value.trim().is_empty())
                    .unwrap_or("broker_rejected").to_owned(),
            }).map_err(|error| format!("broker rejection transition failed: {error:?}"))?;
        }
        "failed" if lifecycle.filled_quantity == rust_decimal::Decimal::ZERO
            && lifecycle.status != crate::execution_lifecycle::OrderStatus::Failed =>
        {
            lifecycle.apply(crate::execution_lifecycle::BrokerEvent::Failed {
                reason_code: receipt.raw_status.as_deref().filter(|value| !value.trim().is_empty())
                    .unwrap_or("broker_failed").to_owned(),
            }).map_err(|error| format!("broker failure transition failed: {error:?}"))?;
        }
        "filled" if lifecycle.status != crate::execution_lifecycle::OrderStatus::Filled => {
            return Err("broker reports the order filled but reconciled executions do not total the requested quantity".into());
        }
        "partially_filled" if lifecycle.status == crate::execution_lifecycle::OrderStatus::Filled => {
            return Err("broker reports a partial fill but reconciled executions total the full requested quantity".into());
        }
        _ => {}
    }
    Ok(Some(lifecycle))
}


/// Persist broker execution reports before the parent order can be marked
/// reconciled. The unique owner/provider/account/execution identity index makes
/// concurrent stream and polling delivery converge on one immutable event.
fn broker_execution_fingerprint(
    report: &broker_contract::BrokerExecutionReport,
    client_order_id: &str,
    requested_quantity: rust_decimal::Decimal,
) -> String {
    format!(
        "{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}",
        client_order_id,
        report.broker_order_id,
        report.cumulative_quantity.normalize(),
        report.last_fill_quantity.normalize(),
        report.last_fill_price.normalize(),
        report.fee_amount.map(|value| value.normalize().to_string()).unwrap_or_else(|| "none".into()),
        report.fee_currency.as_deref().unwrap_or(""),
        report.realized_pnl.map(|value| value.normalize().to_string()).unwrap_or_else(|| "none".into()),
        report.provider_position_id.as_deref().unwrap_or("no-provider-position-id"),
        report.event_time_ms,
        report.broker_id.to_ascii_lowercase(),
        report.account_id,
        requested_quantity.normalize(),
        report.cumulative_quantity == requested_quantity,
    )
}

fn exact_provider_position_id_for_reports<'a>(
    reports: &'a [broker_contract::BrokerExecutionReport],
) -> Option<&'a str> {
    let position_id = reports.first()?.provider_position_id.as_deref()?;
    if position_id.trim().is_empty()
        || reports.iter().any(|report| report.provider_position_id.as_deref() != Some(position_id))
    {
        return None;
    }
    Some(position_id)
}

fn fresh_position_matches_confirmed_opening_fill(
    position: &broker_contract::BrokerPositionSnapshot,
    broker_id: &str,
    account_id: &str,
    instrument_id: &str,
    side: broker_contract::OrderSide,
    minimum_observed_at_ms: i64,
    now_ms: i64,
) -> bool {
    position.validate(broker_id, account_id).is_ok()
        && position.instrument_id == instrument_id
        && position.side == side
        && position.quantity > Decimal::ZERO
        && position.stop_loss.is_some()
        && position.observed_at_ms >= minimum_observed_at_ms
        && position.observed_at_ms <= now_ms
        && now_ms.saturating_sub(position.observed_at_ms) <= 5_000
}

/// Create or refresh the Adaptive Timing association only after durable provider
/// execution reports and a fresh, identity-matched provider position snapshot exist.
async fn register_confirmed_live_position_timing(
    state: &AppState,
    owner_uid: &str,
    submission: &BrokerOrderSubmission,
    receipt: &broker_contract::BrokerOrderReceipt,
    reports: &[broker_contract::BrokerExecutionReport],
    lifecycle: &crate::execution_lifecycle::OrderLifecycle,
    adapter: &dyn broker_contract::BrokerAdapter,
) -> Result<Option<Document>, String> {
    use rust_decimal::prelude::ToPrimitive;
    if submission.order.reduce_only || lifecycle.filled_quantity <= Decimal::ZERO || reports.is_empty() {
        return Ok(None);
    }
    if lifecycle.broker_order_id.as_deref() != Some(receipt.broker_order_id.as_str())
        || reports.iter().any(|report|
            !report.broker_id.eq_ignore_ascii_case(&receipt.broker_id)
                || report.account_id != receipt.account_id
                || report.broker_order_id != receipt.broker_order_id)
        || reports.last().is_none_or(|report| report.cumulative_quantity != lifecycle.filled_quantity)
    {
        return Err("confirmed timing association requires matching durable provider fills".into());
    }
    let approval = match state.database.collection::<Document>("portfolio_risk_approvals")
        .find_one(doc! {
            "owner_uid": owner_uid,
            "client_order_id": &submission.order.client_order_id,
            "broker_id": &receipt.broker_id,
            "account_id": &receipt.account_id,
            "instrument_id": &submission.order.instrument_id,
            "account_mechanics_decision_id": &submission.account_mechanics_decision_id,
        }, None).await.map_err(|error| format!("adaptive opening approval lookup failed: {error}"))? {
            Some(value) => value,
            None => return Ok(None), // non-Mechanics or legacy order; no inferred edge
        };
    let account_decision_id = approval.get_str("account_mechanics_decision_id").unwrap_or_default().trim();
    let account_risk_plan_id = approval.get_str("account_risk_plan_id").unwrap_or_default().trim();
    let edge_generation = approval.get_i64("account_edge_generation").unwrap_or_default();
    let schema_fingerprint = submission.account_edge_schema_fingerprint.as_deref().unwrap_or_default().trim();
    let worker_lease_owner = submission.worker_lease_owner.as_deref().unwrap_or_default().trim();
    let worker_fencing_generation = submission.worker_fencing_generation.unwrap_or_default();
    let session_generation = submission.live_session_generation.unwrap_or_default();
    let persisted_risk_plan = approval.get_document("account_risk_plan")
        .map_err(|_| "account risk approval is missing its persisted account-local plan".to_owned())?;
    let pattern_key = approval.get_str("adaptive_pattern_key").unwrap_or_default().trim();
    let edge_id = approval.get_str("adaptive_edge_id").unwrap_or_default().trim();
    let model_version = approval.get_str("adaptive_model_version").unwrap_or_default().trim();
    let direction = approval.get_str("adaptive_edge_direction").unwrap_or_default().to_ascii_lowercase();
    let expected_direction = match submission.order.side {
        broker_contract::OrderSide::Buy => "buy",
        broker_contract::OrderSide::Sell => "sell",
    };
    if account_decision_id.is_empty()
        || account_decision_id != submission.account_mechanics_decision_id
        || account_risk_plan_id != account_decision_id
        || persisted_risk_plan.get_str("owner_uid").ok() != Some(owner_uid)
        || persisted_risk_plan.get_str("broker_id").ok() != Some(receipt.broker_id.as_str())
        || persisted_risk_plan.get_str("account_id").ok() != Some(receipt.account_id.as_str())
        || persisted_risk_plan.get_str("instrument_id").ok() != Some(submission.order.instrument_id.as_str())
        || persisted_risk_plan.get_str("account_mechanics_decision_id").ok() != Some(account_decision_id)
        || persisted_risk_plan.get_str("schema_fingerprint").ok() != Some(schema_fingerprint)
        || persisted_risk_plan.get_str("edge_id").ok() != Some(edge_id)
        || persisted_risk_plan.get_i64("edge_generation").ok() != Some(edge_generation)
        || edge_id.is_empty()
        || submission.account_edge_id.as_deref() != Some(edge_id)
        || edge_generation <= 0
        || submission.account_edge_generation != Some(edge_generation)
        || schema_fingerprint.is_empty()
        || worker_lease_owner.is_empty()
        || worker_fencing_generation <= 0
        || session_generation <= 0
        || pattern_key.is_empty()
        || model_version != crate::adaptive_mechanics::ADAPTIVE_MECHANICS_MODEL_VERSION
        || direction != expected_direction
    {
        return Err("confirmed position is missing exact account decision, risk-plan, schema or session fencing identity".into());
    }
    // Every confirmed execution must name the same provider-native position.
    // An order/fill ID or instrument key is not a substitute for this evidence.
    let Some(correlated_position_id) = exact_provider_position_id_for_reports(reports) else {
        return Ok(None);
    };
    let now_ms = chrono::Utc::now().timestamp_millis();
    let positions = adapter.open_positions(owner_uid, &receipt.account_id).await
        .map_err(|error| format!("authoritative provider position inventory unavailable: {error}"))?;
    if positions.iter().any(|position| position.validate(&receipt.broker_id, &receipt.account_id).is_err()
        || position.observed_at_ms > now_ms
        || now_ms.saturating_sub(position.observed_at_ms) > 5_000)
    {
        return Err("provider position inventory is stale or contains a mismatched position".into());
    }
    let matching: Vec<_> = positions.into_iter().filter(|position|
        fresh_position_matches_confirmed_opening_fill(
            position, &receipt.broker_id, &receipt.account_id,
            &submission.order.instrument_id, submission.order.side,
            reports.last().map(|report| report.event_time_ms).unwrap_or_default(), now_ms,
        )
    ).collect();
    if matching.len() != 1 || matching[0].position_id != correlated_position_id {
        // Require the exact position ID carried by every confirmed provider fill.
        // A same-symbol/same-side position is not causal evidence.
        return Ok(None);
    }
    let position = matching.into_iter().next().expect("one matching position");
    let associations = state.database.collection::<Document>("live_position_timing_associations");
    let identity = doc! {
        "owner_uid": owner_uid,
        "broker_id": receipt.broker_id.to_ascii_lowercase(),
        "account_id": &receipt.account_id,
        "provider_position_id": &position.position_id,
    };
    let index = mongodb::IndexModel::builder()
        .keys(doc! {
            "owner_uid": 1, "broker_id": 1, "account_id": 1, "provider_position_id": 1
        })
        .options(IndexOptions::builder().unique(true)
            .name("uq_live_timing_position_owner_broker_account_position".to_owned()).build())
        .build();
    associations.create_index(index, None).await
        .map_err(|error| format!("live timing position identity index unavailable: {error}"))?;
    let existing = associations.find_one(identity.clone(), None).await
        .map_err(|error| format!("live timing association lookup failed: {error}"))?;
    if let Some(existing) = existing.as_ref() {
        if existing.get_str("opening_edge_id").ok() != Some(edge_id)
            || existing.get_str("opening_pattern_key").ok() != Some(pattern_key)
            || existing.get_str("opening_model_version").ok() != Some(model_version)
            || existing.get_str("instrument_id").ok() != Some(position.instrument_id.as_str())
            || existing.get_str("client_order_id").ok() != Some(submission.order.client_order_id.as_str())
            || existing.get_str("account_mechanics_decision_id").ok() != Some(account_decision_id)
            || existing.get_str("account_risk_plan_id").ok() != Some(account_risk_plan_id)
            || existing.get_str("schema_fingerprint").ok() != Some(schema_fingerprint)
            || existing.get_i64("edge_generation").ok() != Some(edge_generation)
        {
            return Err("provider position already has a different immutable opening-edge association".into());
        }
    } else if position.quantity != lifecycle.filled_quantity {
        // A pre-existing net position cannot be attributed to this order unless
        // its full provider quantity exactly equals the authoritative fill quantity.
        return Ok(None);
    }
    if position.stop_loss.is_none() {
        return Err("provider position has no confirmed protective stop; timing association withheld".into());
    }
    let stop = position.stop_loss.expect("checked stop");
    let stop_f64 = stop.to_f64().ok_or("provider protective stop cannot be represented for timing")?;
    let position_doc = mongodb::bson::to_document(&position)
        .map_err(|error| format!("provider position snapshot serialization failed: {error}"))?;
    let update = doc! {
        "$setOnInsert": {
            "owner_uid": owner_uid,
            "broker_id": receipt.broker_id.to_ascii_lowercase(),
            "account_id": &receipt.account_id,
            "provider_position_id": &position.position_id,
            "instrument_id": &position.instrument_id,
            "side": expected_direction,
            "opening_pattern_key": pattern_key,
            "opening_edge_id": edge_id,
            "opening_model_version": model_version,
            "account_mechanics_decision_id": account_decision_id,
            "account_risk_plan_id": account_risk_plan_id,
            "schema_fingerprint": schema_fingerprint,
            "edge_generation": edge_generation,
            "session_generation": session_generation,
            "worker_lease_owner": worker_lease_owner,
            "worker_fencing_generation": worker_fencing_generation,
            "client_order_id": &submission.order.client_order_id,
            "broker_order_id": &receipt.broker_order_id,
            "created_at_ms": now_ms,
        },
        "$set": {
            "confirmed_quantity": mongodb::bson::to_bson(&position.quantity).map_err(|error| error.to_string())?,
            "confirmed_protective_stop": mongodb::bson::to_bson(&stop).map_err(|error| error.to_string())?,
            "provider_observed_at_ms": position.observed_at_ms,
            "provider_position_snapshot": position_doc,
            "lifecycle_status": "active",
            "last_confirmed_at_ms": now_ms,
            "updated_at_ms": now_ms,
        },
        "$inc": { "association_revision": 1_i64, "association_fencing_generation": 1_i64 }
    };
    // Compare-and-increment the durable association fence. Concurrent retries
    // that read the same generation cannot both refresh the position snapshot.
    let mut association_filter = identity.clone();
    if let Some(existing) = existing.as_ref() {
        association_filter.insert("opening_edge_id", edge_id);
        association_filter.insert(
            "association_fencing_generation",
            existing.get_i64("association_fencing_generation").unwrap_or(0),
        );
    } else {
        association_filter.insert("opening_edge_id", doc! { "$exists": false });
    }
    associations.update_one(
        association_filter,
        update,
        mongodb::options::UpdateOptions::builder().upsert(true).build(),
    ).await.map_err(|error| format!("durable opening-edge position association failed: {error}"))?;
    let key = crate::instrument_workers::InstrumentWorkerKey {
        owner: owner_uid.to_owned(),
        broker: receipt.broker_id.to_ascii_lowercase(),
        account: receipt.account_id.clone(),
        instrument: position.instrument_id.clone(),
    };
    state.instrument_workers.start_worker(key.clone(), None).await
        .map_err(|error| format!("exact owning instrument worker could not be restored: {error}"))?;
    state.instrument_workers.set_open_trade_timing(&key, crate::adaptive_timing::OpenTradeTiming {
        trade_id: position.position_id.clone(),
        opening_pattern_key: pattern_key.to_owned(),
        opening_edge_id: edge_id.to_owned(),
        opening_model_version: model_version.to_owned(),
        direction: if direction == "buy" { 1 } else { -1 },
        protective_stop_price: stop_f64,
    }).await.map_err(|error| format!("confirmed opening-edge timing could not be installed: {error}"))?;
    associations.find_one(identity, None).await
        .map_err(|error| format!("persisted timing association verification failed: {error}"))
}

/// Restore only associations which still exist in a fresh, owner-authorized provider
/// inventory. A missing provider position is never recreated from MongoDB alone.
pub(crate) async fn restore_active_live_position_timing_associations(state: &AppState) -> Result<usize, String> {
    use futures_util::TryStreamExt;
    use rust_decimal::prelude::ToPrimitive;
    let associations = state.database.collection::<Document>("live_position_timing_associations");
    let index = mongodb::IndexModel::builder()
        .keys(doc! { "owner_uid": 1, "broker_id": 1, "account_id": 1, "provider_position_id": 1 })
        .options(IndexOptions::builder().unique(true)
            .name("uq_live_timing_position_owner_broker_account_position".to_owned()).build())
        .build();
    associations.create_index(index, None).await
        .map_err(|error| format!("live timing association index recovery failed: {error}"))?;
    let mut cursor = associations.find(doc! { "lifecycle_status": { "$in": ["active", "provider_position_unverified"] } }, None).await
        .map_err(|error| format!("active live timing association query failed: {error}"))?;
    let mut restored = 0usize;
    while let Some(document) = cursor.try_next().await
        .map_err(|error| format!("live timing association cursor failed: {error}"))? {
        let owner = document.get_str("owner_uid").unwrap_or_default().to_owned();
        let broker = document.get_str("broker_id").unwrap_or_default().to_ascii_lowercase();
        let account = document.get_str("account_id").unwrap_or_default().to_owned();
        let position_id = document.get_str("provider_position_id").unwrap_or_default().to_owned();
        let instrument = document.get_str("instrument_id").unwrap_or_default().to_owned();
        let pattern = document.get_str("opening_pattern_key").unwrap_or_default().to_owned();
        let edge = document.get_str("opening_edge_id").unwrap_or_default().to_owned();
        let model = document.get_str("opening_model_version").unwrap_or_default().to_owned();
        let direction = document.get_str("side").unwrap_or_default().to_owned();
        if owner.is_empty() || broker.is_empty() || account.is_empty() || position_id.is_empty()
            || instrument.is_empty() || pattern.is_empty() || edge.is_empty()
            || model != crate::adaptive_mechanics::ADAPTIVE_MECHANICS_MODEL_VERSION
        { continue; }
        // New associations are recoverable only when their exact account
        // Mechanics decision and account risk plan still exist with matching
        // owner/broker/account/instrument/edge/schema identity. Legacy records
        // retain their existing provider-position identity checks below.
        let account_decision_id = document.get_str("account_mechanics_decision_id").unwrap_or_default();
        if !account_decision_id.is_empty() {
            let risk_plan_id = document.get_str("account_risk_plan_id").unwrap_or_default();
            let schema_fingerprint = document.get_str("schema_fingerprint").unwrap_or_default();
            let edge_generation = document.get_i64("edge_generation").unwrap_or_default();
            if risk_plan_id != account_decision_id || schema_fingerprint.is_empty() || edge_generation <= 0 {
                continue;
            }
            let account_decisions = state.database.collection::<Document>("account_live_mechanics_decisions");
            let account_decision = account_decisions.find_one(doc! {
                "_id": account_decision_id,
                "owner_uid": &owner,
                "broker_id": &broker,
                "account_id": &account,
                "instrument_id": &instrument,
                "schema_fingerprint": schema_fingerprint,
                "edge_execution_eligible": true,
                "edge_lifecycle.edge_id": &edge,
                "edge_lifecycle.generation": edge_generation,
            }, None).await;
            if !matches!(account_decision, Ok(Some(_))) {
                continue;
            }
            let risk_plans = state.database.collection::<Document>("account_live_execution_risk_plans");
            let risk_plan = risk_plans.find_one(doc! {
                "_id": risk_plan_id,
                "owner_uid": &owner,
                "broker_id": &broker,
                "account_id": &account,
                "instrument_id": &instrument,
                "account_mechanics_decision_id": account_decision_id,
                "schema_fingerprint": schema_fingerprint,
                "edge_id": &edge,
                "edge_generation": edge_generation,
            }, None).await;
            if !matches!(risk_plan, Ok(Some(_))) {
                continue;
            }
        }
        let registered = match state.broker_registry.resolve(&broker) { Ok(value) => value, Err(_) => continue };
        let adapter = match registered.account_scoped_adapter(&owner,&account,&state.database).await {
            Ok(Some(value)) => value, Ok(None) => registered, Err(_) => continue,
        };
        if adapter.authorize_account(&owner,&account,&state.broker_environment,&state.database).await.is_err() { continue; }
        let now_ms = chrono::Utc::now().timestamp_millis();
        let positions = match adapter.open_positions(&owner,&account).await { Ok(value) => value, Err(_) => continue };
        let position = positions.into_iter().find(|position| position.position_id == position_id
            && position.instrument_id == instrument
            && position.validate(&broker,&account).is_ok()
            && position.observed_at_ms <= now_ms
            && now_ms.saturating_sub(position.observed_at_ms) <= 5_000
            && position.stop_loss.is_some());
        let Some(position) = position else {
            let _ = associations.update_one(
                doc! { "_id": document.get_object_id("_id").ok() },
                doc! { "$set": { "lifecycle_status": "provider_position_unverified", "updated_at_ms": now_ms } },
                None,
            ).await;
            continue;
        };
        if position.side != (if direction == "buy" { broker_contract::OrderSide::Buy } else { broker_contract::OrderSide::Sell }) {
            continue;
        }
        let stop = position.stop_loss.and_then(|value| value.to_f64()).ok_or("confirmed stop conversion failed")?;
        let key = crate::instrument_workers::InstrumentWorkerKey {
            owner: owner.clone(), broker: broker.clone(), account: account.clone(), instrument: instrument.clone(),
        };
        if let Err(error) = state.instrument_workers.start_worker(key.clone(), None).await {
            tracing::warn!(owner_uid=%owner, broker_id=%broker, account_id=%account,
                instrument_id=%instrument, %error, "Live timing worker recovery deferred");
            continue;
        }
        if let Err(error) = state.instrument_workers.set_open_trade_timing(&key, crate::adaptive_timing::OpenTradeTiming {
            trade_id: position_id,
            opening_pattern_key: pattern,
            opening_edge_id: edge,
            opening_model_version: model,
            direction: if direction == "buy" { 1 } else { -1 },
            protective_stop_price: stop,
        }).await {
            tracing::warn!(owner_uid=%owner, broker_id=%broker, account_id=%account,
                instrument_id=%instrument, %error, "Live timing association restore deferred");
            continue;
        }
        let _ = associations.update_one(
            doc! { "_id": document.get_object_id("_id").ok(), "lifecycle_status": "active" },
            doc! { "$set": {
                "confirmed_quantity": mongodb::bson::to_bson(&position.quantity).map_err(|error| error.to_string())?,
                "confirmed_protective_stop": mongodb::bson::to_bson(&position.stop_loss).map_err(|error| error.to_string())?,
                "provider_observed_at_ms": position.observed_at_ms,
                "provider_position_snapshot": mongodb::bson::to_document(&position).map_err(|error| error.to_string())?,
                "last_confirmed_at_ms": now_ms,
                "updated_at_ms": now_ms,
            }, "$inc": { "association_revision": 1_i64, "association_fencing_generation": 1_i64 } },
            None,
        ).await;
        restored = restored.saturating_add(1);
    }
    Ok(restored)
}

fn live_timing_close_operation_is_settled(operation: Option<&Document>) -> bool {
    operation.is_some_and(|operation| {
        let details = operation.get_document("execution_reconciliation").ok();
        operation.get_str("status").ok() == Some("settled")
            && operation.get_str("reconciliation_status").ok() == Some("settled")
            && operation.get_str("accounting_status").ok() == Some("settled")
            && details.is_some_and(|details|
                details.get_str("accounting_status").ok() == Some("settled")
                    && details.get_bool("position_converged").ok() == Some(true)
                    && details.get_i64("fill_count").is_ok_and(|count| count > 0)
                    && details.get_document("settlement").is_ok_and(|settlement| !settlement.is_empty())
            )
    })
}

fn live_timing_absent_position_can_complete(operation: Option<&Document>) -> bool {
    operation.is_none_or(|operation|
        live_timing_close_operation_is_settled(Some(operation))
            || operation.get_str("status").ok() == Some("rejected")
    )
}

fn live_timing_residual_retry_is_safe(operation: Option<&Document>, position_still_open: bool) -> bool {
    position_still_open && live_timing_close_operation_is_settled(operation)
}

fn live_timing_prior_close_blocks_new_dispatch(operation: Option<&Document>) -> bool {
    operation.is_some_and(|operation|
        !live_timing_close_operation_is_settled(Some(operation))
            && !live_timing_close_operation_allows_fresh_retry(Some(operation))
    )
}

fn live_timing_close_operation_allows_fresh_retry(operation: Option<&Document>) -> bool {
    // No ledger row means the close handler failed before durable reservation,
    // so it could not have sent a provider request. A persisted operation is
    // retryable only for states that prove no close remains in flight.
    operation.is_none_or(|operation|
        matches!(
            operation.get_str("status").unwrap_or_default(),
            "accounting_snapshot_unavailable" | "rejected"
        )
    )
}


fn live_timing_close_http_outcome(status: StatusCode) -> (&'static str, Option<&'static str>) {
    if status == StatusCode::OK {
        ("accepted_unconfirmed", None)
    } else if status == StatusCode::NOT_FOUND {
        // The close handler checks provider inventory before dispatch. A 404
        // therefore means the position was already absent; it is not evidence
        // that this timing instruction closed it.
        ("completed", Some("closed_external"))
    } else {
        // All other failures need reconciliation: some (for example auth or
        // preflight failures) have no operation row, while a provider rejection
        // has a durable no-fill row. The reconciliation path distinguishes them
        // before rotating to another idempotency key.
        ("reconciliation_required", None)
    }
}

fn live_timing_exit_idempotency_key(
    owner: &str, broker: &str, account: &str, position_id: &str, edge_id: &str, retry: u64,
) -> String {
    use sha2::Digest;
    let identity = format!("{owner}|{broker}|{account}|{position_id}|{edge_id}|{retry}");
    let digest = sha2::Sha256::digest(identity.as_bytes());
    let digest_hex = digest.iter().map(|byte| format!("{byte:02x}")).collect::<String>();
    format!("qoin-timing-exit-{}", &digest_hex[..40])
}

fn live_timing_exit_instruction_matches_association(
    instruction: &Document,
    association: &Document,
    association_generation: i64,
) -> bool {
    let owner = association.get_str("owner_uid").unwrap_or_default();
    let broker = association.get_str("broker_id").unwrap_or_default();
    let account = association.get_str("account_id").unwrap_or_default();
    let position = association.get_str("provider_position_id").unwrap_or_default();
    let instrument = association.get_str("instrument_id").unwrap_or_default();
    let edge = association.get_str("opening_edge_id").unwrap_or_default();
    !owner.is_empty() && !broker.is_empty() && !account.is_empty()
        && !position.is_empty() && !instrument.is_empty() && !edge.is_empty()
        && instruction.get_str("owner_uid").ok() == Some(owner)
        && instruction.get_str("broker_id").ok() == Some(broker)
        && instruction.get_str("account_id").ok() == Some(account)
        && instruction.get_str("provider_position_id").ok() == Some(position)
        && instruction.get_str("instrument_id").ok() == Some(instrument)
        && instruction.get_str("opening_edge_id").ok() == Some(edge)
        && instruction.get_str("opening_pattern_key").ok() == association.get_str("opening_pattern_key").ok()
        && instruction.get_str("opening_model_version").ok() == association.get_str("opening_model_version").ok()
        && instruction.get_str("account_mechanics_decision_id").unwrap_or_default()
            == association.get_str("account_mechanics_decision_id").unwrap_or_default()
        && instruction.get_str("account_risk_plan_id").unwrap_or_default()
            == association.get_str("account_risk_plan_id").unwrap_or_default()
        && instruction.get_str("schema_fingerprint").unwrap_or_default()
            == association.get_str("schema_fingerprint").unwrap_or_default()
        && instruction.get_i64("edge_generation").unwrap_or_default()
            == association.get_i64("edge_generation").unwrap_or_default()
        && instruction.get_i64("session_generation").unwrap_or_default()
            == association.get_i64("session_generation").unwrap_or_default()
        && instruction.get_i64("worker_fencing_generation").unwrap_or_default()
            == association.get_i64("worker_fencing_generation").unwrap_or_default()
        && instruction.get_i64("association_fencing_generation").unwrap_or_default()
            == association_generation
}

/// Poll broker-confirmed opening-edge associations and dispatch a durable,
/// idempotent reduce-only close when the owning instrument worker requires
/// timing risk reduction. Accepted closes remain unconfirmed until provider
/// inventory removes the exact provider position.
pub(crate) async fn process_live_timing_exit_associations(
    state: &AppState,
) -> Result<usize, String> {
    use futures_util::TryStreamExt;
    use rust_decimal::prelude::ToPrimitive;

    const MAX_ASSOCIATIONS_PER_PASS: i64 = 200;
    static LIVE_TIMING_EXIT_INSTRUCTION_INDEX: tokio::sync::OnceCell<()> =
        tokio::sync::OnceCell::const_new();

    let associations = state.database.collection::<Document>("live_position_timing_associations");
    let instructions = state.database.collection::<Document>("live_timing_exit_instructions");
    // The previous index omitted edge identity and blocked a later, distinct
    // opening of the same provider position. The deterministic _id now scopes
    // owner + broker + account + position + opening edge.
    let index = mongodb::IndexModel::builder()
        .keys(doc! { "owner_uid": 1, "broker_id": 1, "account_id": 1, "provider_position_id": 1, "opening_edge_id": 1 })
        .options(IndexOptions::builder().unique(true)
            .name("uq_live_timing_exit_instruction_position_edge".to_owned()).build())
        .build();
    LIVE_TIMING_EXIT_INSTRUCTION_INDEX.get_or_try_init(|| async {
        // Migrate the legacy key once per process, not once per five-second
        // supervisor pass. Repeated DDL on every pass adds database load and
        // lets separate replicas race the same obsolete-index drop.
        let _ = instructions.drop_index("uq_live_timing_exit_instruction_position", None).await;
        instructions.create_index(index, None).await
            .map(|_| ())
            .map_err(|error| format!("Live timing exit instruction index unavailable: {error}"))
    }).await?;

    let mut cursor = associations.find(
        doc! { "lifecycle_status": "active" },
        Some(mongodb::options::FindOptions::builder()
            // Round-robin through the complete active set. Sorting only by
            // creation/update time permanently starves every association after
            // the first 200 when older positions remain open for days.
            .sort(doc! { "last_timing_supervisor_check_at_ms": 1, "updated_at_ms": 1 })
            .limit(MAX_ASSOCIATIONS_PER_PASS)
            .build()),
    ).await.map_err(|error| format!("Live timing association scan failed: {error}"))?;
    let mut processed = 0_usize;
    while let Some(association) = cursor.try_next().await
        .map_err(|error| format!("Live timing association cursor failed: {error}"))?
    {
        let check_at_ms = chrono::Utc::now().timestamp_millis();
        let association_id = association.get("_id").cloned()
            .ok_or_else(|| "Live timing association is missing its MongoDB identity".to_owned())?;
        associations.update_one(
            doc! { "_id": association_id, "lifecycle_status": "active" },
            doc! { "$set": { "last_timing_supervisor_check_at_ms": check_at_ms } },
            None,
        ).await.map_err(|error| format!("Live timing supervisor fairness checkpoint failed: {error}"))?;
        let owner = association.get_str("owner_uid").unwrap_or_default().to_owned();
        let broker = association.get_str("broker_id").unwrap_or_default().to_ascii_lowercase();
        let account = association.get_str("account_id").unwrap_or_default().to_owned();
        let position_id = association.get_str("provider_position_id").unwrap_or_default().to_owned();
        let instrument = association.get_str("instrument_id").unwrap_or_default().to_owned();
        let edge_id = association.get_str("opening_edge_id").unwrap_or_default().to_owned();
        let pattern = association.get_str("opening_pattern_key").unwrap_or_default().to_owned();
        let association_generation = association.get_i64("association_fencing_generation").unwrap_or(0);
        if owner.is_empty() || broker.is_empty() || account.is_empty()
            || position_id.is_empty() || instrument.is_empty()
            || edge_id.is_empty() || pattern.is_empty()
        {
            tracing::error!(owner_uid=%owner, broker_id=%broker, account_id=%account,
                position_id=%position_id, "incomplete Live timing association; refusing automatic close");
            continue;
        }
        let instruction_id = format!(
            "{}:{}|{}:{}|{}:{}|{}:{}|{}:{}",
            owner.len(), owner, broker.len(), broker, account.len(), account,
            position_id.len(), position_id, edge_id.len(), edge_id,
        );
        let instruction_filter = doc! { "_id": &instruction_id };
        let now_ms = chrono::Utc::now().timestamp_millis();

        // Resolve and authorize the exact owner/account adapter before reading
        // position state or evaluating the opening edge.
        let registered = match state.broker_registry.resolve(&broker) {
            Ok(adapter) => adapter,
            Err(error) => {
                tracing::warn!(owner_uid=%owner, broker_id=%broker, %error,
                    "Live timing exit adapter unavailable");
                continue;
            }
        };
        let adapter = match registered.account_scoped_adapter(&owner, &account, &state.database).await {
            Ok(Some(scoped)) => scoped,
            Ok(None) => registered,
            Err(error) => {
                tracing::warn!(owner_uid=%owner, broker_id=%broker, account_id=%account,
                    %error, "Live timing exit account adapter unavailable");
                continue;
            }
        };
        if adapter.authorize_account(&owner, &account, &state.broker_environment, &state.database).await.is_err() {
            tracing::warn!(owner_uid=%owner, broker_id=%broker, account_id=%account,
                "Live timing exit owner/account authorization failed");
            continue;
        }
        let positions = match adapter.open_positions(&owner, &account).await {
            Ok(value) => value,
            Err(error) => {
                tracing::debug!(owner_uid=%owner, broker_id=%broker, account_id=%account,
                    position_id=%position_id, %error, "Live timing provider inventory unavailable");
                continue;
            }
        };
        let inventory_checked_at_ms = chrono::Utc::now().timestamp_millis();
        if positions.iter().any(|position|
            position.validate(&broker, &account).is_err()
                || position.observed_at_ms > inventory_checked_at_ms
                || inventory_checked_at_ms.saturating_sub(position.observed_at_ms) > 5_000
        ) {
            continue;
        }
        let current_position = positions.iter().find(|position| position.position_id == position_id);
        let Some(current_position) = current_position else {
            // Position absence is not financial settlement. If this supervisor
            // already submitted a close, keep the association recoverable until
            // the exact close operation has a durable settled accounting result.
            let existing_instruction = instructions.find_one(instruction_filter.clone(), None).await
                .map_err(|error| format!("Live timing absent-position instruction lookup failed: {error}"))?;
            let mut closed_by_timing = false;
            if let Some(instruction) = existing_instruction.as_ref() {
                let close_key = instruction.get_str("idempotency_key").unwrap_or_default();
                if !close_key.is_empty() {
                    let close_operation = state.database.collection::<Document>("broker_position_operations")
                        .find_one(doc! {
                            "owner_uid": &owner, "idempotency_key": close_key,
                            "operation": "position_close", "broker_id": &broker,
                            "account_id": &account, "position_id": &position_id,
                        }, None).await
                        .map_err(|error| format!("Live timing absent-position settlement lookup failed: {error}"))?;
                    if let Some(operation) = close_operation.as_ref() {
                        if !live_timing_absent_position_can_complete(Some(operation)) {
                            instructions.update_one(
                                instruction_filter,
                                doc! { "$set": {
                                    "status": "reconciliation_required",
                                    "position_absent_pending_settlement": true,
                                    "last_provider_absent_at_ms": inventory_checked_at_ms,
                                    "reconciliation": "provider_position_absent_accounting_not_settled",
                                    "updated_at_ms": inventory_checked_at_ms,
                                }},
                                None,
                            ).await.map_err(|error| format!("Live timing absent-position pending settlement persistence failed: {error}"))?;
                            continue;
                        }
                        closed_by_timing = live_timing_close_operation_is_settled(Some(operation));
                    }
                }
            }
            let lifecycle = if closed_by_timing { "closed_by_timing" } else { "closed_external" };
            let association_closed = associations.update_one(
                doc! { "owner_uid": &owner, "broker_id": &broker, "account_id": &account,
                    "provider_position_id": &position_id, "opening_edge_id": &edge_id,
                    "association_fencing_generation": association_generation,
                    "lifecycle_status": "active" },
                doc! { "$set": {
                    "lifecycle_status": lifecycle,
                    "closed_at_ms": inventory_checked_at_ms,
                    "close_observation": if closed_by_timing {
                        "provider_inventory_absent_and_close_settled"
                    } else {
                        "provider_inventory_absent_external_or_rejected_close"
                    },
                    "updated_at_ms": inventory_checked_at_ms,
                }, "$inc": { "association_fencing_generation": 1_i64 }},
                None,
            ).await.map_err(|error| format!("Live absent-position lifecycle persistence failed: {error}"))?;
            if association_closed.matched_count != 1 {
                continue;
            }
            instructions.update_one(
                instruction_filter.clone(),
                doc! { "$set": { "status": "completed", "closed_at_ms": inventory_checked_at_ms,
                    "reconciliation": if closed_by_timing {
                        "provider_position_absent_and_close_settled"
                    } else {
                        "provider_position_absent_external_or_rejected_close"
                    },
                    "updated_at_ms": inventory_checked_at_ms } },
                None,
            ).await.map_err(|error| format!("Live absent-position instruction completion persistence failed: {error}"))?;
            let key = crate::instrument_workers::InstrumentWorkerKey {
                owner: owner.clone(), broker: broker.clone(), account: account.clone(), instrument: instrument.clone(),
            };
            let _ = state.instrument_workers.clear_open_trade_timing(&key).await;
            processed = processed.saturating_add(1);
            continue;
        };
        let expected_side = match association.get_str("side").unwrap_or_default() {
            "buy" => broker_contract::OrderSide::Buy,
            "sell" => broker_contract::OrderSide::Sell,
            _ => {
                tracing::error!(owner_uid=%owner, broker_id=%broker, account_id=%account,
                    position_id=%position_id, "Live timing association has invalid side");
                continue;
            }
        };
        if current_position.instrument_id != instrument || current_position.side != expected_side {
            let mismatch_quarantined = associations.update_one(
                doc! { "owner_uid": &owner, "broker_id": &broker, "account_id": &account,
                    "provider_position_id": &position_id, "opening_edge_id": &edge_id,
                    "association_fencing_generation": association_generation,
                    "lifecycle_status": "active" },
                doc! { "$set": { "lifecycle_status": "provider_position_identity_mismatch",
                    "updated_at_ms": inventory_checked_at_ms },
                    "$inc": { "association_fencing_generation": 1_i64 } },
                None,
            ).await.map_err(|error| format!("Live position identity mismatch persistence failed: {error}"))?;
            if mismatch_quarantined.matched_count == 1 {
                processed = processed.saturating_add(1);
            }
            continue;
        }
        let Some(stop) = current_position.stop_loss else {
            tracing::warn!(owner_uid=%owner, broker_id=%broker, account_id=%account,
                position_id=%position_id, "provider position has no confirmed stop; timing exit decision deferred");
            continue;
        };
        let stop_f64 = stop.to_f64().ok_or("provider-confirmed protective stop cannot be represented")?;
        let snapshot = mongodb::bson::to_document(current_position)
            .map_err(|error| format!("Live provider position snapshot serialization failed: {error}"))?;
        let previous_quantity = association.get("confirmed_quantity").and_then(|value| {
            let text = match value {
                mongodb::bson::Bson::String(value) => value.clone(),
                mongodb::bson::Bson::Decimal128(value) => value.to_string(),
                _ => return None,
            };
            text.parse::<Decimal>().ok()
        });
        let quantity_change = previous_quantity.filter(|previous| *previous != current_position.quantity)
            .map(|previous| doc! {
                "previous_quantity": previous.normalize().to_string(),
                "provider_quantity": current_position.quantity.normalize().to_string(),
                "observed_at_ms": current_position.observed_at_ms,
                "classification": if current_position.quantity < previous {
                    "provider_quantity_decreased"
                } else {
                    "provider_quantity_increased"
                },
                "cause": "provider_inventory_observation_only",
            });
        let mut refreshed_fields = doc! {
            "confirmed_quantity": mongodb::bson::to_bson(&current_position.quantity).map_err(|error| error.to_string())?,
            "confirmed_protective_stop": mongodb::bson::to_bson(&stop).map_err(|error| error.to_string())?,
            "provider_observed_at_ms": current_position.observed_at_ms,
            "provider_position_snapshot": snapshot,
            "last_confirmed_at_ms": inventory_checked_at_ms,
            "updated_at_ms": inventory_checked_at_ms,
        };
        if let Some(change) = quantity_change {
            refreshed_fields.insert("last_provider_quantity_change", change);
        }
        let expected_fence = association_generation;
        let refreshed = associations.update_one(
            doc! { "owner_uid": &owner, "broker_id": &broker, "account_id": &account,
                "provider_position_id": &position_id, "opening_edge_id": &edge_id,
                "association_fencing_generation": expected_fence, "lifecycle_status": "active" },
            doc! { "$set": refreshed_fields,
                "$inc": { "association_revision": 1_i64, "association_fencing_generation": 1_i64 } },
            None,
        ).await.map_err(|error| format!("Live provider position refresh failed: {error}"))?;
        if refreshed.matched_count != 1 {
            continue;
        }
        let refreshed_generation = expected_fence.saturating_add(1);

        let key = crate::instrument_workers::InstrumentWorkerKey {
            owner: owner.clone(), broker: broker.clone(), account: account.clone(),
            instrument: instrument.clone(),
        };
        let worker_started = state.instrument_workers.start_worker(key.clone(), None).await;
        let timing = crate::adaptive_timing::OpenTradeTiming {
            trade_id: position_id.clone(),
            opening_pattern_key: pattern.clone(),
            opening_edge_id: edge_id.clone(),
            opening_model_version: association.get_str("opening_model_version").unwrap_or_default().to_owned(),
            direction: if expected_side == broker_contract::OrderSide::Buy { 1 } else { -1 },
            protective_stop_price: stop_f64,
        };
        let worker_decision = match worker_started {
            Ok(_) => match state.instrument_workers.set_open_trade_timing(&key, timing).await {
                Ok(()) => state.instrument_workers.timing_exit_required(
                    &key, state.state_paced_config.window_ms.saturating_mul(2).max(60_000),
                ).await,
                Err(error) => Err(error),
            },
            Err(error) => Err(error.to_owned()),
        };
        let required = match worker_decision {
            Ok(value) => value,
            Err(worker_error) => {
                tracing::warn!(owner_uid=%owner, broker_id=%broker, account_id=%account,
                    instrument_id=%instrument, %worker_error,
                    "Live worker unavailable; evaluating the fenced durable checkpoint for risk reduction");
                match state.instrument_workers.timing_exit_required_from_checkpoint(
                    &key, state.state_paced_config.window_ms.saturating_mul(2).max(60_000),
                ).await {
                    Ok(value) => value,
                    Err(error) => {
                        tracing::warn!(owner_uid=%owner, broker_id=%broker, account_id=%account,
                            instrument_id=%instrument, %error,
                            "durable Live timing exit decision unavailable; no close dispatched");
                        continue;
                    }
                }
            }
        };
        let existing = instructions.find_one(instruction_filter.clone(), None).await
            .map_err(|error| format!("Live timing exit instruction lookup failed: {error}"))?;
        if existing.is_none() {
            if !required {
                continue;
            }
            let idempotency_key = live_timing_exit_idempotency_key(
                &owner, &broker, &account, &position_id, &edge_id, 0,
            );
            instructions.update_one(
                instruction_filter.clone(),
                doc! { "$setOnInsert": {
                    "owner_uid": &owner,
                    "broker_id": &broker,
                    "account_id": &account,
                    "provider_position_id": &position_id,
                    "instrument_id": &instrument,
                    "opening_edge_id": &edge_id,
                    "opening_pattern_key": &pattern,
                    "opening_model_version": association.get_str("opening_model_version").unwrap_or_default(),
                    "account_mechanics_decision_id": association.get_str("account_mechanics_decision_id").unwrap_or_default(),
                    "account_risk_plan_id": association.get_str("account_risk_plan_id").unwrap_or_default(),
                    "schema_fingerprint": association.get_str("schema_fingerprint").unwrap_or_default(),
                    "edge_generation": association.get_i64("edge_generation").unwrap_or_default(),
                    "session_generation": association.get_i64("session_generation").unwrap_or_default(),
                    "worker_fencing_generation": association.get_i64("worker_fencing_generation").unwrap_or_default(),
                    "association_fencing_generation": association_generation,
                    "idempotency_key": &idempotency_key,
                    "status": "pending",
                    "attempts": 0_i64,
                    "created_at_ms": now_ms,
                    "updated_at_ms": now_ms,
                }},
                Some(mongodb::options::UpdateOptions::builder().upsert(true).build()),
            ).await.map_err(|error| format!("Live timing exit instruction reservation failed: {error}"))?;
        }

        let instruction = instructions.find_one(instruction_filter.clone(), None).await
            .map_err(|error| format!("Live timing exit instruction read-after-write failed: {error}"))?;
        let Some(instruction) = instruction else { continue; };
        let association_identity_matches = live_timing_exit_instruction_matches_association(
            &instruction, &association, association_generation,
        );
        if !association_identity_matches {
            instructions.update_one(
                instruction_filter,
                doc! { "$set": {
                    "status": "reconciliation_required",
                    "reconciliation": "opening_account_association_identity_changed",
                    "updated_at_ms": now_ms,
                }},
                None,
            ).await.map_err(|error| format!("Live timing exit association mismatch persistence failed: {error}"))?;
            continue;
        }
        let status = instruction.get_str("status").unwrap_or_default();
        if status == "completed" || status == "rejected" {
            continue;
        }

        // Accepted or uncertain closes are reconciled from fresh provider
        // inventory only; they are never blindly resubmitted with a new key.
        if status == "accepted_unconfirmed" || status == "reconciliation_required" {
            let registered = match state.broker_registry.resolve(&broker) {
                Ok(adapter) => adapter,
                Err(error) => {
                    tracing::warn!(owner_uid=%owner, broker_id=%broker, %error,
                        "Live timing exit reconciliation adapter unavailable");
                    continue;
                }
            };
            let adapter = match registered.account_scoped_adapter(&owner, &account, &state.database).await {
                Ok(Some(scoped)) => scoped,
                Ok(None) => registered,
                Err(error) => {
                    tracing::warn!(owner_uid=%owner, broker_id=%broker, account_id=%account,
                        %error, "Live timing exit account adapter unavailable");
                    continue;
                }
            };
            let positions = match adapter.open_positions(&owner, &account).await {
                Ok(value) => value,
                Err(error) => {
                    tracing::debug!(owner_uid=%owner, broker_id=%broker, account_id=%account,
                        position_id=%position_id, %error, "Live timing exit position reconciliation deferred");
                    continue;
                }
            };
            let checked_at_ms = chrono::Utc::now().timestamp_millis();
            if positions.iter().any(|position|
                position.validate(&broker, &account).is_err()
                    || position.observed_at_ms > checked_at_ms
                    || checked_at_ms.saturating_sub(position.observed_at_ms) > 5_000
            ) {
                continue;
            }
            let position_with_id = positions.iter().find(|position|
                position.position_id == position_id
            );
            let still_open = position_with_id.is_some_and(|position|
                position.instrument_id.eq_ignore_ascii_case(&instrument)
            );
            if position_with_id.is_some() && !still_open {
                instructions.update_one(
                    instruction_filter,
                    doc! { "$set": {
                        "status": "reconciliation_required",
                        "updated_at_ms": checked_at_ms,
                        "reconciliation": "provider_position_id_instrument_mismatch",
                    }},
                    None,
                ).await.map_err(|error| format!("Live timing position mismatch persistence failed: {error}"))?;
                continue;
            }
            if !still_open {
                let close_key = instruction.get_str("idempotency_key").unwrap_or_default();
                let close_operation = state.database.collection::<Document>("broker_position_operations")
                    .find_one(doc! {
                        "owner_uid": &owner, "idempotency_key": close_key,
                        "operation": "position_close", "broker_id": &broker,
                        "account_id": &account, "position_id": &position_id,
                    }, None).await
                    .map_err(|error| format!("Live timing close settlement lookup failed: {error}"))?;
                let settled = live_timing_close_operation_is_settled(close_operation.as_ref());
                let definitively_rejected = close_operation.as_ref().is_some_and(|operation|
                    operation.get_str("status").ok() == Some("rejected")
                );
                if !settled && !definitively_rejected {
                    instructions.update_one(
                        instruction_filter,
                        doc! { "$set": {
                            "status": "reconciliation_required",
                            "position_absent_pending_settlement": true,
                            "last_provider_absent_at_ms": checked_at_ms,
                            "updated_at_ms": checked_at_ms,
                            "reconciliation": "provider_position_absent_accounting_not_settled",
                        }},
                        None,
                    ).await.map_err(|error| format!("Live timing pending settlement persistence failed: {error}"))?;
                    continue;
                }
                let close_classification = if settled {
                    "provider_position_absent_and_close_settled"
                } else {
                    "provider_position_absent_after_definitive_close_rejection"
                };
                let lifecycle_status = if settled { "closed_by_timing" } else { "closed_external" };
                instructions.update_one(
                    instruction_filter,
                    doc! { "$set": {
                        "status": "completed",
                        "closed_at_ms": checked_at_ms,
                        "updated_at_ms": checked_at_ms,
                        "reconciliation": close_classification,
                    }},
                    None,
                ).await.map_err(|error| format!("Live timing exit completion persistence failed: {error}"))?;
                associations.update_one(
                    doc! { "owner_uid": &owner, "broker_id": &broker, "account_id": &account,
                        "provider_position_id": &position_id, "opening_edge_id": &edge_id,
                        "lifecycle_status": "active" },
                    doc! { "$set": {
                        "lifecycle_status": lifecycle_status,
                        "closed_at_ms": checked_at_ms,
                        "close_observation": close_classification,
                        "updated_at_ms": checked_at_ms,
                    }},
                    None,
                ).await.map_err(|error| format!("Live timing association close persistence failed: {error}"))?;
                if let Err(error) = state.instrument_workers.clear_open_trade_timing(&key).await {
                    tracing::warn!(owner_uid=%owner, broker_id=%broker, account_id=%account,
                        instrument_id=%instrument, %error,
                        "provider position closed but worker timing link clear is pending");
                }
                processed = processed.saturating_add(1);
            } else {
                if let Some(position) = position_with_id {
                    let previous_quantity = association.get("confirmed_quantity").and_then(|value| {
                        let text = match value {
                            mongodb::bson::Bson::String(value) => value.clone(),
                            mongodb::bson::Bson::Decimal128(value) => value.to_string(),
                            _ => return None,
                        };
                        text.parse::<Decimal>().ok()
                    });
                    instructions.update_one(
                        instruction_filter.clone(),
                        doc! { "$set": {
                            "position_still_open": true,
                            "last_provider_quantity": position.quantity.normalize().to_string(),
                            "last_provider_observed_at_ms": position.observed_at_ms,
                            "partial_position_change_observed": previous_quantity.is_some_and(|previous| position.quantity < previous),
                            "updated_at_ms": checked_at_ms,
                        }},
                        None,
                    ).await.map_err(|error| format!("partial Live close observation persistence failed: {error}"))?;
                }
                let idempotency_key = instruction.get_str("idempotency_key").unwrap_or_default();
                let operations = state.database.collection::<Document>("broker_position_operations");
                let prior_operation = operations.find_one(doc! {
                    "owner_uid": &owner, "idempotency_key": idempotency_key,
                }, None).await;
                if matches!(&prior_operation, Ok(None)) {
                    if live_timing_close_operation_allows_fresh_retry(None) {
                        let attempts = instruction.get_i64("attempts").unwrap_or(1);
                        if attempts < 3 {
                            let next_key = live_timing_exit_idempotency_key(
                                &owner, &broker, &account, &position_id, &edge_id,
                                (attempts + 1) as u64,
                            );
                            instructions.update_one(
                                instruction_filter,
                                doc! { "$set": {
                                    "status": "pending",
                                    "idempotency_key": next_key,
                                    "updated_at_ms": checked_at_ms,
                                    "next_attempt_after_ms": checked_at_ms.saturating_add(5_000),
                                    "reconciliation": "no_close_operation_reserved_provider_request_not_sent",
                                }, "$unset": {
                                    "dispatch_lease_expires_at_ms": "",
                                    "dispatch_claimed_at_ms": "",
                                }},
                                None,
                            ).await.map_err(|error| format!("Live timing unreserved close retry persistence failed: {error}"))?;
                        } else {
                            instructions.update_one(
                                instruction_filter,
                                doc! { "$set": {
                                    "status": "reconciliation_required",
                                    "reconciliation": "maximum_unreserved_close_retries_reached",
                                    "updated_at_ms": checked_at_ms,
                                }},
                                None,
                            ).await.map_err(|error| format!("Live timing unreserved retry limit persistence failed: {error}"))?;
                        }
                    }
                    continue;
                }
                if let Ok(Some(operation)) = prior_operation {
                    // These ledger states prove that no close remains in flight:
                    // accounting_snapshot_unavailable is recorded before dispatch,
                    // while rejected is a definitive no-fill rejection. Rotate the
                    // key only after fresh inventory above confirmed the same
                    // provider position is still open. Never rotate for dispatching,
                    // accepted, or unknown outcomes.
                    if live_timing_close_operation_allows_fresh_retry(Some(&operation)) {
                        let attempts = instruction.get_i64("attempts").unwrap_or(1);
                        if attempts < 3 {
                            let next_key = live_timing_exit_idempotency_key(
                                &owner, &broker, &account, &position_id, &edge_id,
                                (attempts + 1) as u64,
                            );
                            instructions.update_one(
                                instruction_filter,
                                doc! { "$set": {
                                    "status": "pending",
                                    "idempotency_key": next_key,
                                    "last_terminal_order_status": operation.get_str("status").unwrap_or_default(),
                                    "updated_at_ms": checked_at_ms,
                                    "next_attempt_after_ms": checked_at_ms.saturating_add(5_000),
                                    "reconciliation": "prior_close_definitively_not_in_flight_position_still_open",
                                }, "$unset": {
                                    "dispatch_lease_expires_at_ms": "",
                                    "dispatch_claimed_at_ms": "",
                                }},
                                None,
                            ).await.map_err(|error| format!("Live timing safe pre-dispatch retry reservation failed: {error}"))?;
                        } else {
                            instructions.update_one(
                                instruction_filter,
                                doc! { "$set": {
                                    "status": "reconciliation_required",
                                    "reconciliation": "maximum_definitive_no_fill_retries_reached",
                                    "updated_at_ms": checked_at_ms,
                                }},
                                None,
                            ).await.map_err(|error| format!("Live timing safe retry limit persistence failed: {error}"))?;
                        }
                        continue;
                    }
                    // A residual-position close is permitted only after the prior
                    // close has reached the existing ledger's fully settled state
                    // and fresh provider inventory still shows this exact position.
                    if live_timing_residual_retry_is_safe(Some(&operation), position_with_id.is_some()) {
                        let attempts = instruction.get_i64("attempts").unwrap_or(1);
                        if attempts < 3 {
                            let next_key = live_timing_exit_idempotency_key(
                                &owner, &broker, &account, &position_id, &edge_id,
                                (attempts + 1) as u64,
                            );
                            instructions.update_one(
                                instruction_filter,
                                doc! { "$set": {
                                    "status": "pending",
                                    "idempotency_key": next_key,
                                    "last_terminal_order_status": "settled",
                                    "last_settled_position_quantity": position_with_id
                                        .map(|position| position.quantity.normalize().to_string())
                                        .unwrap_or_default(),
                                    "updated_at_ms": checked_at_ms,
                                    "next_attempt_after_ms": checked_at_ms.saturating_add(5_000),
                                    "reconciliation": "prior_close_settled_residual_position_confirmed",
                                }, "$unset": {
                                    "dispatch_lease_expires_at_ms": "",
                                    "dispatch_claimed_at_ms": "",
                                }},
                                None,
                            ).await.map_err(|error| format!("Live timing residual close reservation failed: {error}"))?;
                        } else {
                            instructions.update_one(
                                instruction_filter,
                                doc! { "$set": {
                                    "status": "reconciliation_required",
                                    "reconciliation": "maximum_settled_residual_close_attempts_reached",
                                    "updated_at_ms": checked_at_ms,
                                }},
                                None,
                            ).await.map_err(|error| format!("Live timing residual close limit persistence failed: {error}"))?;
                        }
                        continue;
                    }
                    if let Ok(receipt) = operation.get_document("receipt") {
                        if let Ok(broker_order_id) = receipt.get_str("broker_order_id") {
                            match adapter.order_status(&owner, &account, broker_order_id).await {
                                Ok(order) => {
                                    let order_status = order.status.to_ascii_lowercase();
                                    if order_status == "rejected" {
                                        // A retry is safe only after the close ledger has
                                        // reconciled a definitive provider rejection (no fill).
                                        // Cancelled/expired/filled orders may have partial fills;
                                        // do not overlap another close while accounting is unresolved.
                                        let rejection_reconciled = operation.get_str("reconciliation_status").ok()
                                            == Some("provider_rejected");
                                        let attempts = instruction.get_i64("attempts").unwrap_or(1);
                                        if rejection_reconciled && attempts < 3 {
                                            let next_key = live_timing_exit_idempotency_key(
                                                &owner, &broker, &account, &position_id, &edge_id,
                                                (attempts + 1) as u64,
                                            );
                                            instructions.update_one(
                                                instruction_filter,
                                                doc! { "$set": {
                                                    "status": "pending",
                                                    "idempotency_key": next_key,
                                                    "last_terminal_order_status": order_status,
                                                    "updated_at_ms": checked_at_ms,
                                                    "next_attempt_after_ms": checked_at_ms.saturating_add(5_000),
                                                }, "$unset": {
                                                    "dispatch_lease_expires_at_ms": "",
                                                    "dispatch_claimed_at_ms": "",
                                                }},
                                                None,
                                            ).await.map_err(|error| format!("Live timing exit retry reservation failed: {error}"))?;
                                        } else if !rejection_reconciled {
                                            instructions.update_one(
                                                instruction_filter,
                                                doc! { "$set": {
                                                    "status": "reconciliation_required",
                                                    "last_terminal_order_status": order_status,
                                                    "updated_at_ms": checked_at_ms,
                                                    "reconciliation": "provider_rejection_not_settled",
                                                }},
                                                None,
                                            ).await.map_err(|error| format!("Live timing exit reconciliation status persistence failed: {error}"))?;
                                        } else {
                                            instructions.update_one(
                                                instruction_filter,
                                                doc! { "$set": {
                                                    "status": "rejected",
                                                    "last_terminal_order_status": order_status,
                                                    "updated_at_ms": checked_at_ms,
                                                    "rejection_reason": "maximum_timing_exit_attempts_reached",
                                                }},
                                                None,
                                            ).await.map_err(|error| format!("Live timing exit terminal status persistence failed: {error}"))?;
                                        }
                                    }
                                }
                                Err(error) => tracing::debug!(
                                    owner_uid=%owner, broker_id=%broker, account_id=%account,
                                    position_id=%position_id, %error,
                                    "Live timing exit order-status reconciliation deferred"
                                ),
                            }
                        }
                    }
                }
            }
            continue;
        }

        if status != "pending" && status != "dispatching" {
            continue;
        }
        if now_ms < instruction.get_i64("next_attempt_after_ms").unwrap_or(0) {
            continue;
        }
        let idempotency_key = instruction.get_str("idempotency_key").unwrap_or_default().to_owned();
        let dispatch_generation = instruction.get_i64("dispatch_generation").unwrap_or(0).saturating_add(1);
        // A timing supervisor can run in more than one backend replica. Claim
        // pending work once, and reclaim an interrupted dispatch only after its
        // bounded lease expires. The same durable idempotency key is retained
        // across lease recovery so a late provider response cannot duplicate a
        // close. The monotonic generation fences every post-dispatch write from
        // an older replica after a lease takeover.
        let dispatch_claim = instructions.update_one(
            doc! {
                "_id": &instruction_id,
                "status": status,
                "$or": [
                    { "dispatch_lease_expires_at_ms": { "$lte": now_ms } },
                    { "dispatch_lease_expires_at_ms": { "$exists": false } },
                ],
            },
            doc! { "$set": {
                "status": "dispatching",
                "dispatch_lease_expires_at_ms": now_ms.saturating_add(30_000),
                "dispatch_claimed_at_ms": now_ms,
                "updated_at_ms": now_ms,
            }, "$inc": { "attempts": 1_i64, "dispatch_generation": 1_i64 } },
            None,
        ).await.map_err(|error| format!("Live timing exit dispatch reservation failed: {error}"))?;
        if dispatch_claim.matched_count != 1 {
            continue;
        }
        let dispatch_fence_filter = doc! {
            "_id": &instruction_id, "dispatch_generation": dispatch_generation
        };
        if idempotency_key.is_empty() {
            return Err("Live timing exit instruction has no durable idempotency key".into());
        }
        let unresolved_close = state.database.collection::<Document>("broker_position_operations")
            .find_one(doc! {
                "owner_uid": &owner, "broker_id": &broker, "account_id": &account,
                "position_id": &position_id, "operation": "position_close",
                "idempotency_key": { "$ne": &idempotency_key },
            }, None).await
            .map_err(|error| format!("Live timing prior close-operation lookup failed: {error}"))?;
        if live_timing_prior_close_blocks_new_dispatch(unresolved_close.as_ref()) {
            instructions.update_one(
                dispatch_fence_filter.clone(),
                doc! { "$set": {
                    "status": "reconciliation_required",
                    "reconciliation": "prior_close_execution_or_accounting_unresolved",
                    "updated_at_ms": now_ms,
                }},
                None,
            ).await.map_err(|error| format!("Live timing unresolved-close fence persistence failed: {error}"))?;
            continue;
        }
        let registered = match state.broker_registry.resolve(&broker) {
            Ok(adapter) => adapter,
            Err(error) => {
                tracing::warn!(owner_uid=%owner, broker_id=%broker, %error,
                    "Live timing close preflight adapter unavailable");
                continue;
            }
        };
        let close_adapter = match registered.account_scoped_adapter(&owner, &account, &state.database).await {
            Ok(Some(scoped)) => scoped,
            Ok(None) => registered,
            Err(error) => {
                tracing::warn!(owner_uid=%owner, broker_id=%broker, account_id=%account,
                    %error, "Live timing close preflight account adapter unavailable");
                continue;
            }
        };
        let current_positions = match close_adapter.open_positions(&owner, &account).await {
            Ok(value) => value,
            Err(error) => {
                tracing::debug!(owner_uid=%owner, broker_id=%broker, account_id=%account,
                    position_id=%position_id, %error, "Live timing close preflight inventory deferred");
                continue;
            }
        };
        let preflight_at_ms = chrono::Utc::now().timestamp_millis();
        if current_positions.iter().any(|position|
            position.validate(&broker, &account).is_err()
                || position.observed_at_ms > preflight_at_ms
                || preflight_at_ms.saturating_sub(position.observed_at_ms) > 5_000
        ) {
            continue;
        }
        let Some(position) = current_positions.iter().find(|position|
            position.position_id == position_id
        ) else {
            // The position disappeared before this timing instruction
            // dispatched a close. Attribute it to an external close, never to
            // the timing engine; there is no timing-close settlement to claim.
            instructions.update_one(
                dispatch_fence_filter.clone(),
                doc! { "$set": {
                    "status": "completed",
                    "closed_at_ms": preflight_at_ms,
                    "updated_at_ms": preflight_at_ms,
                    "reconciliation": "provider_position_absent_before_timing_dispatch",
                    "close_observation": "provider_position_absent_before_timing_dispatch",
                }},
                None,
            ).await.map_err(|error| format!("Live timing absent-position persistence failed: {error}"))?;
            associations.update_one(
                doc! { "owner_uid": &owner, "broker_id": &broker, "account_id": &account,
                    "provider_position_id": &position_id, "opening_edge_id": &edge_id,
                    "lifecycle_status": "active" },
                doc! { "$set": {
                    "lifecycle_status": "closed_external",
                    "closed_at_ms": preflight_at_ms,
                    "close_observation": "provider_position_absent_before_timing_dispatch",
                    "updated_at_ms": preflight_at_ms,
                }},
                None,
            ).await.map_err(|error| format!("Live timing association close persistence failed: {error}"))?;
            if let Err(error) = state.instrument_workers.clear_open_trade_timing(&key).await {
                tracing::warn!(owner_uid=%owner, broker_id=%broker, account_id=%account,
                    instrument_id=%instrument, %error,
                    "provider position absent before close but worker timing link clear is pending");
            }
            processed = processed.saturating_add(1);
            continue;
        };
        if !position.instrument_id.eq_ignore_ascii_case(&instrument) {
            instructions.update_one(
                dispatch_fence_filter.clone(),
                doc! { "$set": {
                    "status": "reconciliation_required",
                    "updated_at_ms": preflight_at_ms,
                    "reconciliation": "provider_position_id_instrument_mismatch",
                }},
                None,
            ).await.map_err(|error| format!("Live timing close mismatch persistence failed: {error}"))?;
            continue;
        }
        let response = crate::live_execution::close_live_position_for_owner(
            state.clone(),
            owner.clone(),
            broker.clone(),
            account.clone(),
            position_id.clone(),
            Some(instrument.clone()),
            idempotency_key,
            None,
        ).await;
        let http_status = response.status();
        let attempted_at_ms = chrono::Utc::now().timestamp_millis();
        let (next_status, terminal_lifecycle) = live_timing_close_http_outcome(http_status);
        let dispatch_result = instructions.update_one(
            dispatch_fence_filter.clone(),
            doc! { "$set": {
                "status": next_status,
                "http_status": i32::from(http_status.as_u16()),
                "attempted_at_ms": attempted_at_ms,
                "updated_at_ms": attempted_at_ms,
            }},
            None,
        ).await.map_err(|error| format!("Live timing exit result persistence failed: {error}"))?;
        if dispatch_result.matched_count != 1 {
            // A newer replica owns this instruction generation. Ignore this
            // stale provider response; its durable idempotency key remains the
            // common reconciliation identity.
            continue;
        }
        if let Some(lifecycle_status) = terminal_lifecycle {
            instructions.update_one(
                dispatch_fence_filter.clone(),
                doc! { "$set": {
                    "reconciliation": "provider_position_absent_before_close",
                    "close_observation": "provider_position_absent_before_timing_dispatch",
                }},
                None,
            ).await.map_err(|error| format!("Live timing absent-before-dispatch classification persistence failed: {error}"))?;
            associations.update_one(
                doc! { "owner_uid": &owner, "broker_id": &broker, "account_id": &account,
                    "provider_position_id": &position_id, "opening_edge_id": &edge_id,
                    "association_fencing_generation": refreshed_generation,
                    "lifecycle_status": "active" },
                doc! { "$set": {
                    "lifecycle_status": lifecycle_status,
                    "closed_at_ms": attempted_at_ms,
                    "close_observation": "provider_position_absent_before_timing_dispatch",
                    "updated_at_ms": attempted_at_ms,
                }, "$inc": { "association_fencing_generation": 1_i64 }},
                None,
            ).await.map_err(|error| format!("Live timing association close persistence failed: {error}"))?;
            if let Err(error) = state.instrument_workers.clear_open_trade_timing(&key).await {
                tracing::warn!(owner_uid=%owner, broker_id=%broker, account_id=%account,
                    instrument_id=%instrument, %error,
                    "provider position absent but worker timing link clear is pending");
            }
        }
        processed = processed.saturating_add(1);
    }
    Ok(processed)
}

pub(crate) fn spawn_live_timing_exit_supervisor(state: AppState) {
    tokio::spawn(async move {
        loop {
            match process_live_timing_exit_associations(&state).await {
                Ok(processed) if processed > 0 => {
                    tracing::info!(processed, "Live adaptive timing exit instructions processed");
                }
                Ok(_) => {}
                Err(error) => {
                    tracing::warn!(%error, "Live adaptive timing exit supervisor pass failed");
                }
            }
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
        }
    });
}

async fn persist_broker_execution_reports(
    database: &mongodb::Database,
    owner_uid: &str,
    receipt: &broker_contract::BrokerOrderReceipt,
    reports: &[broker_contract::BrokerExecutionReport],
    requested_quantity: rust_decimal::Decimal,
) -> Result<(), String> {
    if owner_uid.trim().is_empty()
        || receipt.broker_id.trim().is_empty()
        || receipt.account_id.trim().is_empty()
        || receipt.broker_order_id.trim().is_empty()
        || receipt.client_order_id.trim().is_empty()
        || requested_quantity <= rust_decimal::Decimal::ZERO
    {
        return Err("execution ledger identity is incomplete".into());
    }
    let events = database.collection::<Document>("broker_execution_events");
    let index = mongodb::IndexModel::builder()
        .keys(doc! {
            "owner_uid": 1,
            "broker_id": 1,
            "account_id": 1,
            "execution_id": 1
        })
        .options(mongodb::options::IndexOptions::builder()
            .unique(true)
            .name("uq_broker_execution_owner_account_identity".to_string())
            .build())
        .build();
    events.create_index(index, None).await
        .map_err(|error| format!("durable broker execution identity index unavailable: {error}"))?;

    for report in reports {
        if !report.broker_id.eq_ignore_ascii_case(&receipt.broker_id)
            || report.account_id != receipt.account_id
            || report.broker_order_id != receipt.broker_order_id
            || report.execution_id.trim().is_empty()
            || report.event_time_ms <= 0
            || report.cumulative_quantity <= rust_decimal::Decimal::ZERO
            || report.cumulative_quantity > requested_quantity
            || report.last_fill_quantity <= rust_decimal::Decimal::ZERO
            || report.last_fill_price <= rust_decimal::Decimal::ZERO
            || report.fee_amount.is_some() != report.fee_currency.is_some()
            || report.fee_currency.as_ref().is_some_and(|value| value.trim().is_empty() || value.len() > 12)
        {
            return Err("broker execution report cannot be persisted because its identity or economics are invalid".into());
        }
        let fingerprint = broker_execution_fingerprint(report, &receipt.client_order_id, requested_quantity);
        let event = doc! {
            "owner_uid": owner_uid,
            "broker_id": report.broker_id.to_ascii_lowercase(),
            "account_id": &report.account_id,
            "broker_order_id": &report.broker_order_id,
            "client_order_id": &receipt.client_order_id,
            "execution_id": &report.execution_id,
            "cumulative_quantity": report.cumulative_quantity.normalize().to_string(),
            "quantity": report.last_fill_quantity.normalize().to_string(),
            "price": report.last_fill_price.normalize().to_string(),
            "fee_amount": report.fee_amount.map(|value| value.normalize().to_string()),
            "fee_currency": &report.fee_currency,
            "realized_pnl": report.realized_pnl.map(|value| value.normalize().to_string()),
            "provider_position_id": &report.provider_position_id,
            "final_fill": report.cumulative_quantity == requested_quantity,
            "event_time_ms": report.event_time_ms,
            "fingerprint": &fingerprint,
            "persisted_at_ms": chrono::Utc::now().timestamp_millis()
        };
        match events.insert_one(event, None).await {
            Ok(_) => {}
            Err(error) if error.to_string().contains("E11000") => {
                let existing = events.find_one(doc! {
                    "owner_uid": owner_uid,
                    "broker_id": report.broker_id.to_ascii_lowercase(),
                    "account_id": &report.account_id,
                    "execution_id": &report.execution_id
                }, None).await
                    .map_err(|lookup| format!("duplicate execution event lookup failed: {lookup}"))?
                    .ok_or_else(|| "execution identity collision could not be read back".to_string())?;
                if existing.get_str("fingerprint").ok() != Some(fingerprint.as_str()) {
                    return Err(format!(
                        "conflicting broker execution replay for account {} execution {}",
                        report.account_id, report.execution_id
                    ));
                }
            }
            Err(error) => return Err(format!("broker execution event persistence failed: {error}")),
        }
    }
    Ok(())
}


async fn load_persisted_broker_execution_reports(
    database: &mongodb::Database,
    owner_uid: &str,
    receipt: &broker_contract::BrokerOrderReceipt,
) -> Result<Vec<broker_contract::BrokerExecutionReport>, String> {
    let events = database.collection::<Document>("broker_execution_events");
    let mut cursor = events.find(doc! {
        "owner_uid": owner_uid,
        "broker_id": receipt.broker_id.to_ascii_lowercase(),
        "account_id": &receipt.account_id,
        "client_order_id": &receipt.client_order_id,
        "broker_order_id": &receipt.broker_order_id
    }, Some(mongodb::options::FindOptions::builder()
        .sort(doc! { "event_time_ms": 1, "execution_id": 1 })
        .build())).await.map_err(|error| format!("durable execution event query failed: {error}"))?;
    let mut reports = Vec::new();
    while let Some(document) = cursor.try_next().await
        .map_err(|error| format!("durable execution event cursor failed: {error}"))? {
        let decimal = |field: &str| -> Result<rust_decimal::Decimal, String> {
            document.get_str(field).map_err(|_| format!("durable execution event is missing {field}"))?
                .parse::<rust_decimal::Decimal>()
                .map_err(|error| format!("durable execution event {field} is invalid: {error}"))
        };
        let fee_amount = match document.get_str("fee_amount") {
            Ok(value) => Some(value.parse::<rust_decimal::Decimal>()
                .map_err(|error| format!("durable execution fee is invalid: {error}"))?),
            Err(_) => None,
        };
        let fee_currency = document.get_str("fee_currency").ok().map(str::to_owned);
        let realized_pnl = match document.get_str("realized_pnl") {
            Ok(value) => Some(value.parse::<rust_decimal::Decimal>()
                .map_err(|error| format!("durable realized PnL is invalid: {error}"))?),
            Err(_) => None,
        };
        reports.push(broker_contract::BrokerExecutionReport {
            broker_id: document.get_str("broker_id").map_err(|_| "durable execution event broker identity is missing".to_string())?.to_owned(),
            account_id: document.get_str("account_id").map_err(|_| "durable execution event account identity is missing".to_string())?.to_owned(),
            broker_order_id: document.get_str("broker_order_id").map_err(|_| "durable execution event order identity is missing".to_string())?.to_owned(),
            execution_id: document.get_str("execution_id").map_err(|_| "durable execution event ID is missing".to_string())?.to_owned(),
            cumulative_quantity: decimal("cumulative_quantity")?,
            last_fill_quantity: decimal("quantity")?,
            last_fill_price: decimal("price")?,
            fee_amount,
            fee_currency,
            realized_pnl,
            provider_position_id: document.get_str("provider_position_id").ok().map(str::to_owned),
            event_time_ms: document.get_i64("event_time_ms")
                .map_err(|_| "durable execution event timestamp is missing".to_string())?,
        });
    }
    Ok(reports)
}

#[cfg(test)]
mod broker_receipt_lifecycle_tests {
    use super::*;

    fn receipt(status: &str) -> broker_contract::BrokerOrderReceipt {
        broker_contract::BrokerOrderReceipt {
            broker_id: "mock".to_owned(),
            account_id: "account-1".to_owned(),
            client_order_id: "client-1".to_owned(),
            broker_order_id: "broker-1".to_owned(),
            status: status.to_owned(),
            accepted_at_ms: 1_700_000_000_000,
            raw_status: None,
        }
    }

    #[test]
    fn broker_statuses_remain_distinct_after_reconciliation() {
        assert_eq!(broker_receipt_ledger_status("accepted"), "accepted");
        assert_eq!(broker_receipt_ledger_status("partially_filled"), "partially_filled");
        assert_eq!(broker_receipt_ledger_status("filled"), "filled");
        assert_eq!(broker_receipt_ledger_status("cancelled"), "cancelled");
        assert_eq!(broker_receipt_ledger_status("rejected"), "rejected");
        assert_eq!(broker_receipt_ledger_status("failed"), "failed");
        assert_eq!(broker_receipt_ledger_status("provider_new_state"), "reconciled_unknown");
    }

    #[test]
    fn accepted_receipt_creates_a_pending_fill_lifecycle() {
        let lifecycle = broker_receipt_lifecycle(&receipt("accepted"), rust_decimal::Decimal::from(2))
            .expect("valid receipt")
            .expect("accepted lifecycle");
        assert_eq!(lifecycle.status, crate::execution_lifecycle::OrderStatus::Accepted);
        assert_eq!(lifecycle.broker_order_id.as_deref(), Some("broker-1"));
        assert_eq!(lifecycle.requested_quantity, rust_decimal::Decimal::from(2));
        assert_eq!(lifecycle.filled_quantity, rust_decimal::Decimal::ZERO);
    }

    #[test]
    fn rejected_receipt_is_terminal_without_fabricating_a_fill() {
        let lifecycle = broker_receipt_lifecycle(&receipt("rejected"), rust_decimal::Decimal::from(2))
            .expect("valid receipt")
            .expect("rejected lifecycle");
        assert_eq!(lifecycle.status, crate::execution_lifecycle::OrderStatus::Rejected);
        assert_eq!(lifecycle.filled_quantity, rust_decimal::Decimal::ZERO);
    }

    fn execution_report(
        execution_id: &str,
        cumulative: &str,
        quantity: &str,
        price: &str,
        fee: &str,
        time_ms: i64,
    ) -> broker_contract::BrokerExecutionReport {
        broker_contract::BrokerExecutionReport {
            broker_id: "mock".to_owned(),
            account_id: "account-1".to_owned(),
            broker_order_id: "broker-1".to_owned(),
            execution_id: execution_id.to_owned(),
            cumulative_quantity: cumulative.parse().unwrap(),
            last_fill_quantity: quantity.parse().unwrap(),
            last_fill_price: price.parse().unwrap(),
            fee_amount: Some(fee.parse().unwrap()),
            fee_currency: Some("USD".to_owned()),
            realized_pnl: None,
            provider_position_id: None,
            event_time_ms: time_ms,
        }
    }

    #[test]
    fn durable_execution_fingerprint_covers_fee_identity_and_fill_semantics() {
        let original = execution_report("deal-fingerprint", "1.0", "1.0", "100", "-0.1", 1000);
        let base = broker_execution_fingerprint(
            &original, "client-1", rust_decimal::Decimal::from(1),
        );
        assert_eq!(
            base,
            broker_execution_fingerprint(&original, "client-1", rust_decimal::Decimal::from(1)),
        );

        let mut changed_fee = original.clone();
        changed_fee.fee_amount = Some("-0.2".parse().unwrap());
        assert_ne!(
            base,
            broker_execution_fingerprint(&changed_fee, "client-1", rust_decimal::Decimal::from(1)),
        );

        let mut changed_account = original.clone();
        changed_account.account_id = "account-2".to_owned();
        assert_ne!(
            base,
            broker_execution_fingerprint(&changed_account, "client-1", rust_decimal::Decimal::from(1)),
        );

        assert_ne!(
            base,
            broker_execution_fingerprint(&original, "client-1", rust_decimal::Decimal::from(2)),
        );
    }

    #[test]
    fn broker_execution_reports_update_fill_average_and_fees_idempotently() {
        let first = execution_report("deal-1", "0.6", "0.6", "100", "-0.1", 1000);
        let second = execution_report("deal-2", "1.0", "0.4", "110", "-0.2", 2000);
        let lifecycle = apply_broker_execution_reports(
            None,
            &receipt("accepted"),
            rust_decimal::Decimal::from(1),
            &[second.clone(), first.clone()],
        ).expect("valid provider reports").expect("persistable lifecycle");
        assert_eq!(lifecycle.status, crate::execution_lifecycle::OrderStatus::Filled);
        assert_eq!(lifecycle.filled_quantity, rust_decimal::Decimal::from(1));
        assert_eq!(lifecycle.average_fill_price, Some("104".parse().unwrap()));
        assert_eq!(lifecycle.total_fees, "-0.3".parse().unwrap());
        let replayed = apply_broker_execution_reports(
            Some(lifecycle.clone()),
            &receipt("filled"),
            rust_decimal::Decimal::from(1),
            &[first, second],
        ).expect("duplicate reports are idempotent").unwrap();
        assert_eq!(replayed.filled_quantity, lifecycle.filled_quantity);
        assert_eq!(replayed.total_fees, lifecycle.total_fees);
    }

    #[test]
    fn cancelled_order_preserves_partial_fill_before_cancellation() {
        let report = execution_report("deal-1", "0.4", "0.4", "100", "-0.1", 1000);
        let mut cancelled_receipt = receipt("cancelled");
        cancelled_receipt.status = "cancelled".to_owned();
        let lifecycle = apply_broker_execution_reports(
            None, &cancelled_receipt, rust_decimal::Decimal::from(1), &[report],
        ).expect("valid partial fill followed by cancellation").unwrap();
        assert_eq!(lifecycle.status, crate::execution_lifecycle::OrderStatus::Cancelled);
        assert_eq!(lifecycle.filled_quantity, "0.4".parse().unwrap());
    }

    #[test]
    fn rejected_remainder_preserves_authoritative_partial_execution() {
        let report = execution_report("deal-reject-partial", "0.4", "0.4", "100", "-0.1", 1000);
        let mut rejected_receipt = receipt("rejected");
        rejected_receipt.status = "rejected".to_owned();
        let lifecycle = apply_broker_execution_reports(
            None, &rejected_receipt, rust_decimal::Decimal::from(1), &[report],
        ).expect("partial execution before terminal rejection is valid").unwrap();
        assert_eq!(lifecycle.status, crate::execution_lifecycle::OrderStatus::PartiallyFilled);
        assert_eq!(lifecycle.filled_quantity, "0.4".parse().unwrap());
    }

    #[test]
    fn broker_filled_status_without_fill_reports_remains_unreconciled() {
        let mut filled_receipt = receipt("filled");
        filled_receipt.status = "filled".to_owned();
        assert!(apply_broker_execution_reports(
            None, &filled_receipt, rust_decimal::Decimal::from(1), &[],
        ).is_err());
    }

    #[test]
    fn broker_execution_reports_reject_identity_and_cumulative_mismatches() {
        let mut report = execution_report("deal-1", "0.5", "0.5", "100", "-0.1", 1000);
        report.account_id = "another-account".to_owned();
        assert!(apply_broker_execution_reports(
            None, &receipt("accepted"), rust_decimal::Decimal::from(1), &[report],
        ).is_err());

        let wrong_cumulative = execution_report("deal-2", "0.8", "0.5", "100", "-0.1", 1000);
        assert!(apply_broker_execution_reports(
            None, &receipt("accepted"), rust_decimal::Decimal::from(1), &[wrong_cumulative],
        ).is_err());
    }

    #[test]
    fn unknown_terminal_labels_do_not_fabricate_execution_details() {
        assert!(broker_receipt_lifecycle(&receipt("filled"), rust_decimal::Decimal::from(2))
            .expect("unknown status is not a parsing failure")
            .is_none());
    }
}

#[cfg(test)]
mod broker_execution_mongodb_integration_tests {
    use super::*;

    fn test_receipt(account_id: &str) -> broker_contract::BrokerOrderReceipt {
        broker_contract::BrokerOrderReceipt {
            broker_id: "mock".into(),
            account_id: account_id.into(),
            client_order_id: "integration-client-order".into(),
            broker_order_id: "integration-broker-order".into(),
            status: "filled".into(),
            accepted_at_ms: 1_700_000_000_000,
            raw_status: None,
        }
    }

    fn test_report(
        account_id: &str, execution_id: &str, cumulative: &str,
        quantity: &str, price: &str, time_ms: i64,
    ) -> broker_contract::BrokerExecutionReport {
        broker_contract::BrokerExecutionReport {
            broker_id: "mock".into(),
            account_id: account_id.into(),
            broker_order_id: "integration-broker-order".into(),
            execution_id: execution_id.into(),
            cumulative_quantity: cumulative.parse().unwrap(),
            last_fill_quantity: quantity.parse().unwrap(),
            last_fill_price: price.parse().unwrap(),
            fee_amount: Some("-0.01".parse().unwrap()),
            fee_currency: Some("USD".into()),
            realized_pnl: None,
            provider_position_id: None,
            event_time_ms: time_ms,
        }
    }

    #[tokio::test]
    #[ignore = "requires the disposable MongoDB 7 service provided by qoin-integration.yml"]
    async fn broker_execution_mongodb_ledger_is_concurrent_immutable_and_restart_recoverable() {
        let uri = std::env::var("QOIN_TEST_MONGODB_URI")
            .expect("MongoDB integration must run against a disposable MongoDB 7 service");
        let client = mongodb::Client::with_uri_str(&uri).await.expect("MongoDB test client");
        let database_name = format!("qoin_execution_test_{}", mongodb::bson::oid::ObjectId::new().to_hex());
        let database = client.database(&database_name);
        let receipt = test_receipt("account-1");
        let partial = test_report("account-1", "deal-partial", "0.4", "0.4", "100", 1_700_000_000_100);
        let final_fill = test_report("account-1", "deal-final", "1.0", "0.6", "110", 1_700_000_000_200);

        // Concurrent delivery of one identical provider execution must converge
        // on one immutable ledger record under the real MongoDB unique index.
        let concurrent = (0..12).map(|_| {
            let database = database.clone();
            let receipt = receipt.clone();
            let report = partial.clone();
            async move {
                persist_broker_execution_reports(
                    &database, "owner-a", &receipt, &[report], "1.0".parse().unwrap()
                ).await
            }
        });
        for result in futures_util::future::join_all(concurrent).await {
            result.expect("concurrent identical execution delivery is idempotent");
        }

        let mut conflicting = partial.clone();
        conflicting.last_fill_price = "101".parse().unwrap();
        assert!(persist_broker_execution_reports(
            &database, "owner-a", &receipt, &[conflicting], "1.0".parse().unwrap()
        ).await.is_err(), "same execution identity with changed economics must fail");

        persist_broker_execution_reports(
            &database, "owner-a", &receipt, std::slice::from_ref(&final_fill), "1.0".parse().unwrap()
        ).await.expect("persist final fill");

        // The same provider execution ID in a different owner/account namespace
        // is an independent record and cannot leak into owner-a's history.
        let other_receipt = test_receipt("account-2");
        let mut other_account_report = final_fill.clone();
        other_account_report.account_id = "account-2".into();
        persist_broker_execution_reports(
            &database, "owner-b", &other_receipt, &[other_account_report], "1.0".parse().unwrap()
        ).await.expect("isolated owner/account event");

        let recovered = load_persisted_broker_execution_reports(&database, "owner-a", &receipt)
            .await.expect("reload after simulated process restart");
        assert_eq!(recovered.len(), 2);
        let lifecycle = apply_broker_execution_reports(
            None, &receipt, "1.0".parse().unwrap(), &recovered
        ).expect("rebuild lifecycle from durable event history").unwrap();
        assert_eq!(lifecycle.filled_quantity, "1.0".parse().unwrap());
        assert_eq!(lifecycle.total_fees, "-0.02".parse().unwrap());

        let events = database.collection::<Document>("broker_execution_events");
        assert_eq!(events.count_documents(doc!{"owner_uid":"owner-a"}, None).await.unwrap(), 2);
        assert_eq!(events.count_documents(doc!{"owner_uid":"owner-b"}, None).await.unwrap(), 1);

        // A disconnected MongoDB endpoint must fail before any reconciliation
        // can be acknowledged; this is a real driver/network failure path.
        let unavailable = mongodb::Client::with_uri_str("mongodb://127.0.0.1:1/?serverSelectionTimeoutMS=200")
            .await.expect("Mongo client construction does not require a live server");
        let failed = persist_broker_execution_reports(
            &unavailable.database("qoin_execution_unavailable"),
            "owner-a", &receipt, &[partial], "1.0".parse().unwrap()
        ).await;
        assert!(failed.is_err(), "MongoDB interruption must block reconciliation");


        database.drop(None).await.expect("drop isolated integration database");
    }

    #[tokio::test]
    #[ignore = "requires the disposable MongoDB 7 service provided by qoin-integration.yml"]
    async fn broker_position_recovery_claims_are_atomic_and_fenced() {
        let uri = std::env::var("QOIN_TEST_MONGODB_URI")
            .expect("MongoDB integration must run against a disposable MongoDB 7 service");
        let client = mongodb::Client::with_uri_str(&uri).await.expect("MongoDB test client");
        let database_name = format!("qoin_recovery_test_{}", mongodb::bson::oid::ObjectId::new().to_hex());
        let database = client.database(&database_name);
        let operations = database.collection::<Document>("broker_position_operations");
        let now = chrono::Utc::now().timestamp_millis();
        operations.insert_one(doc! {
            "_id": "position-operation-1",
            "owner_uid": "owner-a",
            "broker_id": "mock",
            "account_id": "account-1",
            "idempotency_key": "position-close-key-001",
            "operation": "position_close",
            "status": "accepted",
            "created_at_ms": now - 120_000,
            "updated_at_ms": now - 120_000
        }, None).await.expect("insert disposable recovery operation");

        let claim_filter = || doc! {
            "_id": "position-operation-1",
            "owner_uid": "owner-a",
            "status": {"$in": ["accepted"]},
            "updated_at_ms": {"$lte": now - 60_000},
            "$or": [
                {"recovery_lease_expires_at_ms": {"$exists": false}},
                {"recovery_lease_expires_at_ms": {"$lte": now}}
            ]
        };
        let claim = |worker: String| doc! {
            "$set": {
                "recovery_lease_owner": worker,
                "recovery_lease_expires_at_ms": now + 120_000
            },
            "$inc": {
                "recovery_fencing_token": 1_i64,
                "recovery_attempts": 1_i64
            }
        };
        let options = || Some(mongodb::options::FindOneAndUpdateOptions::builder()
            .return_document(mongodb::options::ReturnDocument::After).build());

        // Concurrent workers race on the same stale operation. MongoDB's
        // atomic find-and-update must grant exactly one active lease.
        let contenders = (0..12).map(|index| {
            let operations = operations.clone();
            let filter = claim_filter();
            let update = claim(format!("worker-{index}"));
            async move { operations.find_one_and_update(filter, update, options()).await }
        });
        let results = futures_util::future::join_all(contenders).await;
        let mut winners = Vec::new();
        for result in results {
            if let Some(document) = result.expect("atomic recovery claim must succeed") {
                winners.push(document);
            }
        }
        assert_eq!(winners.len(), 1, "only one concurrent recovery worker may own the lease");
        let first = &winners[0];
        let first_worker = first.get_str("recovery_lease_owner").unwrap().to_owned();
        let first_token = first.get_i64("recovery_fencing_token").unwrap();

        // Simulate process death by expiring the lease, then reclaim from a
        // restarted worker. The monotonic fencing token must advance.
        operations.update_one(
            doc! {"_id":"position-operation-1", "recovery_lease_owner": &first_worker},
            doc! {"$set":{"recovery_lease_expires_at_ms":now - 1}},
            None
        ).await.expect("expire crashed worker lease");
        let second = operations.find_one_and_update(
            claim_filter(),
            claim("worker-restarted".into()),
            options()
        ).await.expect("restarted worker claim").expect("expired lease must be reclaimable");
        let second_token = second.get_i64("recovery_fencing_token").unwrap();
        assert!(second_token > first_token, "reclaim must advance the fencing token");

        // A late result from the crashed worker must not overwrite the new
        // worker's state, even though it still knows the operation ID.
        let stale = operations.update_one(
            doc! {
                "_id":"position-operation-1",
                "owner_uid":"owner-a",
                "recovery_lease_owner": "worker-restarted",
                "recovery_fencing_token": first_token
            },
            doc! {"$set":{"status":"reconciled"}},
            None
        ).await.expect("stale fenced update");
        assert_eq!(stale.matched_count, 0, "stale fencing token must be rejected");

        let current = operations.update_one(
            doc! {
                "_id":"position-operation-1",
                "owner_uid":"owner-a",
                "recovery_lease_owner":"worker-restarted",
                "recovery_fencing_token": second_token
            },
            doc! {"$set":{"status":"incomplete"}},
            None
        ).await.expect("current fenced update");
        assert_eq!(current.matched_count, 1);

        let cross_owner = operations.find_one_and_update(
            doc! {"_id":"position-operation-1", "owner_uid":"owner-b"},
            claim("wrong-owner".into()),
            options()
        ).await.expect("owner-isolation claim");
        assert!(cross_owner.is_none(), "a different owner cannot claim this operation");

        database.drop(None).await.expect("drop isolated recovery database");
    }
}

pub(crate) async fn get_live_orders(
    State(s): State<AppState>,
    headers: HeaderMap,
) -> impl IntoResponse {
    let owner_uid = match qoin_uid_from_headers(s.identity_verifier.as_ref(), &headers).await {
        Ok(uid) => uid,
        Err(status) => return (status, Json(serde_json::json!({"error":"valid Qoin sign-in is required"}))),
    };
    if let Err(status) = ensure_user_record(&s.users, &owner_uid).await {
        return (status, Json(serde_json::json!({"error":"user account is unavailable"})));
    }
    let options = FindOptions::builder()
        .sort(doc!{"updated_at":-1})
        .limit(100)
        .projection(doc!{
            "_id":0,
            "client_order_id":1,"broker_id":1,"account_id":1,
            "status":1,"broker_status":1,"dispatch_started":1,
            "reconciliation_required":1,"request":1,"risk_approval":1,
            "broker_receipt":1,"execution_lifecycle":1,
            "preflight_error":1,"execution_error":1,
            "created_at":1,"updated_at":1,"reconciled_at":1
        })
        .build();
    let mut cursor = match s.orders.find(doc!{"owner_uid":&owner_uid}, Some(options)).await {
        Ok(cursor) => cursor,
        Err(error) => {
            tracing::error!(error=%error,owner_uid=%owner_uid,"live order history lookup failed");
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"live order history unavailable"})));
        }
    };
    let mut items = Vec::new();
    loop {
        match cursor.try_next().await {
            Ok(Some(document)) => match mongodb::bson::from_document::<serde_json::Value>(document) {
                Ok(value) => items.push(value),
                Err(error) => {
                    tracing::error!(error=%error,owner_uid=%owner_uid,"live order history document conversion failed");
                    return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"live order history could not be decoded"})));
                }
            },
            Ok(None) => break,
            Err(error) => {
                tracing::error!(error=%error,owner_uid=%owner_uid,"live order history cursor failed");
                return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"live order history unavailable"})));
            }
        }
    }
    (StatusCode::OK, Json(serde_json::json!({"items":items,"limit":100})))
}

pub(crate) async fn submit_live_order_for_owner(
    s: AppState,
    owner_uid: String,
    submission: BrokerOrderSubmission,
) -> impl IntoResponse {
    if crate::live_execution::requires_live_entry_session(submission.order.reduce_only) && !live_execution_release_approved() {
        return (StatusCode::LOCKED, Json(serde_json::json!({
            "error":"live execution release approval is not enabled; no order was submitted",
            "dispatch_started":false
        })));
    }
    if let Err(status) = ensure_user_record(&s.users, &owner_uid).await {
        return (status, Json(serde_json::json!({"error":"user account is unavailable; order rejected","dispatch_started":false})));
    }
    if crate::live_execution::requires_live_entry_session(submission.order.reduce_only) {
        match crate::payments::live_wallet_eligibility(&s, &owner_uid).await {
            Ok((true, _, _)) => {}
            Ok((false, balance_kes, Some(minimum_kes))) => {
                return (StatusCode::PAYMENT_REQUIRED, Json(serde_json::json!({
                    "error":"cleared Qoin wallet funds are below the configured live-trading threshold",
                    "wallet_balance_kes":balance_kes,"wallet_minimum_kes":minimum_kes,"dispatch_started":false
                })));
            }
            Ok((false, balance_kes, None)) => {
                return (StatusCode::LOCKED, Json(serde_json::json!({
                    "error":"QOIN_LIVE_MIN_WALLET_KES is not configured; live trading remains locked",
                    "wallet_balance_kes":balance_kes,"dispatch_started":false
                })));
            }
            Err(status) => return (status, Json(serde_json::json!({
                "error":"Qoin wallet eligibility could not be verified; order rejected","dispatch_started":false
            }))),
        }
        let enabled = match s.trading_controls.find_one(doc!{"_id":"execution"}, None).await {
            Ok(Some(control)) => control.get_bool("enabled").unwrap_or(false),
            Ok(None) => false,
            Err(error) => {
                tracing::error!(error=%error, "trading kill-switch lookup failed");
                return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"trading control unavailable; order rejected"})));
            }
        };
        if !enabled {
            return (StatusCode::LOCKED, Json(serde_json::json!({"error":"trading kill switch is engaged; order rejected"})));
        }
        match crate::live_execution::scanner_lease_is_current(
            &s,
            &owner_uid,
            submission.scanner_lease_owner.as_deref(),
            submission.scanner_lease_generation,
        ).await {
            Ok(true) => {}
            Ok(false) => return (StatusCode::LOCKED, Json(serde_json::json!({
                "error":"scanner lease is missing, expired or has been replaced",
                "dispatch_started":false
            }))),
            Err(error) => return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                "error":error,"dispatch_started":false
            }))),
        }
    }
    let broker_id = submission.broker_id.trim().to_ascii_lowercase();
    if broker_id.is_empty() || broker_id.len() > 64 {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"broker_id is required"})));
    }
    let _owned_account = match s.broker_accounts.find_one(
        doc!{"owner_uid":&owner_uid,"account_id":&submission.order.account_id,"broker_id":&broker_id,"account_type":"live","status":"active","account_verified":true,"provider_account_healthy":true,"trading_enabled":true},
        None
    ).await {
        Ok(Some(account)) => account,
        Ok(None) => return (StatusCode::FORBIDDEN, Json(serde_json::json!({
            "error":"selected broker account is not provisioned and active for this Qoin user",
            "dispatch_started":false
        }))),
        Err(error) => {
            tracing::error!(error=%error, "broker account ownership lookup failed");
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                "error":"broker account ownership could not be verified; order rejected",
                "dispatch_started":false
            })));
        }
    };
    if crate::live_execution::requires_live_entry_session(submission.order.reduce_only) {
        if let Err(error) = crate::live_execution::ensure_live_entry_recovery_ready(
            &s, &owner_uid, &broker_id, &submission.order.account_id,
        ).await {
            return (StatusCode::LOCKED, Json(serde_json::json!({
                "error":error,
                "dispatch_started":false,
                "recovery_required":true
            })));
        }
    }
    match crate::broker_account_management::account_is_selected_for_purpose(
        &s.database, &owner_uid, "live_trading", &broker_id, &submission.order.account_id,
    ).await {
        Ok(true) => {}
        Ok(false) => return (StatusCode::FORBIDDEN, Json(serde_json::json!({
            "error":"broker account is not selected for the live_trading purpose",
            "dispatch_started":false
        }))),
        Err(error) => {
            tracing::error!(error=%error, owner_uid=%owner_uid, broker_id=%broker_id,
                account_id=%submission.order.account_id,
                "live-trading purpose selection could not be verified");
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                "error":"live-trading account purpose selection could not be verified; order rejected",
                "dispatch_started":false
            })));
        }
    }
    let adapter = match s.broker_registry.resolve(&broker_id) {
        Ok(adapter) => adapter,
        Err(error) => return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
            "error":error.to_string(),"broker_id":broker_id,"dispatch_started":false
        }))),
    };
    if !crate::providers::descriptor(&broker_id).is_some_and(|provider| provider.live_ready) {
        return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
            "error":"provider is registered for discovery but has not passed live-execution conformance",
            "broker_id":broker_id,
            "dispatch_started":false
        })));
    }
    if !adapter.broker_id().eq_ignore_ascii_case(&broker_id) {
        return (StatusCode::CONFLICT, Json(serde_json::json!({
            "error":"resolved adapter identity mismatch","dispatch_started":false
        })));
    }
    if let Err(error) = adapter.authorize_account(
        &owner_uid,
        &submission.order.account_id,
        &s.broker_environment,
        &s.database,
    ).await {
        tracing::warn!(error=%error, broker_id=%broker_id, account_id=%submission.order.account_id,
            "provider adapter rejected owner-scoped broker credentials");
        return (StatusCode::FORBIDDEN, Json(serde_json::json!({
            "error":"broker credentials or the selected subaccount are not linked to this Qoin user",
            "dispatch_started":false
        })));
    }
    if parse_env_bool(env::var("QOIN_REQUIRE_BROKER_FUNDING_CONFIRMATION").ok().as_deref(), false) {
        let funding_transfers: Collection<Document> = s.database.collection("broker_funding_transfers");
        let funding_confirmation = match funding_transfers.find_one(doc!{
            "owner_uid":&owner_uid,
            "broker_id":&broker_id,
            "account_id":&submission.order.account_id,
            "source":"qoin_wallet",
            "status":"confirmed",
            "broker_balance_verified":true,
            "reconciled":true
        }, Some(FindOneOptions::builder().sort(doc!{"confirmed_at":-1}).build())).await {
            Ok(value) => value,
            Err(error) => {
                tracing::error!(error=%error, owner_uid=%owner_uid, broker_id=%broker_id,
                    "broker funding confirmation lookup failed");
                return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                    "error":"broker funding status could not be verified; no order was submitted",
                    "dispatch_started":false
                })));
            }
        };
        if funding_confirmation.is_none() {
            return (StatusCode::LOCKED, Json(serde_json::json!({
                "error":"wallet funds have not been transferred to and confirmed in this broker account; live trading is locked",
                "funding_required":true,
                "dispatch_started":false
            })));
        }

    }
    let request_doc = match mongodb::bson::to_document(&submission) {
        Ok(document) => document,
        Err(_) => return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"normalized order serialization failed"}))),
    };
    let ledger = doc!{
        "client_order_id": &submission.order.client_order_id,
        "owner_uid": &owner_uid,
        "broker_id": &broker_id,
        "account_id": &submission.order.account_id,
        "status": "preflight_pending",
        "dispatch_started": false,
        "request": request_doc,
        "created_at": mongodb::bson::DateTime::now(),
        "updated_at": mongodb::bson::DateTime::now(),
    };
    match s.orders.insert_one(ledger, None).await {
        Ok(_) => {},
        Err(error) if error.to_string().contains("E11000") => {
            let existing = s.orders.find_one(doc!{
                "client_order_id":&submission.order.client_order_id,
                "owner_uid":&owner_uid
            }, None).await.ok().flatten();
            let existing_status = existing.as_ref()
                .and_then(|record|record.get_str("status").ok())
                .unwrap_or("not_visible");
            let dispatch_started = existing.as_ref()
                .and_then(|record|record.get_bool("dispatch_started").ok())
                .unwrap_or(false);
            let reconciliation_required = existing.as_ref()
                .and_then(|record|record.get_bool("reconciliation_required").ok())
                .unwrap_or(match existing_status {
                    "preflight_pending" | "risk_approved" | "rejected_preflight"
                    | "accepted" | "rejected" | "failed" | "partially_filled"
                    | "filled" | "cancelled" | "cancel_pending" | "confirmed" => false,
                    _ => dispatch_started,
                });
            return (StatusCode::CONFLICT, Json(serde_json::json!({
                "error":"client_order_id has already been reserved; an existing order is never resubmitted",
                "client_order_id":submission.order.client_order_id,
                "existing_status":existing_status,
                "dispatch_started":dispatch_started,
                "reconciliation_required":reconciliation_required
            })));
        },
        Err(error) => {
            tracing::error!(error=%error, "could not persist normalized broker order intent");
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"durable order ledger unavailable; no order submitted"})));
        }
    }
    let risk_policy = match broker_contract::PortfolioRiskPolicy::from_env() {
        Ok(policy) => policy,
        Err(error) => {
            tracing::error!(error=%error, "live broker risk policy configuration is invalid");
            if let Err(ledger_error) = s.orders.update_one(
                doc!{"client_order_id":&submission.order.client_order_id,"owner_uid":&owner_uid,"status":"preflight_pending"},
                doc!{"$set":{
                    "status":"rejected_preflight",
                    "preflight_error":error.to_string(),
                    "dispatch_started":false,
                    "reconciliation_required":false,
                    "updated_at":mongodb::bson::DateTime::now()
                }},
                None
            ).await {
                tracing::error!(error=%ledger_error,client_order_id=%submission.order.client_order_id,
                    "invalid risk policy could not be recorded in the order ledger");
            }
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                "error":"live risk policy configuration is invalid; no broker order was submitted",
                "client_order_id":submission.order.client_order_id,
                "status":"rejected_preflight",
                "dispatch_started":false,
                "reconciliation_required":false
            })));
        }
    };
    let prepared = match broker_contract::preflight_risk_checked(
        adapter.as_ref(),
        &owner_uid,
        &risk_policy,
        submission.order.clone(),
        submission.preflight.clone(),
    ).await {
        Ok(prepared) => prepared,
        Err(error) => {
            let reconciliation_required =
                matches!(&error, broker_contract::ContractError::ExistingOrder(_));
            let ledger_status = if reconciliation_required {
                "reconciliation_required"
            } else {
                "rejected_preflight"
            };
            if let Err(ledger_error) = s.orders.update_one(
                doc!{"client_order_id":&submission.order.client_order_id,"owner_uid":&owner_uid},
                doc!{"$set":{
                    "status":ledger_status,
                    "preflight_error":error.to_string(),
                    "dispatch_started":false,
                    "reconciliation_required":reconciliation_required,
                    "updated_at":mongodb::bson::DateTime::now()
                }},
                None
            ).await {
                tracing::error!(error=%ledger_error,client_order_id=%submission.order.client_order_id,
                    "preflight rejection could not be persisted");
                return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                    "error":"preflight was rejected and the order ledger could not be updated; no broker order was submitted",
                    "client_order_id":submission.order.client_order_id,
                    "dispatch_started":false
                })));
            }
            return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({
                "error":error.to_string(),
                "client_order_id":submission.order.client_order_id,
                "status":ledger_status,
                "dispatch_started":false,
                "reconciliation_required":reconciliation_required
            })));
        }
    };
    // Persist risk approval before crossing the broker boundary. A failed write
    // must stop dispatch rather than create an untracked external order.
    let risk_document = match mongodb::bson::to_bson(&prepared.risk) {
        Ok(value) => value,
        Err(error) => {
            tracing::error!(error=%error,client_order_id=%submission.order.client_order_id,
                "risk approval BSON serialization failed; broker dispatch was not started");
            return (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({
                "error":"risk approval could not be serialized; no broker order was submitted",
                "client_order_id":submission.order.client_order_id,
                "dispatch_started":false,
                "reconciliation_required":false
            })));
        }
    };
    let approval_update = match s.orders.update_one(
        doc!{"client_order_id":&submission.order.client_order_id,"owner_uid":&owner_uid,"status":"preflight_pending"},
        doc!{"$set":{
            "status":"risk_approved",
            "risk_approval":risk_document,
            "dispatch_started":false,
            "updated_at":mongodb::bson::DateTime::now()
        }},
        None
    ).await {
        Ok(result) if result.matched_count == 1 => result,
        Ok(_) => {
            return (StatusCode::CONFLICT, Json(serde_json::json!({
                "error":"order ledger state changed before dispatch; no broker order was submitted",
                "client_order_id":submission.order.client_order_id,
                "dispatch_started":false,
                "reconciliation_required":false
            })));
        }
        Err(error) => {
            tracing::error!(error=%error,client_order_id=%submission.order.client_order_id,
                "risk approval persistence failed; broker dispatch was not started");
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                "error":"risk approval could not be persisted; no broker order was submitted",
                "client_order_id":submission.order.client_order_id,
                "dispatch_started":false,
                "reconciliation_required":false
            })));
        }
    };
    let _ = approval_update;
    if crate::live_execution::requires_live_entry_session(submission.order.reduce_only) {
        let (
            Some(session_generation),
            Some(worker_lease_owner),
            Some(worker_fencing_generation),
            Some(schema_fingerprint),
            Some(edge_id),
            Some(edge_generation),
            Some(scanner_lease_owner),
            Some(scanner_lease_generation),
        ) = (
            submission.live_session_generation,
            submission.worker_lease_owner.as_deref(),
            submission.worker_fencing_generation,
            submission.account_edge_schema_fingerprint.as_deref(),
            submission.account_edge_id.as_deref(),
            submission.account_edge_generation,
            submission.scanner_lease_owner.as_deref(),
            submission.scanner_lease_generation,
        ) else {
            return (StatusCode::LOCKED, Json(serde_json::json!({
                "error":"backend account session fencing proof is incomplete; no broker order was submitted",
                "dispatch_started":false
            })));
        };
        match crate::live_execution::scanner_lease_is_current(
            &s, &owner_uid, Some(scanner_lease_owner), Some(scanner_lease_generation),
        ).await {
            Ok(true) => {}
            Ok(false) => return (StatusCode::LOCKED, Json(serde_json::json!({
                "error":"scanner lease changed during broker preflight; no broker order was submitted",
                "dispatch_started":false
            }))),
            Err(error) => return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                "error":error,"dispatch_started":false
            }))),
        }
        let worker_key = crate::instrument_workers::InstrumentWorkerKey {
            owner: owner_uid.clone(),
            broker: broker_id.clone(),
            account: submission.order.account_id.clone(),
            instrument: submission.order.instrument_id.clone(),
        };
        match crate::live_execution::account_execution_session_is_current(
            &s, &worker_key, &submission.account_mechanics_decision_id,
            schema_fingerprint, edge_id, edge_generation,
            scanner_lease_owner, scanner_lease_generation, session_generation,
            worker_lease_owner, worker_fencing_generation,
            chrono::Utc::now().timestamp_millis(),
        ).await {
            Ok(true) => {}
            Ok(false) => return (StatusCode::LOCKED, Json(serde_json::json!({
                "error":"account execution session or worker fencing changed during broker preflight; no order was submitted",
                "dispatch_started":false
            }))),
            Err(error) => return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                "error":error,"dispatch_started":false
            }))),
        }
    }
    let dispatch_update = match s.orders.update_one(
        doc!{"client_order_id":&submission.order.client_order_id,"owner_uid":&owner_uid,"status":"risk_approved"},
        doc!{"$set":{"dispatch_started":true,"status":"submitting","updated_at":mongodb::bson::DateTime::now()}},
        None
    ).await {
        Ok(result) if result.matched_count == 1 => result,
        Ok(_) => {
            return (StatusCode::CONFLICT, Json(serde_json::json!({
                "error":"order ledger dispatch marker was not reserved; no broker order was submitted",
                "client_order_id":submission.order.client_order_id,
                "dispatch_started":false,
                "reconciliation_required":false
            })));
        }
        Err(error) => {
            tracing::error!(error=%error,client_order_id=%submission.order.client_order_id,
                "dispatch marker persistence failed; broker dispatch was not started");
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                "error":"broker dispatch marker could not be persisted; no broker order was submitted",
                "client_order_id":submission.order.client_order_id,
                "dispatch_started":false,
                "reconciliation_required":false
            })));
        }
    };
    let _ = dispatch_update;
    // Queue identity is required for every Live order, including reduce-only
    // exits. Recheck atomically after preflight and immediately before crossing
    // the provider boundary so a stale/taken-over consumer cannot submit.
    if let Err(error) = crate::live_execution::authorize_live_queue_submission(
        &s, &owner_uid, &submission,
    ).await {
        let _ = s.orders.update_one(
            doc! {
                "client_order_id": &submission.order.client_order_id,
                "owner_uid": &owner_uid,
                "status": "submitting",
            },
            doc! { "$set": {
                "status": "rejected_preflight",
                "dispatch_started": false,
                "execution_error": &error,
                "updated_at": mongodb::bson::DateTime::now(),
            }},
            None,
        ).await;
        return (StatusCode::LOCKED, Json(serde_json::json!({
            "error": error,
            "dispatch_started": false,
            "reconciliation_required": false
        })));
    }
    let result = broker_contract::submit_prepared_order(
        adapter.as_ref(),
        &owner_uid,
        prepared,
    ).await;
    match result {
        Ok(receipt) => {
            let broker_receipt = &receipt.broker_receipt;
            let stored = match mongodb::bson::to_bson(broker_receipt) {
                Ok(value) => value,
                Err(error) => {
                    tracing::error!(error=%error,client_order_id=%submission.order.client_order_id,
                        "broker accepted order but receipt serialization failed");
                    let _ = s.orders.update_one(
                        doc!{"client_order_id":&submission.order.client_order_id,"owner_uid":&owner_uid},
                        doc!{"$set":{
                            "status":"reconciliation_required",
                            "receipt_serialization_error":error.to_string(),
                            "reconciliation_required":true,
                            "updated_at":mongodb::bson::DateTime::now()
                        }},
                        None
                    ).await;
                    return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                        "error":"broker acknowledgement received but its receipt could not be stored; reconcile before retrying",
                        "client_order_id":submission.order.client_order_id,
                        "reconciliation_required":true
                    })));
                }
            };
            let lifecycle = match broker_receipt_lifecycle(broker_receipt, submission.order.quantity) {
                Ok(value) => value,
                Err(error) => {
                    tracing::error!(error=%error,client_order_id=%submission.order.client_order_id,
                        "broker receipt lifecycle could not be initialized");
                    let _ = s.orders.update_one(
                        doc!{"client_order_id":&submission.order.client_order_id,"owner_uid":&owner_uid},
                        doc!{"$set":{"status":"reconciliation_required","reconciliation_required":true,
                            "lifecycle_error":error,"updated_at":mongodb::bson::DateTime::now()}},
                        None
                    ).await;
                    return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                        "error":"broker acknowledgement received but order lifecycle could not be initialized; reconcile before retrying",
                        "client_order_id":submission.order.client_order_id,
                        "reconciliation_required":true
                    })));
                }
            };
            let terminal_without_fills = matches!(
                broker_receipt.status.trim().to_ascii_lowercase().as_str(),
                "rejected" | "failed"
            );
            let mut fields = doc!{
                "status":broker_receipt_ledger_status(&broker_receipt.status),
                "broker_status":broker_receipt.status.clone(),
                "broker_receipt":stored,
                // A broker ACK is not a fill report. Keep order history actionable
                // until the authoritative execution history has been reconciled.
                "reconciliation_required":!terminal_without_fills,
                "execution_reports_complete":terminal_without_fills,
                "updated_at":mongodb::bson::DateTime::now()
            };
            if let Some(lifecycle) = lifecycle {
                match mongodb::bson::to_bson(&lifecycle) {
                    Ok(value) => { fields.insert("execution_lifecycle", value); }
                    Err(error) => {
                        tracing::error!(error=%error,client_order_id=%submission.order.client_order_id,
                            "broker lifecycle serialization failed");
                        let _ = s.orders.update_one(
                            doc!{"client_order_id":&submission.order.client_order_id,"owner_uid":&owner_uid},
                            doc!{"$set":{"status":"reconciliation_required","reconciliation_required":true,
                                "lifecycle_error":error.to_string(),"updated_at":mongodb::bson::DateTime::now()}},
                            None
                        ).await;
                        return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                            "error":"broker acknowledgement received but execution lifecycle could not be stored; reconcile before retrying",
                            "client_order_id":submission.order.client_order_id,
                            "reconciliation_required":true
                        })));
                    }
                }
            }
            let ledger_update = s.orders.update_one(
                doc!{"client_order_id":&submission.order.client_order_id,"owner_uid":&owner_uid,"status":"submitting"},
                doc!{"$set":fields},
                None
            ).await;
            match ledger_update {
                Ok(result) if result.matched_count == 1 => {
                    (StatusCode::OK, Json(serde_json::to_value(receipt).unwrap_or_default()))
                }
                Ok(_) => {
                    tracing::error!(client_order_id=%submission.order.client_order_id,
                        "broker accepted order but matching ledger intent was not found");
                    (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                        "error":"broker acknowledgement received but the order ledger state changed; reconcile before retrying",
                        "client_order_id":submission.order.client_order_id,
                        "reconciliation_required":true
                    })))
                }
                Err(error) => {
                    tracing::error!(error=%error,client_order_id=%submission.order.client_order_id,
                        "broker accepted order but ledger update failed");
                    (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                        "error":"broker acknowledgement received but ledger update failed; reconcile before retrying",
                        "client_order_id":submission.order.client_order_id,
                        "reconciliation_required":true
                    })))
                }
            }
        }
        Err(error) => {
            let definitive_rejection = matches!(&error, broker_contract::ContractError::Rejected(_));
            let ledger_status = if definitive_rejection { "rejected" } else { "reconciliation_required" };
            let reconciliation_required = !definitive_rejection;
            if let Err(ledger_error) = s.orders.update_one(
                doc!{"client_order_id":&submission.order.client_order_id,"owner_uid":&owner_uid},
                doc!{"$set":{
                    "status":ledger_status,
                    "execution_error":error.to_string(),
                    "reconciliation_required":reconciliation_required,
                    "updated_at":mongodb::bson::DateTime::now()
                }},
                None
            ).await {
                tracing::error!(error=%ledger_error, client_order_id=%submission.order.client_order_id,
                    "broker submission failed and Qoin ledger update also failed");
            }
            (
                if definitive_rejection { StatusCode::UNPROCESSABLE_ENTITY } else { StatusCode::BAD_GATEWAY },
                Json(serde_json::json!({
                    "error":error.to_string(),"broker_id":broker_id,
                    "client_order_id":submission.order.client_order_id,
                    "status":ledger_status,
                    "reconciliation_required":reconciliation_required
                }))
            )
        }
    }
}

// Keep the broker/account/instrument/side/quantity/stop/time evidence explicit at this
// safety boundary; grouping it would obscure which broker snapshot each check applies to.
#[allow(clippy::too_many_arguments)]
fn broker_position_confirms_protective_stop(
    positions: &[broker_contract::BrokerPositionSnapshot],
    broker_id: &str,
    account_id: &str,
    instrument_id: &str,
    side: broker_contract::OrderSide,
    filled_quantity: rust_decimal::Decimal,
    expected_stop: rust_decimal::Decimal,
    now_ms: i64,
) -> bool {
    let matching = positions.iter().filter(|position| {
        position.broker_id.eq_ignore_ascii_case(broker_id)
            && position.account_id == account_id
            && position.instrument_id == instrument_id
            && position.side == side
    }).collect::<Vec<_>>();
    if matching.len() != 1 {
        return false;
    }
    let position = matching[0];
    position.validate(broker_id, account_id).is_ok()
        && position.quantity >= filled_quantity
        && position.stop_loss == Some(expected_stop)
        && position.observed_at_ms <= now_ms
        && now_ms.saturating_sub(position.observed_at_ms) <= 30_000
}

fn broker_position_recovery_status(provider_status: &str) -> &'static str {
    match provider_status.trim().to_ascii_lowercase().as_str() {
        "rejected" | "failed" => "rejected",
        // Provider acknowledgement is not proof that immutable execution and
        // accounting effects have been committed.
        "confirmed" | "completed" | "filled" => "incomplete",
        "pending" | "accepted" | "processing" => "accepted",
        _ => "unknown",
    }
}

fn broker_recovery_backoff_ms(attempt: i64) -> i64 {
    60_000_i64
        .saturating_mul(2_i64.saturating_pow(attempt.max(1).saturating_sub(1).min(6) as u32))
        .min(3_600_000)
}

#[cfg(test)]
mod broker_operation_recovery_tests {
    use super::*;

    #[test]
    fn entry_is_not_reconciled_until_the_exact_account_position_has_the_requested_stop() {
        use rust_decimal::Decimal;
        let now = 10_000;
        let position = |stop_loss| broker_contract::BrokerPositionSnapshot {
            broker_id: "mock".into(),
            account_id: "account-1".into(),
            position_id: "position-1".into(),
            instrument_id: "EURUSD".into(),
            side: broker_contract::OrderSide::Buy,
            quantity: Decimal::from(2),
            entry_price: Decimal::from(100),
            mark_price: Decimal::from(101),
            unrealized_pnl: Decimal::ZERO,
            stop_loss,
            take_profit: None,
            observed_at_ms: now,
        };
        let expected = Decimal::from(95);
        assert!(broker_position_confirms_protective_stop(
            &[position(Some(expected))], "mock", "account-1", "EURUSD",
            broker_contract::OrderSide::Buy, Decimal::from(2), expected, now,
        ));
        assert!(!broker_position_confirms_protective_stop(
            &[position(None)], "mock", "account-1", "EURUSD",
            broker_contract::OrderSide::Buy, Decimal::from(2), expected, now,
        ));
        assert!(!broker_position_confirms_protective_stop(
            &[position(Some(Decimal::from(94)))], "mock", "account-1", "EURUSD",
            broker_contract::OrderSide::Buy, Decimal::from(2), expected, now,
        ));
        assert!(!broker_position_confirms_protective_stop(
            &[position(Some(expected)), position(Some(expected))], "mock", "account-1", "EURUSD",
            broker_contract::OrderSide::Buy, Decimal::from(2), expected, now,
        ));
        assert!(!broker_position_confirms_protective_stop(
            &[position(Some(expected))], "mock", "another-account", "EURUSD",
            broker_contract::OrderSide::Buy, Decimal::from(2), expected, now,
        ));
        assert!(!broker_position_confirms_protective_stop(
            &[position(Some(expected))], "mock", "account-1", "EURUSD",
            broker_contract::OrderSide::Buy, Decimal::from(3), expected, now,
        ));
    }

    #[test]
    fn provider_confirmation_never_skips_accounting_completion() {
        assert_eq!(broker_position_recovery_status("confirmed"), "incomplete");
        assert_eq!(broker_position_recovery_status("completed"), "incomplete");
        assert_eq!(broker_position_recovery_status("filled"), "incomplete");
        assert_eq!(broker_position_recovery_status("pending"), "accepted");
        assert_eq!(broker_position_recovery_status("rejected"), "rejected");
        assert_eq!(broker_position_recovery_status("provider_new_state"), "unknown");
    }

    #[test]
    fn recovery_backoff_is_exponential_and_capped() {
        assert_eq!(broker_recovery_backoff_ms(1), 60_000);
        assert_eq!(broker_recovery_backoff_ms(2), 120_000);
        assert_eq!(broker_recovery_backoff_ms(3), 240_000);
        assert_eq!(broker_recovery_backoff_ms(99), 3_600_000);
    }
}

/// Recover stale live-order records from MongoDB without ever resubmitting an
/// order. Every claim is fenced by a per-attempt token and scoped to its owner.
pub(crate) fn spawn_broker_execution_recovery_worker(state: AppState) {
    spawn_broker_position_operation_recovery_worker(state.clone());
    tokio::spawn(async move {
        let worker_id = mongodb::bson::oid::ObjectId::new().to_hex();
        loop {
            let now_ms = chrono::Utc::now().timestamp_millis();
            let stale_before_ms = now_ms.saturating_sub(60_000);
            let filter = doc! {
                "status": {"$in": ["dispatching", "unknown", "reconciliation_required", "accepted", "partially_filled", "cancel_pending", "cancelled"]},
                "$or": [
                    {"updated_at_ms": {"$lte": stale_before_ms}},
                    {"updated_at": {"$lte": mongodb::bson::DateTime::from_millis(stale_before_ms)}}
                ],
                "$and": [
                    {"$or": [
                        {"recovery_retry_at_ms": {"$exists": false}},
                        {"recovery_retry_at_ms": {"$lte": now_ms}}
                    ]},
                    {"$or": [
                        {"recovery_lease_expires_at_ms": {"$exists": false}},
                        {"recovery_lease_expires_at_ms": {"$lte": now_ms}}
                    ]}
                ]
            };
            let mut options = mongodb::options::FindOptions::default();
            options.sort = Some(doc! {"updated_at_ms": 1});
            options.limit = Some(20);
            let mut cursor = match state.orders.find(filter, Some(options)).await {
                Ok(cursor) => cursor,
                Err(error) => {
                    tracing::error!(error=%error, "broker execution recovery scan failed");
                    tokio::time::sleep(std::time::Duration::from_secs(15)).await;
                    continue;
                }
            };
            while let Ok(Some(candidate)) = cursor.try_next().await {
                let Some(id) = candidate.get("_id").cloned() else { continue; };
                let owner_uid = candidate.get_str("owner_uid").unwrap_or("").to_owned();
                let client_order_id = candidate.get_str("client_order_id").unwrap_or("").to_owned();
                if owner_uid.is_empty() || client_order_id.is_empty() { continue; }
                let lease_until = now_ms.saturating_add(120_000);
                let claimed = state.orders.find_one_and_update(
                    doc! {
                        "_id": &id,
                        "owner_uid": &owner_uid,
                        "client_order_id": &client_order_id,
                        "status": {"$in": ["dispatching", "unknown", "reconciliation_required", "accepted", "partially_filled", "cancel_pending", "cancelled"]},
                        "$or": [
                            {"updated_at_ms": {"$lte": stale_before_ms}},
                            {"updated_at": {"$lte": mongodb::bson::DateTime::from_millis(stale_before_ms)}}
                        ],
                        "$and": [
                            {"$or": [
                                {"recovery_retry_at_ms": {"$exists": false}},
                                {"recovery_retry_at_ms": {"$lte": now_ms}}
                            ]},
                            {"$or": [
                                {"recovery_lease_expires_at_ms": {"$exists": false}},
                                {"recovery_lease_expires_at_ms": {"$lte": now_ms}}
                            ]}
                        ]
                    },
                    doc! {
                        "$set": {
                            "recovery_lease_owner": &worker_id,
                            "recovery_lease_expires_at_ms": lease_until,
                            "recovery_started_at_ms": now_ms
                        },
                        "$inc": {
                            "recovery_fencing_token": 1_i64,
                            "recovery_attempts": 1_i64
                        }
                    },
                    Some(mongodb::options::FindOneAndUpdateOptions::builder()
                        .return_document(mongodb::options::ReturnDocument::After).build())
                ).await;
                let record = match claimed {
                    Ok(Some(record)) => record,
                    Ok(None) => continue,
                    Err(error) => {
                        tracing::warn!(error=%error, owner_uid=%owner_uid, client_order_id=%client_order_id,
                            "broker execution recovery lease acquisition failed");
                        continue;
                    }
                };
                let fencing_token = record.get_i64("recovery_fencing_token").unwrap_or(0);
                let result = async {
                    let request = record.get_document("request")
                        .map_err(|_| "stored order request is missing".to_owned())?.clone();
                    let submission: BrokerOrderSubmission = mongodb::bson::from_document(request)
                        .map_err(|error| format!("stored order request is invalid: {error}"))?;
                    if submission.order.client_order_id != client_order_id {
                        return Err("stored client-order identity does not match the recovery key".into());
                    }
                    let broker_id = submission.broker_id.trim().to_ascii_lowercase();
                    let account_id = submission.order.account_id.clone();
                    let mapping = state.broker_accounts.find_one(doc! {
                        "owner_uid": &owner_uid, "broker_id": &broker_id,
                        "account_id": &account_id, "account_type": "live", "status": "active"
                    }, None).await.map_err(|error| format!("broker account mapping lookup failed: {error}"))?;
                    if mapping.is_none() {
                        return Err("active owner-scoped broker account mapping is unavailable".into());
                    }
                    let adapter = state.broker_registry.resolve(&broker_id)
                        .map_err(|error| format!("broker adapter unavailable: {error}"))?;
                    adapter.authorize_account(
                        &owner_uid, &account_id, &state.broker_environment, &state.database
                    ).await.map_err(|error| format!("broker account credentials are no longer authorized: {error}"))?;
                    let mut receipt = if let Ok(stored) = record.get_document("broker_receipt") {
                        mongodb::bson::from_document::<broker_contract::BrokerOrderReceipt>(stored.clone())
                            .map_err(|error| format!("stored broker receipt is invalid: {error}"))?
                    } else {
                        // Lookup only. An absent result or unsupported lookup is never permission to submit again.
                        adapter.find_order_by_client_order_id(
                            &owner_uid, &account_id, &client_order_id
                        ).await.map_err(|error| format!("authoritative client-order lookup unavailable: {error}"))?
                            .ok_or_else(|| "broker has no matching order in its authoritative client-ID history; manual reconciliation required".to_owned())?
                    };
                    if !receipt.broker_id.eq_ignore_ascii_case(&broker_id)
                        || receipt.account_id != account_id
                        || receipt.client_order_id != client_order_id
                        || receipt.broker_order_id.trim().is_empty()
                    {
                        return Err("broker recovery receipt identity does not match owner-scoped order intent".into());
                    }
                    // Always refresh provider status after receipt lookup. Recovery never dispatches.
                    let original_broker_order_id = receipt.broker_order_id.clone();
                    receipt = adapter.order_status(&owner_uid, &account_id, &original_broker_order_id)
                        .await.map_err(|error| format!("broker operation status unavailable: {error}"))?;
                    receipt.client_order_id = client_order_id.clone();
                    if !receipt.broker_id.eq_ignore_ascii_case(&broker_id)
                        || receipt.account_id != account_id
                        || receipt.broker_order_id != original_broker_order_id
                    {
                        return Err("broker status identity does not match the recorded account and order".into());
                    }
                    let now = chrono::Utc::now().timestamp_millis();
                    let from_ms = receipt.accepted_at_ms.saturating_sub(60_000)
                        .max(now.saturating_sub(90 * 24 * 60 * 60 * 1000));
                    let reports = match adapter.execution_reports(
                        &owner_uid, &account_id, &receipt.broker_order_id, from_ms, now
                    ).await {
                        Ok(reports) => Some(reports),
                        Err(broker_contract::ContractError::Unsupported(_)) => None,
                        Err(error) => return Err(format!("broker execution history unavailable: {error}")),
                    };
                    if let Some(reports) = reports.as_deref() {
                        persist_broker_execution_reports(
                            &state.database, &owner_uid, &receipt, reports, submission.order.quantity
                        ).await?;
                    }
                    let durable_reports = load_persisted_broker_execution_reports(
                        &state.database, &owner_uid, &receipt
                    ).await?;
                    let existing_lifecycle = record.get_document("execution_lifecycle").ok()
                        .and_then(|value| mongodb::bson::from_document::<crate::execution_lifecycle::OrderLifecycle>(value.clone()).ok());
                    let lifecycle = apply_broker_execution_reports(
                        existing_lifecycle, &receipt, submission.order.quantity, &durable_reports
                    )?;
                    let filled_quantity = lifecycle.as_ref()
                        .map(|value| value.filled_quantity)
                        .unwrap_or(rust_decimal::Decimal::ZERO);
                    let terminal_broker_status = matches!(
                        receipt.status.trim().to_ascii_lowercase().as_str(),
                        "rejected" | "failed" | "cancelled" | "canceled" | "expired"
                    );
                    let execution_history_available = reports.is_some();
                    let terminal_without_fills = terminal_broker_status
                        && execution_history_available
                        && filled_quantity == rust_decimal::Decimal::ZERO;
                    let terminal_partial_fill = terminal_broker_status
                        && execution_history_available
                        && filled_quantity > rust_decimal::Decimal::ZERO;
                    let execution_complete = lifecycle.as_ref().is_some_and(|value|
                        value.status == crate::execution_lifecycle::OrderStatus::Filled
                    ) || terminal_partial_fill;
                    let requested_stop = submission.preflight.protective_stop_price;
                    let protection_confirmed = if terminal_without_fills {
                        false
                    } else if let Some(requested_stop) = requested_stop {
                        if filled_quantity > rust_decimal::Decimal::ZERO {
                            let positions = adapter.open_positions(&owner_uid, &account_id).await
                                .map_err(|error| format!("broker position inventory unavailable for protective-stop confirmation: {error}"))?;
                            broker_position_confirms_protective_stop(
                                &positions,
                                &broker_id,
                                &account_id,
                                &submission.order.instrument_id,
                                submission.order.side,
                                filled_quantity,
                                requested_stop,
                                now,
                            )
                        } else {
                            false
                        }
                    } else {
                        false
                    };
                    let protection_requirement_satisfied = requested_stop.is_none() || protection_confirmed;
                    let complete = terminal_without_fills || (execution_complete && protection_requirement_satisfied);
                    let receipt_doc = mongodb::bson::to_document(&receipt)
                        .map_err(|error| format!("broker receipt serialization failed: {error}"))?;
                    let mut fields = doc! {
                        "broker_receipt": receipt_doc,
                        "broker_status": &receipt.status,
                        "execution_reports_complete": execution_complete || terminal_without_fills,
                        "protective_stop_required": requested_stop.is_some(),
                        "protective_stop_confirmed": protection_confirmed,
                        "protective_stop_reconciliation": if requested_stop.is_none() { "not_requested" } else if terminal_without_fills { "not_applicable" } else if protection_confirmed { "confirmed" } else if filled_quantity > rust_decimal::Decimal::ZERO { "unconfirmed" } else { "awaiting_fill" },
                        "reconciliation_required": !complete,
                        "status": if complete && execution_complete && filled_quantity == submission.order.quantity { "filled" } else if complete && terminal_partial_fill { "partially_filled" } else if complete { broker_receipt_ledger_status(&receipt.status) } else { "reconciliation_required" },
                        "recovery_last_attempt_at_ms": now,
                        "updated_at_ms": now,
                        "updated_at": mongodb::bson::DateTime::from_millis(now)
                    };
                    if let Some(lifecycle) = lifecycle {
                        fields.insert("execution_lifecycle", mongodb::bson::to_bson(&lifecycle)
                            .map_err(|error| format!("lifecycle serialization failed: {error}"))?);
                    }
                    state.orders.update_one(doc! {
                        "_id": &id, "owner_uid": &owner_uid,
                        "client_order_id": &client_order_id,
                        "recovery_lease_owner": &worker_id,
                        "recovery_fencing_token": fencing_token
                    }, doc! {"$set": fields, "$unset": {
                        "recovery_lease_owner": "", "recovery_lease_expires_at_ms": ""
                    }}, None).await.map_err(|error| format!("recovered order persistence failed: {error}"))?;
                    Ok::<bool, String>(complete)
                }.await;
                match result {
                    Ok(complete) => tracing::info!(owner_uid=%owner_uid, client_order_id=%client_order_id,
                        complete, "broker execution recovery attempt finished"),
                    Err(error) => {
                        let manual_review = error.contains("authoritative client-order lookup unavailable")
                            || error.contains("no matching order in its authoritative client-ID history");
                        let attempts = record.get_i64("recovery_attempts").unwrap_or(1).max(1);
                        let backoff_ms = broker_recovery_backoff_ms(attempts);
                        let retry_at = if manual_review { i64::MAX }
                            else { chrono::Utc::now().timestamp_millis().saturating_add(backoff_ms) };
                        let next_status = if manual_review { "manual_reconciliation_required" }
                            else { "reconciliation_required" };
                        tracing::warn!(error=%error, owner_uid=%owner_uid, client_order_id=%client_order_id,
                            manual_review, "broker execution recovery requires another attempt or operator review");
                        let _ = state.orders.update_one(doc! {
                            "_id": &id, "owner_uid": &owner_uid,
                            "recovery_lease_owner": &worker_id,
                            "recovery_fencing_token": fencing_token
                        }, doc! {"$set": {
                            "status": next_status,
                            "reconciliation_required": true,
                            "recovery_disposition": if manual_review { "manual_reconciliation_required" } else { "retry_scheduled" },
                            "recovery_error": &error,
                            "recovery_retry_at_ms": retry_at,
                            "recovery_last_attempt_at_ms": chrono::Utc::now().timestamp_millis(),
                            "updated_at": mongodb::bson::DateTime::now()
                        }, "$unset": {
                            "recovery_lease_owner": "", "recovery_lease_expires_at_ms": ""
                        }}, None).await;
                    }
                }
            }
            tokio::time::sleep(std::time::Duration::from_secs(15)).await;
        }
    });
}

/// Recover durable position-close and position-protection operations without
/// ever replaying a broker mutation. Provider confirmation is only an input to
/// reconciliation: these operations remain incomplete until execution evidence
/// and all accounting effects have been durably applied.
fn spawn_broker_position_operation_recovery_worker(state: AppState) {
    tokio::spawn(async move {
        let worker_id = mongodb::bson::oid::ObjectId::new().to_hex();
        loop {
            let now_ms = chrono::Utc::now().timestamp_millis();
            let stale_before_ms = now_ms.saturating_sub(60_000);
            let operations = state.database.collection::<Document>("broker_position_operations");
            let filter = doc! {
                "operation": {"$in": ["position_close", "modify_position_protection"]},
                "status": {"$in": ["dispatching", "unknown", "accepted", "incomplete", "reconciliation_required"]},
                "$and": [
                    {"$or": [
                        {"updated_at_ms": {"$lte": stale_before_ms}},
                        {"updated_at_ms": {"$exists": false}, "created_at_ms": {"$lte": stale_before_ms}}
                    ]},
                    {"$or": [
                        {"recovery_retry_at_ms": {"$exists": false}},
                        {"recovery_retry_at_ms": {"$lte": now_ms}}
                    ]},
                    {"$or": [
                        {"recovery_lease_expires_at_ms": {"$exists": false}},
                        {"recovery_lease_expires_at_ms": {"$lte": now_ms}}
                    ]}
                ]
            };
            let mut options = mongodb::options::FindOptions::default();
            options.sort = Some(doc! {"updated_at_ms": 1, "created_at_ms": 1});
            options.limit = Some(20);
            let mut cursor = match operations.find(filter, Some(options)).await {
                Ok(cursor) => cursor,
                Err(error) => {
                    tracing::error!(error=%error, "broker position-operation recovery scan failed");
                    tokio::time::sleep(std::time::Duration::from_secs(15)).await;
                    continue;
                }
            };
            while let Ok(Some(candidate)) = cursor.try_next().await {
                let Some(id) = candidate.get("_id").cloned() else { continue; };
                let owner_uid = candidate.get_str("owner_uid").unwrap_or("").to_owned();
                let broker_id = candidate.get_str("broker_id").unwrap_or("").to_ascii_lowercase();
                let account_id = candidate.get_str("account_id").unwrap_or("").to_owned();
                let idempotency_key = candidate.get_str("idempotency_key").unwrap_or("").to_owned();
                if owner_uid.is_empty() || broker_id.is_empty() || account_id.is_empty() || idempotency_key.is_empty() {
                    continue;
                }
                let lease_until = now_ms.saturating_add(120_000);
                let claimed = operations.find_one_and_update(
                    doc! {
                        "_id": &id,
                        "owner_uid": &owner_uid,
                        "broker_id": &broker_id,
                        "account_id": &account_id,
                        "idempotency_key": &idempotency_key,
                        "status": {"$in": ["dispatching", "unknown", "accepted", "incomplete", "reconciliation_required"]},
                        "$and": [
                            {"$or": [
                                {"updated_at_ms": {"$lte": stale_before_ms}},
                                {"updated_at_ms": {"$exists": false}, "created_at_ms": {"$lte": stale_before_ms}}
                            ]},
                            {"$or": [
                                {"recovery_retry_at_ms": {"$exists": false}},
                                {"recovery_retry_at_ms": {"$lte": now_ms}}
                            ]},
                            {"$or": [
                                {"recovery_lease_expires_at_ms": {"$exists": false}},
                                {"recovery_lease_expires_at_ms": {"$lte": now_ms}}
                            ]}
                        ]
                    },
                    doc! {
                        "$set": {
                            "recovery_lease_owner": &worker_id,
                            "recovery_lease_expires_at_ms": lease_until,
                            "recovery_started_at_ms": now_ms
                        },
                        "$inc": {
                            "recovery_fencing_token": 1_i64,
                            "recovery_attempts": 1_i64
                        }
                    },
                    Some(mongodb::options::FindOneAndUpdateOptions::builder()
                        .return_document(mongodb::options::ReturnDocument::After).build())
                ).await;
                let record = match claimed {
                    Ok(Some(record)) => record,
                    Ok(None) => continue,
                    Err(error) => {
                        tracing::warn!(error=%error, idempotency_key=%idempotency_key,
                            "broker position-operation lease acquisition failed");
                        continue;
                    }
                };
                let fencing_token = record.get_i64("recovery_fencing_token").unwrap_or(0);
                let attempt = record.get_i64("recovery_attempts").unwrap_or(1).max(1);
                let result: Result<(String, Option<Document>), String> = async {
                    let mapping = state.broker_accounts.find_one(doc! {
                        "owner_uid": &owner_uid, "broker_id": &broker_id,
                        "account_id": &account_id, "account_type": "live", "status": "active"
                    }, None).await.map_err(|error| format!("broker account mapping lookup failed: {error}"))?;
                    if mapping.is_none() {
                        return Err("active owner-scoped broker account mapping is unavailable".into());
                    }
                    let adapter = state.broker_registry.resolve(&broker_id)
                        .map_err(|error| format!("broker adapter unavailable: {error}"))?;
                    adapter.authorize_account(
                        &owner_uid, &account_id, &state.broker_environment, &state.database
                    ).await.map_err(|error| format!("broker account credentials are no longer authorized: {error}"))?;
                    let receipt_doc = record.get_document("receipt")
                        .map_err(|_| "broker operation receipt is missing; manual reconciliation is required".to_owned())?
                        .clone();
                    let receipt = mongodb::bson::from_document::<broker_contract::BrokerOrderReceipt>(receipt_doc)
                        .map_err(|error| format!("broker operation receipt is invalid: {error}"))?;
                    if !receipt.broker_id.eq_ignore_ascii_case(&broker_id)
                        || receipt.account_id != account_id
                        || receipt.client_order_id != idempotency_key
                        || receipt.broker_order_id.trim().is_empty()
                    {
                        return Err("provider receipt identity does not match owner-scoped operation".into());
                    }
                    let provider = adapter.order_status(&owner_uid, &account_id, &receipt.broker_order_id)
                        .await.map_err(|error| format!("provider operation status unavailable: {error}"))?;
                    if !provider.broker_id.eq_ignore_ascii_case(&broker_id)
                        || provider.account_id != account_id
                        || provider.broker_order_id != receipt.broker_order_id
                    {
                        return Err("provider operation status identity does not match the durable operation".into());
                    }
                    let mut next = broker_position_recovery_status(&provider.status).to_owned();
                    let mut evidence = doc! {
                        "broker_id": &broker_id,
                        "account_id": &account_id,
                        "provider_operation_id": &receipt.broker_order_id,
                        "provider_status": &provider.status,
                        "observed_at_ms": chrono::Utc::now().timestamp_millis()
                    };
                    if next == "incomplete" {
                        let operation_kind = record.get_str("operation").unwrap_or("");
                        let position_id = record.get_str("position_id").unwrap_or("");
                        if operation_kind == "modify_position_protection" {
                            let positions = adapter.open_positions(&owner_uid, &account_id).await
                                .map_err(|error| format!("position inventory unavailable for protection reconciliation: {error}"))?;
                            let position = positions.iter().find(|position| position.position_id == position_id)
                                .ok_or_else(|| "position inventory does not contain the protected position".to_owned())?;
                            let expected_sl = record.get_str("requested_stop_loss").unwrap_or("");
                            let expected_tp = record.get_str("requested_take_profit").unwrap_or("");
                            let actual_sl = position.stop_loss.map(|value| value.normalize().to_string()).unwrap_or_default();
                            let actual_tp = position.take_profit.map(|value| value.normalize().to_string()).unwrap_or_default();
                            if (expected_sl.is_empty() || actual_sl == expected_sl)
                                && (expected_tp.is_empty() || actual_tp == expected_tp)
                            {
                                next = "reconciled".to_owned();
                                evidence.insert("reconciliation_status", "protection_confirmed");
                            } else {
                                return Err("provider confirmed protection operation but position inventory has not converged".into());
                            }
                        } else if operation_kind == "position_close" {
                            let now = chrono::Utc::now().timestamp_millis();
                            let from_ms = record.get_i64("created_at_ms").unwrap_or(now);
                            let mut reports = adapter.execution_reports(
                                &owner_uid, &account_id, &receipt.broker_order_id, from_ms, now
                            ).await.map_err(|error| format!("position-close execution history unavailable: {error}"))?;
                            reports.sort_by_key(|report| (report.event_time_ms, report.execution_id.clone()));
                            if reports.is_empty() {
                                return Err("provider confirmed position close but supplied no immutable execution reports".into());
                            }
                            let requested = match record.get_str("volume").unwrap_or("all") {
                                "all" => reports.last().map(|report| report.cumulative_quantity)
                                    .ok_or_else(|| "position-close execution quantity is unavailable".to_owned())?,
                                value => value.parse::<rust_decimal::Decimal>()
                                    .map_err(|error| format!("stored partial-close quantity is invalid: {error}"))?,
                            };
                            if requested <= rust_decimal::Decimal::ZERO
                                || reports.last().is_some_and(|report| report.cumulative_quantity > requested)
                            {
                                return Err("position-close execution quantity conflicts with the durable request".into());
                            }
                            persist_broker_execution_reports(
                                &state.database, &owner_uid, &receipt, &reports, requested
                            ).await?;
                            let durable = load_persisted_broker_execution_reports(
                                &state.database, &owner_uid, &receipt
                            ).await?;
                            if durable.len() != reports.len() {
                                return Err("position-close execution evidence is not fully durable".into());
                            }
                            let filled = durable.last().map(|report| report.cumulative_quantity)
                                .unwrap_or(rust_decimal::Decimal::ZERO);
                            let close_complete = filled == requested;
                            if record.get_str("volume").ok() == Some("all") {
                                let positions = adapter.open_positions(&owner_uid, &account_id).await
                                    .map_err(|error| format!("position inventory unavailable after full close: {error}"))?;
                                if positions.iter().any(|position| position.position_id == position_id) {
                                    return Err("provider confirmed full close but the position remains open".into());
                                }
                            } else if !close_complete {
                                return Err("partial-close execution reports do not yet satisfy the requested quantity".into());
                            }
                            evidence.insert("execution_reports_durable", durable.len() as i64);
                            evidence.insert("filled_quantity", filled.normalize().to_string());
                            evidence.insert("accounting_status", "pending");
                            evidence.insert("reconciliation_status", "execution_evidence_durable_accounting_pending");
                            // Financial effects are deliberately not inferred from fills.
                            // Keep the operation incomplete until immutable accounting
                            // entries and balance/position effects are committed.
                        }
                    }
                    if let Ok(raw) = mongodb::bson::to_document(&provider) {
                        evidence.insert("receipt", raw);
                    }
                    Ok((next, Some(evidence)))
                }.await;
                let now = chrono::Utc::now().timestamp_millis();
                let (next_status, evidence, error, manual) = match result {
                    Ok((status, evidence)) => (status, evidence, None, false),
                    Err(error) => {
                        let manual = error.contains("receipt is missing")
                            || error.contains("receipt is invalid")
                            || error.contains("provider receipt identity")
                            || error.to_ascii_lowercase().contains("unsupported");
                        (if manual { "manual_reconciliation_required" } else { "incomplete" }.to_owned(),
                            None, Some(error), manual)
                    }
                };
                let backoff_ms = broker_recovery_backoff_ms(attempt);
                let retry_at = if manual || next_status == "rejected" || next_status == "reconciled" { i64::MAX }
                    else { now.saturating_add(backoff_ms) };
                let mut fields = doc! {
                    "status": &next_status,
                    "reconciliation_required": next_status != "rejected" && next_status != "reconciled",
                    "recovery_last_attempt_at_ms": now,
                    "recovery_retry_at_ms": retry_at,
                    "updated_at_ms": now,
                    "updated_at": mongodb::bson::DateTime::from_millis(now)
                };
                if let Some(evidence) = evidence {
                    fields.insert("provider_recovery_evidence", evidence);
                    if next_status == "incomplete" {
                        fields.insert("reconciliation_status", "provider_confirmed_accounting_pending");
                    } else if next_status == "reconciled" {
                        fields.insert("reconciliation_status", "protection_confirmed");
                    } else {
                        fields.insert("reconciliation_status", "provider_status_observed");
                    }
                }
                if let Some(error) = error {
                    fields.insert("recovery_error", error);
                    fields.insert("recovery_disposition", if manual {
                        "manual_reconciliation_required"
                    } else {
                        "retry_scheduled"
                    });
                }
                if let Err(error) = operations.update_one(
                    doc! {
                        "_id": &id,
                        "owner_uid": &owner_uid,
                        "recovery_lease_owner": &worker_id,
                        "recovery_fencing_token": fencing_token
                    },
                    doc! {
                        "$set": fields,
                        "$unset": {
                            "recovery_lease_owner": "",
                            "recovery_lease_expires_at_ms": ""
                        }
                    },
                    None
                ).await {
                    tracing::error!(error=%error, owner_uid=%owner_uid, idempotency_key=%idempotency_key,
                        "broker position-operation recovery persistence failed");
                }
            }
            tokio::time::sleep(std::time::Duration::from_secs(15)).await;
        }
    });
}

pub(crate) async fn reconcile_live_order(
    State(s): State<AppState>,
    Path(client_order_id): Path<String>,
    headers: HeaderMap,
) -> impl IntoResponse {
    if !execution_token_authorized(&headers) {
        return (StatusCode::UNAUTHORIZED, Json(serde_json::json!({"error":"unauthorized or execution token not configured"})));
    }
    let owner_uid = match qoin_uid_from_headers(s.identity_verifier.as_ref(), &headers).await {
        Ok(uid) => uid,
        Err(status) => return (status, Json(serde_json::json!({"error":"valid Qoin sign-in is required for order reconciliation"}))),
    };
    let record = match s.orders.find_one(doc!{"client_order_id":&client_order_id, "owner_uid":&owner_uid}, None).await {
        Ok(Some(record)) => record,
        Ok(None) => return (StatusCode::NOT_FOUND, Json(serde_json::json!({"error":"order not found"}))),
        Err(error) => {
            tracing::error!(error=%error, "order ledger lookup failed");
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"order ledger unavailable"})));
        }
    };
    let request_doc = match record.get_document("request") {
        Ok(document) => document.clone(),
        Err(_) => return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({"error":"stored normalized order is malformed"}))),
    };
    let submission = match mongodb::bson::from_document::<BrokerOrderSubmission>(request_doc) {
        Ok(value) => value,
        Err(_) => return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({"error":"stored broker order cannot be decoded"}))),
    };
    let registered_adapter = match s.broker_registry.resolve(&submission.broker_id) {
        Ok(adapter) => adapter,
        Err(error) => return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
            "error":error.to_string(),"client_order_id":client_order_id,"reconciliation_required":true
        }))),
    };
    let adapter = match registered_adapter.account_scoped_adapter(
        &owner_uid, &submission.order.account_id, &s.database,
    ).await {
        Ok(Some(scoped)) => scoped,
        Ok(None) => registered_adapter,
        Err(error) => return (StatusCode::FORBIDDEN, Json(serde_json::json!({
            "error":error.to_string(),"client_order_id":client_order_id,"reconciliation_required":true
        }))),
    };
    if let Err(error) = adapter.authorize_account(
        &owner_uid, &submission.order.account_id, &s.broker_environment, &s.database,
    ).await {
        return (StatusCode::FORBIDDEN, Json(serde_json::json!({
            "error":format!("owner-scoped provider authorization failed during order reconciliation: {error}"),
            "client_order_id":client_order_id,"reconciliation_required":true
        })));
    }
    // Query the provider's authoritative order status by its durable broker order ID.
    // Never resend a real-money request from reconciliation.
    if adapter.supports_idempotency_key() {
        if let Ok(receipt_bson) = record.get_document("broker_receipt") {
            if let Ok(receipt) = mongodb::bson::from_document::<broker_contract::BrokerOrderReceipt>(receipt_bson.clone()) {
                match adapter.order_status(&owner_uid, &submission.order.account_id, &receipt.broker_order_id).await {
                    Ok(mut updated) => {
                        // Provider status responses may omit the client ID; preserve Qoin's durable identity.
                        updated.client_order_id = receipt.client_order_id.clone();
                        let now_ms = chrono::Utc::now().timestamp_millis();
                        let from_ms = receipt.accepted_at_ms.saturating_sub(60_000)
                            .max(now_ms.saturating_sub(90 * 24 * 60 * 60 * 1000));
                        let execution_reports = match adapter.execution_reports(
                            &owner_uid, &submission.order.account_id, &receipt.broker_order_id,
                            from_ms, now_ms,
                        ).await {
                            Ok(reports) => Some(reports),
                            Err(broker_contract::ContractError::Unsupported(_)) => None,
                            Err(error) => return (StatusCode::BAD_GATEWAY,Json(serde_json::json!({
                                "error":error.to_string(),"client_order_id":client_order_id,
                                "reconciliation_required":true
                            }))),
                        };
                        let terminal_without_fills = matches!(
                            updated.status.trim().to_ascii_lowercase().as_str(),
                            "rejected" | "failed"
                        );
                        let mut execution_reports_complete = execution_reports.as_ref().is_some_and(|reports| {
                            reports.last().is_some_and(|report| report.cumulative_quantity == submission.order.quantity)
                        }) || terminal_without_fills;
                        if let Err(error) = persist_broker_execution_reports(
                            &s.database, &owner_uid, &updated,
                            execution_reports.as_deref().unwrap_or(&[]),
                            submission.order.quantity,
                        ).await {
                            tracing::error!(error=%error, client_order_id=%client_order_id,
                                "broker execution reports could not be durably persisted");
                            return (StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({
                                "error":"broker status was retrieved but execution events were not durably recorded; reconciliation remains required",
                                "client_order_id":client_order_id,
                                "reconciliation_required":true
                            })));
                        }
                        let durable_reports = match load_persisted_broker_execution_reports(
                            &s.database, &owner_uid, &updated,
                        ).await {
                            Ok(reports) => reports,
                            Err(error) => return (StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({
                                "error":error,"client_order_id":client_order_id,
                                "reconciliation_required":true
                            }))),
                        };
                        execution_reports_complete = execution_reports_complete
                            || durable_reports.last().is_some_and(|report| report.cumulative_quantity == submission.order.quantity);
                        let existing_lifecycle = record.get_document("execution_lifecycle").ok()
                            .and_then(|document| mongodb::bson::from_document::<crate::execution_lifecycle::OrderLifecycle>(document.clone()).ok());
                        let lifecycle = match apply_broker_execution_reports(
                            existing_lifecycle, &updated, submission.order.quantity, &durable_reports,
                        ) {
                            Ok(value) => value,
                            Err(error) => {
                                tracing::error!(error=%error,client_order_id=%client_order_id,
                                    "provider durable execution reports failed lifecycle validation");
                                return (StatusCode::CONFLICT,Json(serde_json::json!({
                                    "error":error,"client_order_id":client_order_id,
                                    "reconciliation_required":true
                                })));
                            }
                        };
                        let updated_receipt = match mongodb::bson::to_bson(&updated) {
                            Ok(value) => value,
                            Err(error) => {
                                tracing::error!(error=%error,client_order_id=%client_order_id,
                                    "provider operation status serialization failed");
                                return (StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({
                                    "error":"operation status was retrieved but could not be serialized; reconciliation remains required",
                                    "client_order_id":client_order_id,
                                    "reconciliation_required":true
                                })));
                            }
                        };
                        let mut fields = doc!{
                            "status":broker_receipt_ledger_status(&updated.status),
                            "broker_status":&updated.status,
                            "broker_receipt":updated_receipt,
                            "reconciliation_required":!execution_reports_complete,
                            "execution_reports_complete":execution_reports_complete,
                            "reconciled_at":mongodb::bson::DateTime::now(),
                            "updated_at":mongodb::bson::DateTime::now()
                        };
                        if let Some(lifecycle) = lifecycle.as_ref() {
                            match mongodb::bson::to_bson(lifecycle) {
                                Ok(value) => { fields.insert("execution_lifecycle", value); }
                                Err(error) => return (StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({
                                    "error":format!("execution lifecycle serialization failed: {error}"),
                                    "client_order_id":client_order_id,"reconciliation_required":true
                                }))),
                            }
                        }
                        if let Err(error) = s.orders.update_one(
                            doc!{"client_order_id":&client_order_id,"owner_uid":&owner_uid},
                            doc!{"$set":fields},
                            None
                        ).await {
                            tracing::error!(error=%error,client_order_id=%client_order_id,"provider operation status persistence failed");
                            return (StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({
                                "error":"operation status retrieved but ledger update failed",
                                "client_order_id":client_order_id,"reconciliation_required":true
                            })));
                        }
            if let Some(lifecycle) = lifecycle.as_ref() {
                match register_confirmed_live_position_timing(
                    &s, &owner_uid, &submission, &receipt, &durable_reports,
                    lifecycle, adapter.as_ref(),
                ).await {
                    Ok(Some(association)) => tracing::info!(
                        owner_uid=%owner_uid,
                        broker_id=%receipt.broker_id,
                        account_id=%receipt.account_id,
                        position_id=association.get_str("provider_position_id").unwrap_or_default(),
                        edge_id=association.get_str("opening_edge_id").unwrap_or_default(),
                        "broker-confirmed Live position linked to its exact Adaptive Timing opening edge"
                    ),
                    Ok(None) => {},
                    Err(error) => {
                        tracing::error!(error=%error, owner_uid=%owner_uid,
                            client_order_id=%client_order_id,
                            "provider fill is reconciled but Adaptive Timing position association is not confirmed");
                        return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                            "error":"provider fill is durable, but exact broker position timing association remains unconfirmed",
                            "client_order_id":client_order_id,
                            "reconciliation_required":true
                        })));
                    }
                }
            }
            let latest_report = durable_reports.last();
                        let realized_pnl = durable_reports.iter().filter_map(|report| report.realized_pnl)
                            .reduce(|sum, value| sum + value);
                        let audit_payload = serde_json::json!({
                            "broker_order_id": &updated.broker_order_id,
                            "realized_pnl": realized_pnl.map(|value| value.to_string()),
                            "fill_price": latest_report.map(|report| report.last_fill_price.to_string()),
                            "fill_quantity": latest_report.map(|report| report.cumulative_quantity.to_string()),
                            "fees": durable_reports.iter().filter_map(|report| report.fee_amount).fold(Decimal::ZERO, |sum, fee| sum + fee).to_string(),
                            "fees_currency": latest_report.and_then(|report| report.fee_currency.clone()),
                            "fill_time_ms": latest_report.map(|report| report.event_time_ms),
                            "accepted_at_ms": updated.accepted_at_ms
                        });
                        crate::scanner_worker::record_state_paced_execution(
                            &s, &owner_uid, &submission.decision_id, &submission.broker_id,
                            &submission.order.account_id, "reconciled", None,
                            Some(&client_order_id), now_ms, &audit_payload,
                        ).await;
                        let response_status = if execution_reports_complete { StatusCode::OK } else { StatusCode::ACCEPTED };
                        let mut response = serde_json::to_value(updated).unwrap_or_default();
                        if let Some(object) = response.as_object_mut() {
                            object.insert("execution_reports_complete".into(), serde_json::json!(execution_reports_complete));
                            object.insert("reconciliation_required".into(), serde_json::json!(!execution_reports_complete));
                        }
                        return (response_status,Json(response));
                    }
                    Err(error) => return (StatusCode::BAD_GATEWAY,Json(serde_json::json!({
                        "error":error.to_string(),"client_order_id":client_order_id,"reconciliation_required":true
                    }))),
                }
            }
        }
        return (StatusCode::CONFLICT,Json(serde_json::json!({
            "status":"manual_reconciliation_required",
            "client_order_id":client_order_id,
            "message":"No provider order ID was durably recorded. Qoin will not resend a real-money request. Reconcile the broker account snapshot and provider transaction history before taking any further action."
        })));
    }
    match broker_contract::lookup_order_by_client_order_id(
        adapter.as_ref(), &owner_uid, &submission.order.account_id, &client_order_id
    ).await {
        Ok(Some(receipt)) => {
            let now_ms = chrono::Utc::now().timestamp_millis();
            let from_ms = receipt.accepted_at_ms.saturating_sub(60_000)
                .max(now_ms.saturating_sub(90 * 24 * 60 * 60 * 1000));
            let (execution_reports, mut execution_reports_complete) = match adapter.execution_reports(
                &owner_uid, &submission.order.account_id, &receipt.broker_order_id,
                from_ms, now_ms,
            ).await {
                Ok(reports) => (reports, true),
                // A broker receipt proves acknowledgement, not the absence of
                // partial fills. Keep reconciliation open if fill history is unavailable.
                Err(broker_contract::ContractError::Unsupported(_)) => (Vec::new(), false),
                Err(error) => return (StatusCode::BAD_GATEWAY, Json(serde_json::json!({
                    "error":error.to_string(),"client_order_id":client_order_id,
                    "reconciliation_required":true
                }))),
            };
            if let Err(error) = persist_broker_execution_reports(
                &s.database, &owner_uid, &receipt, &execution_reports,
                submission.order.quantity,
            ).await {
                tracing::error!(error=%error, client_order_id=%client_order_id,
                    "broker execution reports could not be durably persisted");
                return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                    "error":"broker was queried but execution events were not durably recorded; reconciliation remains required",
                    "client_order_id":client_order_id,
                    "reconciliation_required":true
                })));
            }
            let durable_reports = match load_persisted_broker_execution_reports(
                &s.database, &owner_uid, &receipt,
            ).await {
                Ok(reports) => reports,
                Err(error) => return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                    "error":error,"client_order_id":client_order_id,
                    "reconciliation_required":true
                }))),
            };
            execution_reports_complete = execution_reports_complete
                || durable_reports.last().is_some_and(|report| report.cumulative_quantity == submission.order.quantity);
            let existing_lifecycle = record.get_document("execution_lifecycle").ok()
                .and_then(|document| mongodb::bson::from_document::<crate::execution_lifecycle::OrderLifecycle>(document.clone()).ok());
            let lifecycle = match apply_broker_execution_reports(
                existing_lifecycle, &receipt, submission.order.quantity, &durable_reports,
            ) {
                Ok(value) => value,
                Err(error) => {
                    tracing::error!(error=%error,client_order_id=%client_order_id,
                        "durable broker execution reports failed lifecycle validation");
                    return (StatusCode::CONFLICT, Json(serde_json::json!({
                        "error":error,"client_order_id":client_order_id,
                        "reconciliation_required":true
                    })));
                }
            };
            let receipt_document = match mongodb::bson::to_bson(&receipt) {
                Ok(value) => value,
                Err(error) => {
                    tracing::error!(error=%error,client_order_id=%client_order_id,
                        "broker reconciliation receipt serialization failed");
                    return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                        "error":"broker was queried but its receipt could not be serialized; reconciliation remains required",
                        "client_order_id":client_order_id,
                        "reconciliation_required":true
                    })));
                }
            };
            let mut fields = doc!{
                "status":broker_receipt_ledger_status(&receipt.status),
                "broker_status":&receipt.status,
                "broker_receipt":receipt_document,
                "reconciliation_required":!execution_reports_complete,
                "execution_reports_complete":execution_reports_complete,
                "reconciled_at":mongodb::bson::DateTime::now(),
                "updated_at":mongodb::bson::DateTime::now()
            };
            if let Some(lifecycle) = lifecycle.as_ref() {
                match mongodb::bson::to_bson(lifecycle) {
                    Ok(value) => { fields.insert("execution_lifecycle", value); }
                    Err(error) => return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                        "error":format!("execution lifecycle serialization failed: {error}"),
                        "client_order_id":client_order_id,"reconciliation_required":true
                    }))),
                }
            }
            if let Err(error) = s.orders.update_one(
                doc!{"client_order_id":&client_order_id,"owner_uid":&owner_uid},
                doc!{"$set":fields},
                None
            ).await {
                tracing::error!(error=%error, client_order_id=%client_order_id, "could not persist broker reconciliation");
                return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"broker queried but reconciliation persistence failed","client_order_id":client_order_id,"reconciliation_required":true})));
            }
            if let Some(lifecycle) = lifecycle.as_ref() {
                match register_confirmed_live_position_timing(
                    &s, &owner_uid, &submission, &receipt, &durable_reports,
                    lifecycle, adapter.as_ref(),
                ).await {
                    Ok(Some(association)) => tracing::info!(
                        owner_uid=%owner_uid,
                        broker_id=%receipt.broker_id,
                        account_id=%receipt.account_id,
                        position_id=association.get_str("provider_position_id").unwrap_or_default(),
                        edge_id=association.get_str("opening_edge_id").unwrap_or_default(),
                        "broker-confirmed Live position linked to its exact Adaptive Timing opening edge"
                    ),
                    Ok(None) => {},
                    Err(error) => {
                        tracing::error!(error=%error, owner_uid=%owner_uid,
                            client_order_id=%client_order_id,
                            "provider fill is reconciled but Adaptive Timing position association is not confirmed");
                        return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                            "error":"provider fill is durable, but exact broker position timing association remains unconfirmed",
                            "client_order_id":client_order_id,
                            "reconciliation_required":true
                        })));
                    }
                }
            }
            let latest_report = durable_reports.last();
            let realized_pnl = durable_reports.iter().filter_map(|report| report.realized_pnl)
                .reduce(|sum, value| sum + value);
            let audit_payload = serde_json::json!({
                "broker_order_id": &receipt.broker_order_id,
                "realized_pnl": realized_pnl.map(|value| value.to_string()),
                "fill_price": latest_report.map(|report| report.last_fill_price.to_string()),
                "fill_quantity": latest_report.map(|report| report.cumulative_quantity.to_string()),
                "fees": durable_reports.iter().filter_map(|report| report.fee_amount).fold(Decimal::ZERO, |sum, fee| sum + fee).to_string(),
                "fees_currency": latest_report.and_then(|report| report.fee_currency.clone()),
                "fill_time_ms": latest_report.map(|report| report.event_time_ms),
                "accepted_at_ms": receipt.accepted_at_ms
            });
            crate::scanner_worker::record_state_paced_execution(
                &s, &owner_uid, &submission.decision_id, &submission.broker_id,
                &submission.order.account_id, "reconciled", None,
                Some(&client_order_id), now_ms, &audit_payload,
            ).await;
            let response_status = if execution_reports_complete { StatusCode::OK } else { StatusCode::ACCEPTED };
            let mut response = serde_json::to_value(&receipt).unwrap_or_default();
            if let Some(object) = response.as_object_mut() {
                object.insert("execution_reports_complete".into(), serde_json::json!(execution_reports_complete));
                object.insert("reconciliation_required".into(), serde_json::json!(!execution_reports_complete));
            }
            (response_status, Json(response))
        }
        Ok(None) => (StatusCode::CONFLICT, Json(serde_json::json!({
            "status":"not_found_authoritative","client_order_id":client_order_id,
            "message":"The adapter confirmed a complete client-order-ID search; do not automatically resubmit."
        }))),
        Err(error) => (StatusCode::BAD_GATEWAY, Json(serde_json::json!({
            "error":error.to_string(),"client_order_id":client_order_id,"reconciliation_required":true
        })))
    }
}

/// Legacy single-frame signal endpoint. It is research-only and is never
/// consumed by the live state-paced ingestion or order-dispatch pipeline.
pub(crate) async fn evaluate_signal(State(s): State<AppState>, Json(request): Json<SignalRequest>) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let mut result = decide_signal(
        request.observation,
        &s.signal_config,
        request.has_open_position,
    ).map_err(|error| (StatusCode::BAD_REQUEST, error.to_string()))?;
    result.strategy_version = s.signal_strategy_version.clone();
    let mut payload = serde_json::to_value(result)
        .map_err(|error| (StatusCode::INTERNAL_SERVER_ERROR, error.to_string()))?;
    if let Some(object) = payload.as_object_mut() {
        object.insert("mode".into(), serde_json::json!("research_only"));
        object.insert("research_only".into(), serde_json::json!(true));
        object.insert("live_decision_authority".into(), serde_json::json!(false));
        object.insert("execution_authorized".into(), serde_json::json!(false));
        object.insert("orders_authorized".into(), serde_json::json!(false));
    }
    Ok(Json(payload))
}

pub(crate) async fn health(State(s): State<AppState>) -> impl IntoResponse {
    let database_ok=s.database.run_command(doc!{"ping":1},None).await.is_ok();
    let recovery_ok=s.recovery_skipped_events == 0;
    let market_ingestion_ready = market_ingestion_token_configured();
    let order_entry_enabled=s.trading_controls.find_one(doc!{"_id":"execution"},None).await
        .ok().flatten().and_then(|control|control.get_bool("enabled").ok()).unwrap_or(false);
    let configured_adapters=s.broker_registry.configured_brokers().unwrap_or_default();
    let configured_adapter_count=configured_adapters.len();
    let sole_configured_adapter=if configured_adapter_count==1 {
        configured_adapters.first().cloned()
    } else { None };
    let live_release_approved = live_execution_release_approved();
    let live_order_status=if !live_release_approved {
        "disabled_by_release_gate"
    } else if configured_adapters.is_empty() {
        "disabled_no_execution_adapter"
    } else if !order_entry_enabled {
        "disabled_by_kill_switch"
    } else {
        "blocked_pending_account_preflight"
    };
    let healthy=database_ok && recovery_ok;
    let strategy_version=s.signal_strategy_version.clone();
    let git_commit=env::var("RENDER_GIT_COMMIT").unwrap_or_else(|_|"unknown".into());
    let git_branch=env::var("RENDER_GIT_BRANCH").unwrap_or_else(|_|"unknown".into());
    (if healthy {StatusCode::OK}else{StatusCode::SERVICE_UNAVAILABLE},
     Json(serde_json::json!({"service":"qoin-axum-flow-engine","status":if healthy{"ok"}else{"degraded"},
       "git_commit":git_commit,"git_branch":git_branch,
       "state_paced_model_version":crate::state_paced::DEFAULT_MODEL_VERSION,
       "state_paced_authoritative":false,"decision_authority":"shared_market_diagnostic",
       "live_execution_approved":live_release_approved,
       "mongodb":database_ok,
       "market_event_ingestion":{"ready":market_ingestion_ready,
         "required_secret":"QOIN_LEDGER_MAINTENANCE_TOKEN","minimum_length":32},
       "market_recovery":{"status":if recovery_ok{"ok"}else{"degraded"},
         "replayed_events":s.recovery_replayed_events,"skipped_events":s.recovery_skipped_events},
       "strategy_version":strategy_version,
       "market_streams":{"binance_usdm_enabled":market_ingestion_ready && stream_enabled("QOIN_BINANCE_STREAM_ENABLED", true),
          "coinbase_advanced_trade_enabled":market_ingestion_ready && stream_enabled("QOIN_COINBASE_STREAM_ENABLED", true),
          "kraken_spot_enabled":market_ingestion_ready && stream_enabled("QOIN_KRAKEN_STREAM_ENABLED", true),
          "finnhub_key_configured":env::var("FINNHUB_API_KEY").map(|v|!v.trim().is_empty()).unwrap_or(false)},
       "execution_adapter_registry":{"configured":configured_adapters,"count":configured_adapter_count,
          "sole_adapter":sole_configured_adapter},
       "live_order_submission":live_order_status,
       "new_order_entry_enabled":order_entry_enabled,
       "research_signal_api":"enabled_research_only", "research_signal_live_decision_authority":false, "research_signal_orders_authorized":false, "research_signal_strategy_version":s.signal_strategy_version})))
}

/// Append the immutable V2 observation and temporal-relation records associated
/// with an event. The bounded neighbour query is supported by the raw-event
/// symbol/time index; deterministic record IDs make this safe to retry.
fn require_single_edge_outcome_match(matched_count: u64) -> Result<(), &'static str> {
    if matched_count == 1 {
        Ok(())
    } else {
        Err("completed edge outcome must update exactly one persisted edge observation")
    }
}

#[allow(dead_code)] // Step 6 causal edge-label persistence hook; wire only after label availability timestamps are enforced.
pub(crate) async fn persist_set_ledger_records(
    events: &Collection<Document>,
    ledger: &Collection<Document>,
    event: &MarketEvent,
) -> Result<usize,String> {
    if !crate::legacy_write_guards::explicitly_enabled("QOIN_SET_RELATION_LEDGER_WRITES_ENABLED") {
        return Err("set_relation_ledger writes are disabled by default".to_owned());
    }
    // Always derive from the canonical event already stored in the immutable
    // source log. A duplicate delivery with a reused ID but altered payload must
    // never create memberships or relation edges from caller-supplied data.
    let canonical_document=events.find_one(doc!{
        "venue":&event.venue,"symbol":&event.symbol,"event_id":&event.event_id
    },None).await.map_err(|error|error.to_string())?
        .ok_or_else(||"canonical source event is missing after ingestion".to_string())?;
    let mut canonical_document=canonical_document;
    canonical_document.remove("_id");
    let canonical_event=mongodb::bson::from_document::<MarketEvent>(canonical_document)
        .map_err(|error|error.to_string())?;
    validate_event(&canonical_event)?;
    let event=&canonical_event;
    let from_ts = event.ts_ms.saturating_sub(60_000);
    let to_ts = event.ts_ms.saturating_add(60_000);
    // Fetch bounded nearest candidates independently on each side of the
    // event-time pivot. A single ascending scan would bias truncation toward
    // older events and could omit nearer future observations.
    let before_options=FindOptions::builder()
        .sort(doc!{"ts_ms":-1,"event_id":-1,"venue":-1})
        .limit(5001)
        .build();
    let after_options=FindOptions::builder()
        .sort(doc!{"ts_ms":1,"event_id":1,"venue":1})
        .limit(5001)
        .build();
    let mut neighbours=Vec::new();
    for (filter,options) in [
        (doc!{"symbol":&event.symbol,"ts_ms":{"$gte":from_ts,"$lte":event.ts_ms}},before_options),
        (doc!{"symbol":&event.symbol,"ts_ms":{"$gt":event.ts_ms,"$lte":to_ts}},after_options),
    ] {
        let mut cursor=events.find(filter,Some(options)).await.map_err(|error|error.to_string())?;
        while let Some(mut document)=cursor.try_next().await.map_err(|error|error.to_string())? {
            document.remove("_id");
            if let Ok(candidate)=mongodb::bson::from_document::<MarketEvent>(document) {
                if validate_event(&candidate).is_ok() { neighbours.push(candidate); }
            }
        }
    }
    let relation_scan_truncated=neighbours.len()>5000;
    neighbours.sort_by(|left,right|left.ts_ms.abs_diff(event.ts_ms).cmp(&right.ts_ms.abs_diff(event.ts_ms))
        .then_with(||left.ts_ms.cmp(&right.ts_ms))
        .then_with(||left.event_id.cmp(&right.event_id))
        .then_with(||left.venue.cmp(&right.venue)));
    neighbours.truncate(5000);
    let records=set_ledger::durable_records(event,&neighbours,mongodb::bson::DateTime::now())?;
    let mut inserted=0usize;
    for mut record in records {
        record.insert("relation_scan_truncated",relation_scan_truncated);
        record.insert("relation_scan_candidate_count_lower_bound",if relation_scan_truncated {5001_i64} else {neighbours.len() as i64});
        match ledger.insert_one(record,None).await {
            Ok(_)=>inserted+=1,
            Err(error) if error.to_string().contains("E11000")=>{},
            Err(error)=>return Err(error.to_string()),
        }
    }
    Ok(inserted)
}



const STATE_PACED_CHECKPOINT_INTERVAL_MS: i64 = 30_000;

fn state_paced_checkpoint_due(last_checkpoint_at_ms: i64, now_ms: i64) -> bool {
    last_checkpoint_at_ms <= 0
        || now_ms.saturating_sub(last_checkpoint_at_ms) >= STATE_PACED_CHECKPOINT_INTERVAL_MS
}

async fn persist_state_paced_checkpoint(
    state: &AppState,
    session: &mut crate::state_paced::V1SessionState,
) -> Result<(), String> {
    let now_ms = chrono::Utc::now().timestamp_millis();
    let previous_checkpoint_at_ms = session.last_checkpoint_at_ms;
    session.last_checkpoint_at_ms = now_ms;
    let checkpoint = crate::state_paced::SessionCheckpoint {
        session_id: session.session_id.clone(),
        state: session.clone(),
        updated_at_ms: now_ms,
        checkpoint_revision: 0,
    };
    if let Err(error) =
        crate::state_paced::save_session_checkpoint(&state.session_checkpoints, &checkpoint).await
    {
        session.last_checkpoint_at_ms = previous_checkpoint_at_ms;
        return Err(error);
    }
    Ok(())
}

fn market_event_mark_price(event: &MarketEvent) -> Option<f64> {
    event
        .price
        .filter(|price| price.is_finite() && *price > 0.0)
        .or_else(|| {
            let bid = event.bid.filter(|price| price.is_finite() && *price > 0.0)?;
            let ask = event.ask.filter(|price| price.is_finite() && *price > 0.0)?;
            let mid = (bid + ask) / 2.0;
            (mid.is_finite() && mid > 0.0).then_some(mid)
        })
}

async fn evaluate_open_position_hard_risk_tick(
    state: &AppState,
    session: &crate::state_paced::V1SessionState,
    event: &MarketEvent,
    daily_realized_loss_bps: Option<f64>,
) -> Result<Option<(crate::state_paced::PositionRecord<7>, crate::state_paced::DecisionRecord<7>)>, String> {
    let Some(risk) = state.state_paced_config.position_risk.as_ref() else {
        return Ok(None);
    };
    let Some(mut position) =
        crate::state_paced::load_open_position(&state.positions, &session.session_id).await?
    else {
        return Ok(None);
    };
    // Use the current event price, then the restored in-memory rolling
    // state. Never write a mark to MongoDB for every tick just to maintain
    // stop/time risk checks; the compact session checkpoint already carries it.
    let mark_price = market_event_mark_price(event)
        .or(session.rolling_state.last_price)
        .unwrap_or(position.last_mark_price);
    let hard_exit = match crate::state_paced::hard_risk_exit_reason(
        &position,
        mark_price,
        event.ts_ms,
        daily_realized_loss_bps,
        risk,
    ) {
        Ok(value) => value,
        Err("daily realized loss input is unavailable; position lifecycle must fail closed") => {
            // Stop-loss and max-hold were checked first. Without the B-002
            // daily-loss source, do not proceed to a model exit or open entries.
            return Ok(None);
        }
        Err(error) => return Err(error.to_owned()),
    };
    let Some(reason) = hard_exit else {
        return Ok(None);
    };

    position.status = crate::state_paced::PositionStatus::Closed;
    position.last_mark_price = mark_price;
    position.exit_price = Some(mark_price);
    position.exit_snapshot = Some(session.ring.windows.iter().cloned().collect());
    position.exit_reason = Some(reason);
    position.realized_pnl = None; // decision-only mark, not a broker fill or realized cash PnL
    position.closed_at_ms = Some(event.ts_ms);

    let decision_id = crate::state_paced::deterministic_position_exit_decision_id(
        &position.position_id,
        reason,
    );
    let decision = crate::state_paced::DecisionRecord {
        decision_id,
        session_id: session.session_id.clone(),
        venue: session.venue.clone(),
        symbol: session.symbol.clone(),
        window_start_ms: session.in_progress.window_start_ms,
        window_end_ms: event.ts_ms,
        model_version: crate::state_paced::DEFAULT_MODEL_VERSION.to_owned(),
        strategy_key: "qoin-vector-baseline".to_owned(),
        windows_used: session.ring.windows.iter().cloned().collect(),
        combined_state: session
            .ring
            .combined_mean(state.state_paced_config.decay_half_life_windows)
            .unwrap_or_default(),
        decision: "CLOSE_HARD_RISK".to_owned(),
        size: position.size,
        trigger_angle: None,
        entry_trace: None,
        vector_trace: None,
        evidence_readiness: crate::adaptive_mechanics::EvidenceReadiness::default(),
        risk_results: serde_json::json!({
            "status":"hard_risk_exit",
            "exit_reason":reason,
            "hard_risk_precedence":true,
            "daily_realized_loss_bps_available":false,
            "execution_mode":"decision_only",
            "broker_order_submitted":false
        }),
        order_id: None,
        position_id: Some(position.position_id.clone()),
        created_at_ms: event.ts_ms,
    };
    Ok(Some((position, decision)))
}

async fn evaluate_open_position_model_exit(
    state: &AppState,
    session: &crate::state_paced::V1SessionState,
    event: &MarketEvent,
    daily_realized_loss_bps: Option<f64>,
    learned_signal: &Signal,
) -> Result<Option<(crate::state_paced::PositionRecord<7>, crate::state_paced::DecisionRecord<7>)>, String> {
    let Some(risk) = state.state_paced_config.position_risk.as_ref() else {
        return Ok(None);
    };
    let Some(mut position) =
        crate::state_paced::load_open_position(&state.positions, &session.session_id).await?
    else {
        return Ok(None);
    };
    let mark_price = market_event_mark_price(event)
        .or(session.rolling_state.last_price)
        .unwrap_or(position.last_mark_price);
    let learned_state = session
        .ring
        .combined_mean(state.state_paced_config.decay_half_life_windows)
        .unwrap_or_default();
    let Some(reason) = crate::state_paced::evaluate_position_exit(
        &position,
        mark_price,
        event.ts_ms,
        daily_realized_loss_bps,
        learned_signal,
        &learned_state,
        risk,
    )
    .map_err(str::to_owned)?
    else {
        // Keep ordinary per-tick marks in the event/session memory path.
        // MongoDB is updated only when the position opens or closes; writing
        // last_mark_price for every market tick creates needless durable I/O.
        return Ok(None);
    };

    position.status = crate::state_paced::PositionStatus::Closed;
    position.last_mark_price = mark_price;
    position.exit_price = Some(mark_price);
    position.exit_snapshot = Some(session.ring.windows.iter().cloned().collect());
    position.exit_reason = Some(reason);
    position.realized_pnl = None;
    position.closed_at_ms = Some(event.ts_ms);
    let decision = crate::state_paced::DecisionRecord {
        decision_id: crate::state_paced::deterministic_position_exit_decision_id(
            &position.position_id,
            reason,
        ),
        session_id: session.session_id.clone(),
        venue: session.venue.clone(),
        symbol: session.symbol.clone(),
        window_start_ms: session.in_progress.window_start_ms,
        window_end_ms: event.ts_ms,
        model_version: crate::state_paced::DEFAULT_MODEL_VERSION.to_owned(),
        strategy_key: "qoin-vector-baseline".to_owned(),
        windows_used: session.ring.windows.iter().cloned().collect(),
        combined_state: learned_state,
        decision: match reason {
            crate::state_paced::ExitReason::HardRisk => "CLOSE_HARD_RISK",
            crate::state_paced::ExitReason::OppositeTrigger => "CLOSE_OPPOSITE_TRIGGER",
            crate::state_paced::ExitReason::Decay => "CLOSE_DECAY",
        }
        .to_owned(),
        size: position.size,
        trigger_angle: None,
        entry_trace: None,
        evidence_readiness: crate::adaptive_mechanics::EvidenceReadiness::default(),
        vector_trace: serde_json::to_value(learned_signal).ok().and_then(|mut value| {
            crate::state_paced::normalize_bson_json_numbers(&mut value).ok()?;
            Some(value)
        }),
        risk_results: serde_json::json!({
            "status":"position_exit",
            "exit_reason":reason,
            "hard_risk_precedence":true,
            "daily_realized_loss_bps_available":true,
            "model_exit_source":"S_learned",
            "execution_mode":"decision_only",
            "broker_order_submitted":false
        }),
        order_id: None,
        position_id: Some(position.position_id.clone()),
        created_at_ms: event.ts_ms,
    };
    Ok(Some((position, decision)))
}

fn adaptive_window_from_hierarchy(
    schema: &crate::adaptive_mechanics::AdaptiveVariableSchema,
    hierarchy: &crate::adaptive_vector_hierarchy::HierarchicalVectorSnapshot,
    spread_bps: Option<f64>,
    spread_age_ms: Option<i64>,
) -> Result<crate::adaptive_mechanics::AdaptiveWindowSnapshot, String> {
    if hierarchy.event_time_ms <= 0
        || hierarchy.instrument_id != schema.instrument_id
        || hierarchy.venue_id != schema.venue_id
        || !hierarchy.mainstreams.iter().map(|item| item.key.as_str())
            .eq(schema.variables.iter().map(|item| item.key.as_str()))
    {
        return Err("account hierarchy does not match the exact Mechanics window schema".into());
    }
    let variables = hierarchy.mainstreams.iter().map(|mainstream| {
        let value = mainstream.directional_value.map(|direction| direction.clamp(-1.0, 1.0));
        let event_time_ms = mainstream.event_time_ms.unwrap_or(hierarchy.event_time_ms);
        let available_at_ms = mainstream.available_at_ms.unwrap_or(hierarchy.event_time_ms);
        crate::adaptive_mechanics::AdaptiveVariableObservation {
            key: mainstream.key.clone(),
            value,
            quality: if value.is_some() { mainstream.coverage.clamp(0.0, 1.0) } else { 0.0 },
            source: mainstream.direct_source.clone()
                .unwrap_or_else(|| format!("adaptive_hierarchy:{}", mainstream.key)),
            event_time_ms,
            available_at_ms,
        }
    }).collect::<Vec<_>>();
    if variables.iter().any(|observation|
        observation.event_time_ms <= 0 || observation.event_time_ms > hierarchy.event_time_ms
            || observation.available_at_ms < observation.event_time_ms
            || observation.available_at_ms > hierarchy.event_time_ms
            || !observation.quality.is_finite() || !(0.0..=1.0).contains(&observation.quality)
            || observation.value.is_some_and(|value| !value.is_finite() || !(-1.0..=1.0).contains(&value))
    ) {
        return Err("account hierarchy produced a non-causal Mechanics window observation".into());
    }
    if spread_bps.is_some_and(|spread| !spread.is_finite() || spread < 0.0)
        || spread_age_ms.is_some_and(|age| age < 0)
    {
        return Err("immutable provider spread observation is invalid".into());
    }
    Ok(crate::adaptive_mechanics::AdaptiveWindowSnapshot {
        instrument_id: schema.instrument_id.clone(),
        venue_id: schema.venue_id.clone(),
        window_start_ms: hierarchy.event_time_ms
            .saturating_sub(crate::adaptive_mechanics::ADAPTIVE_WINDOW_DURATION_MS),
        event_time_cutoff_ms: hierarchy.event_time_ms,
        variables,
        spread_bps,
        spread_age_ms,
    })
}

fn adaptive_tick_from_hierarchy(
    schema: &crate::adaptive_mechanics::AdaptiveVariableSchema,
    hierarchy: &crate::adaptive_vector_hierarchy::HierarchicalVectorSnapshot,
    spread_bps: Option<f64>,
    spread_age_ms: Option<i64>,
) -> Result<crate::adaptive_mechanics::AdaptiveTickSnapshot, String> {
    if hierarchy.event_time_ms <= crate::adaptive_mechanics::ADAPTIVE_WINDOW_DURATION_MS
        || hierarchy.instrument_id != schema.instrument_id
        || hierarchy.venue_id != schema.venue_id
        || !hierarchy.mainstreams.iter().map(|item| item.key.as_str())
            .eq(schema.variables.iter().map(|item| item.key.as_str()))
    {
        return Err("account hierarchy does not match the exact Mechanics tick schema".into());
    }
    let variables = hierarchy.mainstreams.iter().map(|mainstream| {
        let value = mainstream.directional_value.map(|direction| direction.clamp(-1.0, 1.0));
        let event_time_ms = mainstream.event_time_ms.unwrap_or(hierarchy.event_time_ms);
        let available_at_ms = mainstream.available_at_ms.unwrap_or(hierarchy.event_time_ms);
        crate::adaptive_mechanics::AdaptiveVariableObservation {
            key: mainstream.key.clone(),
            value,
            quality: if value.is_some() { mainstream.coverage.clamp(0.0, 1.0) } else { 0.0 },
            source: mainstream.direct_source.clone()
                .unwrap_or_else(|| format!("adaptive_hierarchy:{}", mainstream.key)),
            event_time_ms,
            available_at_ms,
        }
    }).collect::<Vec<_>>();
    if variables.iter().any(|observation|
        observation.event_time_ms <= 0 || observation.event_time_ms > hierarchy.event_time_ms
            || observation.available_at_ms < observation.event_time_ms
            || observation.available_at_ms > hierarchy.event_time_ms
            || !observation.quality.is_finite() || !(0.0..=1.0).contains(&observation.quality)
            || observation.value.is_some_and(|value| !value.is_finite() || !(-1.0..=1.0).contains(&value))
    ) {
        return Err("account hierarchy produced a non-causal Mechanics tick".into());
    }
    if spread_bps.is_some_and(|spread| !spread.is_finite() || spread < 0.0)
        || spread_age_ms.is_some_and(|age| age < 0)
    {
        return Err("immutable provider spread observation is invalid".into());
    }
    Ok(crate::adaptive_mechanics::AdaptiveTickSnapshot {
        instrument_id: schema.instrument_id.clone(),
        venue_id: schema.venue_id.clone(),
        event_time_ms: hierarchy.event_time_ms,
        variables,
        spread_bps,
        spread_age_ms,
    })
}

async fn persist_worker_adaptive_mechanics_decision(
    state: &AppState,
    worker_key: &crate::instrument_workers::InstrumentWorkerKey,
    schema: &crate::adaptive_mechanics::AdaptiveVariableSchema,
    hierarchy_schema: &crate::adaptive_vector_hierarchy::HierarchicalVectorSchema,
    hierarchy_snapshot: &crate::adaptive_vector_hierarchy::HierarchicalVectorSnapshot,
    snapshot: &crate::adaptive_mechanics::AdaptiveWindowSnapshot,
    reference_price: Option<f64>,
) -> Result<crate::adaptive_mechanics::AdaptiveMechanicsDecision, String> {
    use crate::adaptive_mechanics::{evaluate_adaptive_snapshot, AdaptiveMechanicsConfig, AdaptiveRelationshipState};
    use crate::instrument_workers::{adaptive_mechanics_workflow_id, AdaptiveMechanicsWorkerCheckpoint};

    worker_key.validate().map_err(str::to_owned)?;
    if !state.instrument_workers.owns_worker_lease(worker_key).await {
        return Err("account Adaptive Mechanics worker lease is not owned".into());
    }
    if hierarchy_snapshot.event_time_ms != snapshot.event_time_cutoff_ms {
        return Err("worker hierarchy snapshot is not aligned to completed bar".into());
    }
    let worker = state.instrument_workers.snapshot(worker_key).await
        .map_err(|error| format!("worker snapshot unavailable: {error}"))?;
    let previous_edge_lifecycle = worker.state.adaptive_mechanics.as_ref()
        .filter(|checkpoint| checkpoint.schema.schema_fingerprint == schema.schema_fingerprint)
        .and_then(|checkpoint| checkpoint.edge_lifecycle.clone());
    let mut relationship_state = match worker.state.adaptive_mechanics.clone() {
        Some(checkpoint) => {
            checkpoint.validate_for_worker(worker_key)?;
            if checkpoint.schema.schema_fingerprint == schema.schema_fingerprint {
                if checkpoint.relationship_state.last_window_end_ms == Some(snapshot.event_time_cutoff_ms)
                    && checkpoint.last_decision_at_ms == Some(snapshot.event_time_cutoff_ms)
                {
                    return checkpoint.last_decision
                        .ok_or_else(|| "worker completed-bar decision checkpoint is missing".to_owned());
                }
                if checkpoint.last_decision_at_ms.is_some_and(|last| last > snapshot.event_time_cutoff_ms) {
                    return Err("worker Adaptive Mechanics event is out of order".into());
                }
                checkpoint.relationship_state.normalized_for_schema(schema)?
            } else {
                checkpoint.relationship_state.migrate_to_schema(&checkpoint.schema, schema)?
            }
        }
        None => AdaptiveRelationshipState::new(schema).map_err(|error| error.to_string())?,
    };
    relationship_state.register_provider_feeders(schema, hierarchy_schema)?;
    relationship_state.sync_provider_feeder_snapshot_weights(schema, hierarchy_schema, hierarchy_snapshot)?;
    relationship_state.observe_provider_feeder_snapshot(schema, hierarchy_schema, hierarchy_snapshot)?;
    let effective_snapshot = adaptive_window_with_hierarchy(schema, snapshot, hierarchy_snapshot)
        .map_err(|error| format!("worker Adaptive Mechanics hierarchy window invalid: {error}"))?;
    if let Some(price) = reference_price.filter(|price| price.is_finite() && *price > 0.0) {
        relationship_state.mature_directional_outcomes(
            schema, snapshot.event_time_cutoff_ms, price,
        ).map_err(|error| format!("account directional outcome maturity failed: {error}"))?;
    }
    let decision = evaluate_adaptive_snapshot(
        schema, &relationship_state, &effective_snapshot, &AdaptiveMechanicsConfig::default(),
    ).map_err(|error| format!("worker Adaptive Mechanics evaluation failed: {error}"))?;
    let edge_lifecycle = crate::edge_lifecycle::advance_edge_with_calibration(
        previous_edge_lifecycle.clone(),
        &effective_snapshot,
        &decision,
        AdaptiveMechanicsConfig::default().minimum_coverage,
        &relationship_state.temporal_calibration,
    ).map_err(|error| format!("account Adaptive Mechanics edge lifecycle failed: {error}"))?;

    if let Some(previous) = previous_edge_lifecycle.as_ref().filter(|previous|
        edge_lifecycle.superseded_transition.is_some()
            || (matches!(edge_lifecycle.lifecycle_status.as_str(), "EXPIRED" | "INVALIDATED")
                && !matches!(previous.lifecycle_status.as_str(), "EXPIRED" | "INVALIDATED"))
    ) {
        let outcome = match (previous.decision_eligible_at_ms, previous.first_deterioration_at_ms) {
            (Some(eligible), Some(deteriorated)) if eligible <= deteriorated => "timely",
            (Some(_), None) => "timely",
            (Some(_), Some(_)) | (None, Some(_)) => "late",
            (None, None) => "unpromoted",
        };
        let scale_outcomes = previous.scales.iter().map(|scale| (
            scale.name.clone(),
            outcome == "timely" && scale.maturity >= 0.5 && scale.confidence >= 0.35,
        )).collect::<Vec<_>>();
        relationship_state.record_completed_edge(
            previous.first_detectable_at_ms,
            previous.first_mature_at_ms,
            previous.peak_strength_at_ms,
            snapshot.event_time_cutoff_ms,
            previous.maximum_strength,
            if edge_lifecycle.superseded_transition.is_some() { 1.0 } else { edge_lifecycle.decay_progression },
            previous.decision_eligible_at_ms,
            previous.first_deterioration_at_ms,
            &scale_outcomes,
        ).map_err(|error| format!("account temporal edge outcome calibration failed: {error}"))?;
    }

    if decision.evidence_readiness.ready
        && matches!(decision.action.as_str(), "buy" | "sell")
        && effective_snapshot.spread_bps.is_some_and(|spread| spread.is_finite() && spread >= 0.0)
        && effective_snapshot.spread_age_ms.is_some_and(|age| (0..=30_000).contains(&age))
    {
        if let Some(price) = reference_price.filter(|price| price.is_finite() && *price > 0.0) {
            let horizon_ms = crate::adaptive_mechanics::ADAPTIVE_WINDOW_DURATION_MS
                .saturating_mul(decision.temporal.decision_horizon_windows.clamp(1, 288) as i64);
            relationship_state.record_directional_decision(
                schema, &effective_snapshot, &decision, &edge_lifecycle.edge_id, price, horizon_ms,
            ).map_err(|error| format!("account directional decision staging failed: {error}"))?;
        }
    }
    relationship_state.observe_window(schema, &effective_snapshot)
        .map_err(|error| format!("worker Adaptive Mechanics window update failed: {error}"))?;
    let edge_execution_eligible = edge_lifecycle.execution_eligible(snapshot.event_time_cutoff_ms);
    let current_edge_sample_staged = relationship_state.pending_directional_outcomes.iter().any(|sample|
        sample.decision_ts_ms == snapshot.event_time_cutoff_ms
            && sample.edge_id.as_deref() == Some(edge_lifecycle.edge_id.as_str())
            && sample.decision_action == decision.action
    );
    if decision.evidence_readiness.ready && edge_execution_eligible && current_edge_sample_staged
        && ((edge_lifecycle.direction == "buy" && decision.action == "buy")
            || (edge_lifecycle.direction == "sell" && decision.action == "sell"))
    {
        let hierarchy_collection = state.database.collection::<Document>("adaptive_vector_hierarchy_checkpoints");
        let workflow = adaptive_mechanics_workflow_id(worker_key);
        match crate::provider_feeder_adapter::queue_edge_outcome_for_observed_workflows(
            &hierarchy_collection, &worker_key.instrument, &worker_key.broker,
            &workflow, snapshot.event_time_cutoff_ms, &edge_lifecycle.edge_id,
        ).await {
            Ok(1) => {}
            Ok(count) => return Err(format!(
                "account hierarchy edge outcome was not queued exactly once (count={count})"
            )),
            Err(error) => return Err(format!("account hierarchy edge outcome queue failed: {error}")),
        }
    }
    let checkpoint = AdaptiveMechanicsWorkerCheckpoint {
        owner_uid: worker_key.owner.clone(),
        broker_id: worker_key.broker.clone(),
        account_id: worker_key.account.clone(),
        worker_instrument_id: worker_key.instrument.clone(),
        schema: schema.clone(),
        relationship_state,
        last_decision: Some(decision.clone()),
        last_decision_at_ms: Some(snapshot.event_time_cutoff_ms),
        edge_lifecycle: Some(edge_lifecycle.clone()),
        hierarchy_workflow_id: adaptive_mechanics_workflow_id(worker_key),
    };
    state.instrument_workers.set_adaptive_mechanics_checkpoint(worker_key, checkpoint).await?;

    // Publish an immutable, exact-account decision record. The shared
    // instrument diagnostic is never a substitute for this owner/broker/
    // account/instrument-scoped decision and cannot mutate this record.
    let decision_record_id = format!(
        "{}:{}|{}:{}|{}:{}|{}:{}|{}",
        worker_key.owner.len(), worker_key.owner,
        worker_key.broker.len(), worker_key.broker,
        worker_key.account.len(), worker_key.account,
        worker_key.instrument.len(), worker_key.instrument,
        snapshot.event_time_cutoff_ms,
    ) + "|window";
    let account_decisions = state.database.collection::<Document>("account_live_mechanics_decisions");
    let decision_document = doc! {
        "_id": &decision_record_id,
        "owner_uid": &worker_key.owner,
        "broker_id": &worker_key.broker,
        "account_id": &worker_key.account,
        "instrument_id": &worker_key.instrument,
        "venue_id": &schema.venue_id,
        "event_time_ms": snapshot.event_time_cutoff_ms,
        "schema_fingerprint": &schema.schema_fingerprint,
        "hierarchy_workflow_id": adaptive_mechanics_workflow_id(worker_key),
        "decision_source": "completed_window",
        "edge_lifecycle": mongodb::bson::to_bson(&edge_lifecycle)
            .map_err(|error| format!("account edge lifecycle serialization failed: {error}"))?,
        "edge_execution_eligible": edge_execution_eligible,
        "decision": mongodb::bson::to_bson(&decision)
            .map_err(|error| format!("account Mechanics decision serialization failed: {error}"))?,
        "execution_authorized": false,
        "orders_authorized": false,
        "source": "account_scoped_adaptive_mechanics_worker",
    };
    account_decisions.update_one(
        doc! { "_id": &decision_record_id },
        doc! { "$setOnInsert": decision_document },
        Some(UpdateOptions::builder().upsert(true).build()),
    ).await.map_err(|error| format!(
        "account-scoped Mechanics decision persistence failed: {error}"
    ))?;
    Ok(decision)
}

fn adaptive_tick_with_hierarchy(
    schema: &crate::adaptive_mechanics::AdaptiveVariableSchema,
    tick: &crate::adaptive_mechanics::AdaptiveTickSnapshot,
    hierarchy: &crate::adaptive_vector_hierarchy::HierarchicalVectorSnapshot,
) -> Result<crate::adaptive_mechanics::AdaptiveTickSnapshot, String> {
    if hierarchy.event_time_ms != tick.event_time_ms
        || hierarchy.instrument_id != schema.instrument_id
        || hierarchy.venue_id != schema.venue_id
        || tick.instrument_id != schema.instrument_id
        || tick.venue_id != schema.venue_id
        || !hierarchy.mainstreams.iter().map(|item| item.key.as_str())
            .eq(schema.variables.iter().map(|item| item.key.as_str())) {
        return Err("workflow hierarchy does not match the exact Mechanics tick identity".into());
    }
    let mut effective = tick.clone();
    effective.variables = hierarchy.mainstreams.iter().map(|mainstream| {
        let value = mainstream.directional_value.map(|direction| direction.clamp(-1.0, 1.0));
        let event_time_ms = mainstream.event_time_ms.unwrap_or(hierarchy.event_time_ms);
        let available_at_ms = mainstream.available_at_ms.unwrap_or(hierarchy.event_time_ms);
        crate::adaptive_mechanics::AdaptiveVariableObservation {
            key: mainstream.key.clone(),
            value,
            quality: if value.is_some() { mainstream.coverage.clamp(0.0, 1.0) } else { 0.0 },
            source: mainstream.direct_source.clone()
                .unwrap_or_else(|| format!("adaptive_hierarchy:{}", mainstream.key)),
            event_time_ms,
            available_at_ms,
        }
    }).collect();
    if effective.variables.iter().any(|observation|
        observation.event_time_ms <= 0 || observation.event_time_ms > tick.event_time_ms
            || observation.available_at_ms < observation.event_time_ms
            || observation.available_at_ms > tick.event_time_ms
            || !observation.quality.is_finite() || !(0.0..=1.0).contains(&observation.quality)) {
        return Err("workflow hierarchy produced a non-causal Mechanics observation".into());
    }
    Ok(effective)
}

fn adaptive_window_with_hierarchy(
    schema: &crate::adaptive_mechanics::AdaptiveVariableSchema,
    snapshot: &crate::adaptive_mechanics::AdaptiveWindowSnapshot,
    hierarchy: &crate::adaptive_vector_hierarchy::HierarchicalVectorSnapshot,
) -> Result<crate::adaptive_mechanics::AdaptiveWindowSnapshot, String> {
    if hierarchy.event_time_ms != snapshot.event_time_cutoff_ms
        || hierarchy.instrument_id != schema.instrument_id
        || hierarchy.venue_id != schema.venue_id
        || snapshot.instrument_id != schema.instrument_id
        || snapshot.venue_id != schema.venue_id
        || !hierarchy.mainstreams.iter().map(|item| item.key.as_str())
            .eq(schema.variables.iter().map(|item| item.key.as_str())) {
        return Err("workflow hierarchy does not match the exact Mechanics window identity".into());
    }
    let mut effective = snapshot.clone();
    effective.variables = hierarchy.mainstreams.iter().map(|mainstream| {
        let value = mainstream.directional_value.map(|direction| direction.clamp(-1.0, 1.0));
        let event_time_ms = mainstream.event_time_ms.unwrap_or(hierarchy.event_time_ms);
        let available_at_ms = mainstream.available_at_ms.unwrap_or(hierarchy.event_time_ms);
        crate::adaptive_mechanics::AdaptiveVariableObservation {
            key: mainstream.key.clone(),
            value,
            quality: if value.is_some() { mainstream.coverage.clamp(0.0, 1.0) } else { 0.0 },
            source: mainstream.direct_source.clone()
                .unwrap_or_else(|| format!("adaptive_hierarchy:{}", mainstream.key)),
            event_time_ms,
            available_at_ms,
        }
    }).collect();
    if effective.variables.iter().any(|observation|
        observation.event_time_ms <= 0 || observation.event_time_ms > snapshot.event_time_cutoff_ms
            || observation.available_at_ms < observation.event_time_ms
            || observation.available_at_ms > snapshot.event_time_cutoff_ms
            || !observation.quality.is_finite() || !(0.0..=1.0).contains(&observation.quality)) {
        return Err("workflow hierarchy produced a non-causal Mechanics window observation".into());
    }
    Ok(effective)
}

async fn persist_worker_adaptive_mechanics_tick_decision(
    state: &AppState,
    worker_key: &crate::instrument_workers::InstrumentWorkerKey,
    schema: &crate::adaptive_mechanics::AdaptiveVariableSchema,
    hierarchy_schema: &crate::adaptive_vector_hierarchy::HierarchicalVectorSchema,
    hierarchy_snapshot: &crate::adaptive_vector_hierarchy::HierarchicalVectorSnapshot,
    tick: &crate::adaptive_mechanics::AdaptiveTickSnapshot,
) -> Result<crate::adaptive_mechanics::AdaptiveMechanicsDecision, String> {
    use crate::adaptive_mechanics::{evaluate_adaptive_tick_snapshot, AdaptiveMechanicsConfig, AdaptiveRelationshipState};
    use crate::instrument_workers::{adaptive_mechanics_workflow_id, AdaptiveMechanicsWorkerCheckpoint};
    worker_key.validate().map_err(str::to_owned)?;
    if hierarchy_snapshot.event_time_ms != tick.event_time_ms
        || hierarchy_snapshot.instrument_id != worker_key.instrument
        || hierarchy_snapshot.venue_id != schema.venue_id
        || tick.instrument_id != schema.instrument_id
        || tick.venue_id != schema.venue_id
        || worker_key.instrument != schema.instrument_id
    { return Err("account worker tick or hierarchy identity mismatch".into()); }
    if !state.instrument_workers.owns_worker_lease(worker_key).await {
        return Err("account Adaptive Mechanics worker lease is not owned".into());
    }
    let worker = state.instrument_workers.snapshot(worker_key).await
        .map_err(|error| format!("account worker snapshot unavailable: {error}"))?;
    let previous_edge_lifecycle = worker.state.adaptive_mechanics.as_ref()
        .filter(|checkpoint| checkpoint.schema.schema_fingerprint == schema.schema_fingerprint)
        .and_then(|checkpoint| checkpoint.edge_lifecycle.clone());
    let mut relationship_state = match worker.state.adaptive_mechanics.clone() {
        Some(checkpoint) => {
            checkpoint.validate_for_worker(worker_key)?;
            if checkpoint.schema.schema_fingerprint == schema.schema_fingerprint {
                if checkpoint.last_decision_at_ms == Some(tick.event_time_ms) {
                    return checkpoint.last_decision
                        .ok_or_else(|| "account tick decision checkpoint is missing".to_owned());
                }
                if checkpoint.last_decision_at_ms.is_some_and(|last| last > tick.event_time_ms) {
                    return Err("account Adaptive Mechanics tick is out of order".into());
                }
                checkpoint.relationship_state.normalized_for_schema(schema)?
            } else {
                checkpoint.relationship_state.migrate_to_schema(&checkpoint.schema, schema)?
            }
        }
        None => AdaptiveRelationshipState::new(schema).map_err(|error| error.to_string())?,
    };
    relationship_state.register_provider_feeders(schema, hierarchy_schema)?;
    relationship_state.sync_provider_feeder_snapshot_weights(schema, hierarchy_schema, hierarchy_snapshot)?;
    relationship_state.observe_provider_feeder_snapshot(schema, hierarchy_schema, hierarchy_snapshot)?;
    let effective_tick = adaptive_tick_with_hierarchy(schema, tick, hierarchy_snapshot)
        .map_err(|error| format!("account Adaptive Mechanics hierarchy tick invalid: {error}"))?;
    let decision = evaluate_adaptive_tick_snapshot(
        schema, &relationship_state, &effective_tick, &AdaptiveMechanicsConfig::default(),
    ).map_err(|error| format!("account Adaptive Mechanics tick evaluation failed: {error}"))?;
    relationship_state.observe_tick(schema, &effective_tick)
        .map_err(|error| format!("account Adaptive Mechanics tick observation failed: {error}"))?;
    let checkpoint = AdaptiveMechanicsWorkerCheckpoint {
        owner_uid: worker_key.owner.clone(),
        broker_id: worker_key.broker.clone(),
        account_id: worker_key.account.clone(),
        worker_instrument_id: worker_key.instrument.clone(),
        schema: schema.clone(),
        relationship_state,
        last_decision: Some(decision.clone()),
        last_decision_at_ms: Some(tick.event_time_ms),
        edge_lifecycle: previous_edge_lifecycle,
        hierarchy_workflow_id: adaptive_mechanics_workflow_id(worker_key),
    };
    state.instrument_workers.set_adaptive_mechanics_checkpoint(worker_key, checkpoint).await?;

    let decision_record_id = format!(
        "{}:{}|{}:{}|{}:{}|{}:{}|{}",
        worker_key.owner.len(), worker_key.owner,
        worker_key.broker.len(), worker_key.broker,
        worker_key.account.len(), worker_key.account,
        worker_key.instrument.len(), worker_key.instrument,
        tick.event_time_ms,
    ) + "|tick";
    let account_decisions = state.database.collection::<Document>("account_live_mechanics_decisions");
    let decision_document = doc! {
        "_id": &decision_record_id,
        "owner_uid": &worker_key.owner,
        "broker_id": &worker_key.broker,
        "account_id": &worker_key.account,
        "instrument_id": &worker_key.instrument,
        "venue_id": &schema.venue_id,
        "event_time_ms": tick.event_time_ms,
        "schema_fingerprint": &schema.schema_fingerprint,
        "hierarchy_workflow_id": adaptive_mechanics_workflow_id(worker_key),
        "decision_source": "account_worker_tick",
        "decision": mongodb::bson::to_bson(&decision)
            .map_err(|error| format!("account Mechanics decision serialization failed: {error}"))?,
        "execution_authorized": false,
        "orders_authorized": false,
        "source": "account_scoped_adaptive_mechanics_worker",
    };
    account_decisions.update_one(
        doc! { "_id": &decision_record_id },
        doc! { "$setOnInsert": decision_document },
        Some(UpdateOptions::builder().upsert(true).build()),
    ).await.map_err(|error| format!(
        "account-scoped Mechanics decision persistence failed: {error}"
    ))?;
    Ok(decision)
}

pub(crate) async fn ingest(
    State(s): State<AppState>,
    headers: HeaderMap,
    Json(event): Json<MarketEvent>,
) -> impl IntoResponse {
    if !ledger_maintenance_token_authorized(&headers) {
        return (StatusCode::UNAUTHORIZED, Json(serde_json::json!({"error":"unauthorized"})));
    }
    if let Err(message) = validate_event(&event) {
        tracing::warn!(symbol=%event.symbol,event_type=%event.event_type,reason=%message,
            "invalid market event rejected");
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":message})));
    }

    // A bounded lock stripe serializes each symbol's state transition without
    // retaining raw events or creating a lock per caller-controlled symbol.
    let lock_stripe = event.symbol.bytes().fold(0usize, |hash, byte|
        hash.wrapping_mul(31).wrapping_add(byte as usize)) % s.symbol_ingest_locks.len();
    let _symbol_guard = s.symbol_ingest_locks[lock_stripe].lock().await;

    // Advance each matching worker's provider-activity cursor before the
    // canonical Mechanics evaluation. A prediction produced below is therefore
    // associated with this completed activity bar, never with a future event.
    // Worker-local validated venue/native-symbol metadata performs the match.
    let active_worker_keys = s.instrument_workers.active_keys().await;
    let mut owned_worker_keys = Vec::new();
    let mut completed_worker_keys = Vec::new();
    for worker_key in &active_worker_keys {
        // feed_poke_provider_event performs the authoritative session + lease
        // check itself. Avoid querying the same durable authority twice for
        // every market event and every active Poke instrument.
        let activity = if worker_key.account.starts_with("poke:") {
            s.instrument_workers.feed_poke_provider_event(worker_key, event.clone()).await
        } else {
            s.instrument_workers.feed_provider_activity_event_with_result(worker_key, event.clone()).await
        };
        match activity {
            Ok(result) if result.accepted => {
                // Poke may evaluate this provider event only after its exact
                // owner/account/instrument worker accepted it under the lease.
                owned_worker_keys.push(worker_key.clone());
                if result.bar_completed && result.closed_at_ms == event.ts_ms {
                    completed_worker_keys.push((worker_key.clone(), result));
                }
            }
            Ok(_) => {}
            Err(error) => tracing::debug!(broker=%worker_key.broker, account=%worker_key.account,
                instrument=%worker_key.instrument, %error,
                "provider activity event was not advanced into instrument worker"),
        }
    }

    let config = &s.state_paced_config;
    // B-002 remains open: no authoritative daily realized-loss provider or
    // account-currency denominator has been approved, so this remains None and
    // blocks new entries. Protective stop/time exits and model exits remain enabled.
    let daily_realized_loss_bps: Option<f64> = None;
    let session_id = format!("live:{}:{}", event.venue, event.symbol);
    let existing_session = match s.state_paced_sessions.read() {
        Ok(sessions) => sessions.get(&session_id).cloned(),
        Err(_) => return (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({"error":"session state lock poisoned"}))),
    };
    let is_new_session = existing_session.is_none();
    let existing_session = if existing_session.is_some() {
        existing_session
    } else {
        match crate::state_paced::load_session_checkpoint(&s.session_checkpoints, &session_id).await {
            Ok(Some(checkpoint)) => {
                let recovered = checkpoint.state;
                if checkpoint.session_id != session_id
                    || recovered.session_id != session_id
                    || recovered.venue != event.venue
                    || recovered.symbol != event.symbol
                {
                    tracing::error!(session_id=%session_id,
                        "persisted state-paced checkpoint identity mismatch; refusing cold reset");
                    return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                        "error":"persisted session checkpoint identity mismatch",
                        "event_persisted":false,
                        "decision_generated":false
                    })));
                }
                if let Err(error) = recovered.validate() {
                    tracing::error!(error, session_id=%session_id,
                        "persisted state-paced checkpoint failed validation; refusing cold reset");
                    return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                        "error":"persisted session checkpoint is invalid",
                        "event_persisted":false,
                        "decision_generated":false
                    })));
                }
                // Durable learner state is resumed whenever its schema, chronology
                // and integrity validate. Wall-clock age is not an expiry signal.
                Some(recovered)
            }
            Ok(None) => None,
            Err(error) => {
                tracing::error!(error=%error, session_id=%session_id,
                    "persisted state-paced session recovery unavailable");
                return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                    "error":"persisted session recovery unavailable",
                    "event_persisted":false,
                    "decision_generated":false
                })));
            }
        }
    };
    let mut session = existing_session.unwrap_or_else(|| {
        let window_start_ms = event.ts_ms.div_euclid(config.window_ms) * config.window_ms;
        let window_end_ms = window_start_ms.saturating_add(config.window_ms);
        let accumulator = crate::state_paced::MomentAccumulator::<7>::new(window_start_ms, window_end_ms)
            .expect("validated state-paced window configuration");
        let rolling_state = SymbolState {
            venue: event.venue.clone(),
            symbol: event.symbol.clone(),
            ..SymbolState::default()
        };
        crate::state_paced::SessionState {
            session_id: session_id.clone(),
            venue: event.venue.clone(),
            symbol: event.symbol.clone(),
            started_at_ms: event.ts_ms,
            rolling_state,
            adaptive_state: None,
            ring: crate::state_paced::WindowRing {
                capacity: config.ring_capacity,
                windows: VecDeque::with_capacity(config.ring_capacity),
            },
            in_progress: accumulator.checkpoint(),
            last_committed_window_end_ms: None,
            last_decision_id: None,
            last_checkpoint_at_ms: 0,
            pending_decision: None,
            pending_position: None,
            adaptive_ring: None,
            adaptive_in_progress: None,
            pending_adaptive_position: None,
        }
    });

    // Admission and insertion happen under one write lock. The per-symbol
    // stripe protects this key; the registry lock prevents concurrent symbols
    // from passing a stale read-count and exceeding the global session cap.
    if is_new_session {
        let mut sessions = match s.state_paced_sessions.write() {
            Ok(sessions) => sessions,
            Err(_) => return (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({"error":"session state lock poisoned"}))),
        };
        if !crate::state_paced::reserve_session_slot(
            &mut sessions,
            session_id.clone(),
            session.clone(),
            config.max_active_sessions,
        ) {
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                "error":"active state-paced session capacity reached",
                "max_active_sessions":config.max_active_sessions
            })));
        }
    }

    if session.rolling_state.last_event_id.as_deref() == Some(event.event_id.as_str())
        && session.rolling_state.last_event_venue.as_deref() == Some(event.venue.as_str()) {
        return (StatusCode::OK, Json(serde_json::json!({
            "status":"duplicate_ignored","event_id":event.event_id,
            "event_persisted":false,"state_persisted":true,"decision_generated":false
        })));
    }
    if !event_follows_state(&event, &session.rolling_state) {
        return (StatusCode::OK, Json(serde_json::json!({
            "status":"late_event_ignored","event_id":event.event_id,
            "event_ts_ms":event.ts_ms,
            "last_applied_event_ts_ms":session.rolling_state.last_event_ts_ms,
            "event_persisted":false,"decision_generated":false
        })));
    }

    // Complete a checkpointed position transition before advancing the
    // session. Position persistence precedes its decision record on recovery.
    let mut checkpoint_persisted =
        session.pending_position.is_some()
            || session.pending_adaptive_position.is_some()
            || session.pending_decision.is_some();
    if let Some(pending_position) = session.pending_position.clone() {
        if let Err(error) =
            crate::state_paced::persist_position_state(&s.positions, &pending_position).await
        {
            tracing::error!(error=%error,position_id=%pending_position.position_id,
                "pending state-paced position recovery failed");
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                "error":"pending position recovery unavailable"
            })));
        }
        session.pending_position = None;
        if let Err(error) = persist_state_paced_checkpoint(&s, &mut session).await {
            tracing::error!(error=%error,session_id=%session_id,
                "pending state-paced position checkpoint cleanup failed");
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                "error":"position checkpoint recovery cleanup failed"
            })));
        }
    }

    if let Some(pending_position) = session.pending_adaptive_position.clone() {
        if let Err(error) = crate::state_paced::persist_dynamic_position_state(&s.positions, &pending_position).await {
            tracing::error!(error=%error,position_id=%pending_position.position_id,
                "pending adaptive position recovery failed");
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                "error":"adaptive position recovery unavailable"
            })));
        }
        session.pending_adaptive_position = None;
        if let Err(error) = persist_state_paced_checkpoint(&s, &mut session).await {
            tracing::error!(error=%error,session_id=%session_id,
                "adaptive position checkpoint cleanup failed");
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                "error":"adaptive position checkpoint cleanup failed"
            })));
        }
    }

    // Complete any previously checkpointed decision before advancing the
    // session. This is also a retry path for an earlier Mongo response loss.
    if let Some(pending) = session.pending_decision.clone() {
        if let Err(error) = crate::state_paced::persist_decision_once(&s.state_paced_decisions, &pending).await {
            tracing::error!(error=%error,decision_id=%pending.decision_id,
                "pending state-paced decision recovery failed");
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"pending decision recovery unavailable"})));
        }
        session.pending_decision = None;
        if let Err(error) = persist_state_paced_checkpoint(&s, &mut session).await {
            tracing::error!(error=%error,session_id=%session_id,
                "pending state-paced decision checkpoint cleanup failed");
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"checkpoint recovery cleanup failed"})));
        }
    }

    let mut snapshot = session.rolling_state.clone();
    apply(&mut snapshot, &event);
    session.rolling_state = snapshot.clone();

    let observation = ForceObservation::from_rolling_market_state(
        snapshot.order_flow_imbalance,
        snapshot.liquidity_imbalance,
        snapshot.ewma_abs_return,
        snapshot.funding_rate,
        snapshot.open_interest_change,
        snapshot.liquidation_pressure,
        snapshot.basis_bps,
        snapshot.spread_bps,
        snapshot.last_book_ts_ms.zip(snapshot.last_event_ts_ms)
            .map(|(book_ts, latest_ts)| latest_ts.saturating_sub(book_ts)),
    );

    let mut boundary_closed = false;
    let target_window_start = event.ts_ms.div_euclid(config.window_ms) * config.window_ms;
    if target_window_start > session.in_progress.window_start_ms {
        let windows_to_close = target_window_start
            .saturating_sub(session.in_progress.window_start_ms) / config.window_ms;
        if windows_to_close > config.ring_capacity as i64 {
            // A long feed outage invalidates the old ring. Do not perform an
            // unbounded catch-up loop or pretend missing windows were observed.
            session.ring.windows.clear();
            session.last_committed_window_end_ms = Some(target_window_start);
            let next_end = target_window_start.saturating_add(config.window_ms);
            let next_accumulator = match crate::state_paced::MomentAccumulator::<7>::new(
                target_window_start, next_end,
            ) {
                Ok(value) => value,
                Err(error) => return (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({"error":error}))),
            };
            session.in_progress = next_accumulator.checkpoint();
            boundary_closed = true;
        } else {
            while session.in_progress.window_start_ms < target_window_start {
                let accumulator = match crate::state_paced::MomentAccumulator::<7>::from_checkpoint(
                    &session.in_progress, session.in_progress.window_end_ms,
                ) {
                    Ok(value) => value,
                    Err(error) => return (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({"error":error}))),
                };
                let summary = accumulator.summary(config.min_observations, config.max_feed_gap_ms);
                let next_start = session.in_progress.window_end_ms;
                // Once an adaptive schema has been discovered, its runtime-dimensional
                // history is authoritative; stop extending the V1 seven-force ring.
                if session.adaptive_ring.is_none() {
                    session.ring.push(summary);
                }
                session.last_committed_window_end_ms = Some(next_start);
                let next_end = next_start.saturating_add(config.window_ms);
                let next_accumulator = match crate::state_paced::MomentAccumulator::<7>::new(
                    next_start, next_end,
                ) {
                    Ok(value) => value,
                    Err(error) => return (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({"error":error}))),
                };
                session.in_progress = next_accumulator.checkpoint();
                boundary_closed = true;
            }
        }
    }

    let side = if event.event_type == "trade" {
        match event.side.as_deref() {
            Some("buy") => crate::state_paced::FlowSide::Buy,
            Some("sell") => crate::state_paced::FlowSide::Sell,
            _ => crate::state_paced::FlowSide::Neutral,
        }
    } else {
        crate::state_paced::FlowSide::Neutral
    };
    let mut accumulator = match crate::state_paced::MomentAccumulator::<7>::from_checkpoint(
        &session.in_progress, session.in_progress.window_end_ms,
    ) {
        Ok(value) => value,
        Err(error) => return (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({"error":error}))),
    };
    if session.adaptive_ring.is_none() {
        if let Err(error) = accumulator.update(event.ts_ms, &observation.values(), side) {
            return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":error})));
        }
        session.in_progress = accumulator.checkpoint();
    }

    // Hard-risk position exits run on every accepted market event, not just
    // five-minute model boundaries. B-002 leaves the daily-loss source absent,
    // so this path can still enforce configured stop/time exits but cannot
    // create entries or proceed to model exits.
    let hard_risk_exit = match evaluate_open_position_hard_risk_tick(
        &s,
        &session,
        &event,
        daily_realized_loss_bps,
    )
    .await
    {
        Ok(value) => value,
        Err(error) => {
            tracing::error!(error=%error,session_id=%session_id,
                "state-paced per-tick position risk evaluation failed");
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                "error":"position risk evaluation unavailable",
                "event_persisted":false
            })));
        }
    };

    let received_at_ms = chrono::Utc::now().timestamp_millis();
    let mut decision_json = serde_json::json!({
        "decision":"WAIT","action":"wait","reason":"window_not_complete",
        "model_version":"qoin-seven-force-vector-v1",
        "next_window_end_ms":session.in_progress.window_end_ms
    });
    let mut decision_record = None;
    let mut actual_signal: Option<Signal> = None;
    let mut learned_signal_for_exit: Option<Signal> = None;
    let mut new_position: Option<crate::state_paced::PositionRecord<7>> = None;
    let mut entry_trace: Option<crate::state_paced::WeightedEntryTrace> = None;
    let mut market_vector_value: Option<serde_json::Value> = None;
    let mut market_vector_persisted = false;
    let mut adaptive_v2 = serde_json::json!({"status":"not_evaluated","mode":"checkpoint_memory"});
    let combined_state: Vec<f64>;
    // The market-profile kernel is the live directional veto. A missing or
    // unregistered canonical instrument must never fall back to the generic
    // seven-force BUY/SELL path.
    let mut market_mechanics_decision: Option<serde_json::Value> = None;
    let mut market_mechanics_action: Option<String> = None;

    // Evaluate each accepted event from a bounded in-memory cache, then train
    // pairwise relationships at a capped cadence in that cache. Tick samples
    // remain memory-only until merged into a completed-window checkpoint.
    let mut adaptive_tick_evaluation: Option<serde_json::Value> = None;
    let mut hierarchy_snapshot_for_decision: Option<serde_json::Value> = None;
    let live_account_worker_keys = owned_worker_keys.iter()
        .filter(|key| !key.account.starts_with("poke:"))
        .cloned().collect::<Vec<_>>();
    let mut live_account_workflows = std::collections::HashMap::<
        String, crate::instrument_workers::InstrumentWorkerKey,
    >::new();
    let mut account_hierarchy_snapshots = std::collections::HashMap::<
        String, crate::adaptive_vector_hierarchy::HierarchicalVectorSnapshot,
    >::new();
    let mut workflow_hierarchy_snapshots = std::collections::HashMap::<
        String, crate::adaptive_vector_hierarchy::HierarchicalVectorSnapshot,
    >::new();
    let mut account_adaptive_decisions = BTreeMap::<String, serde_json::Value>::new();
    let mut account_adaptive_schema: Option<crate::adaptive_mechanics::AdaptiveVariableSchema> = None;
    let mut account_hierarchy_schema: Option<crate::adaptive_vector_hierarchy::HierarchicalVectorSchema> = None;
    if !live_account_worker_keys.is_empty() {
        let definition_document = match s.market_instrument_definitions.find_one(
            doc! { "venue_id": &event.venue, "native_symbol": &event.symbol }, None,
        ).await {
            Ok(Some(document)) => document,
            Ok(None) => {
                tracing::warn!(venue=%event.venue, symbol=%event.symbol,
                    "account Mechanics hierarchy skipped because canonical instrument metadata is missing");
                return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                    "error":"account Mechanics requires canonical instrument metadata",
                    "event_persisted":false,"decision_generated":false
                })));
            }
            Err(error) => {
                tracing::error!(%error, venue=%event.venue, symbol=%event.symbol,
                    "account Mechanics instrument metadata lookup failed");
                return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                    "error":"account Mechanics instrument metadata unavailable",
                    "event_persisted":false,"decision_generated":false
                })));
            }
        };
        let definition = match mongodb::bson::from_document::<crate::market_instrument::InstrumentDefinition>(definition_document) {
            Ok(value) if value.validate().is_ok()
                && value.venue_id == event.venue && value.native_symbol == event.symbol => value,
            _ => return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({
                "error":"account Mechanics instrument metadata is invalid or mismatched",
                "event_persisted":false,"decision_generated":false
            }))),
        };
        let profile = match crate::state_paced_backtest::market_profile_for_definition(&definition) {
            Ok(value) => value,
            Err(error) => {
                tracing::error!(%error, instrument_id=%definition.instrument_id,
                    "account Mechanics has no canonical market profile");
                return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                    "error":"account Mechanics market profile unavailable",
                    "event_persisted":false,"decision_generated":false
                })));
            }
        };
        let schema = match crate::state_paced_backtest::adaptive_schema_for_profile(
            profile, &definition.instrument_id, &definition.venue_id, &event.symbol,
        ) {
            Ok(value) => value,
            Err(error) => {
                tracing::error!(%error, instrument_id=%definition.instrument_id,
                    "account Mechanics schema creation failed");
                return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                    "error":"account Mechanics schema unavailable",
                    "event_persisted":false,"decision_generated":false
                })));
            }
        };
        let hierarchy_schema = crate::provider_feeder_adapter::schema_for_adaptive_variables(&schema);
        let hierarchy_checkpoints = s.database.collection::<Document>("adaptive_vector_hierarchy_checkpoints");
        account_adaptive_schema = Some(schema);
        account_hierarchy_schema = Some(hierarchy_schema.clone());
        for worker_key in &live_account_worker_keys {
            let workflow = crate::instrument_workers::adaptive_mechanics_workflow_id(worker_key);
            live_account_workflows.insert(workflow.clone(), worker_key.clone());
            match crate::provider_feeder_adapter::observe_and_persist(
                &hierarchy_checkpoints, &workflow, &hierarchy_schema, &event, &snapshot,
            ).await {
                Ok(value) => match serde_json::from_value::<crate::adaptive_vector_hierarchy::HierarchicalVectorSnapshot>(value) {
                    Ok(hierarchy_snapshot) => {
                        account_hierarchy_snapshots.insert(workflow, hierarchy_snapshot);
                    }
                    Err(error) => {
                        tracing::error!(%error, workflow=%workflow,
                            "account hierarchy snapshot decode failed");
                        return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                            "error":"account hierarchy snapshot invalid",
                            "event_persisted":false,"decision_generated":false
                        })));
                    }
                },
                Err(error) => {
                    tracing::error!(error=%error, workflow=%workflow,
                        "account hierarchy checkpoint failed independently of shared adaptive cache");
                    return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                        "error":"account hierarchy checkpoint unavailable",
                        "event_persisted":false,"decision_generated":false
                    })));
                }
            }
        }
    }
    if let (Some(schema), Some(hierarchy_schema)) = (
        account_adaptive_schema.as_ref(), account_hierarchy_schema.as_ref(),
    ) {
        let account_reference_price = event.price.filter(|_| event.event_type == "trade")
            .or_else(|| snapshot.last_price.filter(|price|
                price.is_finite() && *price > 0.0
                    && snapshot.last_price_ts_ms.is_some_and(|timestamp|
                        timestamp <= event.ts_ms
                            && event.ts_ms.saturating_sub(timestamp) <= 30_000)));
        let spread_age_ms = snapshot.last_book_ts_ms.zip(snapshot.last_event_ts_ms)
            .map(|(book_time, event_time)| event_time.saturating_sub(book_time));
        for (workflow, worker_key) in &live_account_workflows {
            let Some(account_hierarchy) = account_hierarchy_snapshots.get(workflow) else {
                tracing::error!(workflow=%workflow, "account hierarchy snapshot is missing");
                return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                    "error":"account hierarchy snapshot missing",
                    "event_persisted":false,"decision_generated":false
                })));
            };
            if account_hierarchy.event_time_ms != event.ts_ms {
                tracing::error!(workflow=%workflow,
                    hierarchy_event_ms=account_hierarchy.event_time_ms,
                    provider_event_ms=event.ts_ms,
                    "account hierarchy did not observe the current provider event");
                return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                    "error":"account hierarchy is stale for this provider event",
                    "event_persisted":false,"decision_generated":false
                })));
            }
            let account_snapshot = match adaptive_window_from_hierarchy(
                schema, account_hierarchy, snapshot.spread_bps, spread_age_ms,
            ) {
                Ok(value) => value,
                Err(error) => {
                    tracing::error!(workflow=%workflow, %error,
                        "account Mechanics window construction failed");
                    return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                        "error":"account Mechanics window construction failed",
                        "event_persisted":false,"decision_generated":false
                    })));
                }
            };
            let account_tick = match adaptive_tick_from_hierarchy(
                schema, account_hierarchy, snapshot.spread_bps, spread_age_ms,
            ) {
                Ok(value) => value,
                Err(error) => {
                    tracing::error!(workflow=%workflow, %error,
                        "account Mechanics tick construction failed");
                    return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                        "error":"account Mechanics tick construction failed",
                        "event_persisted":false,"decision_generated":false
                    })));
                }
            };
            if let Err(error) = persist_worker_adaptive_mechanics_tick_decision(
                &s, worker_key, schema, hierarchy_schema, account_hierarchy, &account_tick,
            ).await {
                tracing::error!(workflow=%workflow, %error,
                    "account Mechanics tick checkpoint failed independently of shared adaptive cache");
                return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                    "error":"account Mechanics tick checkpoint unavailable",
                    "event_persisted":false,"decision_generated":false
                })));
            }
            let before = match s.instrument_workers.snapshot(worker_key).await {
                Ok(value) => value,
                Err(error) => {
                    tracing::error!(workflow=%workflow, %error,
                        "account Mechanics worker snapshot unavailable");
                    return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                        "error":"account Mechanics worker snapshot unavailable",
                        "event_persisted":false,"decision_generated":false
                    })));
                }
            };
            let pending_account_outcomes = before.state.adaptive_mechanics.as_ref()
                .map(|checkpoint| checkpoint.relationship_state.pending_directional_outcomes.clone())
                .unwrap_or_default();
            if before.state.adaptive_mechanics.as_ref()
                .and_then(|checkpoint| checkpoint.relationship_state.last_window_end_ms)
                .is_some_and(|last| account_snapshot.window_start_ms < last
                    || account_snapshot.event_time_cutoff_ms <= last)
            {
                let decisions = s.database.collection::<Document>("account_live_mechanics_decisions");
                let decision_record_id = format!(
                    "{}:{}|{}:{}|{}:{}|{}:{}|{}|window",
                    worker_key.owner.len(), worker_key.owner,
                    worker_key.broker.len(), worker_key.broker,
                    worker_key.account.len(), worker_key.account,
                    worker_key.instrument.len(), worker_key.instrument,
                    account_snapshot.event_time_cutoff_ms,
                );
                let exact_record = match decisions.find_one(
                    doc! { "_id": &decision_record_id, "owner_uid": &worker_key.owner,
                        "broker_id": &worker_key.broker, "account_id": &worker_key.account,
                        "instrument_id": &worker_key.instrument },
                    None,
                ).await {
                    Ok(value) => value,
                    Err(error) => {
                        tracing::error!(workflow=%workflow, %error,
                            "account decision idempotency lookup failed");
                        return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                            "error":"account decision record lookup unavailable",
                            "event_persisted":false,"decision_generated":false
                        })));
                    }
                };
                if let Some(record) = exact_record {
                    if let Ok(payload) = account_mechanics_record_payload(&record, &worker_key.owner) {
                        account_adaptive_decisions.insert(workflow.clone(), payload);
                    }
                } else if let Some(checkpoint) = before.state.adaptive_mechanics.as_ref().filter(|checkpoint|
                    checkpoint.schema.schema_fingerprint == schema.schema_fingerprint
                        && checkpoint.relationship_state.last_window_end_ms == Some(account_snapshot.event_time_cutoff_ms)
                        && checkpoint.last_decision_at_ms == Some(account_snapshot.event_time_cutoff_ms)
                ) {
                    if let Err(error) = checkpoint.validate_for_worker(worker_key) {
                        tracing::error!(workflow=%workflow, %error,
                            "account worker checkpoint identity invalid during decision recovery");
                        return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                            "error":"account worker checkpoint identity invalid",
                            "event_persisted":false,"decision_generated":false
                        })));
                    }
                    if let Some(decision) = checkpoint.last_decision.clone() {
                        let edge_lifecycle = checkpoint.edge_lifecycle.clone();
                        let edge_execution_eligible = edge_lifecycle.as_ref().is_some_and(|edge|
                            edge.execution_eligible(account_snapshot.event_time_cutoff_ms));
                        let decision_bson = match mongodb::bson::to_bson(&decision) {
                            Ok(value) => value,
                            Err(error) => {
                                tracing::error!(workflow=%workflow, %error,
                                    "account Mechanics decision recovery serialization failed");
                                return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                                    "error":"account Mechanics decision recovery serialization failed",
                                    "event_persisted":false,"decision_generated":false
                                })));
                            }
                        };
                        let decision_document = doc! {
                            "_id": &decision_record_id,
                            "owner_uid": &worker_key.owner,
                            "broker_id": &worker_key.broker,
                            "account_id": &worker_key.account,
                            "instrument_id": &worker_key.instrument,
                            "venue_id": &schema.venue_id,
                            "event_time_ms": account_snapshot.event_time_cutoff_ms,
                            "schema_fingerprint": &schema.schema_fingerprint,
                            "hierarchy_workflow_id": workflow,
                            "decision_source": "completed_window",
                            "edge_lifecycle": mongodb::bson::to_bson(&edge_lifecycle)
                                .unwrap_or(mongodb::bson::Bson::Null),
                            "edge_execution_eligible": edge_execution_eligible,
                            "decision": decision_bson,
                            "execution_authorized": false,
                            "orders_authorized": false,
                            "source": "account_scoped_adaptive_mechanics_worker_recovery",
                        };
                        if let Err(error) = decisions.update_one(
                            doc! { "_id": &decision_record_id, "owner_uid": &worker_key.owner,
                                "broker_id": &worker_key.broker, "account_id": &worker_key.account,
                                "instrument_id": &worker_key.instrument },
                            doc! { "$setOnInsert": decision_document.clone() },
                            Some(UpdateOptions::builder().upsert(true).build()),
                        ).await {
                            tracing::error!(workflow=%workflow, %error,
                                "account Mechanics decision record recovery failed");
                            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                                "error":"account Mechanics decision recovery unavailable",
                                "event_persisted":false,"decision_generated":false
                            })));
                        }
                        if let Ok(payload) = account_mechanics_record_payload(&decision_document, &worker_key.owner) {
                            account_adaptive_decisions.insert(workflow.clone(), payload);
                        }
                    }
                } else {
                    if let Ok(Some(record)) = decisions.find_one(
                        doc! {
                            "owner_uid": &worker_key.owner,
                            "broker_id": &worker_key.broker,
                            "account_id": &worker_key.account,
                            "instrument_id": &worker_key.instrument,
                            "decision_source": "completed_window",
                        },
                        Some(FindOneOptions::builder().sort(doc! { "event_time_ms": -1_i32 }).build()),
                    ).await {
                        if let Ok(payload) = account_mechanics_record_payload(&record, &worker_key.owner) {
                            account_adaptive_decisions.insert(workflow.clone(), payload);
                        }
                    }
                }
                continue;
            }
            if let Some(label_price) = account_reference_price
                .filter(|price| price.is_finite() && *price > 0.0)
            {
                let hierarchy_collection = s.database.collection::<Document>("adaptive_vector_hierarchy_checkpoints");
                for sample in pending_account_outcomes.iter().filter(|sample|
                    sample.label_due_at_ms <= account_snapshot.event_time_cutoff_ms
                        && sample.reference_price.is_finite() && sample.reference_price > 0.0
                        && sample.round_trip_cost_bps.is_finite() && sample.round_trip_cost_bps >= 0.0
                ) {
                    let Some(edge_id) = sample.edge_id.as_deref() else { continue; };
                    let gross_directional_bps =
                        (label_price - sample.reference_price) / sample.reference_price
                            * 10_000.0 * if sample.decision_action.eq_ignore_ascii_case("buy") { 1.0 } else if sample.decision_action.eq_ignore_ascii_case("sell") { -1.0 } else { continue };
                    let signed_net_outcome_bps = gross_directional_bps - sample.round_trip_cost_bps;
                    if !signed_net_outcome_bps.is_finite() { continue; }
                    match crate::provider_feeder_adapter::mature_edge_outcome_for_workflows(
                        &hierarchy_collection, &worker_key.instrument, &worker_key.broker,
                        workflow, edge_id, sample.decision_ts_ms,
                        account_snapshot.event_time_cutoff_ms, (signed_net_outcome_bps / 20.0).tanh(),
                    ).await {
                        Ok(0 | 1) => {}
                        Ok(count) => {
                            tracing::error!(workflow=%workflow, count, edge_id,
                                decision_ts_ms=sample.decision_ts_ms,
                                "account hierarchy outcome maturity matched multiple records");
                            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                                "error":"account hierarchy outcome maturity was ambiguous",
                                "event_persisted":false,"decision_generated":false,"retryable":true
                            })));
                        }
                        Err(error) => {
                            tracing::error!(workflow=%workflow, %error, edge_id,
                                decision_ts_ms=sample.decision_ts_ms,
                                "account hierarchy outcome maturity failed");
                            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                                "error":"account hierarchy outcome maturity failed",
                                "event_persisted":false,"decision_generated":false,"retryable":true
                            })));
                        }
                    }
                }
            }
            match persist_worker_adaptive_mechanics_decision(
                &s, worker_key, schema, hierarchy_schema, account_hierarchy,
                &account_snapshot, account_reference_price,
            ).await {
                Ok(account_decision) => {
                    let worker_snapshot = match s.instrument_workers.snapshot(worker_key).await {
                        Ok(value) => value,
                        Err(error) => {
                            tracing::error!(workflow=%workflow, %error,
                                "account Mechanics checkpoint unavailable after decision persistence");
                            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                                "error":"account Mechanics checkpoint unavailable",
                                "event_persisted":false,"decision_generated":false
                            })));
                        }
                    };
                    let Some(checkpoint) = worker_snapshot.state.adaptive_mechanics.clone() else {
                        return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                            "error":"account Mechanics worker checkpoint disappeared",
                            "event_persisted":false,"decision_generated":false
                        })));
                    };
                    let account_decision_record_id = format!(
                        "{}:{}|{}:{}|{}:{}|{}:{}|{}|window",
                        worker_key.owner.len(), worker_key.owner,
                        worker_key.broker.len(), worker_key.broker,
                        worker_key.account.len(), worker_key.account,
                        worker_key.instrument.len(), worker_key.instrument,
                        account_snapshot.event_time_cutoff_ms,
                    );
                    let mut payload = serde_json::to_value(&account_decision)
                        .unwrap_or(serde_json::Value::Null);
                    payload["owner_uid"] = serde_json::json!(worker_key.owner);
                    payload["broker_id"] = serde_json::json!(worker_key.broker);
                    payload["account_id"] = serde_json::json!(worker_key.account);
                    payload["instrument_id"] = serde_json::json!(worker_key.instrument);
                    payload["decision_authority"] = serde_json::json!("account_adaptive_mechanics");
                    payload["live_decision_authority"] = serde_json::json!(true);
                    payload["execution_authorized"] = serde_json::json!(false);
                    payload["orders_authorized"] = serde_json::json!(false);
                    payload["decision_record_id"] = serde_json::json!(account_decision_record_id);
                    payload["decision_id"] = serde_json::json!(account_decision_record_id);
                    payload["edge_lifecycle"] = serde_json::to_value(
                        checkpoint.edge_lifecycle.clone(),
                    ).unwrap_or(serde_json::Value::Null);
                    payload["edge_execution_eligible"] = serde_json::json!(
                        checkpoint.edge_lifecycle.as_ref().is_some_and(|edge|
                            edge.execution_eligible(account_snapshot.event_time_cutoff_ms))
                    );
                    payload["hierarchy"] = serde_json::json!({
                        "schema_fingerprint": hierarchy_schema.fingerprint,
                        "normalized_snapshot": account_hierarchy,
                        "source": "account_scoped_provider_hierarchy",
                        "persisted": true,
                        "persisted_in_same_account_checkpoint": true
                    });

                    if let Some(edge) = checkpoint.edge_lifecycle.as_ref()
                        .filter(|edge| edge.execution_eligible(account_snapshot.event_time_cutoff_ms))
                    {
                        let direction = match account_decision.action.as_str() {
                            "buy" => Some(1_i8),
                            "sell" => Some(-1_i8),
                            _ => None,
                        };
                        if let Some(direction) = direction {
                            if let (Some(calibration), Some((_, completed_bar))) = (
                                checkpoint.relationship_state.timing_calibration_for_direction(direction),
                                completed_worker_keys.iter().find(|(key, bar)|
                                    key == worker_key && bar.closed_at_ms == event.ts_ms),
                            ) {
                                let sample = checkpoint.relationship_state.pending_directional_outcomes
                                    .iter().rev().find(|sample|
                                        sample.decision_ts_ms == account_snapshot.event_time_cutoff_ms
                                            && sample.edge_id.as_deref() == Some(edge.edge_id.as_str())
                                            && sample.decision_action == account_decision.action
                                    );
                                if let Some(sample) = sample {
                                    let timing = worker_snapshot.state.adaptive_timing.as_ref();
                                    let worker_close_price = timing.and_then(|state| state.last_bar_close_price)
                                        .filter(|price| price.is_finite() && *price > 0.0);
                                    let spread_bps = account_snapshot.spread_bps
                                        .filter(|spread| spread.is_finite() && *spread >= 0.0)
                                        .filter(|_| account_snapshot.spread_age_ms
                                            .is_some_and(|age| (0..=30_000).contains(&age)));
                                    if let (Some(timing), Some(worker_close_price), Some(spread_bps)) =
                                        (timing, worker_close_price, spread_bps)
                                    {
                                        let reference_deviation_bps =
                                            (sample.reference_price - worker_close_price).abs()
                                                / worker_close_price * 10_000.0;
                                        if timing.last_bar_sequence > 0
                                            && timing.last_bar_sequence == completed_bar.bar_sequence
                                            && timing.last_bar_closed_at_ms == completed_bar.closed_at_ms
                                            && completed_bar.closed_at_ms == event.ts_ms
                                            && sample.round_trip_cost_bps.is_finite()
                                            && sample.round_trip_cost_bps >= 0.0
                                            && (sample.round_trip_cost_bps - spread_bps).abs() <= 0.1
                                            && reference_deviation_bps <= spread_bps.max(0.1) + 0.1
                                        {
                                            let provider_commission_bps =
                                                cached_round_trip_commission_bps(
                                                    &s, worker_key, sample.reference_price, event.ts_ms,
                                                ).await;
                                            let direction_label = if direction > 0 { "BUY" } else { "SELL" };
                                            let historical_slippage_bps =
                                                cached_historical_slippage_bps(
                                                    &s, worker_key, direction_label, event.ts_ms,
                                                ).await;
                                            let slippage_cost_bps = historical_slippage_bps.unwrap_or(0.0);
                                            let transaction_cost_verified =
                                                provider_commission_bps.is_some()
                                                    && historical_slippage_bps.is_some();
                                            let total_estimated_cost_bps =
                                                sample.round_trip_cost_bps
                                                    + provider_commission_bps.unwrap_or(0.0)
                                                    + slippage_cost_bps;
                                            if total_estimated_cost_bps.is_finite()
                                                && total_estimated_cost_bps >= 0.0
                                            {
                                                let draft = crate::adaptive_timing::TimingPredictionDraft {
                                                    schema_version: 4,
                                                    prediction_id: format!(
                                                        "{}:{}:{}",
                                                        edge.model_version, edge.edge_id, sample.decision_id,
                                                    ),
                                                    edge_id: edge.edge_id.clone(),
                                                    pattern_key: edge.relationship_fingerprint.clone(),
                                                    relationship_fingerprint: edge.relationship_fingerprint.clone(),
                                                    model_version: edge.model_version.clone(),
                                                    mechanics_score: account_decision.score,
                                                    decision_bar: completed_bar.bar_sequence,
                                                    decision_ts_ms: sample.decision_ts_ms,
                                                    label_due_at_ms: sample.label_due_at_ms,
                                                    reference_price: sample.reference_price,
                                                    direction,
                                                    baseline_direction: 0,
                                                    expected_move_bps: calibration.expected_move_bps,
                                                    transaction_cost_bps: total_estimated_cost_bps,
                                                    transaction_cost_verified,
                                                    pass_id: calibration.validation_pass_id,
                                                    independence_key: sample.decision_id.clone(),
                                                };
                                                if let Err(error) = s.instrument_workers
                                                    .persist_timing_prediction_draft(worker_key, draft).await
                                                {
                                                    tracing::warn!(workflow=%workflow, %error,
                                                        edge_id=%edge.edge_id,
                                                        "account-local Mechanics timing outbox write failed; entry remains fail-closed");
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    account_adaptive_decisions.insert(workflow.clone(), payload);
                }
                Err(error) => {
                    tracing::error!(workflow=%workflow, %error,
                        "account completed-window Mechanics decision failed closed");
                    return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                        "error":"account completed-window Mechanics decision unavailable",
                        "event_persisted":false,"decision_generated":false
                    })));
                }
            }
        }
    }
    let mut poke_adaptive_decisions: BTreeMap<String, crate::adaptive_mechanics::AdaptiveMechanicsDecision> = BTreeMap::new();
    let mut poke_adaptive_checkpoints: Vec<(String, PaperSession)> = Vec::new();
    let mut card_poke_adaptive_decisions: BTreeMap<String, crate::adaptive_mechanics::AdaptiveMechanicsDecision> = BTreeMap::new();
    let mut card_poke_adaptive_checkpoints: Vec<(String, String, PaperSession)> = Vec::new();
    let mut card_poke_staged_sessions: BTreeMap<String, PaperSession> = BTreeMap::new();
    let mut card_poke_event_error: Option<String> = None;
    // Stage Poke learner mutations off-cache until the corresponding account
    // event and its idempotent history records are durable in MongoDB.
    let mut poke_staged_sessions: BTreeMap<String, PaperSession> = BTreeMap::new();
    if config.window_ms == crate::adaptive_mechanics::ADAPTIVE_WINDOW_DURATION_MS {
        let cache_key = format!("{}:{}", event.venue, event.symbol);
        let cached_entry = s.adaptive_tick_cache.read().ok()
            .and_then(|cache| cache.get(&cache_key).cloned());
        // The shared cache may already have claimed this event even though a
        // previous request failed before Poke could durably stage its decision.
        // Replay only that exact event for Poke owners whose session lacks it.
        let owner_poke_needs_replay = {
            let sessions = s.active_paper_sessions.lock().await;
            sessions.iter().any(|(owner_uid, paper)| {
                paper.instrument_worker_keys(owner_uid).iter().any(|key| {
                    key.broker.eq_ignore_ascii_case(&event.venue)
                        && key.instrument.eq_ignore_ascii_case(&event.symbol)
                        && owned_worker_keys.contains(key)
                }) && paper.adaptive_decision_for_event(&event).is_none()
            })
        };
        let card_poke_needs_replay = {
            let sessions = s.card_poke_sessions.lock().await;
            sessions.iter().any(|(session_key, paper)| {
                let owner = session_key.split('|').next().unwrap_or_default();
                paper.instrument_worker_keys(owner).iter().any(|key| {
                    key.broker.eq_ignore_ascii_case(&event.venue)
                        && key.instrument.eq_ignore_ascii_case(&event.symbol)
                        && owned_worker_keys.contains(key)
                }) && paper.adaptive_decision_for_event(&event).is_none()
            })
        };
        let poke_needs_adaptive_replay = owner_poke_needs_replay || card_poke_needs_replay;
        let skip_stale_tick = cached_entry.as_ref().is_some_and(|entry| {
            (event.ts_ms <= entry.checkpoint_updated_at_ms
                || event.ts_ms <= entry.last_tick_event_time_ms
                || event.ts_ms < entry.cache_loaded_at_ms)
                && !(poke_needs_adaptive_replay
                    && event.ts_ms == entry.last_tick_event_time_ms
                    && event.ts_ms > entry.checkpoint_updated_at_ms)
        });
        let cached = cached_entry.filter(|entry| {
            event.ts_ms >= entry.cache_loaded_at_ms
                && (event.ts_ms.saturating_sub(entry.cache_loaded_at_ms)
                    < crate::adaptive_mechanics::ADAPTIVE_WINDOW_DURATION_MS
                    || entry.last_tick_event_time_ms > entry.checkpoint_updated_at_ms)
        });
        let refresh_backoff_active = s.adaptive_tick_refresh_backoff.read().ok()
            .and_then(|backoff| backoff.get(&cache_key).copied())
            .is_some_and(|retry_after_ms| event.ts_ms < retry_after_ms);
        let entry = if skip_stale_tick || refresh_backoff_active {
            None
        } else if let Some(entry) = cached {
            Some(entry)
        } else {
            'bootstrap: {
            match s.market_instrument_definitions.find_one(
                doc! { "venue_id": &event.venue, "native_symbol": &event.symbol }, None,
            ).await {
                Ok(Some(document)) => {
                    let definition = match mongodb::bson::from_document::<crate::market_instrument::InstrumentDefinition>(document) {
                        Ok(value) if value.validate().is_ok()
                            && value.venue_id == event.venue && value.native_symbol == event.symbol => value,
                        _ => {
                            tracing::debug!(symbol=%event.symbol, "adaptive tick cache cold miss had invalid instrument metadata");
                            break 'bootstrap None;
                        }
                    };
                    let profile = match crate::state_paced_backtest::market_profile_for_definition(&definition) {
                        Ok(value) => value,
                        Err(_) => {
                            tracing::debug!(symbol=%event.symbol, "adaptive tick cache cold miss has no registered profile");
                            break 'bootstrap None;
                        }
                    };
                    let market_snapshot = match crate::state_paced_backtest::build_market_profile_snapshot(
                        &event, &snapshot, profile.clone(), &definition.instrument_id, &definition.venue_id,
                    ) {
                        Ok(value) => value,
                        Err(error) => {
                            tracing::debug!(%error, symbol=%event.symbol, "adaptive tick cache schema bootstrap skipped");
                            break 'bootstrap None;
                        }
                    };
                    let (schema, _) = match crate::state_paced_backtest::adaptive_profile_window(
                        &event, &market_snapshot, profile.clone(), &definition.instrument_id, &definition.venue_id,
                    ) {
                        Ok(value) => value,
                        Err(error) => {
                            tracing::debug!(%error, symbol=%event.symbol, "adaptive tick cache schema bootstrap skipped");
                            break 'bootstrap None;
                        }
                    };
                    let adaptive_states: Collection<Document> =
                        s.database.collection("adaptive_mechanics_runtime_states");
                    let stored = match adaptive_states.find_one(doc! {
                        "instrument_id": &definition.instrument_id,
                        "venue_id": &definition.venue_id,
                        "schema_fingerprint": &schema.schema_fingerprint,
                    }, None).await {
                        Ok(value) => value,
                        Err(error) => {
                            tracing::error!(error=%error, instrument_id=%definition.instrument_id,
                                "adaptive learner cache bootstrap failed; no cold reset permitted");
                            break 'bootstrap None;
                        }
                    };
                    let checkpoint_updated_at_ms = stored.as_ref()
                        .and_then(|document| document.get_i64("updated_at_ms").ok())
                        .unwrap_or(0);
                    let learner = match stored {
                        Some(document) => document.get_document("learner").ok()
                            .and_then(|value| mongodb::bson::from_document::<crate::adaptive_mechanics::AdaptiveRelationshipState>(value.clone()).ok())
                            .and_then(|value| value.normalized_for_schema(&schema).ok()),
                        None => crate::adaptive_mechanics::AdaptiveRelationshipState::new(&schema).ok(),
                    };
                    let Some(learner) = learner else {
                        tracing::error!(instrument_id=%definition.instrument_id,
                            "adaptive learner cache bootstrap rejected invalid persisted state");
                        break 'bootstrap None;
                    };
                    let entry = crate::models::AdaptiveTickCacheEntry {
                        instrument_id: definition.instrument_id,
                        venue_id: definition.venue_id,
                        profile,
                        schema,
                        learner,
                        updated_at_ms: event.ts_ms,
                        last_tick_event_time_ms: 0,
                        checkpoint_updated_at_ms,
                        cache_loaded_at_ms: event.ts_ms,
                    };
                    if let Ok(mut cache) = s.adaptive_tick_cache.write() {
                        if cache.len() >= 512 && !cache.contains_key(&cache_key) {
                            if let Some(oldest_key) = cache.iter()
                                .min_by_key(|(_, value)| value.updated_at_ms)
                                .map(|(key, _)| key.clone()) {
                                cache.remove(&oldest_key);
                            }
                        }
                        cache.insert(cache_key.clone(), entry.clone());
                    }
                    Some(entry)
                }
                Ok(None) => None,
                Err(error) => {
                    tracing::debug!(error=%error, symbol=%event.symbol,
                        "adaptive tick evaluation skipped because canonical instrument lookup failed");
                    None
                }
            }
            }
        };
        if !skip_stale_tick && !refresh_backoff_active {
            if let Ok(mut backoff) = s.adaptive_tick_refresh_backoff.write() {
                if entry.is_some() {
                    backoff.remove(&cache_key);
                } else {
                    if backoff.len() >= 512 && !backoff.contains_key(&cache_key) {
                        if let Some(oldest_key) = backoff.iter()
                            .min_by_key(|(_, retry_after_ms)| **retry_after_ms)
                            .map(|(key, _)| key.clone()) {
                            backoff.remove(&oldest_key);
                        }
                    }
                    backoff.insert(cache_key.clone(), event.ts_ms.saturating_add(30_000));
                }
            }
        }
        if let Some(mut entry) = entry {
            // Feed the hierarchical learner from the same accepted, provider-reduced
            // SymbolState used by the live decision path. Every execution workflow
            // receives a distinct durable checkpoint and cannot borrow another
            // workflow's learner or outcome history.
            let adaptive_hierarchy_base = crate::state_paced_backtest::adaptive_schema_for_profile(
                entry.profile.clone(), &entry.instrument_id, &entry.venue_id, &event.symbol,
            );
            let hierarchy_schema = match adaptive_hierarchy_base {
                Ok(schema) => crate::provider_feeder_adapter::schema_for_adaptive_variables(&schema),
                Err(error) => {
                    tracing::error!(error=%error, instrument_id=%entry.instrument_id,
                        "provider hierarchy schema discovery failed");
                    return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                        "error":"provider hierarchy schema discovery failed",
                        "event_persisted":false,"decision_generated":false
                    })));
                }
            };
            let hierarchy_checkpoints = s.database.collection::<Document>("adaptive_vector_hierarchy_checkpoints");
            let live_hierarchy_key = format!("live:{}:{}", event.venue, event.symbol);
            match crate::provider_feeder_adapter::observe_and_persist(
                &hierarchy_checkpoints, &live_hierarchy_key, &hierarchy_schema, &event, &snapshot,
            ).await {
                Ok(value) => hierarchy_snapshot_for_decision = Some(value),
                Err(error) => {
                    tracing::error!(error=%error, workflow=%live_hierarchy_key,
                        "live provider-fed hierarchy checkpoint failed");
                    return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                        "error":"live adaptive hierarchy checkpoint unavailable",
                        "event_persisted":false,"decision_generated":false
                    })));
                }
            }
            let mut isolated_workflows = Vec::<String>::new();
            {
                let sessions = s.active_paper_sessions.lock().await;
                for (owner_uid, paper) in sessions.iter() {
                    let owns = paper.instrument_worker_keys(owner_uid).iter().any(|key|
                        key.broker.eq_ignore_ascii_case(&event.venue)
                            && key.instrument.eq_ignore_ascii_case(&event.symbol)
                            && owned_worker_keys.contains(key));
                    if owns && paper.is_active() && !paper.is_paused() {
                        isolated_workflows.push(format!("appheader-poke:{owner_uid}:{}:{}", event.venue, event.symbol));
                    }
                }
            }
            {
                let sessions = s.card_poke_sessions.lock().await;
                for (session_key, paper) in sessions.iter() {
                    let owner = session_key.split('|').next().unwrap_or_default();
                    let owns = paper.instrument_worker_keys(owner).iter().any(|key|
                        key.broker.eq_ignore_ascii_case(&event.venue)
                            && key.instrument.eq_ignore_ascii_case(&event.symbol)
                            && owned_worker_keys.contains(key));
                    if owns && paper.is_active() && !paper.is_paused() {
                        isolated_workflows.push(format!("card-poke:{session_key}"));
                    }
                }
            }
            isolated_workflows.sort();
            isolated_workflows.dedup();
            for workflow in isolated_workflows {
                match crate::provider_feeder_adapter::observe_and_persist(
                    &hierarchy_checkpoints, &workflow, &hierarchy_schema, &event, &snapshot,
                ).await {
                    Ok(value) => {
                        match serde_json::from_value::<crate::adaptive_vector_hierarchy::HierarchicalVectorSnapshot>(value) {
                            Ok(hierarchy_snapshot) => {
                                workflow_hierarchy_snapshots.insert(workflow.clone(), hierarchy_snapshot);
                            }
                            Err(error) => {
                                tracing::error!(%error, workflow=%workflow,
                                    "isolated provider hierarchy snapshot decode failed");
                                return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                                    "error":"isolated provider hierarchy snapshot invalid",
                                    "event_persisted":false
                                })));
                            }
                        }
                    }
                    Err(error) => {
                        tracing::error!(error=%error, workflow=%workflow,
                            "isolated provider hierarchy checkpoint failed");
                        return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                            "error":"isolated provider hierarchy checkpoint unavailable",
                            "event_persisted":false
                        })));
                    }
                }
            }
            // Atomically claim the event timestamp before evaluating so concurrent
            // duplicate deliveries cannot both produce a tick preview.
            let tick_claimed = s.adaptive_tick_cache.write().ok()
                .and_then(|mut cache| cache.get_mut(&cache_key).map(|current| {
                    if event.ts_ms <= current.checkpoint_updated_at_ms {
                        false
                    } else if event.ts_ms <= current.last_tick_event_time_ms {
                        poke_needs_adaptive_replay
                            && event.ts_ms == current.last_tick_event_time_ms
                    } else {
                        current.last_tick_event_time_ms = event.ts_ms;
                        current.updated_at_ms = event.ts_ms;
                        true
                    }
                }))
                .unwrap_or(false);
            if tick_claimed {
            let market_snapshot = crate::state_paced_backtest::build_market_profile_snapshot(
                &event, &snapshot, entry.profile.clone(), &entry.instrument_id, &entry.venue_id,
            );
            if let Ok(market_snapshot) = market_snapshot {
                if let Ok((_, window_view)) = crate::state_paced_backtest::adaptive_profile_window(
                    &event, &market_snapshot, entry.profile.clone(), &entry.instrument_id, &entry.venue_id,
                ) {
                    let mut tick = crate::adaptive_mechanics::AdaptiveTickSnapshot {
                        instrument_id: window_view.instrument_id,
                        venue_id: window_view.venue_id,
                        event_time_ms: window_view.event_time_cutoff_ms,
                        variables: window_view.variables,
                        spread_bps: window_view.spread_bps,
                        spread_age_ms: window_view.spread_age_ms,
                    };
                    if let Some(hierarchy_value) = hierarchy_snapshot_for_decision.as_ref() {
                        let hierarchy = match serde_json::from_value::<
                            crate::adaptive_vector_hierarchy::HierarchicalVectorSnapshot
                        >(hierarchy_value.clone()) {
                            Ok(value) if value.event_time_ms == tick.event_time_ms
                                && value.instrument_id == tick.instrument_id
                                && value.venue_id == tick.venue_id
                                && value.mainstreams.iter().map(|item| item.key.as_str())
                                    .eq(entry.schema.variables.iter().map(|item| item.key.as_str())) => value,
                            Ok(_) => {
                                tracing::error!(symbol=%event.symbol,
                                    "provider hierarchy snapshot identity mismatch for Poke tick");
                                return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                                    "error":"provider hierarchy snapshot identity mismatch for Poke tick",
                                    "event_persisted":false
                                })));
                            }
                            Err(error) => {
                                tracing::error!(error=%error, symbol=%event.symbol,
                                    "provider hierarchy snapshot decode failed for Poke tick");
                                return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                                    "error":"provider hierarchy snapshot decode failed for Poke tick",
                                    "event_persisted":false
                                })));
                            }
                        };
                        if let Err(error) = entry.learner.register_provider_feeders(
                            &entry.schema, &hierarchy_schema,
                        ) {
                            tracing::error!(%error, symbol=%event.symbol,
                                "live Adaptive Mechanics provider feeder registry rejected");
                            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                                "error":"live provider feeder registry mismatch",
                                "event_persisted":false
                            })));
                        }
                        if let Err(error) = entry.learner.sync_provider_feeder_snapshot_weights(
                            &entry.schema, &hierarchy_schema, &hierarchy,
                        ) {
                            tracing::error!(%error, symbol=%event.symbol,
                                "live Adaptive Mechanics feeder weight synchronization failed");
                            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                                "error":"live provider feeder weights unavailable",
                                "event_persisted":false
                            })));
                        }
                        tick.variables = hierarchy.mainstreams.iter().map(|mainstream| {
                            let source_time = hierarchy.feeders.iter()
                                .filter(|feeder| feeder.mainstream_key == mainstream.key
                                    && feeder.normalized_value.is_some())
                                .map(|feeder| feeder.event_time_ms)
                                .max().unwrap_or(hierarchy.event_time_ms);
                            crate::adaptive_mechanics::AdaptiveVariableObservation {
                                key: mainstream.key.clone(),
                                value: mainstream.directional_value,
                                quality: if mainstream.directional_value.is_some() {
                                    mainstream.coverage.clamp(0.0, 1.0)
                                } else { 0.0 },
                                source: entry.schema.variables.iter().find(|definition| definition.key == mainstream.key).map(|definition| definition.source.clone()).unwrap_or_default(),
                                event_time_ms: source_time,
                                available_at_ms: hierarchy.event_time_ms,
                            }
                        }).collect();
                    } else {
                        tracing::error!(symbol=%event.symbol,
                            "provider hierarchy snapshot missing for Poke tick");
                        return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                            "error":"provider hierarchy snapshot missing for Poke tick",
                            "event_persisted":false
                        })));
                    }
                    // Each owner-scoped Poke account maintains its own learner,
                    // matured outcome queue, edge lifecycle and timing calibration.
                    // This is deliberately separate from the shared Live learner.
                    {
                        let mut sessions = s.active_paper_sessions.lock().await;
                        for (owner_uid, current_paper) in sessions.iter() {
                            let owns_instrument_worker = current_paper.instrument_worker_keys(owner_uid).iter()
                                .any(|key| key.broker.eq_ignore_ascii_case(&event.venue)
                                    && key.instrument.eq_ignore_ascii_case(&event.symbol)
                                    && owned_worker_keys.contains(key));
                            if !owns_instrument_worker || !current_paper.is_active() || current_paper.is_paused() { continue; }
                            let mut staged_paper = current_paper.clone();
                            let workflow = format!("appheader-poke:{}:{}:{}", owner_uid, event.venue, event.symbol);
                            let Some(workflow_hierarchy) = workflow_hierarchy_snapshots.get(&workflow) else {
                                tracing::error!(workflow=%workflow, "AppHeader Poke hierarchy snapshot missing");
                                return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                                    "error":"AppHeader Poke hierarchy snapshot missing","event_persisted":false
                                })));
                            };
                            let poke_tick = match adaptive_tick_with_hierarchy(&entry.schema, &tick, workflow_hierarchy) {
                                Ok(value) => value,
                                Err(error) => {
                                    tracing::error!(%error, workflow=%workflow, "AppHeader Poke hierarchy tick rejected");
                                    return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                                        "error":"AppHeader Poke hierarchy tick invalid","event_persisted":false
                                    })));
                                }
                            };
                            match staged_paper.observe_adaptive_tick(
                                &event,
                                &entry.schema,
                                &poke_tick,
                                &crate::adaptive_mechanics::AdaptiveMechanicsConfig::default(),
                            ) {
                                Ok(Some(decision)) => {
                                    if let Err(error) = crate::provider_feeder_adapter::sync_poke_workflow_outcomes(
                                        &hierarchy_checkpoints, &workflow, &entry.instrument_id, &entry.venue_id,
                                        &staged_paper, &event,
                                    ).await {
                                        tracing::error!(error=%error, workflow=%workflow,
                                            "AppHeader Poke hierarchy outcome synchronization failed");
                                        return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                                            "error":"AppHeader Poke hierarchy outcome synchronization failed",
                                            "event_persisted":false
                                        })));
                                    }
                                    poke_adaptive_decisions.insert(owner_uid.clone(), decision);
                                    if staged_paper.adaptive_checkpoint_due(&event) {
                                        let mut checkpoint = staged_paper.clone();
                                        checkpoint.mark_adaptive_checkpointed(&event);
                                        poke_adaptive_checkpoints.push((owner_uid.clone(), checkpoint));
                                    }
                                    poke_staged_sessions.insert(owner_uid.clone(), staged_paper);
                                }
                                Ok(None) => {
                                    if let Err(error) = crate::provider_feeder_adapter::sync_poke_workflow_outcomes(
                                        &hierarchy_checkpoints, &workflow, &entry.instrument_id, &entry.venue_id,
                                        &staged_paper, &event,
                                    ).await {
                                        tracing::error!(error=%error, workflow=%workflow,
                                            "AppHeader Poke hierarchy outcome replay synchronization failed");
                                        return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                                            "error":"AppHeader Poke hierarchy outcome replay synchronization failed",
                                            "event_persisted":false
                                        })));
                                    }
                                    if staged_paper.adaptive_checkpoint_due(&event) {
                                        let mut checkpoint = staged_paper.clone();
                                        checkpoint.mark_adaptive_checkpointed(&event);
                                        poke_adaptive_checkpoints.push((owner_uid.clone(), checkpoint));
                                    }
                                    poke_staged_sessions.insert(owner_uid.clone(), staged_paper);
                                }
                                Err(error) => tracing::warn!(
                                    error=%error, owner_uid=%owner_uid, symbol=%event.symbol,
                                    "Poke-owned adaptive tick rejected; this event remains fail-closed"
                                ),
                            }
                        }
                        for (owner_uid, checkpoint) in poke_adaptive_checkpoints.drain(..) {
                            if let Err(error) = persist_poke_adaptive_checkpoint(&s, &owner_uid, &checkpoint, &event).await {
                                tracing::error!(error=%error, owner_uid=%owner_uid, symbol=%event.symbol,
                                    "Poke adaptive learner checkpoint persistence failed");
                                return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                                    "error":"Poke adaptive learner checkpoint persistence failed",
                                    "retryable":true
                                })));
                            }
                            sessions.insert(owner_uid.clone(), checkpoint.clone());
                            poke_staged_sessions.insert(owner_uid, checkpoint);
                        }
                        // Publish neutral as well as directional learner progress
                        // before releasing the session lock. This prevents a later
                        // provider callback from cloning an older learner snapshot.
                        for (owner_uid, staged) in &poke_staged_sessions {
                            if let Some(current) = sessions.get(owner_uid) {
                                if current.cycle_id_owned() != staged.cycle_id_owned()
                                    || current.persisted_state_is_newer_than(staged) { continue; }
                            }
                            sessions.insert(owner_uid.clone(), staged.clone());
                        }
                    }
                    // Instrument-card Poke owns a separate adaptive learner and
                    // checkpoint for each card session; it never borrows the
                    // owner-wide AppHeader learner or its paper account.
                    {
                        let mut sessions = s.card_poke_sessions.lock().await;
                        for (session_key, current_paper) in sessions.iter() {
                            let owner = session_key.split('|').next().unwrap_or_default();
                            let owns_instrument_worker = current_paper.instrument_worker_keys(owner).iter()
                                .any(|key| key.broker.eq_ignore_ascii_case(&event.venue)
                                    && key.instrument.eq_ignore_ascii_case(&event.symbol)
                                    && owned_worker_keys.contains(key));
                            if !owns_instrument_worker || !current_paper.is_active() || current_paper.is_paused() { continue; }
                            let mut staged_paper = current_paper.clone();
                            let workflow = format!("card-poke:{}", session_key);
                            let Some(workflow_hierarchy) = workflow_hierarchy_snapshots.get(&workflow) else {
                                tracing::error!(workflow=%workflow, "instrument-card Poke hierarchy snapshot missing");
                                return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                                    "error":"instrument-card Poke hierarchy snapshot missing","event_persisted":false
                                })));
                            };
                            let card_tick = match adaptive_tick_with_hierarchy(&entry.schema, &tick, workflow_hierarchy) {
                                Ok(value) => value,
                                Err(error) => {
                                    tracing::error!(%error, workflow=%workflow, "instrument-card Poke hierarchy tick rejected");
                                    return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                                        "error":"instrument-card Poke hierarchy tick invalid","event_persisted":false
                                    })));
                                }
                            };
                            match staged_paper.observe_adaptive_tick(
                                &event, &entry.schema, &card_tick,
                                &crate::adaptive_mechanics::AdaptiveMechanicsConfig::default(),
                            ) {
                                Ok(Some(decision)) => {
                                    if let Err(error) = crate::provider_feeder_adapter::sync_poke_workflow_outcomes(
                                        &hierarchy_checkpoints, &workflow, &entry.instrument_id, &entry.venue_id,
                                        &staged_paper, &event,
                                    ).await {
                                        tracing::error!(error=%error, workflow=%workflow,
                                            "instrument-card Poke hierarchy outcome synchronization failed");
                                        return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                                            "error":"instrument-card Poke hierarchy outcome synchronization failed",
                                            "event_persisted":false
                                        })));
                                    }
                                    card_poke_adaptive_decisions.insert(session_key.clone(), decision);
                                    if staged_paper.adaptive_checkpoint_due(&event) {
                                        let mut checkpoint = staged_paper.clone();
                                        checkpoint.mark_adaptive_checkpointed(&event);
                                        card_poke_adaptive_checkpoints.push((session_key.clone(), owner.to_owned(), checkpoint));
                                    }
                                    card_poke_staged_sessions.insert(session_key.clone(), staged_paper);
                                }
                                Ok(None) => {
                                    if let Err(error) = crate::provider_feeder_adapter::sync_poke_workflow_outcomes(
                                        &hierarchy_checkpoints, &workflow, &entry.instrument_id, &entry.venue_id,
                                        &staged_paper, &event,
                                    ).await {
                                        tracing::error!(error=%error, workflow=%workflow,
                                            "instrument-card Poke hierarchy outcome replay synchronization failed");
                                        return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                                            "error":"instrument-card Poke hierarchy outcome replay synchronization failed",
                                            "event_persisted":false
                                        })));
                                    }
                                    if staged_paper.adaptive_checkpoint_due(&event) {
                                        let mut checkpoint = staged_paper.clone();
                                        checkpoint.mark_adaptive_checkpointed(&event);
                                        card_poke_adaptive_checkpoints.push((session_key.clone(), owner.to_owned(), checkpoint));
                                    }
                                    card_poke_staged_sessions.insert(session_key.clone(), staged_paper);
                                }
                                Err(error) => tracing::warn!(
                                    error=%error, session_key=%session_key, symbol=%event.symbol,
                                    "instrument-card Poke adaptive tick rejected; this event remains fail-closed"
                                ),
                            }
                        }
                        for (session_key, owner_uid, checkpoint) in card_poke_adaptive_checkpoints.drain(..) {
                            let suffix = session_key.splitn(2, '|').nth(1).unwrap_or_default();
                            let mut parts = suffix.splitn(2, '|');
                            let venue = parts.next().unwrap_or_default();
                            let symbol = parts.next().unwrap_or_default();
                            if venue.is_empty() || symbol.is_empty() {
                                return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                                    "error":"instrument-card Poke checkpoint identity is invalid",
                                    "event_persisted":false
                                })));
                            }
                            let persisted_key = format!("card:{venue}:{symbol}");
                            if let Err(error) = persist_card_poke_adaptive_checkpoint(
                                &s, &owner_uid, &persisted_key, &checkpoint, &event,
                            ).await {
                                tracing::error!(error=%error, owner_uid=%owner_uid, session_key=%session_key,
                                    "instrument-card Poke adaptive checkpoint persistence failed");
                                return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                                    "error":"instrument-card Poke adaptive checkpoint persistence failed",
                                    "retryable":true
                                })));
                            }
                            sessions.insert(session_key.clone(), checkpoint.clone());
                            card_poke_staged_sessions.insert(session_key, checkpoint);
                        }
                        for (session_key, staged) in &card_poke_staged_sessions {
                            if let Some(current) = sessions.get(session_key) {
                                if current.cycle_id_owned() != staged.cycle_id_owned()
                                    || current.persisted_state_is_newer_than(staged) { continue; }
                            }
                            sessions.insert(session_key.clone(), staged.clone());
                        }
                    }
                    if let Ok(decision) = crate::adaptive_mechanics::evaluate_adaptive_tick_snapshot(
                        &entry.schema, &entry.learner, &tick,
                        &crate::adaptive_mechanics::AdaptiveMechanicsConfig {
                            learned_weight: config.learned_weight,
                            live_weight: config.live_weight,
                            ..crate::adaptive_mechanics::AdaptiveMechanicsConfig::default()
                        },
                    ) {
                        let learning_sample_recorded = if let Ok(mut cache) = s.adaptive_tick_cache.write() {
                            if let Some(current) = cache.get_mut(&cache_key) {
                                if current.instrument_id == entry.instrument_id && current.venue_id == entry.venue_id
                                    && current.schema.schema_fingerprint == entry.schema.schema_fingerprint
                                    && event.ts_ms > current.last_tick_event_time_ms
                                    && event.ts_ms > current.checkpoint_updated_at_ms {
                                    current.learner = entry.learner.clone();
                                    let trained = match current.learner.observe_tick(&current.schema, &tick) {
                                        Ok(value) => value,
                                        Err(error) => { tracing::warn!(%error, instrument_id=%entry.instrument_id, "adaptive tick relationship sample rejected"); false }
                                    };
                                    current.updated_at_ms = event.ts_ms;
                                    current.last_tick_event_time_ms = event.ts_ms;
                                    trained
                                } else { false }
                            } else { false }
                        } else { false };
                        let mut payload = serde_json::to_value(decision).unwrap_or(serde_json::Value::Null);
                        payload["decision_scope"] = serde_json::Value::String("live_tick_relationship_evaluation".to_owned());
                        payload["execution_eligible"] = serde_json::Value::Bool(false);
                        payload["learning_sample_recorded"] = serde_json::Value::Bool(learning_sample_recorded);
                        payload["learning_sample_policy"] = serde_json::Value::String("one_accepted_sample_per_second_per_instrument;in_memory_until_completed_window_checkpoint".to_owned());
                        adaptive_tick_evaluation = Some(payload);
                    }
                }
            }
            }
        }
    }

    if boundary_closed {
        let window_end_ms = session.last_committed_window_end_ms.unwrap_or(target_window_start);
        let window_start_ms = window_end_ms.saturating_sub(config.window_ms);
        let valid_windows = session.ring.valid_window_count();
        combined_state = session.ring.combined_mean(config.decay_half_life_windows).unwrap_or_default();

        // The live seven-force observation remains separate from the decayed
        // learned state. The current V1 engine is evaluated only at a window
        // boundary; its implementation and thresholds are untouched.
        let shadow_signal = match decide_signal(observation, &s.signal_config, false) {
            Ok(value) => Some(value),
            Err(error) => {
                tracing::warn!(error=%error,symbol=%event.symbol,
                    "state-paced shadow signal unavailable at window boundary");
                None
            }
        };

        if let Some(shadow) = shadow_signal.as_ref() {
            // The generic force trace is diagnostic only. Until canonical
            // instrument metadata and the matching market-specific profile
            // produce a valid BUY/SELL, the live decision is held at WAIT.
            market_mechanics_action = Some("WAIT".to_owned());
            // Weight updates require an explicitly registered canonical instrument.
            // Provider symbols alone never determine whether an asset is Forex,
            // a derivative, or an equity.
            if !shadow.feature_trace.is_empty() {
                match s.market_instrument_definitions.find_one(
                    doc! { "venue_id": &event.venue, "native_symbol": &event.symbol }, None,
                ).await {
                    Ok(Some(document)) => {
                        match mongodb::bson::from_document::<crate::market_instrument::InstrumentDefinition>(document) {
                            Ok(definition) if definition.validate().is_ok()
                                && definition.venue_id == event.venue
                                && definition.native_symbol == event.symbol => {
                                // Resolve the seven-variable profile exclusively
                                // from the validated canonical instrument master.
                                // Do not infer a market from symbol spelling.
                                let profile = crate::state_paced_backtest::market_profile_for_definition(
                                    &definition,
                                ).ok();
                                if let Some(profile) = profile {
                                    // Live ingestion and replay share the same causal,
                                    // provider-derived schema and feature extractor.
                                    match if config.window_ms == crate::adaptive_mechanics::ADAPTIVE_WINDOW_DURATION_MS {
                                        crate::state_paced_backtest::build_market_profile_snapshot(
                                            &event, &snapshot, profile,
                                            &definition.instrument_id, &definition.venue_id,
                                        ).map_err(|error| error.to_string()).and_then(|market_snapshot| {
                                            crate::state_paced_backtest::adaptive_profile_window(
                                                &event, &market_snapshot, profile,
                                                &definition.instrument_id, &definition.venue_id,
                                            )
                                        })
                                    } else {
                                        Err("live adaptive Mechanics requires exact five-minute windows".to_owned())
                                    } {
                                        Ok((schema, mut adaptive_snapshot)) => {
                                            // The provider-fed hierarchy is the authoritative mainstream
                                            // measurement layer for live decisions. Replace the direct
                                            // rolling-state projections with its causal feeder aggregates;
                                            // unavailable mainstreams remain explicit missing coordinates.
                                            let hierarchy_value = hierarchy_snapshot_for_decision.as_ref()
                                                .ok_or_else(|| "live hierarchy snapshot missing".to_owned())
                                                .and_then(|value| serde_json::from_value::<
                                                    crate::adaptive_vector_hierarchy::HierarchicalVectorSnapshot
                                                >(value.clone()).map_err(|error| error.to_string()));
                                            let hierarchy_snapshot = match hierarchy_value {
                                                Ok(value) if value.instrument_id == definition.instrument_id
                                                    && value.venue_id == definition.venue_id
                                                    && value.event_time_ms == event.ts_ms
                                                    && value.mainstreams.iter().map(|item| item.key.as_str())
                                                        .eq(schema.variables.iter().map(|item| item.key.as_str())) => value,
                                                Ok(_) => {
                                                    tracing::error!(instrument_id=%definition.instrument_id,
                                                        "provider hierarchy snapshot identity mismatch");
                                                    return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                                                        "error":"provider hierarchy snapshot identity mismatch",
                                                        "event_persisted":false,"decision_generated":false
                                                    })));
                                                }
                                                Err(error) => {
                                                    tracing::error!(error=%error, instrument_id=%definition.instrument_id,
                                                        "provider hierarchy snapshot unavailable for adaptive decision");
                                                    return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                                                        "error":"provider hierarchy snapshot unavailable for adaptive decision",
                                                        "event_persisted":false,"decision_generated":false
                                                    })));
                                                }
                                            };
                                            let hierarchy_schema =
                                                crate::provider_feeder_adapter::schema_for_adaptive_variables(&schema);
                                            adaptive_snapshot.variables = hierarchy_snapshot.mainstreams.iter().map(|mainstream| {
                                                 crate::adaptive_mechanics::AdaptiveVariableObservation {
                                                     key: mainstream.key.clone(),
                                                     value: mainstream.directional_value,
                                                     quality: if mainstream.directional_value.is_some() {
                                                         mainstream.coverage.clamp(0.0, 1.0)
                                                     } else { 0.0 },
                                                     source: mainstream.direct_source.clone()
                                                         .unwrap_or_else(|| format!("adaptive_hierarchy:{}", mainstream.key)),
                                                     event_time_ms: mainstream.event_time_ms
                                                         .unwrap_or(hierarchy_snapshot.event_time_ms),
                                                     available_at_ms: mainstream.available_at_ms
                                                         .unwrap_or(hierarchy_snapshot.event_time_ms),
                                                 }
                                             }).collect();
                                            // Keep adaptive window history in a runtime-dimensional,
                                            // schema-fingerprinted ring. The legacy V1 ring remains
                                            // only for old persisted position/diagnostic records.
                                            if !schema.variables.is_empty() {
                                                let dimensions = schema.variables.len();
                                                let values = schema.variables.iter().map(|definition| {
                                                    adaptive_snapshot.variables.iter()
                                                        .find(|observation| observation.key == definition.key)
                                                        .and_then(|observation| observation.value)
                                                }).collect::<Vec<_>>();
                                                let complete = values.iter().all(Option::is_some);
                                                if session.adaptive_ring.as_ref().is_none_or(|ring|
                                                    ring.schema_fingerprint != schema.schema_fingerprint
                                                        || ring.dimension_count != dimensions
                                                ) {
                                                    session.adaptive_ring = crate::state_paced::DynamicWindowRing::new(
                                                        config.ring_capacity.max(1),
                                                        schema.schema_fingerprint.clone(),
                                                        dimensions,
                                                    ).ok();
                                                }
                                                if let Some(ring) = session.adaptive_ring.as_mut() {
                                                    let mut dynamic_accumulator = match crate::state_paced::DynamicMomentAccumulator::new(
                                                        schema.schema_fingerprint.clone(),
                                                        dimensions,
                                                        adaptive_snapshot.window_start_ms,
                                                        adaptive_snapshot.event_time_cutoff_ms.saturating_add(1),
                                                    ) {
                                                        Ok(value) => value,
                                                        Err(error) => {
                                                            tracing::error!(error=%error,
                                                                instrument_id=%definition.instrument_id,
                                                                "adaptive dynamic accumulator initialization failed");
                                                            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                                                                "error":"adaptive dynamic accumulator initialization failed",
                                                                "event_persisted":false
                                                            })));
                                                        }
                                                    };
                                                    let mut observation_valid = complete;
                                                    if complete {
                                                        let values = values.into_iter().flatten().collect::<Vec<_>>();
                                                        if let Err(error) = dynamic_accumulator.update(
                                                            adaptive_snapshot.event_time_cutoff_ms,
                                                            &values,
                                                            side,
                                                        ) {
                                                            tracing::warn!(error=%error,
                                                                instrument_id=%definition.instrument_id,
                                                                "adaptive dynamic observation rejected");
                                                            observation_valid = false;
                                                        }
                                                    }
                                                    session.adaptive_in_progress = Some(dynamic_accumulator.checkpoint());
                                                    let mut summary = dynamic_accumulator.summary(1, config.max_feed_gap_ms);
                                                    summary.valid = summary.valid && observation_valid
                                                        && adaptive_snapshot.variables.iter().all(|observation|
                                                            observation.event_time_ms <= adaptive_snapshot.event_time_cutoff_ms
                                                                && observation.available_at_ms <= adaptive_snapshot.event_time_cutoff_ms
                                                        );
                                                    if let Err(error) = ring.push(summary) {
                                                        tracing::error!(error=%error,
                                                            instrument_id=%definition.instrument_id,
                                                            "adaptive dynamic window history rejected");
                                                        return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                                                            "error":"adaptive dynamic window history rejected",
                                                            "event_persisted":false
                                                        })));
                                                    }
                                                }
                                            }
                                            let adaptive_states: Collection<Document> =
                                                s.database.collection("adaptive_mechanics_runtime_states");
                                            let mut state_filter = doc! {
                                                "instrument_id": &definition.instrument_id,
                                                "venue_id": &definition.venue_id,
                                                "schema_fingerprint": &schema.schema_fingerprint,
                                            };
                                            let mut stored = match adaptive_states.find_one(
                                                state_filter.clone(), None,
                                            ).await {
                                                Ok(value) => value,
                                                Err(error) => {
                                                    tracing::error!(error=%error,
                                                        instrument_id=%definition.instrument_id,
                                                        "adaptive live learner recovery unavailable; refusing to reset learner state");
                                                    return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                                                        "error":"adaptive learner recovery unavailable",
                                                        "event_persisted":false,
                                                        "decision_generated":false
                                                    })));
                                                }
                                            };
                                            // A provider capability update changes the schema fingerprint.
                                            // Recover the latest checkpoint for this same canonical instrument
                                            // and migrate its shared dimensions instead of cold-resetting learning.
                                            if stored.is_none() {
                                                let migration_filter = doc! {
                                                    "instrument_id": &definition.instrument_id,
                                                    "venue_id": &definition.venue_id,
                                                };
                                                let options = mongodb::options::FindOneOptions::builder()
                                                    .sort(doc! { "updated_at_ms": -1 })
                                                    .build();
                                                stored = match adaptive_states.find_one(migration_filter, Some(options)).await {
                                                    Ok(value) => value,
                                                    Err(error) => {
                                                        tracing::error!(error=%error,
                                                            instrument_id=%definition.instrument_id,
                                                            "adaptive schema migration lookup failed");
                                                        return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                                                            "error":"adaptive learner migration lookup failed",
                                                            "event_persisted":false,
                                                            "decision_generated":false
                                                        })));
                                                    }
                                                };
                                                if let Some(document) = stored.as_ref() {
                                                    let Some(id) = document.get("_id").cloned() else {
                                                        tracing::error!(instrument_id=%definition.instrument_id,
                                                            "adaptive migration checkpoint has no document identity");
                                                        return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                                                            "error":"adaptive migration checkpoint identity is invalid",
                                                            "event_persisted":false,
                                                            "decision_generated":false
                                                        })));
                                                    };
                                                    state_filter = doc! { "_id": id };
                                                }
                                            }
                                            if stored.as_ref().is_some_and(|document|
                                                document.get_document("edge_lifecycle").is_err()
                                            ) {
                                                tracing::error!(instrument_id=%definition.instrument_id,
                                                    "persisted adaptive checkpoint is missing its edge lifecycle state");
                                                return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                                                    "error":"persisted edge lifecycle checkpoint is missing",
                                                    "event_persisted":false,
                                                    "decision_generated":false
                                                })));
                                            }
                                            let is_new_checkpoint = stored.is_none();
                                            let checkpoint_revision = stored.as_ref()
                                                .and_then(|document| document.get_i64("checkpoint_revision").ok()
                                                    .or_else(|| document.get_i32("checkpoint_revision").ok().map(i64::from)))
                                                .unwrap_or(0);
                                            let has_checkpoint_revision = stored.as_ref()
                                                .is_some_and(|document| document.contains_key("checkpoint_revision"));
                                            let previous_edge = match stored.as_ref()
                                                .and_then(|document| document.get_document("edge_lifecycle").ok()) {
                                                Some(edge_document) => match mongodb::bson::from_document::<crate::edge_lifecycle::EdgeLifecycleState>(edge_document.clone()) {
                                                    Ok(edge) => {
                                                        if let Err(error) = edge.validate_checkpoint(
                                                            &definition.instrument_id, &definition.venue_id,
                                                            &edge.schema_fingerprint,
                                                        ) {
                                                            tracing::error!(error, instrument_id=%definition.instrument_id,
                                                                "persisted edge lifecycle checkpoint failed identity validation");
                                                            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                                                                "error":"persisted edge lifecycle checkpoint is invalid",
                                                                "event_persisted":false,
                                                                "decision_generated":false
                                                            })));
                                                        }
                                                        // The edge transition engine recognizes a changed schema
                                                        // and starts a new generation while preserving supersession.
                                                        Some(edge)
                                                    },
                                                    Err(error) => {
                                                        tracing::error!(error=%error, instrument_id=%definition.instrument_id,
                                                            "persisted edge lifecycle checkpoint is invalid; refusing to reset edge identity");
                                                        return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                                                            "error":"persisted edge lifecycle checkpoint is invalid",
                                                            "event_persisted":false,
                                                            "decision_generated":false
                                                        })));
                                                    }
                                                },
                                                None => None,
                                            };
                                            let checkpoint_updated_at_ms = stored.as_ref()
                                                .and_then(|document| document.get_i64("updated_at_ms").ok())
                                                .unwrap_or(0);
                                            let mut learner = match stored {
                                                Some(document) => {
                                                    let learner_document = match document.get_document("learner") {
                                                        Ok(value) => value.clone(),
                                                        Err(error) => {
                                                            tracing::error!(error=%error,
                                                                instrument_id=%definition.instrument_id,
                                                                "persisted adaptive learner checkpoint is missing or malformed");
                                                            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                                                                "error":"persisted adaptive learner checkpoint is invalid",
                                                                "event_persisted":false,
                                                                "decision_generated":false
                                                            })));
                                                        }
                                                    };
                                                    let value = match mongodb::bson::from_document::<
                                                        crate::adaptive_mechanics::AdaptiveRelationshipState
                                                    >(learner_document) {
                                                        Ok(value) => value,
                                                        Err(error) => {
                                                            tracing::error!(error=%error,
                                                                instrument_id=%definition.instrument_id,
                                                                "persisted adaptive learner checkpoint failed validation");
                                                            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                                                                "error":"persisted adaptive learner checkpoint is invalid",
                                                                "event_persisted":false,
                                                                "decision_generated":false
                                                            })));
                                                        }
                                                    };
                                                    match value.normalized_for_schema(&schema) {
                                                        Ok(normalized) => normalized,
                                                        Err(validation_error) => {
                                                            let previous_schema_document = match document.get_document("schema") {
                                                                Ok(stored_schema) => stored_schema.clone(),
                                                                Err(error) => {
                                                                    tracing::error!(error=%error,
                                                                        instrument_id=%definition.instrument_id,
                                                                        "legacy adaptive schema metadata is missing");
                                                                    return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                                                                        "error":"adaptive schema migration metadata is invalid",
                                                                        "event_persisted":false,
                                                                        "decision_generated":false
                                                                    })));
                                                                }
                                                            };
                                                            let previous_schema = match mongodb::bson::from_document::<
                                                                crate::adaptive_mechanics::AdaptiveVariableSchema
                                                            >(previous_schema_document) {
                                                                Ok(previous_schema) => previous_schema,
                                                                Err(error) => {
                                                                    tracing::error!(error=%error,
                                                                        instrument_id=%definition.instrument_id,
                                                                        "legacy adaptive schema metadata is malformed");
                                                                    return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                                                                        "error":"adaptive schema migration metadata is invalid",
                                                                        "event_persisted":false,
                                                                        "decision_generated":false
                                                                    })));
                                                                }
                                                            };
                                                            match value.migrate_to_schema(&previous_schema, &schema) {
                                                                Ok(migrated) => {
                                                                    tracing::info!(instrument_id=%definition.instrument_id,
                                                                        old_schema=%value.schema_fingerprint,
                                                                        new_schema=%schema.schema_fingerprint,
                                                                        "migrated adaptive learner onto the active provider feature schema");
                                                                    migrated
                                                                }
                                                                Err(migration_error) => {
                                                                    tracing::error!(validation_error, migration_error,
                                                                        instrument_id=%definition.instrument_id,
                                                                        "persisted adaptive learner could not be migrated safely");
                                                                    return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                                                                        "error":"persisted adaptive learner checkpoint is invalid",
                                                                        "event_persisted":false,
                                                                        "decision_generated":false
                                                                    })));
                                                                }
                                                            }
                                                        }
                                                    }
                                                }
                                                None => crate::adaptive_mechanics::AdaptiveRelationshipState::new(&schema)
                                                    .expect("validated adaptive schema"),
                                            };
                                            // Carry in-memory tick training forward only from the exact
                                            // Mongo checkpoint timestamp and active schema generation.
                                            let cache_key = format!("{}:{}", definition.venue_id, definition.native_symbol);
                                            if let Ok(cache) = s.adaptive_tick_cache.read() {
                                                if let Some(cached) = cache.get(&cache_key).filter(|cached| {
                                                    cached.instrument_id == definition.instrument_id
                                                        && cached.venue_id == definition.venue_id
                                                        && cached.schema.schema_fingerprint == schema.schema_fingerprint
                                                        && cached.checkpoint_updated_at_ms == checkpoint_updated_at_ms
                                                        && cached.last_tick_event_time_ms > checkpoint_updated_at_ms
                                                }) {
                                                    if let Ok(cached_learner) = cached.learner.normalized_for_schema(&schema) {
                                                        learner = cached_learner;
                                                    }
                                                }
                                            }
                                            if learner.first_window_start_ms.is_none() {
                                                learner.first_window_start_ms = Some(adaptive_snapshot.window_start_ms);
                                            }
                                            let already_observed = learner.last_window_end_ms
                                                .is_some_and(|last| last >= adaptive_snapshot.event_time_cutoff_ms);
                                            if already_observed {
                                                market_mechanics_action = Some("WAIT".to_owned());
                                                market_mechanics_decision = Some(serde_json::json!({
                                                    "action":"neutral",
                                                    "reason":"adaptive window was already processed",
                                                    "schema_fingerprint":schema.schema_fingerprint,
                                                    "feature_names":schema.variables.iter().map(|item| item.key.clone()).collect::<Vec<_>>(),
                                                    "coverage":0.0
                                                }));
                                            } else {
                                                if hierarchy_snapshot.event_time_ms != adaptive_snapshot.event_time_cutoff_ms {
                                                    tracing::error!(instrument_id=%definition.instrument_id,
                                                        hierarchy_time=hierarchy_snapshot.event_time_ms,
                                                        window_time=adaptive_snapshot.event_time_cutoff_ms,
                                                        "provider hierarchy snapshot is not the completed Mechanics bar");
                                                    return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                                                        "error":"provider hierarchy snapshot is not aligned to completed bar",
                                                        "event_persisted":false,"decision_generated":false
                                                    })));
                                                }
                                                if let Err(error) = learner.register_provider_feeders(&schema, &hierarchy_schema)
                                                    .and_then(|_| learner.sync_provider_feeder_snapshot_weights(
                                                        &schema, &hierarchy_schema, &hierarchy_snapshot,
                                                    ))
                                                    .and_then(|_| learner.observe_provider_feeder_snapshot(
                                                        &schema, &hierarchy_schema, &hierarchy_snapshot,
                                                    ))
                                                {
                                                    tracing::error!(error, instrument_id=%definition.instrument_id,
                                                        "live Adaptive Mechanics feeder registry update failed");
                                                    return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                                                        "error":"live provider feeder registry update failed",
                                                        "event_persisted":false,"decision_generated":false
                                                    })));
                                                }
                                                // Mature prior decisions only after a later market price is observable.
                                                // This occurs before evaluation so the current decision can use past labels,
                                                // never its own future outcome.
                                                let label_observation = crate::adaptive_mechanics::causal_forward_price_observation(
                                                    event.price, event.ts_ms,
                                                    snapshot.last_price, snapshot.last_price_ts_ms, 30_000,
                                                );
                                                if let Some((label_price, label_available_at_ms)) = label_observation {
                                                    let due_labels = learner.pending_directional_outcomes.iter()
                                                        .filter(|sample| sample.label_due_at_ms <= label_available_at_ms)
                                                        .cloned().collect::<Vec<_>>();
                                                    if let Err(error) = learner.mature_directional_outcomes(
                                                        &schema, label_available_at_ms, label_price,
                                                    ) {
                                                        tracing::error!(error, instrument_id=%definition.instrument_id,
                                                            "adaptive directional outcome label rejected");
                                                        return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                                                            "error":"adaptive directional outcome label rejected",
                                                            "event_persisted":false,
                                                            "decision_generated":false
                                                        })));
                                                    }
                                                    if !due_labels.is_empty() {
                                                        let outcomes: Collection<Document> = s.database.collection("adaptive_directional_outcomes");
                                                        let edge_observations: Collection<Document> = s.database.collection("adaptive_edge_observations");
                                                        for sample in due_labels {
                                                            let gross_bps = (label_price / sample.reference_price - 1.0) * 10_000.0;
                                                            let net_bps = gross_bps - sample.round_trip_cost_bps;
                                                            if !gross_bps.is_finite() || !net_bps.is_finite() {
                                                                return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                                                                    "error":"matured directional outcome arithmetic is invalid",
                                                                    "event_persisted":false,
                                                                    "decision_generated":false,
                                                                    "retryable":true
                                                                })));
                                                            }
                                                            let direction = match sample.decision_action.as_str() {
                                                                "buy" => 1.0,
                                                                "sell" => -1.0,
                                                                _ => 0.0,
                                                            };
                                                            let gross_directional_bps = gross_bps * direction;
                                                            let net_directional_bps = gross_directional_bps - sample.round_trip_cost_bps;
                                                            let target = (net_directional_bps / 20.0).tanh();
                                                            let status = if sample.edge_id.is_some() { "matured" } else { "matured_legacy_unlinked" };
                                                            let price_source = if event.price.is_some() { "canonical_market_event" } else { "bounded_snapshot_fallback" };
                                                            let outcome = doc! {
                                                                "decision_id": &sample.decision_id,
                                                                "edge_id": sample.edge_id.clone(),
                                                                "instrument_id": &definition.instrument_id,
                                                                "venue_id": &definition.venue_id,
                                                                "schema_fingerprint": &schema.schema_fingerprint,
                                                                "decision_action": &sample.decision_action,
                                                                "decision_ts_ms": sample.decision_ts_ms,
                                                                "label_due_at_ms": sample.label_due_at_ms,
                                                                "outcome_available_at_ms": label_available_at_ms,
                                                                "source_event_id": if event.price.is_some() { mongodb::bson::Bson::String(event.event_id.clone()) } else { mongodb::bson::Bson::Null },
                                                                "source_venue": &event.venue,
                                                                "source_event_time_ms": label_available_at_ms,
                                                                "label_horizon_ms": sample.label_due_at_ms.saturating_sub(sample.decision_ts_ms),
                                                                "price_source": price_source,
                                                                "reference_price": sample.reference_price,
                                                                "forward_price": label_price,
                                                                "gross_forward_return_bps": gross_bps,
                                                                "gross_directional_return_bps": gross_directional_bps,
                                                                "round_trip_cost_bps": sample.round_trip_cost_bps,
                                                                "net_forward_return_bps": net_bps,
                                                                "net_directional_return_bps": net_directional_bps,
                                                                "direction": direction as i32,
                                                                "learning_target": target,
                                                                "feature_values": mongodb::bson::to_bson(&sample.feature_values).unwrap_or(mongodb::bson::Bson::Null),
                                                                "feature_qualities": mongodb::bson::to_bson(&sample.feature_qualities).unwrap_or(mongodb::bson::Bson::Null),
                                                                "learning_status": status,
                                                                "persisted_at_ms": chrono::Utc::now().timestamp_millis(),
                                                            };
                                                            if let Err(error) = outcomes.update_one(
                                                                doc! { "decision_id": &sample.decision_id },
                                                                doc! { "$setOnInsert": outcome },
                                                                Some(UpdateOptions::builder().upsert(true).build()),
                                                            ).await {
                                                                tracing::error!(error=%error, decision_id=%sample.decision_id,
                                                                    "adaptive directional outcome persistence failed");
                                                                return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                                                                    "error":"adaptive directional outcome persistence failed",
                                                                    "event_persisted":false,
                                                                    "decision_generated":false,
                                                                    "retryable":true
                                                                })));
                                                            }
                                                            let stored = match outcomes.find_one(doc! { "decision_id": &sample.decision_id }, None).await {
                                                                Ok(Some(value)) => value,
                                                                Ok(None) => return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                                                                    "error":"adaptive directional outcome read-back was missing",
                                                                    "event_persisted":false,
                                                                    "decision_generated":false,
                                                                    "retryable":true
                                                                }))),
                                                                Err(error) => {
                                                                    tracing::error!(error=%error, decision_id=%sample.decision_id,
                                                                        "adaptive directional outcome read-back failed");
                                                                    return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                                                                        "error":"adaptive directional outcome read-back failed",
                                                                        "event_persisted":false,
                                                                        "decision_generated":false,
                                                                        "retryable":true
                                                                    })));
                                                                }
                                                            };
                                                            let edge_identity_matches = match sample.edge_id.as_deref() {
                                                                Some(edge_id) => stored.get_str("edge_id").ok() == Some(edge_id),
                                                                None => matches!(stored.get("edge_id"), Some(mongodb::bson::Bson::Null)),
                                                            };
                                                            let source_event_identity_matches = if event.price.is_some() {
                                                                stored.get_str("source_event_id").ok() == Some(event.event_id.as_str())
                                                            } else {
                                                                matches!(stored.get("source_event_id"), Some(mongodb::bson::Bson::Null))
                                                            };
                                                            let feature_values_match = stored.get("feature_values")
                                                                == mongodb::bson::to_bson(&sample.feature_values).ok().as_ref();
                                                            let feature_qualities_match = stored.get("feature_qualities")
                                                                == mongodb::bson::to_bson(&sample.feature_qualities).ok().as_ref();
                                                            if !edge_identity_matches
                                                                || !source_event_identity_matches
                                                                || !feature_values_match
                                                                || !feature_qualities_match
                                                                || stored.get_i64("decision_ts_ms").ok() != Some(sample.decision_ts_ms)
                                                                || stored.get_i64("label_horizon_ms").ok() != Some(sample.label_due_at_ms.saturating_sub(sample.decision_ts_ms))
                                                                || stored.get_i64("outcome_available_at_ms").ok() != Some(label_available_at_ms)
                                                                || stored.get_f64("reference_price").ok() != Some(sample.reference_price)
                                                                || stored.get_f64("forward_price").ok() != Some(label_price)
                                                                || stored.get_f64("round_trip_cost_bps").ok() != Some(sample.round_trip_cost_bps)
                                                                || stored.get_f64("net_forward_return_bps").ok() != Some(net_bps)
                                                                || stored.get_str("source_venue").ok() != Some(event.venue.as_str())
                                                                || stored.get_str("decision_action").ok() != Some(sample.decision_action.as_str())
                                                                || stored.get_str("learning_status").ok() != Some(status) {
                                                                tracing::error!(decision_id=%sample.decision_id,
                                                                    "adaptive directional outcome replay conflicts with persisted evidence");
                                                                return (StatusCode::CONFLICT, Json(serde_json::json!({
                                                                    "error":"adaptive directional outcome conflicts with persisted evidence",
                                                                    "event_persisted":false,
                                                                    "decision_generated":false,
                                                                    "retryable":false
                                                                })));
                                                            }
                                                            if let Some(edge_id) = sample.edge_id.as_deref() {
                                                                let edge_update = edge_observations.update_one(
                                                                    doc! { "edge_id": edge_id, "event_time_ms": sample.decision_ts_ms },
                                                                    doc! { "$set": {
                                                                        "directional_decision_id": &sample.decision_id,
                                                                        "directional_outcome_status": "matured",
                                                                        "directional_label_due_at_ms": sample.label_due_at_ms,
                                                                        "directional_outcome_available_at_ms": label_available_at_ms,
                                                                        "directional_source_event_id": if event.price.is_some() { mongodb::bson::Bson::String(event.event_id.clone()) } else { mongodb::bson::Bson::Null },
                                                                        "directional_source_venue": &event.venue,
                                                                        "directional_label_horizon_ms": sample.label_due_at_ms.saturating_sub(sample.decision_ts_ms),
                                                                        "directional_price_source": price_source,
                                                                        "directional_decision_action": &sample.decision_action,
                                                                        "directional_reference_price": sample.reference_price,
                                                                        "directional_forward_price": label_price,
                                                                        "directional_gross_return_bps": gross_bps,
                                                                        "directional_round_trip_cost_bps": sample.round_trip_cost_bps,
                                                                        "directional_net_return_bps": net_bps,
                                                                        "directional_learning_target": target,
                                                                        "directional_feature_values": mongodb::bson::to_bson(&sample.feature_values).unwrap_or(mongodb::bson::Bson::Null),
                                                                        "directional_feature_qualities": mongodb::bson::to_bson(&sample.feature_qualities).unwrap_or(mongodb::bson::Bson::Null),
                                                                    }},
                                                                    None,
                                                                ).await;
                                                                match edge_update {
                                                                    Ok(result) if require_single_edge_outcome_match(result.matched_count).is_ok() => {}
                                                                    Ok(result) => {
                                                                        tracing::error!(matched_count=result.matched_count, edge_id,
                                                                            "matured directional label did not match exactly one edge observation");
                                                                        return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                                                                            "error":"matured directional label could not be attached to exactly one edge",
                                                                            "event_persisted":false,
                                                                            "decision_generated":false,
                                                                            "retryable":true
                                                                        })));
                                                                    }
                                                                    Err(error) => {
                                                                        tracing::error!(error=%error, edge_id,
                                                                            "matured directional edge label persistence failed");
                                                                        return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                                                                            "error":"matured directional edge label persistence failed",
                                                                            "event_persisted":false,
                                                                            "decision_generated":false,
                                                                            "retryable":true
                                                                        })));
                                                                    }
                                                                }
                                                                let hierarchy_collection = s.database.collection::<Document>("adaptive_vector_hierarchy_checkpoints");
                                                                if let Err(error) = crate::provider_feeder_adapter::mature_edge_outcome_for_workflows(
                                                                    &hierarchy_collection, &definition.instrument_id, &definition.venue_id,
                                                                    &format!("live:{}:{}", event.venue, event.symbol),
                                                                    edge_id, sample.decision_ts_ms, label_available_at_ms, target,
                                                                ).await {
                                                                    tracing::error!(error=%error, edge_id, decision_id=%sample.decision_id,
                                                                        "hierarchical feeder outcome maturity failed");
                                                                    return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                                                                        "error":"hierarchical feeder outcome maturity failed",
                                                                        "event_persisted":false,
                                                                        "decision_generated":false,
                                                                        "retryable":true
                                                                    })));
                                                                }

                                                            }
                                                        }
                                                    }
                                                }
                                                match crate::adaptive_mechanics::evaluate_adaptive_snapshot(
                                                    &schema, &learner, &adaptive_snapshot,
                                                    &crate::adaptive_mechanics::AdaptiveMechanicsConfig {
                                                        learned_weight: config.learned_weight,
                                                        live_weight: config.live_weight,
                                                        ..crate::adaptive_mechanics::AdaptiveMechanicsConfig::default()
                                                    },
                                                ) {
                                                    Ok(decision) => {
                                                        let mut edge_state = match crate::edge_lifecycle::advance_edge_with_calibration(
                                                            previous_edge.clone(), &adaptive_snapshot, &decision,
                                                            crate::adaptive_mechanics::AdaptiveMechanicsConfig::default().minimum_coverage,
                                                            &learner.temporal_calibration,
                                                        ) {
                                                            Ok(value) => value,
                                                            Err(error) => {
                                                                tracing::warn!(error, instrument_id=%definition.instrument_id,
                                                                    "adaptive edge lifecycle rejected observation");
                                                                return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                                                                    "error":"edge lifecycle state could not be advanced safely",
                                                                    "event_persisted":false,
                                                                    "decision_generated":false
                                                                })));
                                                            }
                                                        };
                                                        if let Some(previous) = previous_edge.as_ref().filter(|previous|
                                                            previous.schema_fingerprint == schema.schema_fingerprint
                                                                && (edge_state.superseded_transition.is_some()
                                                                    || (matches!(edge_state.lifecycle_status.as_str(), "EXPIRED" | "INVALIDATED")
                                                                        && !matches!(previous.lifecycle_status.as_str(), "EXPIRED" | "INVALIDATED")))) {
                                                            let timely = previous.decision_eligible_at_ms.is_some_and(|eligible|
                                                                previous.first_deterioration_at_ms.is_none_or(|deteriorated| eligible <= deteriorated));
                                                            let scale_outcomes = previous.scales.iter().map(|scale| (
                                                                scale.name.clone(),
                                                                timely && scale.maturity >= 0.5 && scale.confidence >= 0.35,
                                                            )).collect::<Vec<_>>();
                                                            if let Err(error) = learner.record_completed_edge(
                                                                previous.first_detectable_at_ms,
                                                                previous.first_mature_at_ms,
                                                                previous.peak_strength_at_ms,
                                                                event.ts_ms,
                                                                previous.maximum_strength,
                                                                if edge_state.superseded_transition.is_some() { 1.0 } else { edge_state.decay_progression },
                                                                previous.decision_eligible_at_ms,
                                                                previous.first_deterioration_at_ms,
                                                                &scale_outcomes,
                                                            ) {
                                                                tracing::error!(error, instrument_id=%definition.instrument_id,
                                                                    "causal temporal outcome calibration rejected edge completion");
                                                                return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                                                                    "error":"temporal outcome calibration rejected edge completion",
                                                                    "event_persisted":false,
                                                                    "decision_generated":false
                                                                })));
                                                            }
                                                            for scale in &mut edge_state.scales {
                                                                scale.completed_outcomes = learner.temporal_calibration
                                                                    .scale_completed_outcomes.get(&scale.name).copied().unwrap_or(0);
                                                                scale.successful_outcomes = learner.temporal_calibration
                                                                    .scale_timely_outcomes.get(&scale.name).copied().unwrap_or(0);
                                                            }
                                                        }
                                                        let edge_eligible = edge_state.execution_eligible(event.ts_ms);
                                                        market_mechanics_action = Some(if edge_eligible {
                                                            match decision.action.as_str() {
                                                                "buy" => "BUY",
                                                                "sell" => "SELL",
                                                                _ => "WAIT",
                                                            }.to_owned()
                                                        } else { "WAIT".to_owned() });
                                                        let mut decision_payload = serde_json::to_value(&decision).unwrap_or(serde_json::Value::Null);
                                                        decision_payload["edge_lifecycle"] = serde_json::to_value(&edge_state).unwrap_or(serde_json::Value::Null);
                                                        decision_payload["edge_execution_eligible"] = serde_json::Value::Bool(edge_eligible);
                                                        if !edge_eligible {
                                                            decision_payload["reason"] = serde_json::Value::String(
                                                                "edge lifecycle has not independently established decision eligibility".to_owned());
                                                        }
                                                        market_mechanics_decision = Some(decision_payload);
                                                        // Save the evaluated feature vector for delayed forward-return supervision.
                                                        // The label becomes usable only after the five-minute horizon is observable.
                                                        let reference_price = event.price.or_else(|| snapshot.last_price.filter(|price| {
                                                            price.is_finite() && *price > 0.0
                                                                && snapshot.last_price_ts_ms.is_some_and(|timestamp|
                                                                    timestamp <= event.ts_ms && event.ts_ms.saturating_sub(timestamp) <= 30_000)
                                                        }));
                                                        if decision.evidence_readiness.ready
                                                            && adaptive_snapshot.spread_bps.is_some()
                                                            && adaptive_snapshot.spread_age_ms.is_some_and(|age| (0..=30_000).contains(&age))
                                                        {
                                                            if let Some(reference_price) = reference_price {
                                                                let label_horizon_ms = crate::adaptive_mechanics::ADAPTIVE_WINDOW_DURATION_MS
                                                                    .saturating_mul(decision.temporal.decision_horizon_windows.clamp(1, 288) as i64);
                                                                if let Err(error) = learner.record_directional_decision(
                                                                    &schema, &adaptive_snapshot, &decision, &edge_state.edge_id, reference_price,
                                                                    label_horizon_ms,
                                                                ) {
                                                                    tracing::warn!(error, instrument_id=%definition.instrument_id,
                                                                        "adaptive directional decision sample rejected");
                                                                    market_mechanics_action = Some("WAIT".to_owned());
                                                                } else if edge_eligible {
                                                                    let hierarchy_collection = s.database.collection::<Document>("adaptive_vector_hierarchy_checkpoints");
                                                                    match crate::provider_feeder_adapter::queue_edge_outcome_for_observed_workflows(
                                                                        &hierarchy_collection, &definition.instrument_id, &definition.venue_id,
                                                                        &format!("live:{}:{}", event.venue, event.symbol),
                                                                        event.ts_ms, &edge_state.edge_id,
                                                                    ).await {
                                                                        Ok(queued) if queued > 0 => {
                                                                             if let Some(payload) = market_mechanics_decision.as_mut() {
                                                                                 payload["hierarchy_outcome_queued_workflows"] = serde_json::json!(queued);
                                                                             }

                                                                         }
                                                                         Ok(_) => {
                                                                            tracing::warn!(instrument_id=%definition.instrument_id, edge_id=%edge_state.edge_id,
                                                                                "eligible edge has no provider hierarchy checkpoint to supervise");
                                                                            market_mechanics_action = Some("WAIT".to_owned());
                                                                        }
                                                                        Err(error) => {
                                                                            tracing::error!(error=%error, edge_id=%edge_state.edge_id,
                                                                                "hierarchical feeder outcome queue failed");
                                                                            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                                                                                "error":"hierarchical feeder outcome queue failed",
                                                                                "event_persisted":false,
                                                                                "decision_generated":false,
                                                                                "retryable":true
                                                                            })));
                                                                        }
                                                                    }
                                                                }
                                                            }
                                                        }
                                                        // Evaluate first, then learn from every completed window.
                                                        // Missing coordinates remain None; a failed Mongo write leaves
                                                        // the old checkpoint authoritative.
                                                        {
                                                            if let Err(error) = learner.observe_window(
                                                                &schema, &adaptive_snapshot,
                                                            ) {
                                                                tracing::warn!(error=%error,
                                                                    instrument_id=%definition.instrument_id,
                                                                    "adaptive live observation rejected");
                                                                market_mechanics_action = Some("WAIT".to_owned());
                                                                market_mechanics_decision = Some(serde_json::json!({
                                                                    "action":"neutral",
                                                                    "reason":"adaptive learner could not accept the completed provider window",
                                                                    "schema_fingerprint":schema.schema_fingerprint
                                                                }));
                                                            } else {
                                                                match mongodb::bson::to_document(&learner) {
                                                                    Ok(learner_doc) => {
                                                                        let update = doc! { "$set": {
                                                                            "instrument_id": &definition.instrument_id,
                                                                            "venue_id": &definition.venue_id,
                                                                            "schema_fingerprint": &schema.schema_fingerprint,
                                                                            "schema": mongodb::bson::to_bson(&schema).unwrap_or(mongodb::bson::Bson::Null),
                                                                            "learner": learner_doc,
                                                                            "edge_lifecycle": mongodb::bson::to_document(&edge_state).unwrap_or_default(),
                                                                            "updated_at_ms": event.ts_ms,
                                                                        }};
                                                                        let edge_events: Collection<Document> = s.database.collection("adaptive_edge_lifecycle_events");
                                                                        let edge_event_index = mongodb::IndexModel::builder()
                                                                            .keys(doc! { "edge_id": 1_i32, "event_time_ms": 1_i32, "to": 1_i32 })
                                                                            .options(mongodb::options::IndexOptions::builder().unique(true).build())
                                                                            .build();
                                                                        if let Err(error) = edge_events.create_index(edge_event_index, None).await {
                                                                            tracing::error!(error=%error, "edge lifecycle event index unavailable");
                                                                            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                                                                                "error":"edge lifecycle event idempotency index unavailable",
                                                                                "event_persisted":false,
                                                                                "decision_generated":false
                                                                            })));
                                                                        } else {
                                                                            if let (Some(previous_edge_id), Some(transition)) =
                                                                                (edge_state.supersedes_edge_id.as_ref(), edge_state.superseded_transition.as_ref()) {
                                                                                let old_filter = doc! {
                                                                                    "edge_id": previous_edge_id,
                                                                                    "event_time_ms": transition.event_time_ms,
                                                                                    "to": "INVALIDATED",
                                                                                };
                                                                                let old_event = doc! {
                                                                                    "edge_id": previous_edge_id,
                                                                                    "superseded_by_edge_id": &edge_state.edge_id,
                                                                                    "instrument_id": &edge_state.instrument_id,
                                                                                    "venue_id": &edge_state.venue_id,
                                                                                    "schema_fingerprint": &edge_state.schema_fingerprint,
                                                                                    "from": &transition.from,
                                                                                    "to": &transition.to,
                                                                                    "event_time_ms": transition.event_time_ms,
                                                                                    "reason": &transition.reason,
                                                                                };
                                                                                if let Err(error) = edge_events.update_one(
                                                                                    old_filter, doc! { "$setOnInsert": old_event },
                                                                                    Some(UpdateOptions::builder().upsert(true).build()),
                                                                                ).await {
                                                                                    tracing::error!(error=%error, edge_id=%previous_edge_id,
                                                                                        "superseded edge invalidation persistence failed");
                                                                                    return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                                                                                        "error":"superseded edge invalidation persistence failed",
                                                                                        "event_persisted":false,
                                                                                        "decision_generated":false,
                                                                                        "retryable":true
                                                                                    })));
                                                                                }
                                                                            }
                                                                            for transition in &edge_state.transitions {
                                                                                let event_filter = doc! {
                                                                                    "edge_id": &edge_state.edge_id,
                                                                                    "event_time_ms": transition.event_time_ms,
                                                                                    "to": &transition.to,
                                                                                };
                                                                                let event_doc = doc! {
                                                                                    "edge_id": &edge_state.edge_id,
                                                                                    "generation": edge_state.generation as i64,
                                                                                    "instrument_id": &edge_state.instrument_id,
                                                                                    "venue_id": &edge_state.venue_id,
                                                                                    "schema_fingerprint": &edge_state.schema_fingerprint,
                                                                                    "from": &transition.from,
                                                                                    "to": &transition.to,
                                                                                    "event_time_ms": transition.event_time_ms,
                                                                                    "reason": &transition.reason,
                                                                                    "strength": edge_state.strength,
                                                                                    "maximum_strength": edge_state.maximum_strength,
                                                                                    "dominant_scale": &edge_state.dominant_scale,
                                                                                };
                                                                                if let Err(error) = edge_events.update_one(
                                                                                    event_filter, doc! { "$setOnInsert": event_doc },
                                                                                    Some(UpdateOptions::builder().upsert(true).build()),
                                                                                ).await {
                                                                                    tracing::error!(error=%error, edge_id=%edge_state.edge_id,
                                                                                        "edge lifecycle transition persistence failed");
                                                                                    return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                                                                                        "error":"edge lifecycle transition persistence failed",
                                                                                        "event_persisted":false,
                                                                                        "decision_generated":false,
                                                                                        "retryable":true
                                                                                    })));
                                                                                }
                                                                            }
                                                                        }
                                                                        let edge_observations: Collection<Document> = s.database.collection("adaptive_edge_observations");
                                                                        let observation_persisted = edge_observations.update_one(
                                                                                doc! { "edge_id": &edge_state.edge_id, "event_time_ms": edge_state.last_event_time_ms },
                                                                                doc! { "$setOnInsert": {
                                                                                    "edge_id": &edge_state.edge_id,
                                                                                    "generation": edge_state.generation as i64,
                                                                                    "instrument_id": &edge_state.instrument_id,
                                                                                    "venue_id": &edge_state.venue_id,
                                                                                    "schema_fingerprint": &edge_state.schema_fingerprint,
                                                                                    "model_version": &edge_state.model_version,
                                                                                    "relationship_fingerprint": &edge_state.relationship_fingerprint,
                                                                                    "event_time_ms": edge_state.last_event_time_ms,
                                                                                    "data_availability_status": &edge_state.data_availability_status,
                                                                                    "missed_observation_windows": edge_state.missed_observation_windows as i64,
                                                                                    "direction": &edge_state.direction,
                                                                                    "originating_scale": &edge_state.originating_scale,
                                                                                    "lifecycle_status": &edge_state.lifecycle_status,
                                                                                    "strength": edge_state.strength,
                                                                                    "maximum_strength": edge_state.maximum_strength,
                                                                                    "maturity": edge_state.maturity,
                                                                                    "decay_progression": edge_state.decay_progression,
                                                                                    "estimated_remaining_validity_windows": edge_state.estimated_remaining_validity_windows as i64,
                                                                                    "dominant_scale": &edge_state.dominant_scale,
                                                                                    "conflicting_scales": edge_state.conflicting_scales,
                                                                                    "scales": mongodb::bson::to_bson(&edge_state.scales).unwrap_or(mongodb::bson::Bson::Null),
                                                                                    "transitions": mongodb::bson::to_bson(&edge_state.transitions).unwrap_or(mongodb::bson::Bson::Null),
                                                                                    "decision_eligible_at_ms": mongodb::bson::to_bson(&edge_state.decision_eligible_at_ms).unwrap_or(mongodb::bson::Bson::Null),
                                                                                    "first_deterioration_at_ms": mongodb::bson::to_bson(&edge_state.first_deterioration_at_ms).unwrap_or(mongodb::bson::Bson::Null),
                                                                                    "expired_at_ms": mongodb::bson::to_bson(&edge_state.expired_at_ms).unwrap_or(mongodb::bson::Bson::Null),
                                                                                    "invalidated_at_ms": mongodb::bson::to_bson(&edge_state.invalidated_at_ms).unwrap_or(mongodb::bson::Bson::Null),
                                                                                    "outcome": mongodb::bson::Bson::Null,
                                                                                    "outcome_available_at_ms": mongodb::bson::Bson::Null,
                                                                                    "calibration_version": "qoin-temporal-calibration-v2",
                                                                                }},
                                                                                Some(UpdateOptions::builder().upsert(true).build()),
                                                                            ).await;
                                                                        if let Err(error) = observation_persisted {
                                                                            tracing::error!(error=%error, edge_id=%edge_state.edge_id,
                                                                                "edge lifecycle observation persistence failed");
                                                                            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                                                                                "error":"edge lifecycle observation persistence failed",
                                                                                "event_persisted":false,
                                                                                "decision_generated":false,
                                                                                "retryable":true
                                                                            })));
                                                                        }
                                                                        // Do not attach the shared instrument learner's timing
                                                                        // prediction to funded-account workers. Account-local
                                                                        // completed-window edge and outcome calibration must supply
                                                                        // their own prediction before the Live timing gate can pass.
                                                                        if let Some(previous) = previous_edge.as_ref().filter(|previous|
                                                            previous.schema_fingerprint == schema.schema_fingerprint
                                                                && (edge_state.superseded_transition.is_some()
                                                                    || (matches!(edge_state.lifecycle_status.as_str(), "EXPIRED" | "INVALIDATED")
                                                                        && !matches!(previous.lifecycle_status.as_str(), "EXPIRED" | "INVALIDATED")))) {
                                                                            let outcome = match (previous.decision_eligible_at_ms, previous.first_deterioration_at_ms) {
                                                                                (Some(eligible), Some(deteriorated)) if eligible <= deteriorated => "timely",
                                                                                (Some(_), None) => "timely",
                                                                                (Some(_), Some(_)) | (None, Some(_)) => "late",
                                                                                (None, None) => "unpromoted",
                                                                            };
                                                                            let mut outcome_fields = doc! {
                                                                                "outcome": outcome,
                                                                                "outcome_available_at_ms": event.ts_ms,
                                                                                "calibration_version": "qoin-temporal-calibration-v2",
                                                                            };
                                                                            if edge_state.superseded_transition.is_some() {
                                                                                outcome_fields.insert("lifecycle_status", "INVALIDATED");
                                                                                outcome_fields.insert("invalidated_at_ms", event.ts_ms);
                                                                                outcome_fields.insert("decay_progression", 1.0_f64);
                                                                            }
                                                                            match edge_observations.update_one(
                                                                                doc! { "edge_id": &previous.edge_id, "event_time_ms": previous.last_event_time_ms },
                                                                                doc! { "$set": outcome_fields },
                                                                                None,
                                                                            ).await {
                                                                                Ok(result) if require_single_edge_outcome_match(result.matched_count).is_ok() => {}
                                                                                Ok(result) => {
                                                                                    tracing::error!(matched_count=result.matched_count, edge_id=%previous.edge_id,
                                                                                        "completed edge outcome persistence did not match exactly one observation");
                                                                                    return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                                                                                        "error":"completed edge outcome persistence was not confirmed",
                                                                                        "event_persisted":false,
                                                                                        "decision_generated":false,
                                                                                        "retryable":true
                                                                                    })));
                                                                                }
                                                                                Err(error) => {
                                                                                    tracing::error!(error=%error, edge_id=%previous.edge_id,
                                                                                        "completed edge outcome persistence failed");
                                                                                    return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                                                                                        "error":"completed edge outcome persistence was not confirmed",
                                                                                        "event_persisted":false,
                                                                                        "decision_generated":false,
                                                                                        "retryable":true
                                                                                    })));
                                                                                }
                                                                            }
                                                                        }
                                                                        let mut write_filter = state_filter.clone();
                                                                        if is_new_checkpoint {
                                                                            write_filter.insert("checkpoint_revision", doc! { "$exists": false });
                                                                        } else {
                                                                            if has_checkpoint_revision {
                                                                                write_filter.insert("checkpoint_revision", checkpoint_revision);
                                                                            } else {
                                                                                write_filter.insert("$or", vec![
                                                                                    doc! { "checkpoint_revision": { "$exists": false } },
                                                                                    doc! { "checkpoint_revision": 0_i64 },
                                                                                ]);
                                                                            }
                                                                        }
                                                                        let next_checkpoint_revision = match checkpoint_revision.checked_add(1) {
                                                                            Some(value) => value,
                                                                            None => return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                                                                                "error":"adaptive checkpoint revision overflow",
                                                                                "event_persisted":false,
                                                                                "decision_generated":false
                                                                            }))),
                                                                        };
                                                                        let mut checkpoint_update = update;
                                                                        if let Ok(fields) = checkpoint_update.get_document_mut("$set") {
                                                                            fields.insert("checkpoint_revision", next_checkpoint_revision);
                                                                        } else {
                                                                            return (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({
                                                                                "error":"adaptive learner checkpoint update is invalid",
                                                                                "event_persisted":false,
                                                                                "decision_generated":false
                                                                            })));
                                                                        }
                                                                        let checkpoint_write = adaptive_states.update_one(
                                                                            write_filter,
                                                                            checkpoint_update,
                                                                            Some(UpdateOptions::builder().upsert(is_new_checkpoint).build()),
                                                                        ).await;
                                                                        let checkpoint_saved = match checkpoint_write {
                                                                            Ok(result) if is_new_checkpoint || result.matched_count == 1 => true,
                                                                            Ok(_) => {
                                                                                tracing::warn!(instrument_id=%definition.instrument_id,
                                                                                    expected_revision=checkpoint_revision,
                                                                                    "adaptive checkpoint changed concurrently; refusing stale overwrite");
                                                                                false
                                                                            }
                                                                            Err(error) => {
                                                                                tracing::error!(error=%error,
                                                                                    instrument_id=%definition.instrument_id,
                                                                                    "adaptive live learner checkpoint persistence failed");
                                                                                false
                                                                            }
                                                                        };
                                                                        if checkpoint_saved {
                                                                            let cache_key = format!("{}:{}", definition.venue_id, definition.native_symbol);
                                                                            if let Ok(mut cache) = s.adaptive_tick_cache.write() {
                                                                                if cache.len() >= 512 && !cache.contains_key(&cache_key) {
                                                                                    if let Some(oldest_key) = cache.iter()
                                                                                        .min_by_key(|(_, value)| value.updated_at_ms)
                                                                                        .map(|(key, _)| key.clone()) {
                                                                                        cache.remove(&oldest_key);
                                                                                    }
                                                                                }
                                                                                cache.insert(cache_key, crate::models::AdaptiveTickCacheEntry {
                                                                                    instrument_id: definition.instrument_id.clone(),
                                                                                    venue_id: definition.venue_id.clone(),
                                                                                    profile: profile.clone(),
                                                                                    schema: schema.clone(),
                                                                                    learner: learner.clone(),
                                                                                    updated_at_ms: event.ts_ms,
                                                                                    last_tick_event_time_ms: 0,
                                                                                    checkpoint_updated_at_ms: event.ts_ms,
                                                                                    cache_loaded_at_ms: event.ts_ms,
                                                                                });
                                                                            }
                                                                        }
                                                                        if !checkpoint_saved {
                                                                            market_mechanics_action = Some("WAIT".to_owned());
                                                                            market_mechanics_decision = Some(serde_json::json!({
                                                                                "action":"neutral",
                                                                                "reason":"adaptive learner checkpoint could not be persisted safely",
                                                                                "schema_fingerprint":schema.schema_fingerprint
                                                                            }));
                                                                        }
                                                                    }
                                                                    Err(error) => {
                                                                        tracing::error!(error=%error,
                                                                            "adaptive live learner serialization failed");
                                                                        market_mechanics_action = Some("WAIT".to_owned());
                                                                    }
                                                                }
                                                            }
                                                        }
                                                    }
                                                    Err(error) => {
                                                        tracing::warn!(error=%error,
                                                            instrument_id=%definition.instrument_id,
                                                            "adaptive live mechanics evaluation failed closed");
                                                        market_mechanics_action = Some("WAIT".to_owned());
                                                    }
                                                }
                                            }
                                        }
                                        Err(error) => {
                                            tracing::warn!(error=%error,
                                                instrument_id=%definition.instrument_id,
                                                "adaptive live feature extraction failed closed");
                                            market_mechanics_action = Some("WAIT".to_owned());
                                        }
                                    }
                                }
                                if let Some(asset_class) = crate::asset_universe::AssetClass::from_market_class(definition.market_class) {
                                    let key = crate::asset_universe::InstrumentKey::new(
                                        asset_class, &definition.venue_id, &definition.native_symbol,
                                    );
                                    if let Ok(key) = key {
                                        // Legacy portfolio-weight diagnostics retain seven slots;
                                        // missing positions are neutral and never gate adaptive discovery.
                                        let activations = std::array::from_fn(|index|
                                            shadow.feature_trace.get(index)
                                                .map(|feature| feature.normalized_value.tanh())
                                                .unwrap_or(0.0));
                                        let engine_contributions = std::array::from_fn(|index|
                                            shadow.feature_trace.get(index)
                                                .map(|feature| feature.directional_contribution.tanh())
                                                .unwrap_or(0.0));
                                        let quality_gates_passed = shadow.diagnostics.spread_present
                                            && shadow.diagnostics.spread_within_limit
                                            && shadow.diagnostics.spread_fresh;
                                        let update = crate::asset_universe::WeightUpdate {
                                            key,
                                            activations,
                                            engine_contributions,
                                            evidence_quality: if quality_gates_passed {
                                                snapshot.state_quality.clamp(0.0, 1.0)
                                            } else { 0.0 },
                                            updated_at_ms: event.ts_ms,
                                        };
                                        match s.weight_book.update(update) {
                                            Ok(weight_state) => {
                                                if let Err(error) = crate::asset_universe::persist_weight_state(
                                                    &s.instrument_weight_states, &weight_state,
                                                ).await {
                                                    tracing::error!(error=%error,venue=%event.venue,symbol=%event.symbol,
                                                        "instrument weight state persistence failed");
                                                }
                                                // Persist the latest authoritative seven-force signal per canonical
                                                // instrument. This is raw decision evidence only: cost, venue,
                                                // portfolio-risk and execution checks still gate Archive promotion.
                                                let signal_snapshots: Collection<Document> = s.database.collection("market_signal_snapshots");
                                                let signal_history: Collection<Document> = s.database.collection("market_signal_history");
                                                match mongodb::bson::to_document(shadow) {
                                                    Ok(mut signal_document) => {
                                                        signal_document.remove("_id");
                                                        // Market-signal snapshots are consumed downstream. Publish the
                                                        // adaptive decision as their strategy output; retain the old
                                                        // seven-force values only as explicitly named diagnostics.
                                                        signal_document.insert("legacy_shadow_decision", &shadow.action);
                                                        signal_document.insert("legacy_shadow_score", shadow.score);
                                                        signal_document.insert("strategy_version", "adaptive-mechanics-v1");
                                                        signal_document.insert("model_version", "adaptive-mechanics-v1");
                                                        signal_document.insert("decision", market_mechanics_action.as_deref().unwrap_or("WAIT"));
                                                        signal_document.insert("action", match market_mechanics_action.as_deref() {
                                                            Some("BUY") => "buy",
                                                            Some("SELL") => "sell",
                                                            _ => "wait",
                                                        });
                                                        signal_document.insert("adaptive_mechanics", market_mechanics_decision.as_ref()
                                                            .and_then(|value| mongodb::bson::to_bson(value).ok())
                                                            .unwrap_or(mongodb::bson::Bson::Null));
                                                        signal_document.insert(
                                                            "evidence_readiness",
                                                            mongodb::bson::to_bson(&evidence_readiness_from_adaptive_decision(
                                                                market_mechanics_decision.as_ref(),
                                                            )).unwrap_or(mongodb::bson::Bson::Null),
                                                        );
                                                        if let Some(adaptive) = market_mechanics_decision.as_ref() {
                                                            for field in [
                                                                "score", "feature_names", "feature_values", "availability",
                                                                "coverage", "attention", "learned_relationships",
                                                                "attended_features", "directional_contributions",
                                                                "directional_weights", "directional_weight_observations",
                                                                "directional_outcomes_matured",
                                                                "reason", "schema_fingerprint", "temporal",
                                                                "edge_lifecycle", "edge_execution_eligible",
                                                                "evidence_readiness",
                                                            ] {
                                                                if let Some(value) = adaptive.get(field) {
                                                                    if let Ok(value) = mongodb::bson::to_bson(value) {
                                                                        signal_document.insert(field, value);
                                                                    }
                                                                }
                                                            }
                                                        }
                                                        signal_document.insert("instrument_id", &definition.instrument_id);
                                                        signal_document.insert("market_class", mongodb::bson::to_bson(&definition.market_class).unwrap_or(mongodb::bson::Bson::Null));
                                                        signal_document.insert("venue_id", &definition.venue_id);
                                                        signal_document.insert("native_symbol", &definition.native_symbol);
                                                        signal_document.insert("event_id", &event.event_id);
                                                        signal_document.insert("event_ts_ms", event.ts_ms);
                                                        signal_document.insert("received_at_ms", received_at_ms);
                                                        signal_document.insert("data_quality", snapshot.state_quality.clamp(0.0, 1.0));
                                                        signal_document.insert("weight_observations", weight_state.observations as i64);
                                                        signal_document.insert("weight_direction", weight_state.direction as i32);
                                                        signal_document.insert("weight_magnitude", weight_state.magnitude);
                                                        signal_document.insert("weight_evidence_quality", weight_state.evidence_quality);
                                                        signal_document.insert("validation_state", "awaiting_cost_and_risk_validation");
                                                        signal_document.insert("execution_authorized", false);

                                                        // The latest-signal document is mutable. Keep an immutable source
                                                        // record for every provider event and point the latest document at it.
                                                        let history_filter = doc! {
                                                            "venue_id": &definition.venue_id,
                                                            "native_symbol": &definition.native_symbol,
                                                            "strategy_version": "adaptive-mechanics-v1",
                                                            "event_id": &event.event_id
                                                        };
                                                        let mut history_document = signal_document.clone();
                                                        history_document.insert("created_at", mongodb::bson::DateTime::from_millis(received_at_ms));
                                                        let history_write = signal_history.update_one(
                                                            history_filter.clone(),
                                                            doc! { "$setOnInsert": history_document },
                                                            Some(UpdateOptions::builder().upsert(true).build()),
                                                        ).await;
                                                        match history_write {
                                                            Ok(_) => match signal_history.find_one(history_filter, None).await {
                                                                Ok(Some(history)) => match history.get("_id").cloned() {
                                                                    Some(source_signal_id) => {
                                                                        signal_document.insert("source_signal_id", source_signal_id);
                                                                        let options = UpdateOptions::builder().upsert(true).build();
                                                                        let snapshot_filter = doc! {
                                                                            "venue_id": &definition.venue_id,
                                                                            "native_symbol": &definition.native_symbol,
                                                                            "strategy_version": "adaptive-mechanics-v1"
                                                                        };
                                                                        let snapshot_update = doc! { "$set": signal_document };
                                                                        if let Err(error) = signal_snapshots.update_one(
                                                                            snapshot_filter.clone(),
                                                                            snapshot_update.clone(),
                                                                            Some(options),
                                                                        ).await {
                                                                            if error.to_string().contains("E11000") {
                                                                                if let Err(retry_error) = signal_snapshots.update_one(
                                                                                    snapshot_filter, snapshot_update, None,
                                                                                ).await {
                                                                                    tracing::warn!(error=%retry_error,venue=%event.venue,symbol=%event.symbol,
                                                                                        "latest market signal snapshot duplicate-key retry failed");
                                                                                }
                                                                            } else {
                                                                                tracing::warn!(error=%error,venue=%event.venue,symbol=%event.symbol,
                                                                                    "latest market signal snapshot persistence failed");
                                                                            }
                                                                        }
                                                                    }
                                                                    None => tracing::warn!(venue=%event.venue,symbol=%event.symbol,
                                                                        "immutable market signal history row has no id"),
                                                                },
                                                                Ok(None) => tracing::warn!(venue=%event.venue,symbol=%event.symbol,
                                                                    "immutable market signal history row was not readable after upsert"),
                                                                Err(error) => tracing::warn!(error=%error,venue=%event.venue,symbol=%event.symbol,
                                                                    "immutable market signal history lookup failed"),
                                                            },
                                                            Err(error) => tracing::warn!(error=%error,venue=%event.venue,symbol=%event.symbol,
                                                                "immutable market signal history persistence failed; latest snapshot was not advanced"),
                                                        }
                                                    }
                                                    Err(error) => tracing::warn!(error=%error,venue=%event.venue,symbol=%event.symbol,
                                                        "market signal snapshot serialization failed"),
                                                }
                                            }
                                            Err(error) => tracing::warn!(error=%error,venue=%event.venue,symbol=%event.symbol,
                                                "instrument weight update rejected"),
                                        }
                                    }
                                }
                            }
                            Ok(_) => tracing::warn!(venue=%event.venue,symbol=%event.symbol,
                                "invalid canonical instrument definition; weight update skipped"),
                            Err(error) => tracing::warn!(error=%error,venue=%event.venue,symbol=%event.symbol,
                                "canonical instrument definition could not be decoded; weight update skipped"),
                        }
                    }
                    Ok(None) => {}
                    Err(error) => tracing::warn!(error=%error,venue=%event.venue,symbol=%event.symbol,
                        "canonical instrument lookup failed; weight update skipped"),
                }
            }
            let peers = match s.memory.read() {
                Ok(memory) => {
                    let mut peers = memory.values()
                        .filter(|peer| peer.venue == event.venue && peer.symbol != event.symbol)
                        .cloned().collect::<Vec<_>>();
                    peers.sort_by(|left, right| right.last_price_ts_ms.cmp(&left.last_price_ts_ms)
                        .then_with(|| left.symbol.cmp(&right.symbol)));
                    peers.truncate(50);
                    peers
                }
                Err(_) => Vec::new(),
            };
            if let Some(vector) = market_vector::build_market_vector(
                &event, &snapshot, shadow, received_at_ms, &peers,
            ) {
                let decision_id = crate::state_paced::deterministic_decision_id(
                    &session.session_id, &session.symbol, window_end_ms,
                    crate::state_paced::DEFAULT_MODEL_VERSION,
                );
                let previous_adaptive = session.adaptive_state.clone();
                match adaptive_learning::update_adaptive_state_memory(
                    &mut session.adaptive_state,
                    &vector,
                    &decision_id,
                    event.price.filter(|_| event.event_type == "trade"),
                    event.event_type == "trade",
                    shadow.score,
                ) {
                    Ok(value) => adaptive_v2 = serde_json::to_value(value).unwrap_or_else(|_| {
                        serde_json::json!({"status":"serialization_failed","mode":"checkpoint_memory"})
                    }),
                    Err(error) => {
                        session.adaptive_state = previous_adaptive;
                        tracing::warn!(error=%error,symbol=%event.symbol,
                            "adaptive V2 in-memory update unavailable; state-paced live decision remains authoritative");
                        adaptive_v2 = serde_json::json!({"status":"shadow_unavailable","mode":"checkpoint_memory"});
                    }
                }
                match mongodb::bson::to_document(&vector) {
                    Ok(mut vector_document) => {
                        vector_document.insert("stored_at", mongodb::bson::DateTime::from_millis(received_at_ms));
                        let vector_id = vector.vector_id.clone();
                        match s.market_vectors.update_one(
                            doc! { "vector_id": &vector_id },
                            doc! { "$setOnInsert": vector_document },
                            Some(UpdateOptions::builder().upsert(true).build()),
                        ).await {
                            Ok(_) => market_vector_persisted = true,
                            Err(error) => tracing::error!(error=%error, venue=%event.venue,
                                symbol=%event.symbol, vector_id=%vector_id,
                                "market vector MongoDB persistence failed"),
                        }
                    }
                    Err(error) => tracing::error!(error=%error, venue=%event.venue,
                        symbol=%event.symbol, "market vector BSON serialization failed"),
                }
                market_vector_value = serde_json::to_value(vector).ok();
            }
        }

        // Provider-backed adaptive decisions own schema coverage,
        // relationship uncertainty and evidence-readiness gates. The legacy
        // seven-dimensional diagnostic ring remains a count-based state check.
        let hold_reason = if market_mechanics_decision.is_some() {
            None
        } else if valid_windows < config.min_valid_windows || combined_state.len() != 7 {
            Some("insufficient_state")
        } else {
            None
        };

        if let Some(reason) = hold_reason {
            decision_json = serde_json::json!({
                "decision":"WAIT","action":"wait","reason":reason,
                "model_version":"qoin-seven-force-vector-v1",
                "window_start_ms":window_start_ms,"window_end_ms":window_end_ms,
                "valid_windows":valid_windows,"required_valid_windows":config.min_valid_windows,
                "combined_state":combined_state,"adaptive_v2":adaptive_v2,
                "market_mechanics":market_mechanics_decision.clone().unwrap_or(serde_json::Value::Null),
                "market_mechanics_gate":market_mechanics_action.as_deref().unwrap_or("WAIT")
            });
        } else {
            let legacy_component = |index: usize| combined_state.get(index).copied().unwrap_or(0.0);
            let combined_observation = ForceObservation {
                ofi: legacy_component(0),
                liquidity: legacy_component(1),
                volatility: legacy_component(2),
                funding: legacy_component(3),
                open_interest_change: legacy_component(4),
                liquidation_pressure: legacy_component(5),
                basis: legacy_component(6),
                spread_bps: observation.spread_bps,
                spread_age_ms: observation.spread_age_ms,
            };
            match decide_signal(combined_observation, &s.signal_config, false) {
                Ok(learned_signal) => {
                    learned_signal_for_exit = Some(learned_signal.clone());
                    if let Some(live_signal) = shadow_signal.as_ref() {
                        let (mut signal, trace) = match crate::state_paced::weighted_entry_signal(
                            &learned_signal,
                            live_signal,
                            &s.signal_config,
                            config,
                        ) {
                            Ok(value) => value,
                            Err(error) => {
                                tracing::error!(error=%error,symbol=%event.symbol,
                                    "state-paced weighted entry evaluation failed");
                                return (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({
                                    "error":"weighted entry evaluation failed",
                                    "event_persisted":false,"checkpoint_persisted":false
                                })));
                            }
                        };
                        // Adaptive Mechanics is the directional authority. The
                        // legacy seven-force calculation remains only as a temporary
                        // compatibility shell for the existing risk/position record
                        // contract; it cannot veto or reverse an adaptive direction.
                        let adaptive = market_mechanics_decision.as_ref()
                            .and_then(|value| serde_json::from_value::<
                                crate::adaptive_mechanics::AdaptiveMechanicsDecision
                            >(value.clone()).ok());
                        let adaptive_action = market_mechanics_action.as_deref().unwrap_or("WAIT");
                        if let Some(adaptive) = adaptive {
                            signal.decision = match adaptive_action {
                                "BUY" => qoin_vector_engine::Decision::Buy,
                                "SELL" => qoin_vector_engine::Decision::Sell,
                                _ => qoin_vector_engine::Decision::Wait,
                            };
                            signal.action = match signal.decision {
                                qoin_vector_engine::Decision::Buy => "buy",
                                qoin_vector_engine::Decision::Sell => "sell",
                                _ => "wait",
                            }.to_owned();
                            signal.score = adaptive.score;
                            signal.alignment = adaptive.score.abs();
                            signal.active_force_count = adaptive.availability.iter()
                                .filter(|available| **available).count();
                            signal.strategy_version = "adaptive-mechanics-v1".to_owned();
                            signal.config_fingerprint = adaptive.schema_fingerprint.clone();
                            signal.reject_reason = (signal.decision == qoin_vector_engine::Decision::Wait)
                                .then_some(qoin_vector_engine::RejectReason::Misaligned);
                            signal.rationale = adaptive.reason.clone();
                            signal.feature_names = adaptive.feature_names.clone();
                            signal.raw_inputs = adaptive.feature_names.iter().enumerate()
                                .filter_map(|(index, key)| adaptive.feature_values.get(index)
                                    .and_then(|value| *value).map(|value| (key.clone(), value)))
                                .collect();
                            signal.features = signal.raw_inputs.clone();
                            signal.attention = adaptive.attention.clone();
                            signal.attend = adaptive.attention.clone();
                            signal.attended_features = adaptive.attended_features.clone();
                            signal.decision_vector = [adaptive.score.max(0.0), (-adaptive.score).max(0.0)];
                            signal.pulse = signal.decision_vector;
                            signal.magnitude = adaptive.score.abs();
                            signal.interaction_contribution = 0.0;
                            signal.feature_trace = adaptive.feature_names.iter().enumerate()
                                .map(|(index, name)| {
                                    let value = adaptive.feature_values.get(index)
                                        .and_then(|value| *value).unwrap_or(0.0);
                                    let attended = adaptive.attended_features.get(index).copied().unwrap_or(0.0);
                                    let contribution = adaptive.directional_contributions.get(index).copied().unwrap_or(0.0);
                                    let directional_weight = if attended.abs() > f64::EPSILON {
                                        contribution / attended
                                    } else { 0.0 };
                                    qoin_vector_engine::FeatureTrace {
                                        name: name.clone(),
                                        raw_value: value,
                                        transform: "adaptive_provider_normalized".to_owned(),
                                        scale: 1.0,
                                        normalized_value: value,
                                        clamped_value: value,
                                        selected: adaptive.availability.get(index).copied().unwrap_or(false),
                                        attended_value: attended,
                                        bullish_weight: if directional_weight > 0.0 { directional_weight } else { 0.0 },
                                        bearish_weight: if directional_weight < 0.0 { -directional_weight } else { 0.0 },
                                        bullish_weighted_term: contribution.max(0.0),
                                        bearish_weighted_term: (-contribution).max(0.0),
                                        directional_weight,
                                        directional_contribution: contribution,
                                        interaction_contribution: attended - value,
                                    }
                                }).collect();
                        } else {
                            signal.decision = qoin_vector_engine::Decision::Wait;
                            signal.action = "wait".to_owned();
                            signal.reject_reason = Some(qoin_vector_engine::RejectReason::Misaligned);
                            signal.rationale = "WAIT: adaptive provider decision is unavailable.".to_owned();
                        }
                        decision_json = serde_json::to_value(&signal).unwrap_or_default();
                        if let Err(error) = crate::state_paced::normalize_bson_json_numbers(&mut decision_json) {
                            tracing::error!(error=%error,symbol=%event.symbol,
                                "state-paced vector trace contains an integer outside BSON range");
                            return (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({
                                "error":"vector trace is not BSON-compatible",
                                "event_persisted":false,"checkpoint_persisted":false
                            })));
                        }
                        if let Some(object) = decision_json.as_object_mut() {
                            object.insert("window_start_ms".into(), serde_json::json!(window_start_ms));
                            object.insert("window_end_ms".into(), serde_json::json!(window_end_ms));
                            object.insert("valid_windows".into(), serde_json::json!(valid_windows));
                            object.insert("combined_state".into(), serde_json::json!(combined_state));
                            object.insert("adaptive_v2".into(), adaptive_v2.clone());
                            object.insert("state_paced_entry".into(), serde_json::to_value(&trace).unwrap_or_default());
                            object.insert("market_mechanics".into(),
                                market_mechanics_decision.clone().unwrap_or(serde_json::Value::Null));
                            object.insert("market_mechanics_gate".into(),
                                serde_json::json!(market_mechanics_action.as_deref().unwrap_or("WAIT")));
                        }
                        entry_trace = Some(trace);
                        // Model-driven position exits consume the same adaptive
                        // directional signal used for entry, never the legacy shadow.
                        if market_mechanics_decision.is_some() {
                            learned_signal_for_exit = Some(signal.clone());
                        }
                        actual_signal = Some(signal);
                        if let (Some(risk), Some(daily_loss_bps)) =
                            (config.position_risk.as_ref(), daily_realized_loss_bps)
                        {
                            if daily_loss_bps.is_finite()
                                && daily_loss_bps > -risk.max_daily_loss_bps
                                && hard_risk_exit.is_none()
                            {
                                let open_position = match crate::state_paced::load_open_position(
                                    &s.positions,
                                    &session.session_id,
                                )
                                .await
                                {
                                    Ok(value) => value,
                                    Err(error) => {
                                        tracing::error!(error=%error,session_id=%session.session_id,
                                            "open position lookup failed before entry");
                                        return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                                            "error":"open position lookup unavailable"
                                        })));
                                    }
                                };
                                if open_position.is_none() {
                                    if let (Some(entry_signal), Some(mark_price)) = (
                                        actual_signal.as_ref(),
                                        market_event_mark_price(&event),
                                    ) {
                                        let entry_windows =
                                            session.ring.windows.iter().cloned().collect::<Vec<_>>();
                                        if let Some(adaptive) = market_mechanics_decision.as_ref() {
                                            let feature_keys = adaptive.get("feature_names")
                                                .and_then(serde_json::Value::as_array)
                                                .map(|items| items.iter().filter_map(serde_json::Value::as_str)
                                                    .map(str::to_owned).collect::<Vec<_>>()).unwrap_or_default();
                                            let feature_values = adaptive.get("feature_values")
                                                .and_then(serde_json::Value::as_array)
                                                .map(|items| items.iter().map(serde_json::Value::as_f64).collect::<Vec<_>>())
                                                .unwrap_or_default();
                                            let contributions = adaptive.get("directional_contributions")
                                                .and_then(serde_json::Value::as_array)
                                                .map(|items| items.iter().filter_map(serde_json::Value::as_f64).collect::<Vec<_>>())
                                                .unwrap_or_default();
                                            let fingerprint = adaptive.get("schema_fingerprint")
                                                .and_then(serde_json::Value::as_str).unwrap_or_default();
                                            let observed_at_ms = adaptive.get("event_time_cutoff_ms")
                                                .and_then(serde_json::Value::as_i64).unwrap_or(window_end_ms.saturating_sub(1));
                                            if feature_keys.is_empty()
                                                || feature_values.len() != feature_keys.len()
                                                || feature_values.iter().any(Option::is_none)
                                                || contributions.len() != feature_keys.len()
                                                || fingerprint.is_empty()
                                            {
                                                tracing::warn!(session_id=%session.session_id,
                                                    "adaptive position rejected: incomplete schema-native entry evidence");
                                            } else {
                                                let values = feature_values.into_iter().flatten().collect::<Vec<_>>();
                                                let snapshot = crate::state_paced::DynamicPositionWindow {
                                                    schema_fingerprint: fingerprint.to_owned(),
                                                    dimension_count: feature_keys.len(),
                                                    feature_keys,
                                                    feature_values: values.iter().copied().map(Some).collect(),
                                                    directional_contributions: contributions,
                                                    window_start_ms: window_end_ms.saturating_sub(config.window_ms),
                                                    window_end_ms,
                                                    observed_at_ms: observed_at_ms.clamp(
                                                        window_end_ms.saturating_sub(config.window_ms),
                                                        window_end_ms.saturating_sub(1),
                                                    ),
                                                };
                                                let position = crate::state_paced::DynamicPositionRecord {
                                                    position_id: crate::state_paced::deterministic_position_id(
                                                        &session.session_id, window_end_ms, "adaptive-mechanics-v1",
                                                    ),
                                                    session_id: session.session_id.clone(),
                                                    venue: session.venue.clone(),
                                                    symbol: session.symbol.clone(),
                                                    status: crate::state_paced::PositionStatus::Open,
                                                    side: match entry_signal.decision {
                                                        qoin_vector_engine::Decision::Buy => crate::state_paced::PositionSide::Long,
                                                        qoin_vector_engine::Decision::Sell => crate::state_paced::PositionSide::Short,
                                                        _ => crate::state_paced::PositionSide::Long,
                                                    },
                                                    execution_mode: "decision_only".to_owned(),
                                                    entry_price: mark_price,
                                                    last_mark_price: mark_price,
                                                    size: risk.position_size,
                                                    entry_score: entry_signal.score,
                                                    schema_fingerprint: fingerprint.to_owned(),
                                                    entry_features: values,
                                                    entry_snapshot: vec![snapshot],
                                                    opened_at_ms: window_end_ms,
                                                    stop_loss_bps: risk.stop_loss_bps,
                                                    max_hold_ms: risk.max_hold_ms,
                                                    exit_price: None,
                                                    exit_snapshot: None,
                                                    exit_reason: None,
                                                    realized_pnl: None,
                                                    closed_at_ms: None,
                                                };
                                                if position.validate() {
                                                    session.pending_adaptive_position = Some(position);
                                                } else {
                                                    tracing::warn!(session_id=%session.session_id,
                                                        "adaptive position failed schema validation");
                                                }
                                            }
                                        } else {
                                            match crate::state_paced::position_from_entry(
                                                &session.session_id,
                                                &session.venue,
                                                &session.symbol,
                                                window_end_ms,
                                                crate::state_paced::DEFAULT_MODEL_VERSION,
                                                entry_signal,
                                                mark_price,
                                                &combined_state,
                                                &entry_windows,
                                                risk,
                                            ) {
                                                Ok(position) => new_position = Some(position),
                                                Err(error) => tracing::warn!(error=%error,
                                                    session_id=%session.session_id,
                                                    "state-paced entry position rejected; decision remains non-executable"),
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    } else {
                        decision_json = serde_json::json!({
                            "decision":"WAIT","action":"wait","reason":"live_signal_unavailable",
                            "model_version":"qoin-state-paced-v1",
                            "window_start_ms":window_start_ms,"window_end_ms":window_end_ms,
                            "valid_windows":valid_windows,"required_valid_windows":config.min_valid_windows,
                            "combined_state":combined_state,"adaptive_v2":adaptive_v2
                        });
                    }
                }
                Err(error) => {
                    tracing::error!(error=%error,symbol=%event.symbol,
                        "authoritative seven-force learned-state evaluation failed at state-paced boundary");
                    return (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({
                        "error":"vector decision failed","event_persisted":false,"checkpoint_persisted":false
                    })));
                }
            }
        }

        let decision_evidence_readiness =
            evidence_readiness_from_adaptive_decision(market_mechanics_decision.as_ref());
        decision_json["evidence_readiness"] = serde_json::to_value(&decision_evidence_readiness)
            .unwrap_or(serde_json::Value::Null);
        let decision_id = crate::state_paced::deterministic_decision_id(
            &session.session_id, &session.symbol, window_end_ms,
            crate::state_paced::DEFAULT_MODEL_VERSION,
        );
        let decision_label = actual_signal.as_ref()
            .map(|signal| signal.action.to_ascii_uppercase())
            .unwrap_or_else(|| "WAIT".to_owned());
        let record = crate::state_paced::DecisionRecord {
            decision_id: decision_id.clone(),
            session_id: session.session_id.clone(),
            venue: session.venue.clone(),
            symbol: session.symbol.clone(),
            window_start_ms,
            window_end_ms,
            model_version: crate::state_paced::DEFAULT_MODEL_VERSION.to_owned(),
            strategy_key: "qoin-vector-baseline".to_owned(),
            windows_used: session.ring.windows.iter().cloned().collect(),
            combined_state: combined_state.clone(),
            decision: decision_label,
            size: new_position.as_ref().map(|position| position.size)
                .or_else(|| session.pending_adaptive_position.as_ref().map(|position| position.size))
                .unwrap_or(0.0),
            trigger_angle: actual_signal.as_ref().map(|signal| signal.angle_radians),
            entry_trace: entry_trace.clone(),
            // Persist the same enriched live snapshot returned to clients,
            // including the canonical market profile, feature availability and
            // market-specific veto. Historical replay must not lose this evidence.
            vector_trace: actual_signal.as_ref().map(|_| decision_json.clone()).and_then(|mut value| {
                crate::state_paced::normalize_bson_json_numbers(&mut value).ok()?;
                Some(value)
            }),
            evidence_readiness: decision_evidence_readiness.clone(),
            risk_results: serde_json::json!({
                "status":"not_authorized",
                "execution_authorized":false,
                "risk_checks":"not_run_in_decisions_only_mode",
                "position_lifecycle":if new_position.is_some() {
                    "decision_only_position_opened"
                } else if config.position_risk.is_some() {
                    "blocked_by_B-002_daily_realized_loss_source"
                } else {
                    "disabled_missing_position_risk_config"
                },
                "daily_realized_loss_bps_available":daily_realized_loss_bps.is_some(),
                "execution_mode":"decision_only",
                "broker_order_submitted":false
            }),
            order_id: None,
            position_id: new_position.as_ref().map(|position| position.position_id.clone())
                .or_else(|| session.pending_adaptive_position.as_ref().map(|position| position.position_id.clone())),
            created_at_ms: received_at_ms,
        };
        session.last_decision_id = Some(decision_id);
        session.pending_decision = Some(record.clone());
        if let Some(position) = new_position.clone() {
            session.pending_position = Some(position);
        }
        decision_record = Some(record);
    }

    let model_exit = if hard_risk_exit.is_none() && boundary_closed {
        if let Some(learned_signal) = learned_signal_for_exit.as_ref() {
            match evaluate_open_position_model_exit(
                &s,
                &session,
                &event,
                daily_realized_loss_bps,
                learned_signal,
            )
            .await
            {
                Ok(value) => value,
                Err(error) => {
                    tracing::error!(error=%error,session_id=%session_id,
                        "learned-state position exit evaluation failed");
                    return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                        "error":"model position exit evaluation unavailable"
                    })));
                }
            }
        } else {
            None
        }
    } else {
        None
    };

    // A per-tick hard-risk exit overrides any model entry decision generated
    // at the same boundary. It is a decision-only close; no broker order is
    // created or handed off.
    if let Some((closed_position, mut exit_record)) = hard_risk_exit.clone().or(model_exit) {
        let exit_evidence_readiness =
            evidence_readiness_from_adaptive_decision(market_mechanics_decision.as_ref());
        exit_record.evidence_readiness = exit_evidence_readiness.clone();
        let is_hard_risk = closed_position.exit_reason
            == Some(crate::state_paced::ExitReason::HardRisk);
        decision_json = serde_json::json!({
            "decision":"CLOSE",
            "action":"close",
            "reason":if is_hard_risk { "hard_risk_exit" } else { "learned_state_exit" },
            "exit_reason":closed_position.exit_reason,
            "evidence_readiness":exit_evidence_readiness,
            "position_id":closed_position.position_id,
            "execution_mode":"decision_only",
            "broker_order_submitted":false
        });
        actual_signal = None;
        session.last_decision_id = Some(exit_record.decision_id.clone());
        session.pending_position = Some(closed_position);
        session.pending_decision = Some(exit_record.clone());
        decision_record = Some(exit_record);
    }

    // Adaptive positions have their own schema-native risk lifecycle.
    // Never deserialize them into PositionRecord<7> or derive exits from V1 state.
    if hard_risk_exit.is_none() && session.pending_adaptive_position.is_none() {
        if let Some(risk) = config.position_risk.as_ref() {
            let loaded = match crate::state_paced::load_open_dynamic_position(
                &s.positions, &session.session_id,
            ).await {
                Ok(value) => value,
                Err(error) => {
                    tracing::error!(error=%error,session_id=%session_id,
                        "adaptive open position lookup failed during risk tick");
                    return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                        "error":"adaptive position risk lookup unavailable"
                    })));
                }
            };
            if let Some(mut position) = loaded {
                let mark_price = market_event_mark_price(&event)
                    .or(session.rolling_state.last_price).unwrap_or(position.last_mark_price);
                let reason = match crate::state_paced::dynamic_hard_risk_exit_reason(
                    &position, mark_price, event.ts_ms, daily_realized_loss_bps, risk,
                ) {
                    Ok(value) => value,
                    Err("daily realized loss input is unavailable; position lifecycle must fail closed") => None,
                    Err(error) => {
                        tracing::error!(error=%error,position_id=%position.position_id,
                            "adaptive position hard-risk evaluation failed");
                        return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                            "error":"adaptive position risk evaluation unavailable"
                        })));
                    }
                };
                if let Some(reason) = reason {
                    position.status = crate::state_paced::PositionStatus::Closed;
                    position.last_mark_price = mark_price;
                    position.exit_price = Some(mark_price);
                    position.exit_snapshot = session.adaptive_ring.as_ref().map(|ring|
                        ring.windows.iter().map(|window| crate::state_paced::DynamicPositionWindow {
                            schema_fingerprint: window.schema_fingerprint.clone(),
                            dimension_count: window.dimension_count,
                            feature_keys: position.entry_snapshot.last()
                                .map(|snapshot| snapshot.feature_keys.clone()).unwrap_or_default(),
                            feature_values: window.mean.iter().copied().map(Some).collect(),
                            directional_contributions: vec![0.0; window.dimension_count],
                            window_start_ms: window.window_start_ms,
                            window_end_ms: window.window_end_ms,
                            observed_at_ms: window.last_observation_ms.unwrap_or(window.window_end_ms - 1),
                        }).filter(|snapshot| snapshot.validate()).collect());
                    position.exit_reason = Some(reason);
                    position.realized_pnl = None;
                    position.closed_at_ms = Some(event.ts_ms);
                    let decision_id = crate::state_paced::deterministic_position_exit_decision_id(
                        &position.position_id, reason,
                    );
                    let record = crate::state_paced::DecisionRecord {
                        decision_id: decision_id.clone(),
                        session_id: session.session_id.clone(),
                        venue: session.venue.clone(),
                        symbol: session.symbol.clone(),
                        window_start_ms: event.ts_ms.saturating_sub(config.window_ms),
                        window_end_ms: event.ts_ms,
                        model_version: "adaptive-mechanics-v1".to_owned(),
                        strategy_key: "adaptive-mechanics".to_owned(),
                        windows_used: session.ring.windows.iter().cloned().collect(),
                        combined_state: position.entry_features.clone(),
                        decision: "CLOSE_HARD_RISK".to_owned(),
                        size: position.size,
                        trigger_angle: None,
                        entry_trace: None,
                        vector_trace: market_mechanics_decision.clone(),
                        evidence_readiness: evidence_readiness_from_adaptive_decision(
                            market_mechanics_decision.as_ref(),
                        ),
                        risk_results: serde_json::json!({
                            "status":"hard_risk_exit",
                            "exit_reason":reason,
                            "adaptive_schema_fingerprint":position.schema_fingerprint,
                            "dimension_count":position.entry_features.len(),
                            "daily_realized_loss_bps_available":daily_realized_loss_bps.is_some(),
                            "execution_mode":"decision_only",
                            "broker_order_submitted":false
                        }),
                        order_id: None,
                        position_id: Some(position.position_id.clone()),
                        created_at_ms: event.ts_ms,
                    };
                    decision_json = serde_json::json!({
                        "decision":"CLOSE","action":"close","reason":"adaptive_hard_risk_exit",
                        "exit_reason":reason,"position_id":position.position_id,
                        "execution_mode":"decision_only","broker_order_submitted":false
                    });
                    actual_signal = None;
                    session.last_decision_id = Some(decision_id);
                    session.pending_adaptive_position = Some(position);
                    session.pending_decision = Some(record.clone());
                    decision_record = Some(record);
                }
            }
        }
    }

    // Poke always processes an accepted provider event for its own leased
    // owner/instrument workers. It does not wait for a Live signal or Live
    // position decision; missing Scanner instructions remain neutral while
    // protective paper exits continue to be evaluated.
    if let Err(error) = process_card_poke_market_event(
        &s, &event, &owned_worker_keys, &completed_worker_keys, &card_poke_adaptive_decisions,
    ).await {
        tracing::error!(error=%error, venue=%event.venue, symbol=%event.symbol,
            "instrument-card Poke event checkpoint failed");
        card_poke_event_error = Some(error);
    }

    // Serialize the account decision and MongoDB checkpoint against other
    // provider callbacks. Without this critical section, concurrent callbacks
    // can both clone the same owner ledger and one accepted event overwrites
    // the other's counters, watermark or paper-order transition.
    let mut poke_timing_drafts = Vec::new();
    {
        let mut sessions = s.active_paper_sessions.lock().await;
        let owners = sessions.keys().cloned().collect::<Vec<_>>();
        for owner_uid in owners {
            let Some(current_paper) = sessions.get(&owner_uid).cloned() else { continue; };
            let mut paper = poke_staged_sessions.get(&owner_uid).cloned()
                .unwrap_or(current_paper);
            let worker_keys = paper.instrument_worker_keys(&owner_uid);
            let owns_instrument_worker = worker_keys.iter()
                .any(|key| key.broker.eq_ignore_ascii_case(&event.venue)
                    && key.instrument.eq_ignore_ascii_case(&event.symbol)
                    && owned_worker_keys.contains(key));
            if !owns_instrument_worker { continue; }

            let adaptive_decision = poke_adaptive_decisions.get(&owner_uid).cloned()
                .or_else(|| paper.adaptive_decision_for_event(&event));
            let scanner_decision = paper.scanner_decision_for_event(
                &owner_uid, &event, adaptive_decision.as_ref(),
            );
            let poke_timing_draft = adaptive_decision.as_ref()
                .and_then(|adaptive| worker_keys.iter().find_map(|worker_key| {
                    let completed_bar = completed_worker_keys.iter()
                        .find(|(completed_key, result)| completed_key == worker_key
                            && result.bar_completed && result.closed_at_ms == event.ts_ms)?;
                    paper.poke_timing_prediction_draft(
                        &event, adaptive, completed_bar.1.bar_sequence,
                    ).map(|draft| (worker_key.clone(), draft))
                }));

            let cycle_id = paper.cycle_id_owned().ok_or_else(||
                "active Poke event has no cycle identity".to_owned()).unwrap_or_default();
            match claim_poke_adaptive_event(&s, &owner_uid, "active", &cycle_id,
                "paper_event", &event).await {
                Ok(true) => {}
                Ok(false) => continue,
                Err(error) => {
                    tracing::error!(error=%error, owner_uid=%owner_uid,
                        "Poke ordinary event ledger claim failed");
                    return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                        "error":"Poke ordinary event ledger claim failed","retryable":true
                    })));
                }
            }
            let Some((decision, trade)) = paper.process_event_with_scanner_decision(
                &owner_uid, &event, scanner_decision.as_ref(),
            ) else {
                let _ = finish_poke_adaptive_event(&s, &owner_uid, "active",
                    &cycle_id, "paper_event", &event, "skipped").await;
                continue;
            };
            if let Err(error) = persist_poke_decision_once(&s, &owner_uid, &decision).await {
                tracing::error!(error=%error,owner_uid=%owner_uid,event_id=%decision.event_id,
                    "Poke decision history persistence failed");
                return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                    "error":"Poke decision history persistence failed","retryable":true
                })));
            }
            if let Some(trade) = trade.as_ref() {
                if let Err(error) = persist_poke_trade_once(&s, &owner_uid, trade).await {
                    tracing::error!(error=%error,owner_uid=%owner_uid,exit_event_id=%trade.exit_event_id,
                        "Poke trade history persistence failed");
                    return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                        "error":"Poke trade history persistence failed","retryable":true
                    })));
                }
            }
            if let Err(error) = persist_paper_account_checkpoint(&s, &owner_uid, &paper, &event).await {
                tracing::error!(error=%error,owner_uid=%owner_uid,
                    "Poke simulated account state upsert failed");
                return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                    "error":"Poke simulated account state persistence failed","retryable":true
                })));
            }
            if let Err(error) = finish_poke_adaptive_event(&s, &owner_uid, "active",
                &cycle_id, "paper_event", &event, "applied").await {
                tracing::error!(error=%error, owner_uid=%owner_uid,
                    "Poke ordinary event ledger completion failed");
                return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                    "error":"Poke ordinary event ledger completion failed","retryable":true
                })));
            }
            sessions.insert(owner_uid.clone(), paper.clone());
            poke_staged_sessions.insert(owner_uid.clone(), paper);
            if let Some(draft) = poke_timing_draft {
                poke_timing_drafts.push(draft);
            }
        }
    }
    for (worker_key, draft) in poke_timing_drafts {
        match s.instrument_workers.record_mechanics_timing_draft(&worker_key, draft).await {
            Ok(true) => {}
            Ok(false) => tracing::debug!(
                owner=%worker_key.owner, broker=%worker_key.broker,
                account=%worker_key.account, instrument=%worker_key.instrument,
                "Poke timing prediction was not attached to its exact worker activity bar"
            ),
            Err(error) => tracing::warn!(
                owner=%worker_key.owner, broker=%worker_key.broker,
                account=%worker_key.account, instrument=%worker_key.instrument,
                %error, "Poke-owned timing prediction checkpoint failed"
            ),
        }
    }

    // Publish staged Poke state only after MongoDB has accepted the event
    // decision, optional trade, account checkpoint, and adaptive checkpoint.
    // A failed write leaves the prior in-memory state retryable.
    if !poke_staged_sessions.is_empty() {
        let mut sessions = s.active_paper_sessions.lock().await;
        for (owner_uid, staged) in poke_staged_sessions {
            if let Some(current) = sessions.get(&owner_uid) {
                if current.cycle_id_owned() != staged.cycle_id_owned()
                    || current.persisted_state_is_newer_than(&staged) {
                    continue;
                }
            }
            sessions.insert(owner_uid, staged);
        }
    }

    if card_poke_event_error.is_some() {
        return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
            "error":"instrument-card Poke event checkpoint failed",
            "retryable":true,
            "checkpoint_persisted":checkpoint_persisted
        })));
    }


    if let Err(error) = session.validate() {
        return (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({"error":error})));
    }

    // Commit the checkpoint before the insert-once decision. Startup recovery
    // finishes any pending decision left by a crash between these two writes.
    if let Some(record) = decision_record.as_ref() {
        if let Err(error) = persist_state_paced_checkpoint(&s, &mut session).await {
            tracing::error!(error=%error,session_id=%session_id,
                "state-paced pending checkpoint persistence failed");
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"checkpoint persistence failed"})));
        }
        checkpoint_persisted = true;
        if let Some(pending_position) = session.pending_adaptive_position.clone() {
            if let Err(error) = crate::state_paced::persist_dynamic_position_state(&s.positions, &pending_position).await {
                if let Ok(mut sessions) = s.state_paced_sessions.write() {
                    sessions.insert(session_id.clone(), session.clone());
                }
                tracing::error!(error=%error,position_id=%pending_position.position_id,
                    "adaptive position persistence failed; pending checkpoint retained");
                return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                    "error":"adaptive position persistence failed","checkpoint_persisted":true
                })));
            }
        }
        if let Some(pending_position) = session.pending_position.clone() {
            if let Err(error) =
                crate::state_paced::persist_position_state(&s.positions, &pending_position).await
            {
                if let Ok(mut sessions) = s.state_paced_sessions.write() {
                    sessions.insert(session_id.clone(), session.clone());
                }
                tracing::error!(error=%error,position_id=%pending_position.position_id,
                    "state-paced position persistence failed; pending checkpoint retained");
                return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                    "error":"position persistence failed","checkpoint_persisted":true
                })));
            }
        }
        if let Err(error) = crate::state_paced::persist_decision_once(&s.state_paced_decisions, record).await {
            if let Ok(mut sessions) = s.state_paced_sessions.write() {
                sessions.insert(session_id.clone(), session.clone());
            }
            tracing::error!(error=%error,decision_id=%record.decision_id,
                "state-paced decision persistence failed; pending checkpoint retained");
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"decision persistence failed","checkpoint_persisted":true})));
        }
        let pending_position = session.pending_position.clone();
        let pending_adaptive_position = session.pending_adaptive_position.clone();
        session.pending_position = None;
        session.pending_adaptive_position = None;
        session.pending_decision = None;
        if let Err(error) = persist_state_paced_checkpoint(&s, &mut session).await {
            session.pending_position = pending_position;
            session.pending_adaptive_position = pending_adaptive_position;
            session.pending_decision = Some(record.clone());
            if let Ok(mut sessions) = s.state_paced_sessions.write() {
                sessions.insert(session_id.clone(), session.clone());
            }
            tracing::error!(error=%error,decision_id=%record.decision_id,
                "state-paced checkpoint finalization failed; pending marker retained");
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"checkpoint finalization failed","decision_persisted":true})));
        }
    } else if state_paced_checkpoint_due(
        session.last_checkpoint_at_ms,
        chrono::Utc::now().timestamp_millis(),
    ) {
        if let Err(error) = persist_state_paced_checkpoint(&s, &mut session).await {
            tracing::error!(error=%error,session_id=%session_id,"state-paced checkpoint persistence failed");
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"checkpoint persistence failed"})));
        }
        checkpoint_persisted = true;
    }

    if let Ok(mut sessions) = s.state_paced_sessions.write() {
        sessions.insert(session_id.clone(), session.clone());
    } else {
        return (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({"error":"session state lock poisoned"})));
    }
    if let Ok(mut memory) = s.memory.write() {
        memory.insert(venue_state_key(&event.venue, &event.symbol), snapshot.clone());
    } else {
        return (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({"error":"state lock poisoned"})));
    }

    // Operating-cycle observations remain driven by the Live signal.
    // They are deliberately separate from the independent Poke paper pipeline.
    if let Some(signal) = actual_signal.as_ref() {
        let mut cycle_updates = Vec::new();
        {
            let mut cycles = s.active_cycles.lock().await;
            for (owner_uid, cycle) in cycles.iter_mut() {
                let before = cycle.snapshot();
                if before.phase == "completed" {
                    cycle.stop();
                    cycle_updates.push((owner_uid.clone(), cycle.clone()));
                    continue;
                }
                if before.active {
                    if before.phase == "observation" {
                        cycle.record_observation();
                    } else if before.phase == "weight_evaluation" {
                        let bullish = signal.feature_trace.iter()
                            .map(|trace| (trace.name.clone(), trace.bullish_weight))
                            .collect::<BTreeMap<_, _>>();
                        let bearish = signal.feature_trace.iter()
                            .map(|trace| (trace.name.clone(), trace.bearish_weight))
                            .collect::<BTreeMap<_, _>>();
                        cycle.record_signal_evaluation(
                            signal.score, signal.alignment, &signal.action, &signal.features,
                            &signal.attention, &signal.attended_features, &bullish, &bearish,
                        );
                    }
                    if before.phase == "observation" || before.phase == "weight_evaluation" {
                        cycle_updates.push((owner_uid.clone(), cycle.clone()));
                    }
                }
            }
        }
        for (owner_uid, cycle) in cycle_updates {
            if let Err(error) = persist_operating_cycle_observation(&s, &owner_uid, &cycle).await {
                tracing::error!(error=%error,owner_uid=%owner_uid,
                    "operating cycle state persistence failed");
                return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                    "error":"operating cycle state persistence failed","checkpoint_persisted":checkpoint_persisted
                })));
            }
        }
    }

    decision_json = state_paced_live_decision_payload(decision_json);
    decision_json["account_adaptive_decisions"] = serde_json::to_value(&account_adaptive_decisions)
        .unwrap_or_else(|_| serde_json::json!({}));
    if let Some(hierarchy_snapshot) = hierarchy_snapshot_for_decision {
        decision_json["hierarchy"] = serde_json::json!({
            "normalized_snapshot": hierarchy_snapshot,
            "source": "provider_reduced_market_state",
            "persisted": true
        });
    }
    let update = serde_json::json!({
        "type":"market.update",
        "symbol":snapshot.symbol,
        "event":event,
        "state":snapshot,
        "decision":decision_json,
        "market_vector":market_vector_value,
        "adaptive_tick_evaluation":adaptive_tick_evaluation,
        "account_adaptive_decisions":account_adaptive_decisions,
        "market_vector_persisted":market_vector_persisted,
        "checkpoint_persisted":checkpoint_persisted,
        "v2_relationship_discovery":{
            "status":"explicit_request_required",
            "decision_authority":"shared_market_diagnostic",
            "live_decision_authority":false,
            "v1_signal_role":"input_component_only",
            "orders_authorized":false
        },
        "decision_generated":boundary_closed,
        "server_ts_ms":chrono::Utc::now().timestamp_millis()
    });
    let _ = s.stream.send(update);
    (StatusCode::OK, Json(serde_json::json!({
        "status":"accepted",
        "state":snapshot,
        "decision":decision_json,
        "adaptive_tick_evaluation":adaptive_tick_evaluation,
        "account_adaptive_decisions":account_adaptive_decisions,
        "market_vector_persisted":market_vector_persisted,
        "event_persisted":false,
        "state_persisted":true,
        "checkpoint_persisted":checkpoint_persisted,
        "decision_generated":boundary_closed,
        "window_end_ms":session.last_committed_window_end_ms
    })))
}
pub(crate) async fn get_state(State(s):State<AppState>,Query(q):Query<SymbolQuery>)->impl IntoResponse{
    let symbol=q.symbol.unwrap_or_else(||"BTCUSDT".into());
    match s.memory.read() {
        Ok(memory) => {
            let state=if let Some(venue)=q.venue.as_deref(){memory.get(&venue_state_key(venue,&symbol))}
                else{memory.values().filter(|value|value.symbol==symbol).max_by_key(|value|value.last_event_ts_ms.unwrap_or(0))};
            match state {
                Some(value)=>(StatusCode::OK,Json(serde_json::to_value(value).unwrap_or_default())),
                None=>(StatusCode::OK,Json(serde_json::json!({"symbol":symbol,"venue":q.venue,"event_count":0,"order_flow_imbalance":0.0,"state_quality":0.0,"source":"state_paced_memory"}))),
            }
        }
        Err(_)=>(StatusCode::INTERNAL_SERVER_ERROR,Json(serde_json::json!({"error":"state memory unavailable"}))),
    }
}
pub(crate) async fn get_vector(State(s):State<AppState>,Query(q):Query<SymbolQuery>)->impl IntoResponse{
    let symbol=q.symbol.unwrap_or_else(||"BTCUSDT".into());
    let mut filter=doc!{"symbol":&symbol,"strategy_key":"qoin-vector-baseline"};
    if let Some(venue)=q.venue.as_deref(){filter.insert("venue",venue);}
    match s.state_paced_decisions.find_one(filter,FindOneOptions::builder().sort(doc!{"window_end_ms":-1}).build()).await{
        Ok(Some(mut d))=>{d.remove("_id");(StatusCode::OK,Json(mongodb::bson::from_document::<serde_json::Value>(d).unwrap_or_default()))},
        Ok(None)=>(StatusCode::OK,Json(serde_json::json!({"symbol":symbol,"venue":q.venue,"strategy_key":"qoin-vector-baseline","model_version":"qoin-seven-force-vector-v1","decision":"WAIT","action":"wait","reason":"no state-paced decision available yet"}))),
        Err(_)=>(StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"decision storage unavailable"})))
    }
}



/// Reports measured live ingestion only. It never claims exchange-side
/// completeness or switches providers; historical backfill rows are excluded.
pub(crate) async fn get_market_provider_health(
    State(s): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<ProviderHealthQuery>,
) -> impl IntoResponse {
    if !ledger_maintenance_token_authorized(&headers) {
        return (StatusCode::UNAUTHORIZED, Json(serde_json::json!({"error":"unauthorized"})));
    }
    let venue = query.venue.unwrap_or_default().trim().to_string();
    let symbol = query.symbol.unwrap_or_default().trim().to_string();
    let max_age_ms = query.max_age_ms.unwrap_or(market_data_health::DEFAULT_MAX_INGEST_AGE_MS);
    if venue.is_empty() || venue.len() > 64 || symbol.is_empty() || symbol.len() > 96
        || !(100..=market_data_health::MAX_INGEST_AGE_MS).contains(&max_age_ms)
    {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({
            "error":"venue and symbol are required; max_age_ms must be between 100 and 600000"
        })));
    }

    let state = match s.memory.read() {
        Ok(memory) => memory.get(&venue_state_key(&venue, &symbol)).cloned(),
        Err(_) => return (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({
            "error":"state-paced memory unavailable"
        }))),
    };
    let now_ms = chrono::Utc::now().timestamp_millis();
    let worker_key = match venue.as_str() {
        "finnhub" => Some("finnhub-market"),
        "binance_usdm" => Some("binance-market"),
        "binance_coinm" => Some("binance-coinm-market"),
        "binance_options" => Some("binance-options-market"),
        "exness" => Some("exness-quotes"),
        _ => None,
    };
    let worker_lease = if let Some(key) = worker_key {
        let leases: Collection<Document> = s.database.collection("market_provider_worker_leases");
        match leases.find_one(doc! {
            "worker_key": key,
            "lease_expires_at_ms": { "$gt": now_ms }
        }, None).await {
            Ok(value) => value,
            Err(error) => {
                tracing::error!(worker_key=key,error=%error,"market provider lease diagnostic query failed");
                return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                    "error":"provider worker status is temporarily unavailable"
                })));
            }
        }
    } else { None };
    let worker_lease_status = if worker_key.is_none() { "not_tracked" }
        else if worker_lease.is_some() { "leased" } else { "not_leased" };
    let provider_configuration_status = match venue.as_str() {
        "finnhub" => if env::var("FINNHUB_API_KEY").map(|value| !value.trim().is_empty()).unwrap_or(false) {
            "credentials_configured"
        } else { "not_configured" },
        "binance_usdm" | "binance_coinm" | "binance_options" => "public_feed_no_api_key_required",
        "exness" | "hfm" | "xm" | "fxpesa" | "fxtm" => {
            if s.broker_environment.credentials(&venue).is_some() { "credentials_configured" }
            else { "not_configured" }
        }
        _ => "provider_not_registered",
    };
    let worker_heartbeat_at_ms = worker_lease.as_ref()
        .and_then(|document| document.get_i64("heartbeat_at_ms").ok());
    let worker_lease_expires_at_ms = worker_lease.as_ref()
        .and_then(|document| document.get_i64("lease_expires_at_ms").ok());
    let Some(state) = state else {
        return (StatusCode::OK, Json(serde_json::json!({
            "venue":venue,
            "symbol":symbol,
            "live_event_count":0,
            "freshness_status":"no_observations",
            "max_ingest_age_ms":max_age_ms,
            "provider_configuration_status":provider_configuration_status,
            "worker_key":worker_key,
            "worker_lease_status":worker_lease_status,
            "worker_heartbeat_at_ms":worker_heartbeat_at_ms,
            "worker_lease_expires_at_ms":worker_lease_expires_at_ms,
            "observed_at_ms":now_ms,
            "coverage_note":"no live state-paced observations in memory; worker lease is a separate process-liveness signal and does not prove provider connectivity; no raw event history is written to MongoDB"
        })));
    };
    let last_event_ts_ms = state.last_event_ts_ms;
    let source_event_age_ms = last_event_ts_ms.map(|event_time| now_ms.saturating_sub(event_time));
    let source_timestamp_status = match source_event_age_ms {
        Some(age) if age >= 0 && age <= max_age_ms => "source_timestamp_recent",
        Some(_) => "source_timestamp_stale",
        None => "no_observations",
    };
    (
        StatusCode::OK,
        Json(serde_json::json!({
            "venue":venue,
            "symbol":symbol,
            "live_event_count":state.event_count,
            "last_event_id":state.last_event_id,
            "last_event_ts_ms":last_event_ts_ms,
            "last_received_at_ms":null,
            "ingest_age_ms":null,
            "source_event_lag_ms":null,
            "freshness_status":"unmeasured_receipt_time",
            "source_timestamp_status":source_timestamp_status,
            "source_event_age_ms":source_event_age_ms,
            "max_source_event_age_ms":max_age_ms,
            "provider_configuration_status":provider_configuration_status,
            "worker_key":worker_key,
            "worker_lease_status":worker_lease_status,
            "worker_heartbeat_at_ms":worker_heartbeat_at_ms,
            "worker_lease_expires_at_ms":worker_lease_expires_at_ms,
            "observed_at_ms":now_ms,
            "coverage_note":"derived from the current state-paced in-memory session; worker lease is not proof of provider connectivity; receipt latency and provider-side completeness are not inferred"
        }))
    )
}

pub(crate) async fn list_dataset_manifests(State(s):State<AppState>,Query(query):Query<DatasetManifestQuery>)->impl IntoResponse {
    if query.symbol.as_deref().is_some_and(|v|v.trim().is_empty()||v.len()>96)
        || query.venue.as_deref().is_some_and(|v|v.trim().is_empty()||v.len()>64) {
        return (StatusCode::BAD_REQUEST,Json(serde_json::json!({"error":"invalid symbol or venue filter"})));
    }
    let limit=query.limit.unwrap_or(50).clamp(1,200);
    let mut filter=doc!{};
    if let Some(value)=query.symbol.as_deref(){filter.insert("symbol",value);}
    if let Some(value)=query.venue.as_deref(){filter.insert("venue",value);}
    let options=FindOptions::builder().sort(doc!{"created_at":-1,"dataset_version":1}).limit(limit).build();
    let mut cursor=match s.dataset_manifests.find(filter,Some(options)).await {
        Ok(value)=>value,
        Err(error)=>{tracing::error!(error=%error,"dataset manifest listing failed");return (StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"dataset manifests unavailable"})));}
    };
    let mut items=Vec::new();
    loop {
        match cursor.try_next().await {
            Ok(Some(mut document))=>{document.remove("_id");items.push(mongodb::bson::from_document::<serde_json::Value>(document).unwrap_or_default());}
            Ok(None)=>break,
            Err(error)=>{tracing::error!(error=%error,"dataset manifest cursor failed");return (StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"dataset manifest read failed"})));}
        }
    }
    (StatusCode::OK,Json(serde_json::json!({"items":items,"count":items.len(),"limit":limit})))
}


pub(crate) async fn get_market_data_coverage(
    State(s): State<AppState>,
    Query(q): Query<MarketDataCoverageQuery>,
) -> impl IntoResponse {
    let symbol=q.symbol.as_deref().unwrap_or("").trim();
    if symbol.is_empty()||symbol.len()>96 {
        return (StatusCode::BAD_REQUEST,Json(serde_json::json!({"error":"a valid symbol is required"})));
    }
    let mut filter=doc!{"symbol":symbol,"historical_only":true};
    if let Some(venue)=q.venue.as_deref().map(str::trim).filter(|value|!value.is_empty()) {
        if venue.len()>64 {
            return (StatusCode::BAD_REQUEST,Json(serde_json::json!({"error":"venue is invalid"})));
        }
        filter.insert("venue",venue);
    }
    let count=match s.events.count_documents(filter.clone(),None).await {
        Ok(value)=>value,
        Err(error)=>{
            tracing::error!(error=%error,symbol=%symbol,"historical market data coverage count failed");
            return (StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"historical market data coverage unavailable"})));
        }
    };
    // Only explicitly tagged live rows count as captured live history.
    // Legacy rows without historical_only are not misreported as live data.
    let mut live_filter=doc!{"symbol":symbol,"historical_only":false};
    if let Some(venue)=q.venue.as_deref().map(str::trim).filter(|value|!value.is_empty()) {
        live_filter.insert("venue",venue);
    }
    let live_event_count=match s.events.count_documents(live_filter.clone(),None).await {
        Ok(value)=>value,
        Err(error)=>{
            tracing::error!(error=%error,symbol=%symbol,"captured live market data coverage count failed");
            return (StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"captured live market data coverage unavailable"})));
        }
    };
    let live_first=match s.events.find_one(live_filter.clone(),Some(FindOneOptions::builder().sort(doc!{"ts_ms":1}).projection(doc!{"ts_ms":1}).build())).await {
        Ok(value)=>value,Err(error)=>{
            tracing::error!(error=%error,symbol=%symbol,"captured live coverage first event lookup failed");
            return (StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"captured live coverage range unavailable"})));
        }
    };
    let live_last=match s.events.find_one(live_filter.clone(),Some(FindOneOptions::builder().sort(doc!{"ts_ms":-1}).projection(doc!{"ts_ms":1}).build())).await {
        Ok(value)=>value,Err(error)=>{
            tracing::error!(error=%error,symbol=%symbol,"captured live coverage last event lookup failed");
            return (StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"captured live coverage range unavailable"})));
        }
    };
    let first_options=FindOneOptions::builder().sort(doc!{"ts_ms":1}).projection(doc!{"ts_ms":1,"venue":1}).build();
    let last_options=FindOneOptions::builder().sort(doc!{"ts_ms":-1}).projection(doc!{"ts_ms":1,"venue":1}).build();
    let first=match s.events.find_one(filter.clone(),Some(first_options)).await {
        Ok(value)=>value,Err(error)=>{
            tracing::error!(error=%error,symbol=%symbol,"historical coverage first event lookup failed");
            return (StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"historical coverage range unavailable"})));
        }
    };
    let last=match s.events.find_one(filter.clone(),Some(last_options)).await {
        Ok(value)=>value,Err(error)=>{
            tracing::error!(error=%error,symbol=%symbol,"historical coverage last event lookup failed");
            return (StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"historical coverage range unavailable"})));
        }
    };
    let pipeline=vec![
        doc!{"$match":filter},
        doc!{"$group":{"_id":"$event_type","count":{"$sum":1}}},
        doc!{"$sort":{"_id":1}},
    ];
    let mut cursor=match s.events.aggregate(pipeline,None).await {
        Ok(value)=>value,Err(error)=>{
            tracing::error!(error=%error,symbol=%symbol,"historical coverage event-type aggregation failed");
            return (StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"historical coverage breakdown unavailable"})));
        }
    };
    let mut event_type_counts=BTreeMap::<String,i64>::new();
    loop {
        match cursor.try_next().await {
            Ok(Some(document))=>{
                let count=document.get_i64("count").ok().or_else(||document.get_i32("count").ok().map(i64::from));
                if let (Ok(kind),Some(value))=(document.get_str("_id"),count) {
                    event_type_counts.insert(kind.to_owned(),value);
                }
            }
            Ok(None)=>break,
            Err(error)=>{
                tracing::error!(error=%error,symbol=%symbol,"historical coverage aggregation cursor failed");
                return (StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"historical coverage breakdown read failed"})));
            }
        }
    }
    let first_ts=first.as_ref().and_then(|doc|doc.get_i64("ts_ms").ok());
    let last_ts=last.as_ref().and_then(|doc|doc.get_i64("ts_ms").ok());
    let venues=first.as_ref().and_then(|doc|doc.get_str("venue").ok()).map(str::to_owned)
        .into_iter().chain(last.as_ref().and_then(|doc|doc.get_str("venue").ok()).map(str::to_owned))
        .collect::<std::collections::BTreeSet<_>>();
    (StatusCode::OK,Json(serde_json::json!({
        "symbol":symbol,"venue":q.venue,"historical_only":true,"historical_event_count":count,
        "live_event_count":live_event_count,
        "live_event_archive_enabled":false,
        "live_first_event_ts_ms":live_first.as_ref().and_then(|doc|doc.get_i64("ts_ms").ok()),
        "live_last_event_ts_ms":live_last.as_ref().and_then(|doc|doc.get_i64("ts_ms").ok()),
        "first_event_ts_ms":first_ts,"last_event_ts_ms":last_ts,
        "event_type_counts":event_type_counts,"boundary_venues":venues,
        "status":if count>0{"available"}else{"empty"}
    })))
}

pub(crate) async fn run_synthetic_state_paced_backtest(
    State(_state): State<AppState>,
    _headers: HeaderMap,
) -> impl IntoResponse {
    (
        StatusCode::GONE,
        Json(serde_json::json!({
            "error":"Historical backfill/import is disabled. Backtests stream provider history on demand and MongoDB stores compact run metadata only.",
            "raw_market_history_persisted":false
        })),
    )
}

pub(crate) async fn run_mongo_state_paced_backtest(
    State(_state): State<AppState>,
    _headers: HeaderMap,
) -> impl IntoResponse {
    (
        StatusCode::GONE,
        Json(serde_json::json!({
            "error":"MongoDB historical-event backtesting is disabled. Historical runs must use an on-demand provider stream; MongoDB stores compact run metadata only.",
            "supported_stream_routes":[
                "/api/v1/backtest/state-paced/exness-stream",
                "/api/v1/backtest/state-paced/binance-usdm-stream"
            ],
            "raw_market_history_persisted":false
        })),
    )
}

pub(crate) async fn evaluate_portfolio_research(
    Json(input): Json<qoin_portfolio_research::PortfolioInput>,
) -> impl IntoResponse {
    match qoin_portfolio_research::evaluate_portfolio(&input) {
        Ok(report) => (StatusCode::OK, Json(serde_json::to_value(report).unwrap_or_default())),
        Err(error) => (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({
            "error":"portfolio research input failed validation",
            "detail":error.to_string()
        }))),
    }
}

pub(crate) async fn spawn_binance_open_interest(axum_addr: String, symbols: Vec<String>) {
    spawn_binance_open_interest_for_venue(
        axum_addr, symbols, "binance_usdm",
        "https://fapi.binance.com/fapi/v1/openInterest",
        "binance_usdm_open_interest",
    ).await;
}

pub(crate) async fn spawn_binance_coinm_open_interest(axum_addr: String, symbols: Vec<String>) {
    spawn_binance_open_interest_for_venue(
        axum_addr, symbols, "binance_coinm",
        "https://dapi.binance.com/dapi/v1/openInterest",
        "binance_coinm_open_interest",
    ).await;
}

async fn spawn_binance_open_interest_for_venue(
    axum_addr: String,
    symbols: Vec<String>,
    venue: &'static str,
    open_interest_url: &'static str,
    provider_source: &'static str,
) {
    if symbols.is_empty() { return; }
    let client = reqwest::Client::new();
    let endpoint = format!("http://{axum_addr}/internal/events");
    loop {
        for symbol in &symbols {
            let response = client.get(open_interest_url)
                .query(&[("symbol", symbol.as_str())]).send().await;
            let response = match response {
                Ok(value) if value.status().is_success() => value,
                Ok(value) => {
                    tracing::warn!(venue, symbol=%symbol, status=%value.status(), "Binance open-interest endpoint rejected request");
                    continue;
                }
                Err(error) => {
                    tracing::warn!(venue, symbol=%symbol, error=%error, "Binance open-interest request failed");
                    continue;
                }
            };
            let payload: serde_json::Value = match response.json().await {
                Ok(value) => value,
                Err(error) => {
                    tracing::warn!(venue, symbol=%symbol, error=%error, "invalid Binance open-interest JSON");
                    continue;
                }
            };
            let Some(open_interest) = stream_number(payload.get("openInterest")) else {
                tracing::warn!(venue, symbol=%symbol, payload=?payload, "Binance open-interest response missing numeric value");
                continue;
            };
            let Some(ts_ms) = payload.get("time").and_then(|value| value.as_i64()) else {
                tracing::warn!(venue, symbol=%symbol, "Binance open-interest response missing exchange timestamp");
                continue;
            };
            let event = MarketEvent {
                event_id: format!("open_interest:{symbol}:{ts_ms}"),
                venue: venue.into(),
                symbol: symbol.clone(),
                event_type: "open_interest".into(),
                ts_ms,
                price: None,
                size: None,
                side: None,
                bid: None,
                ask: None,
                bid_size: None,
                ask_size: None,
                funding_rate: None,
                open_interest: Some(open_interest),
                liquidation_side: None,
            };
            submit_market_event(&client, &endpoint, &event, provider_source).await;
        }
        tokio::time::sleep(Duration::from_secs(30)).await;
    }
}
pub(crate) fn parse_kraken_trade_message(payload: &serde_json::Value) -> Vec<MarketEvent> {
    if payload.get("channel").and_then(|v|v.as_str()) != Some("trade") ||
       payload.get("type").and_then(|v|v.as_str()) != Some("update") {
        return Vec::new();
    }
    let Some(rows)=payload.get("data").and_then(|v|v.as_array()) else { return Vec::new(); };
    let mut parsed=Vec::new();
    for row in rows {
        let (Some(product),Some(side),Some(time))=(
            row.get("symbol").and_then(|v|v.as_str()),
            row.get("side").and_then(|v|v.as_str()),
            row.get("timestamp").and_then(|v|v.as_str()),
        ) else { continue; };
        let Some(timestamp)=chrono::DateTime::parse_from_rfc3339(time).ok().map(|v|v.timestamp_millis()) else { continue; };
        let side=match side.to_ascii_lowercase().as_str() {"buy"=>"buy","sell"=>"sell",_=>continue};
        let (Some(price),Some(size))=(stream_number(row.get("price")),stream_number(row.get("qty"))) else {continue;};
        let Some(trade_id)=row.get("trade_id").map(|v|v.to_string()) else {continue;};
        let observation=MarketEvent{
            event_id:format!("kraken_trade:{trade_id}"),
            venue:"kraken_spot".into(),
            symbol:format!("{}_KRAKEN",product.replace(['/', '-'], "").to_ascii_uppercase()),
            event_type:"trade".into(),ts_ms:timestamp,price:Some(price),size:Some(size),
            side:Some(side.into()),bid:None,ask:None,bid_size:None,ask_size:None,
            funding_rate:None,open_interest:None,liquidation_side:None,
        };
        if validate_event(&observation).is_ok(){parsed.push(observation);}
    }
    parsed
}

pub(crate) async fn spawn_kraken_stream(axum_addr:String,symbols:Vec<String>){
    if symbols.is_empty(){return;}
    let url="wss://ws.kraken.com/v2";
    let client=reqwest::Client::new();
    let endpoint=format!("http://{axum_addr}/internal/events");
    let mut backoff=1_u64;
    loop{
        match connect_async(url).await{
            Ok((mut socket,_))=>{
                tracing::info!(symbols=?symbols,"connected to Kraken Spot public market stream");
                backoff=1;
                let subscription=serde_json::json!({"method":"subscribe","params":{"channel":"trade","symbol":symbols}});
                if let Err(error)=socket.send(tokio_tungstenite::tungstenite::Message::Text(subscription.to_string())).await{
                    tracing::warn!(error=%error,"Kraken subscription send failed");
                }else{
                    while let Some(message)=socket.next().await{
                        let message=match message{Ok(v)=>v,Err(error)=>{tracing::warn!(error=%error,"Kraken stream disconnected");break;}};
                        let text=match message.to_text(){Ok(v)=>v,Err(_)=>continue};
                        let payload:serde_json::Value=match serde_json::from_str(text){
                            Ok(v)=>v,Err(error)=>{tracing::warn!(error=%error,"invalid Kraken stream JSON");continue;}
                        };
                        for event in parse_kraken_trade_message(&payload){
                            submit_market_event(&client,&endpoint,&event,"kraken_spot").await;
                        }
                    }
                }
            }
            Err(error)=>tracing::warn!(error=%error,retry_seconds=backoff,"Kraken stream connection failed"),
        }
        tokio::time::sleep(Duration::from_secs(backoff)).await;
        backoff=(backoff*2).min(30);
    }
}

pub(crate) fn parse_coinbase_trade_message(payload: &serde_json::Value) -> Vec<MarketEvent> {
    if payload.get("channel").and_then(|v|v.as_str()) != Some("market_trades") {
        return Vec::new();
    }
    let Some(events) = payload.get("events").and_then(|v|v.as_array()) else {
        return Vec::new();
    };
    let mut parsed = Vec::new();
    for event in events {
        let Some(trades) = event.get("trades").and_then(|v|v.as_array()) else { continue; };
        for trade in trades {
            let (Some(trade_id), Some(product), Some(side), Some(time)) = (
                trade.get("trade_id").and_then(|v|v.as_str()),
                trade.get("product_id").and_then(|v|v.as_str()),
                trade.get("side").and_then(|v|v.as_str()),
                trade.get("time").and_then(|v|v.as_str()),
            ) else { continue; };
            let Some(timestamp) = chrono::DateTime::parse_from_rfc3339(time).ok()
                .map(|value| value.timestamp_millis()) else { continue; };
            let symbol = format!("{}_COINBASE", product.replace(['-', '/'], "").to_ascii_uppercase());
            let side = match side.to_ascii_uppercase().as_str() {
                "BUY" => "buy",
                "SELL" => "sell",
                _ => continue,
            };
            let (Some(price), Some(size)) = (
                stream_number(trade.get("price")),
                stream_number(trade.get("size")),
            ) else { continue; };
            let observation = MarketEvent {
                event_id: format!("coinbase_trade:{trade_id}"),
                venue: "coinbase_advanced_trade".into(),
                symbol,
                event_type: "trade".into(),
                ts_ms: timestamp,
                price: Some(price),
                size: Some(size),
                side: Some(side.into()),
                bid: None, ask: None, bid_size: None, ask_size: None,
                funding_rate: None, open_interest: None, liquidation_side: None,
            };
            if validate_event(&observation).is_ok() {
                parsed.push(observation);
            }
        }
    }
    parsed
}

pub(crate) async fn spawn_coinbase_stream(axum_addr: String, products: Vec<String>) {
    if products.is_empty() { return; }
    let url = "wss://advanced-trade-ws.coinbase.com";
    let client = reqwest::Client::new();
    let endpoint = format!("http://{axum_addr}/internal/events");
    let mut backoff = 1_u64;
    loop {
        match connect_async(url).await {
            Ok((mut socket, _)) => {
                tracing::info!(products=?products, "connected to Coinbase Advanced Trade public market stream");
                backoff = 1;
                let subscription = serde_json::json!({
                    "type":"subscribe",
                    "channel":"market_trades",
                    "product_ids":products
                });
                if let Err(error) = socket.send(tokio_tungstenite::tungstenite::Message::Text(subscription.to_string())).await {
                    tracing::warn!(error=%error, "Coinbase subscription send failed");
                } else {
                    while let Some(message) = socket.next().await {
                        let message = match message {
                            Ok(value) => value,
                            Err(error) => { tracing::warn!(error=%error, "Coinbase stream disconnected"); break; }
                        };
                        if message.is_ping() {
                            if let Err(error) = socket.send(tokio_tungstenite::tungstenite::Message::Pong(message.into_data())).await {
                                tracing::warn!(error=%error, "Coinbase websocket pong failed");
                                break;
                            }
                            continue;
                        }
                        let text = match message.to_text() { Ok(value) => value, Err(_) => continue };
                        let payload: serde_json::Value = match serde_json::from_str(text) {
                            Ok(value) => value,
                            Err(error) => { tracing::warn!(error=%error, "invalid Coinbase market stream JSON"); continue; }
                        };
                        for event in parse_coinbase_trade_message(&payload) {
                            submit_market_event(&client, &endpoint, &event, "coinbase_advanced_trade").await;
                        }
                    }
                }
            }
            Err(error) => tracing::warn!(error=%error,retry_seconds=backoff,"Coinbase stream connection failed"),
        }
        tokio::time::sleep(Duration::from_secs(backoff)).await;
        backoff = (backoff * 2).min(60);
    }
}

/// Finnhub's OANDA namespace carries FX/CFD price ticks, not exchange
/// executions. Keep those observations distinct from actual equity trade prints.
fn finnhub_event_type(symbol: &str) -> &'static str {
    if symbol.trim().to_ascii_uppercase().starts_with("OANDA:") {
        "mark_price"
    } else {
        "trade"
    }
}

pub(crate) async fn spawn_finnhub_stream(axum_addr: String, token: String, symbols: Vec<String>) {
    if symbols.is_empty() { return; }
    let url = format!("wss://ws.finnhub.io?token={token}");
    let client = reqwest::Client::new();
    let endpoint = format!("http://{axum_addr}/internal/events");
    let mut backoff = 1_u64;
    loop {
        match connect_async(url.as_str()).await {
            Ok((mut socket, _)) => {
                tracing::info!(symbols=?symbols, "connected to Finnhub public market trade stream");
                backoff = 1;
                for symbol in &symbols {
                    let command = serde_json::json!({"type":"subscribe","symbol":symbol});
                    if let Err(error) = socket.send(tokio_tungstenite::tungstenite::Message::Text(command.to_string())).await {
                        tracing::warn!(symbol=%symbol,error=%error,"Finnhub subscription send failed");
                        break;
                    }
                }
                while let Some(message) = socket.next().await {
                    let message = match message {
                        Ok(value) => value,
                        Err(error) => { tracing::warn!(error=%error,"Finnhub stream disconnected"); break; }
                    };
                    let text = match message.to_text() { Ok(value) => value, Err(_) => continue };
                    let payload: serde_json::Value = match serde_json::from_str(text) {
                        Ok(value) => value,
                        Err(error) => { tracing::warn!(error=%error,"invalid Finnhub stream JSON"); continue; }
                    };
                    let message_type=payload.get("type").and_then(|v|v.as_str()).unwrap_or_default();
                    if message_type=="error" {
                        tracing::warn!(provider_message=?payload.get("msg"),"Finnhub reported a subscription or entitlement error");
                        continue;
                    }
                    if message_type != "trade" { continue; }
                    let Some(rows) = payload.get("data").and_then(|v|v.as_array()) else { continue; };
                    for (row_index, row) in rows.iter().enumerate() {
                        let Some(symbol) = row.get("s").and_then(|v|v.as_str()) else { continue; };
                        let Some(ts_ms) = row.get("t").and_then(|v|v.as_i64()) else {
                            tracing::warn!(symbol=%symbol,"Finnhub trade missing provider timestamp; observation skipped");
                            continue;
                        };
                        let price = stream_number(row.get("p"));
                        let size = stream_number(row.get("v"));
                        let event_type = finnhub_event_type(symbol);
                        let observed_size = if event_type == "trade" { size } else { None };
                        let event_id = format!("{}:{}:{}:{}:{}",event_type,ts_ms,price.unwrap_or_default(),observed_size.unwrap_or_default(),row_index);
                        let event = MarketEvent {
                            event_id, venue:"finnhub".into(), symbol:symbol.into(), event_type:event_type.into(), ts_ms,
                            price, size:observed_size, side:None, bid:None, ask:None, bid_size:None, ask_size:None,
                            funding_rate:None, open_interest:None, liquidation_side:None,
                        };
                        submit_market_event(&client,&endpoint,&event,"finnhub").await;
                    }
                }
            }
            Err(error) => tracing::warn!(error=%error,retry_seconds=backoff,"Finnhub market stream connection failed"),
        }
        tokio::time::sleep(Duration::from_secs(backoff)).await;
        backoff = (backoff * 2).min(60);
    }
}
/// Append a proposed correction without mutating raw source or historical ledger
/// records. Promotion is deliberately separate: V1 and the active V2 projection
/// continue to use canonical source evidence until a reviewed migration exists.
/// Rebuild the finite-set projection exclusively from durable observation records.
/// Hash checks make missing, malformed, or altered source evidence visible.
pub(crate) async fn get_vector_history(State(s):State<AppState>,Query(q):Query<HistoryQuery>)->impl IntoResponse {
    let symbol=q.symbol.unwrap_or_else(||"BTCUSDT".into()).trim().to_ascii_uppercase();
    if symbol.is_empty() || symbol.len()>96 {
        return (StatusCode::BAD_REQUEST,Json(serde_json::json!({"error":"invalid instrument symbol"})));
    }
    if let Some(at_ms)=q.at_ms {
        if at_ms<=0 {
            return (StatusCode::BAD_REQUEST,Json(serde_json::json!({"error":"at_ms must be a positive Unix timestamp in milliseconds"})));
        }
        let mut filter=doc!{"symbol":&symbol,"strategy_key":"qoin-vector-baseline","window_end_ms":{"$lte":at_ms}};
        if let Some(venue)=q.venue.as_deref(){filter.insert("venue",venue);}
        let options=FindOneOptions::builder().sort(doc!{"window_end_ms":-1}).build();
        return match s.state_paced_decisions.find_one(filter,Some(options)).await {
            Ok(Some(mut document))=>{
                document.remove("_id");
                let mut value = mongodb::bson::from_document::<serde_json::Value>(document).unwrap_or_default();
                ensure_evidence_readiness_payload(&mut value);
                (StatusCode::OK,Json(value))
            }
            Ok(None)=>(StatusCode::NOT_FOUND,Json(serde_json::json!({
                "error":"no state-paced decision exists at or before this timestamp",
                "symbol":symbol,"at_ms":at_ms
            }))),
            Err(error)=>{
                tracing::error!(%error,"historical state-paced decision lookup failed");
                (StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"historical decision storage unavailable"})))
            }
        };
    }
    let limit=q.limit.unwrap_or(120).clamp(1,500);
    let mut filter=doc!{"symbol":&symbol,"strategy_key":"qoin-vector-baseline"};
    if let Some(venue)=q.venue.as_deref(){filter.insert("venue",venue);}
    let options=FindOptions::builder().sort(doc!{"window_end_ms":-1}).limit(limit).build();
    let mut cursor=match s.state_paced_decisions.find(filter,Some(options)).await {
        Ok(cursor)=>cursor,
        Err(error)=>{
            tracing::error!(error=%error,"state-paced decision history query failed");
            return (StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"decision history unavailable","symbol":symbol})));
        }
    };
    let mut items=Vec::new();
    loop {
        match cursor.try_next().await {
            Ok(Some(mut document))=>{
                document.remove("_id");
                let mut value = mongodb::bson::from_document::<serde_json::Value>(document).unwrap_or_default();
                ensure_evidence_readiness_payload(&mut value);
                items.push(value);
            }
            Ok(None)=>break,
            Err(error)=>{
                tracing::error!(error=%error,"state-paced decision history cursor failed");
                return (StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"decision history read failed","symbol":symbol})));
            }
        }
    }
    items.reverse();
    (StatusCode::OK,Json(serde_json::json!({"symbol":symbol,"items":items,"count":items.len(),"limit":limit})))
}
async fn fetch_registry_json(
    client: &reqwest::Client,
    url: &str,
    query: &[(&str, &str)],
    max_bytes: usize,
) -> Result<serde_json::Value, String> {
    let response = client.get(url).query(query).send().await
        .map_err(|error| format!("provider request failed: {error}"))?;
    let status = response.status();
    if !status.is_success() {
        return Err(format!("provider returned HTTP {}", status.as_u16()));
    }
    if response.content_length().is_some_and(|length| length > max_bytes as u64) {
        return Err("provider response exceeded the registry size limit".into());
    }
    let bytes = response.bytes().await
        .map_err(|error| format!("provider response read failed: {error}"))?;
    if bytes.len() > max_bytes {
        return Err("provider response exceeded the registry size limit".into());
    }
    serde_json::from_slice(&bytes).map_err(|_| "provider returned invalid JSON".into())
}

pub(crate) async fn build_instrument_registry() -> serde_json::Value {
    use std::{sync::OnceLock, time::Instant};
    static REGISTRY_CACHE: OnceLock<tokio::sync::Mutex<Option<(Instant, serde_json::Value)>>> = OnceLock::new();
    let cache = REGISTRY_CACHE.get_or_init(|| tokio::sync::Mutex::new(None));
    let mut cached = cache.lock().await;
    if let Some((created_at, payload)) = cached.as_ref() {
        if created_at.elapsed() < std::time::Duration::from_secs(300) {
            return payload.clone();
        }
    }

    let finnhub_key = env::var("FINNHUB_API_KEY").unwrap_or_default();
    let binance_enabled = stream_enabled("QOIN_BINANCE_STREAM_ENABLED", true);
    let binance_coinm_enabled = stream_enabled("QOIN_BINANCE_COINM_STREAM_ENABLED", true);
    let binance_options_enabled = stream_enabled("QOIN_BINANCE_OPTIONS_STREAM_ENABLED", true);
    let mut items = serde_json::json!([
      {"symbol":"BTC/USD","engine_symbol":"BTCUSDT","name":"Bitcoin","asset_class":"Crypto","venue":"Binance USD-M","venue_id":"binance_usdm","provider":"Binance public market stream","description":"Bitcoin perpetual · USDT quote","quote_currency":"USDT"},
      {"symbol":"ETH/USD","engine_symbol":"ETHUSDT","name":"Ethereum","asset_class":"Crypto","venue":"Binance USD-M","venue_id":"binance_usdm","provider":"Binance public market stream","description":"Ether perpetual · USDT quote","quote_currency":"USDT"},
      {"symbol":"BTC/USD","engine_symbol":"BTCUSD_COINBASE","name":"Bitcoin","asset_class":"Crypto","venue":"Coinbase Advanced Trade","venue_id":"coinbase_advanced_trade","provider":"Coinbase public market stream","description":"Bitcoin spot · USD quote","quote_currency":"USD"},
      {"symbol":"ETH/USD","engine_symbol":"ETHUSD_COINBASE","name":"Ethereum","asset_class":"Crypto","venue":"Coinbase Advanced Trade","venue_id":"coinbase_advanced_trade","provider":"Coinbase public market stream","description":"Ether spot · USD quote","quote_currency":"USD"},
      {"symbol":"SOL/USD","engine_symbol":"SOLUSD_COINBASE","name":"Solana","asset_class":"Crypto","venue":"Coinbase Advanced Trade","venue_id":"coinbase_advanced_trade","provider":"Coinbase public market stream","description":"Solana spot · USD quote","quote_currency":"USD"},
      {"symbol":"BTC/USD","engine_symbol":"BTCUSD_KRAKEN","name":"Bitcoin","asset_class":"Crypto","venue":"Kraken Spot","venue_id":"kraken_spot","provider":"Kraken public market stream","description":"Bitcoin spot · USD quote","quote_currency":"USD"},
      {"symbol":"ETH/USD","engine_symbol":"ETHUSD_KRAKEN","name":"Ethereum","asset_class":"Crypto","venue":"Kraken Spot","venue_id":"kraken_spot","provider":"Kraken public market stream","description":"Ether spot · USD quote","quote_currency":"USD"},
      {"symbol":"SOL/USD","engine_symbol":"SOLUSD_KRAKEN","name":"Solana","asset_class":"Crypto","venue":"Kraken Spot","venue_id":"kraken_spot","provider":"Kraken public market stream","description":"Solana spot · USD quote","quote_currency":"USD"},
      {"symbol":"SOL/USD","engine_symbol":"SOLUSDT","name":"Solana","asset_class":"Crypto","venue":"Binance USD-M","venue_id":"binance_usdm","provider":"Binance public market stream","description":"Solana perpetual · USDT quote","quote_currency":"USDT"},
      {"symbol":"BNB/USD","engine_symbol":"BNBUSDT","name":"BNB","asset_class":"Crypto","venue":"Binance USD-M","venue_id":"binance_usdm","provider":"Binance public market stream","description":"BNB perpetual · USDT quote","quote_currency":"USDT"},
      {"symbol":"XRP/USD","engine_symbol":"XRPUSDT","name":"XRP","asset_class":"Crypto","venue":"Binance USD-M","venue_id":"binance_usdm","provider":"Binance public market stream","description":"XRP perpetual · USDT quote","quote_currency":"USDT"},
      {"symbol":"DOGE/USD","engine_symbol":"DOGEUSDT","name":"Dogecoin","asset_class":"Crypto","venue":"Binance USD-M","venue_id":"binance_usdm","provider":"Binance public market stream","description":"Dogecoin perpetual · USDT quote","quote_currency":"USDT"},
      {"symbol":"AAPL","engine_symbol":"AAPL","name":"Apple","asset_class":"Equities","venue":"NASDAQ","venue_id":"finnhub","provider":"Finnhub","description":"Apple Inc. · common stock","quote_currency":"USD"},
      {"symbol":"MSFT","engine_symbol":"MSFT","name":"Microsoft","asset_class":"Equities","venue":"NASDAQ","venue_id":"finnhub","provider":"Finnhub","description":"Microsoft Corporation · common stock","quote_currency":"USD"},
      {"symbol":"NVDA","engine_symbol":"NVDA","name":"NVIDIA","asset_class":"Equities","venue":"NASDAQ","venue_id":"finnhub","provider":"Finnhub","description":"NVIDIA Corporation · common stock","quote_currency":"USD"},
      {"symbol":"AMZN","engine_symbol":"AMZN","name":"Amazon","asset_class":"Equities","venue":"NASDAQ","venue_id":"finnhub","provider":"Finnhub","description":"Amazon.com Inc. · common stock","quote_currency":"USD"},
      {"symbol":"GOOGL","engine_symbol":"GOOGL","name":"Alphabet","asset_class":"Equities","venue":"NASDAQ","venue_id":"finnhub","provider":"Finnhub","description":"Alphabet Inc. · Class A","quote_currency":"USD"},
      {"symbol":"META","engine_symbol":"META","name":"Meta Platforms","asset_class":"Equities","venue":"NASDAQ","venue_id":"finnhub","provider":"Finnhub","description":"Meta Platforms Inc. · common stock","quote_currency":"USD"},
      {"symbol":"TSLA","engine_symbol":"TSLA","name":"Tesla","asset_class":"Equities","venue":"NASDAQ","venue_id":"finnhub","provider":"Finnhub","description":"Tesla Inc. · common stock","quote_currency":"USD"},
      {"symbol":"EUR/USD","engine_symbol":"OANDA:EUR_USD","name":"Euro / US Dollar","asset_class":"FX","venue":"OANDA","venue_id":"finnhub","provider":"Finnhub","description":"Major FX pair","quote_currency":"USD"},
      {"symbol":"GBP/USD","engine_symbol":"OANDA:GBP_USD","name":"Pound / US Dollar","asset_class":"FX","venue":"OANDA","venue_id":"finnhub","provider":"Finnhub","description":"Major FX pair","quote_currency":"USD"},
      {"symbol":"USD/JPY","engine_symbol":"OANDA:USD_JPY","name":"US Dollar / Yen","asset_class":"FX","venue":"OANDA","venue_id":"finnhub","provider":"Finnhub","description":"Major FX pair","quote_currency":"JPY"},
      {"symbol":"AUD/USD","engine_symbol":"OANDA:AUD_USD","name":"Australian Dollar / US Dollar","asset_class":"FX","venue":"OANDA","venue_id":"finnhub","provider":"Finnhub","description":"Major FX pair","quote_currency":"USD"},
      {"symbol":"SPX500","engine_symbol":"OANDA:SPX500_USD","name":"S&P 500","asset_class":"Indices","venue":"OANDA","venue_id":"finnhub","provider":"Finnhub","description":"US large-cap equity index CFD reference","quote_currency":"USD"},
      {"symbol":"NAS100","engine_symbol":"OANDA:NAS100_USD","name":"NASDAQ 100","asset_class":"Indices","venue":"OANDA","venue_id":"finnhub","provider":"Finnhub","description":"US technology-heavy equity index reference","quote_currency":"USD"},
      {"symbol":"US30","engine_symbol":"OANDA:US30_USD","name":"Dow Jones 30","asset_class":"Indices","venue":"OANDA","venue_id":"finnhub","provider":"Finnhub","description":"US blue-chip equity index reference","quote_currency":"USD"},
      {"symbol":"GER40","engine_symbol":"OANDA:DE30_EUR","name":"DAX 40","asset_class":"Indices","venue":"OANDA","venue_id":"finnhub","provider":"Finnhub","description":"German equity index reference","quote_currency":"EUR"},
      {"symbol":"XAU/USD","engine_symbol":"OANDA:XAU_USD","name":"Gold","asset_class":"Commodities","venue":"OANDA","venue_id":"finnhub","provider":"Finnhub","description":"Gold spot reference","quote_currency":"USD"},
      {"symbol":"XAG/USD","engine_symbol":"OANDA:XAG_USD","name":"Silver","asset_class":"Commodities","venue":"OANDA","venue_id":"finnhub","provider":"Finnhub","description":"Silver spot reference","quote_currency":"USD"},
      {"symbol":"WTI","engine_symbol":"OANDA:WTICO_USD","name":"WTI Crude Oil","asset_class":"Commodities","venue":"OANDA","venue_id":"finnhub","provider":"Finnhub","description":"US crude oil reference","quote_currency":"USD"},
      {"symbol":"BRENT","engine_symbol":"OANDA:BCO_USD","name":"Brent Crude","asset_class":"Commodities","venue":"OANDA","venue_id":"finnhub","provider":"Finnhub","description":"Brent crude oil reference","quote_currency":"USD"},
      {"symbol":"NATGAS","engine_symbol":"OANDA:NATGAS_USD","name":"Natural Gas","asset_class":"Commodities","venue":"OANDA","venue_id":"finnhub","provider":"Finnhub","description":"Natural gas reference","quote_currency":"USD"}
    ]).as_array().cloned().unwrap_or_default();

    let http = reqwest::Client::builder().timeout(std::time::Duration::from_secs(8))
        .build().ok();
    let mut provider_status = serde_json::json!({
        "finnhub_stocks": if finnhub_key.trim().is_empty() {"not_configured"} else {"pending"},
        "finnhub_forex": if finnhub_key.trim().is_empty() {"not_configured"} else {"pending"},
        "binance_usdm": "pending",
        "binance_coinm": "pending",
        "binance_options": "pending"
    });

    if let Some(client) = http.as_ref() {
        let (stock_result, exchanges_result, usdm_result, coinm_result, options_result,
            usdm_funding_result, coinm_funding_result) = tokio::join!(
            async {
                if finnhub_key.trim().is_empty() { return Ok(serde_json::Value::Null); }
                fetch_registry_json(client, "https://finnhub.io/api/v1/stock/symbol",
                    &[("exchange", "US"), ("token", finnhub_key.as_str())], 24 * 1024 * 1024).await
            },
            async {
                if finnhub_key.trim().is_empty() { return Ok(serde_json::Value::Null); }
                fetch_registry_json(client, "https://finnhub.io/api/v1/forex/exchange",
                    &[("token", finnhub_key.as_str())], 256 * 1024).await
            },
            fetch_registry_json(client, "https://fapi.binance.com/fapi/v1/exchangeInfo", &[], 16 * 1024 * 1024),
            fetch_registry_json(client, "https://dapi.binance.com/dapi/v1/exchangeInfo", &[], 16 * 1024 * 1024),
            fetch_registry_json(client, "https://eapi.binance.com/eapi/v1/exchangeInfo", &[], 16 * 1024 * 1024),
            fetch_registry_json(client, "https://fapi.binance.com/fapi/v1/fundingInfo", &[], 2 * 1024 * 1024),
            fetch_registry_json(client, "https://dapi.binance.com/dapi/v1/fundingInfo", &[], 2 * 1024 * 1024)
        );

        if !finnhub_key.trim().is_empty() {
            match stock_result {
                Ok(payload) => {
                    if let Some(rows) = payload.as_array() {
                        let mut added = 0usize;
                        for row in rows {
                            let symbol = row.get("symbol").and_then(|v| v.as_str()).unwrap_or("").trim();
                            let kind = row.get("type").and_then(|v| v.as_str()).unwrap_or("");
                            if symbol.is_empty() || symbol.len() > 48
                                || !kind.eq_ignore_ascii_case("Common Stock") {
                                continue;
                            }
                            let name = row.get("description").and_then(|v| v.as_str()).unwrap_or(symbol);
                            let venue = row.get("mic").and_then(|v| v.as_str()).filter(|v| !v.is_empty()).unwrap_or("US listed");
                            let currency = row.get("currency").and_then(|v| v.as_str()).unwrap_or("USD");
                            items.push(serde_json::json!({
                                "symbol": row.get("displaySymbol").and_then(|v| v.as_str()).filter(|v| !v.is_empty()).unwrap_or(symbol),
                                "engine_symbol": symbol, "name": name, "asset_class": "Equities",
                                "venue": venue, "venue_id": "finnhub", "provider": "Finnhub symbol catalogue",
                                "provider_status": "catalogue_available", "description": format!("{kind} · {name}"),
                                "quote_currency": currency
                            }));
                            added += 1;
                        }
                        provider_status["finnhub_stocks"] = serde_json::json!({"status":"ok","count":added});
                    } else {
                        provider_status["finnhub_stocks"] = serde_json::json!({"status":"invalid_response"});
                    }
                }
                Err(error) => {
                    tracing::warn!(error=%error, "Finnhub stock symbol catalogue unavailable");
                    provider_status["finnhub_stocks"] = serde_json::json!({"status":"unavailable","message":error});
                }
            }

            let exchange_names = match exchanges_result {
                Ok(payload) => payload.as_array().cloned().unwrap_or_default().into_iter()
                    .filter_map(|value| value.as_str().map(str::trim).filter(|value| !value.is_empty()).map(str::to_owned))
                    .take(12).collect::<Vec<_>>(),
                Err(error) => {
                    tracing::warn!(error=%error, "Finnhub FX exchange catalogue unavailable");
                    provider_status["finnhub_forex"] = serde_json::json!({"status":"unavailable","message":error});
                    Vec::new()
                }
            };
            let forex_results = futures_util::future::join_all(exchange_names.iter().map(|exchange| {
                let finnhub_key = finnhub_key.clone();
                async move {
                    let result = fetch_registry_json(client, "https://finnhub.io/api/v1/forex/symbol",
                        &[("exchange", exchange.as_str()), ("token", finnhub_key.as_str())], 4 * 1024 * 1024).await;
                    (exchange.clone(), result)
                }
            })).await;
            let mut forex_count = 0usize;
            let mut forex_failures = Vec::new();
            if exchange_names.is_empty() && provider_status["finnhub_forex"].as_str() == Some("pending") {
                forex_failures.push("provider returned no supported exchanges".to_owned());
            }
            for (exchange, result) in forex_results {
                match result {
                    Ok(payload) => {
                        if let Some(rows) = payload.as_array() {
                            for row in rows {
                                let symbol = row.get("symbol").and_then(|v| v.as_str()).unwrap_or("").trim();
                                if symbol.is_empty() || symbol.len() > 64 { continue; }
                                let display = row.get("displaySymbol").and_then(|v| v.as_str()).filter(|v| !v.is_empty()).unwrap_or(symbol);
                                let name = row.get("description").and_then(|v| v.as_str()).filter(|v| !v.is_empty()).unwrap_or(display);
                                let quote = display.split('/').nth(1).unwrap_or("USD");
                                items.push(serde_json::json!({
                                    "symbol": display, "engine_symbol": symbol, "name": name, "asset_class": "FX",
                                    "venue": exchange, "venue_id": "finnhub", "provider": "Finnhub FX symbol catalogue",
                                    "provider_status": "catalogue_available", "description": format!("Spot FX · {exchange}"),
                                    "quote_currency": quote
                                }));
                                forex_count += 1;
                            }
                        } else {
                            forex_failures.push(format!("{exchange}: invalid response"));
                        }
                    }
                    Err(error) => {
                        tracing::warn!(exchange, error=%error, "Finnhub FX symbol catalogue unavailable");
                        forex_failures.push(format!("{exchange}: {error}"));
                    }
                }
            }
            if provider_status["finnhub_forex"].as_str() == Some("pending") || !forex_failures.is_empty() {
                provider_status["finnhub_forex"] = if forex_failures.is_empty() {
                    serde_json::json!({"status":"ok","count":forex_count})
                } else {
                    serde_json::json!({"status":"partial","count":forex_count,"errors":forex_failures})
                };
            }
        }

        for (venue_id, status_key, result, funding_result) in [
            ("binance_usdm", "binance_usdm", usdm_result, usdm_funding_result),
            ("binance_coinm", "binance_coinm", coinm_result, coinm_funding_result),
        ] {
            let funding_payload = funding_result.ok();
            let funding_metadata_available = funding_payload.as_ref().map(|payload| payload.is_array()).unwrap_or(false);
            match result {
                Ok(payload) => {
                    if let Some(rows) = payload.get("symbols").and_then(|v| v.as_array()) {
                        let mut added = 0usize;
                        for row in rows {
                            if row.get("status").and_then(|v| v.as_str()) != Some("TRADING") { continue; }
                            let contract_type = row.get("contractType").and_then(|v| v.as_str()).unwrap_or("");
                            if !["PERPETUAL", "CURRENT_QUARTER", "NEXT_QUARTER"].contains(&contract_type) { continue; }
                            let symbol = row.get("symbol").and_then(|v| v.as_str()).unwrap_or("");
                            let base = row.get("baseAsset").and_then(|v| v.as_str()).unwrap_or("");
                            let quote = row.get("quoteAsset").and_then(|v| v.as_str()).unwrap_or("");
                            if symbol.is_empty() || base.is_empty() || quote.is_empty() { continue; }
                            let margin = row.get("marginAsset").and_then(|v| v.as_str()).unwrap_or(quote);
                            let expiry_ts_ms = row.get("deliveryDate").and_then(|v| v.as_i64()).filter(|value| *value > 0);
                            if contract_type == "PERPETUAL" && !funding_metadata_available { continue; }
                            let funding_hours = if contract_type == "PERPETUAL" {
                                let adjusted = funding_payload.as_ref().and_then(|payload| payload.as_array())
                                    .and_then(|rows| rows.iter().find(|entry| entry.get("symbol").and_then(|v| v.as_str()) == Some(symbol)));
                                match adjusted {
                                    Some(entry) => entry.get("fundingIntervalHours").and_then(|v| v.as_i64())
                                        .or_else(|| entry.get("fundingIntervalHours").and_then(|v| v.as_str()).and_then(|value| value.parse::<i64>().ok()))
                                        .filter(|hours| *hours > 0),
                                    None => Some(8_i64),
                                }
                            } else { None };
                            if contract_type == "PERPETUAL" && funding_hours.is_none() { continue; }
                            let funding_interval_ms = funding_hours.and_then(|hours| hours.checked_mul(3_600_000));
                            let filters = row.get("filters").and_then(|v| v.as_array()).cloned().unwrap_or_default();
                            let filter_value = |filter_type: &str, field: &str| filters.iter()
                                .find(|filter| filter.get("filterType").and_then(|v| v.as_str()) == Some(filter_type))
                                .and_then(|filter| filter.get(field)).and_then(|v| v.as_str());
                            let tick_size = filter_value("PRICE_FILTER", "tickSize").unwrap_or("");
                            let quantity_step = filter_value("LOT_SIZE", "stepSize").unwrap_or("");
                            let contract_size = row.get("contractSize").and_then(|v| v.as_str()).unwrap_or("1");
                            let display = if contract_type == "PERPETUAL" { format!("{base}/{quote} PERP") } else { format!("{base}/{quote} {contract_type}") };
                            items.push(serde_json::json!({
                                "symbol": display, "engine_symbol": symbol, "name": format!("{base} {contract_type}"),
                                "asset_class": "Derivatives", "venue": if venue_id == "binance_usdm" {"Binance USD-M"} else {"Binance COIN-M"},
                                "venue_id": venue_id, "provider": "Binance public exchangeInfo",
                                "provider_status": "catalogue_available",
                                "description": format!("{contract_type} futures contract · {margin} margined"),
                                "quote_currency": quote, "base_currency": base, "settlement_currency": margin,
                                "margin_currency": margin, "inverse": venue_id == "binance_coinm",
                                "contract_value": if venue_id == "binance_coinm" { Some(contract_size) } else { None },
                                "funding_interval_ms": funding_interval_ms,
                                "contract_type": contract_type, "contract_multiplier": contract_size,
                                "tick_size": tick_size, "quantity_step": quantity_step,
                                "expiry_ts_ms": expiry_ts_ms
                            }));
                            added += 1;
                        }
                        provider_status[status_key] = serde_json::json!({
                            "status": if funding_metadata_available {"ok"} else {"partial_funding_metadata_unavailable"},
                            "count":added
                        });
                    } else {
                        provider_status[status_key] = serde_json::json!({"status":"invalid_response"});
                    }
                }
                Err(error) => {
                    tracing::warn!(venue_id, error=%error, "Binance derivatives catalogue unavailable");
                    provider_status[status_key] = serde_json::json!({"status":"unavailable","message":error});
                }
            }
        }

        match options_result {
            Ok(payload) => {
                if let Some(rows) = payload.get("optionSymbols").and_then(|v| v.as_array()) {
                    let mut added = 0usize;
                    for row in rows {
                        if row.get("status").and_then(|v| v.as_str()) != Some("TRADING") { continue; }
                        let symbol = row.get("symbol").and_then(|v| v.as_str()).unwrap_or("");
                        let underlying = row.get("underlying").and_then(|v| v.as_str()).unwrap_or("");
                        let quote = row.get("quoteAsset").and_then(|v| v.as_str()).unwrap_or("USDT");
                        let settle_asset = payload.get("optionContracts").and_then(|v| v.as_array())
                            .and_then(|contracts| contracts.iter().find(|contract|
                                contract.get("underlying").and_then(|v| v.as_str()) == Some(underlying)))
                            .and_then(|contract| contract.get("settleAsset").and_then(|v| v.as_str()));
                        let Some(settlement_currency) = settle_asset else { continue; };
                        let side = row.get("side").and_then(|v| v.as_str()).unwrap_or("");
                        let strike = row.get("strikePrice").and_then(|v| v.as_str()).unwrap_or("");
                        let Some(expiry_ts_ms) = row.get("expiryDate").and_then(|v| v.as_i64()) else { continue; };
                        if symbol.is_empty() || underlying.is_empty() || !["CALL", "PUT"].contains(&side) {
                            continue;
                        }
                        let base = underlying.strip_suffix(quote).unwrap_or(underlying);
                        let contract_type = row.get("contractType").and_then(|v| v.as_str()).unwrap_or("CRYPTO_OPTIONS");
                        let filters = row.get("filters").and_then(|v| v.as_array()).cloned().unwrap_or_default();
                        let filter_value = |filter_type: &str, field: &str| filters.iter()
                            .find(|filter| filter.get("filterType").and_then(|v| v.as_str()) == Some(filter_type))
                            .and_then(|filter| filter.get(field)).and_then(|v| v.as_str());
                        let tick_size = filter_value("PRICE_FILTER", "tickSize").unwrap_or("");
                        let quantity_step = filter_value("LOT_SIZE", "stepSize").unwrap_or("");
                        let minimum_quantity = filter_value("LOT_SIZE", "minQty").unwrap_or("");
                        let contract_multiplier = row.get("unit").and_then(|v| v.as_i64())
                            .filter(|value| *value > 0).map(|value| value.to_string()).unwrap_or_default();
                        if tick_size.is_empty() || quantity_step.is_empty()
                            || minimum_quantity.is_empty() || contract_multiplier.is_empty() {
                            continue;
                        }
                        items.push(serde_json::json!({
                            "symbol": symbol, "engine_symbol": symbol, "name": format!("{base} {side} {strike}"),
                            "asset_class": "Derivatives", "venue": "Binance Options", "venue_id": "binance_options",
                            "provider": "Binance public options exchangeInfo", "provider_status": "catalogue_available",
                            "description": format!("{contract_type} {side} option · strike {strike} · expiry {expiry_ts_ms}"),
                            "quote_currency": quote, "underlying": underlying, "expiry_ts_ms": expiry_ts_ms,
                            "strike_price": strike, "option_right": side, "contract_type": contract_type,
                            "base_currency": base, "settlement_currency": settlement_currency, "margin_currency": settlement_currency,
                            "exercise_style": "EUROPEAN", "inverse": false,
                            "contract_multiplier": contract_multiplier, "tick_size": tick_size,
                            "quantity_step": quantity_step, "minimum_quantity": minimum_quantity
                        }));
                        added += 1;
                    }
                    provider_status["binance_options"] = serde_json::json!({"status":"ok","count":added});
                } else {
                    provider_status["binance_options"] = serde_json::json!({"status":"invalid_response"});
                }
            }
            Err(error) => {
                tracing::warn!(error=%error, "Binance options catalogue unavailable");
                provider_status["binance_options"] = serde_json::json!({"status":"unavailable","message":error});
            }
        }
    } else {
        provider_status["binance_usdm"] = serde_json::json!({"status":"http_client_unavailable"});
        provider_status["binance_coinm"] = serde_json::json!({"status":"http_client_unavailable"});
        provider_status["binance_options"] = serde_json::json!({"status":"http_client_unavailable"});
        if !finnhub_key.trim().is_empty() {
            provider_status["finnhub_stocks"] = serde_json::json!({"status":"http_client_unavailable"});
            provider_status["finnhub_forex"] = serde_json::json!({"status":"http_client_unavailable"});
        }
    }

    for row in &mut items {
        let venue_id = row.get("venue_id").and_then(|v| v.as_str()).unwrap_or_default();
        if venue_id == "coinbase_advanced_trade" {
            let enabled = stream_enabled("QOIN_COINBASE_STREAM_ENABLED", true);
            row["provider_status"] = serde_json::json!(if enabled {"public_stream_enabled"} else {"stream_disabled"});
        } else if venue_id == "kraken_spot" {
            let enabled = stream_enabled("QOIN_KRAKEN_STREAM_ENABLED", true);
            row["provider_status"] = serde_json::json!(if enabled {"public_stream_enabled"} else {"stream_disabled"});
        } else if venue_id == "binance_usdm" {
            row["provider_status"] = serde_json::json!(if binance_enabled {"catalogue_available_stream_configurable"} else {"stream_disabled"});
        } else if venue_id == "binance_coinm" {
            row["provider_status"] = serde_json::json!(if binance_coinm_enabled {"catalogue_available_stream_configurable"} else {"stream_disabled"});
        } else if venue_id == "binance_options" {
            row["provider_status"] = serde_json::json!(if binance_options_enabled {"catalogue_available_stream_configurable"} else {"stream_disabled"});
        } else if venue_id == "finnhub" && row.get("provider_status").and_then(|v| v.as_str()) != Some("catalogue_available") {
            row["provider_status"] = serde_json::json!(if finnhub_key.trim().is_empty() {"seed_only_requires_FINNHUB_API_KEY"} else {"provider_key_configured"});
        }
    }
    let count = items.len();
    let payload = serde_json::json!({
        "source":"Qoin multi-provider instrument registry",
        "providers":provider_status,
        "items":items,
        "count":count,
        "generated_at":chrono::Utc::now().to_rfc3339()
    });
    *cached = Some((Instant::now(), payload.clone()));
    payload
}



fn canonical_definition_from_registry_item(
    item: &serde_json::Value,
) -> Option<crate::market_instrument::InstrumentDefinition> {
    use rust_decimal::Decimal;
    use std::str::FromStr;
    use crate::market_instrument::{InstrumentDefinition, MarketClass, OptionExerciseStyle, OptionRight, SettlementType};
    let text = |key: &str| item.get(key).and_then(serde_json::Value::as_str).map(str::trim).filter(|v| !v.is_empty());
    let asset_class = text("asset_class")?;
    let venue_id = text("venue_id")?;
    let native_symbol = text("engine_symbol")?;
    let quote_currency = text("quote_currency")?.to_ascii_uppercase();
    let settlement_currency = text("settlement_currency").unwrap_or(&quote_currency).to_ascii_uppercase();
    let decimal = |key: &str| text(key).and_then(|value| Decimal::from_str(value).ok()).filter(|value| *value > Decimal::ZERO);
    let contract_multiplier = if asset_class == "Derivatives" {
        decimal("contract_multiplier")?
    } else {
        decimal("contract_multiplier").unwrap_or(Decimal::ONE)
    };
    let (market_class, base_currency, underlying_instrument_id, expiry_ts_ms, strike_price, option_right, settlement_type) =
        match asset_class {
            "FX" => {
                let pair = text("symbol")?.split('/').collect::<Vec<_>>();
                if pair.len() != 2 { return None; }
                (MarketClass::Forex, Some(pair[0].to_ascii_uppercase()), None, None, None, None, None)
            }
            "Equities" => (MarketClass::Equity, None, None, None, None, None, None),
            "Derivatives" => {
                let contract_type = text("contract_type")?;
                let base = text("base_currency")?.to_ascii_uppercase();
                let underlying = text("underlying").map(str::to_owned)
                    .unwrap_or(format!("{base}{quote_currency}"));
                if contract_type == "CRYPTO_OPTIONS" || text("option_right").is_some() {
                    let right = match text("option_right")? {
                        "CALL" => OptionRight::Call, "PUT" => OptionRight::Put, _ => return None,
                    };
                    let expiry = item.get("expiry_ts_ms").and_then(serde_json::Value::as_i64).filter(|v| *v > 0)?;
                    let strike = decimal("strike_price")?;
                    (MarketClass::Option, Some(base), Some(format!("{venue_id}:{underlying}")),
                        Some(expiry), Some(strike), Some(right), Some(SettlementType::Cash))
                } else if contract_type == "PERPETUAL" {
                    (MarketClass::PerpetualSwap, Some(base), Some(format!("{venue_id}:{underlying}")),
                        None, None, None, Some(SettlementType::Cash))
                } else {
                    let expiry = item.get("expiry_ts_ms").and_then(serde_json::Value::as_i64).filter(|v| *v > 0)?;
                    (MarketClass::Future, Some(base), Some(format!("{venue_id}:{underlying}")),
                        Some(expiry), None, None, Some(SettlementType::Cash))
                }
            }
            _ => return None,
        };
    let tick_size = decimal("tick_size").or_else(|| match market_class {
        MarketClass::Forex if quote_currency == "JPY" => Some(Decimal::new(1, 3)),
        MarketClass::Forex => Some(Decimal::new(1, 5)),
        MarketClass::Equity => Some(Decimal::new(1, 2)),
        _ => None,
    })?;
    let quantity_step = decimal("quantity_step").or(match market_class {
        MarketClass::Forex | MarketClass::Equity => Some(Decimal::ONE),
        _ => None,
    })?;
    let exercise_style = if market_class == MarketClass::Option {
        Some(match text("exercise_style")?.to_ascii_uppercase().as_str() {
            "EUROPEAN" => OptionExerciseStyle::European,
            "AMERICAN" => OptionExerciseStyle::American,
            "BERMUDAN" => OptionExerciseStyle::Bermudan,
            _ => return None,
        })
    } else { None };
    let inverse = item.get("inverse").and_then(serde_json::Value::as_bool).unwrap_or(false);
    let contract_value = if inverse { Some(decimal("contract_value")?) } else { None };
    let funding_interval_ms = if market_class == MarketClass::PerpetualSwap {
        Some(item.get("funding_interval_ms").and_then(serde_json::Value::as_i64).filter(|v| *v > 0)?)
    } else { None };
    let margin_currency = if market_class.is_derivative() {
        Some(text("margin_currency").unwrap_or(&settlement_currency).to_ascii_uppercase())
    } else { None };
    let last_trade_ts_ms = item.get("last_trade_ts_ms").and_then(serde_json::Value::as_i64);
    let delivery_ts_ms = item.get("delivery_ts_ms").and_then(serde_json::Value::as_i64);
    let definition = InstrumentDefinition {
        instrument_id: format!("{venue_id}:{native_symbol}"),
        market_class, venue_id: venue_id.to_owned(), native_symbol: native_symbol.to_owned(),
        underlying_instrument_id, base_currency, quote_currency, settlement_currency,
        contract_multiplier, tick_size, quantity_step,
        activity_threshold: decimal("activity_threshold"),
        expiry_ts_ms, strike_price, option_right, settlement_type,
        exercise_style, margin_currency, inverse, contract_value, funding_interval_ms,
        last_trade_ts_ms, delivery_ts_ms,
    };
    definition.validate().ok()?;
    Some(definition)
}

pub(crate) async fn sync_registry_definitions(state: &AppState, payload: &serde_json::Value) -> (usize, usize) {
    use futures_util::StreamExt;
    let Some(items) = payload.get("items").and_then(serde_json::Value::as_array) else { return (0, 0); };
    let definitions = items.iter().filter_map(canonical_definition_from_registry_item).collect::<Vec<_>>();
    let skipped_at_normalization = items.len().saturating_sub(definitions.len());
    let collection = state.market_instrument_definitions.clone();
    let results = futures_util::stream::iter(definitions)
        .map(|definition| {
            let collection = collection.clone();
            async move {
                let filter = doc! { "venue_id": &definition.venue_id, "native_symbol": &definition.native_symbol };
                let document = match mongodb::bson::to_document(&definition) {
                    Ok(value) => value,
                    Err(error) => {
                        tracing::warn!(error=%error, "registry definition serialization failed");
                        return false;
                    }
                };
                match collection.replace_one(
                    filter, document, Some(mongodb::options::ReplaceOptions::builder().upsert(true).build()),
                ).await {
                    Ok(_) => true,
                    Err(error) => {
                        tracing::warn!(error=%error,venue=%definition.venue_id,symbol=%definition.native_symbol,
                            "provider catalogue instrument registration failed");
                        false
                    }
                }
            }
        })
        .buffer_unordered(16)
        .collect::<Vec<_>>()
        .await;
    let registered = results.iter().filter(|success| **success).count();
    let failed = results.len().saturating_sub(registered);
    (registered, skipped_at_normalization + failed)
}

/// Register or replace an explicit canonical market instrument mapping.
/// Protected by the internal ingestion credential; this does not enable execution.
pub(crate) async fn put_market_instrument_definition(
    State(s): State<AppState>,
    headers: HeaderMap,
    Json(definition): Json<crate::market_instrument::InstrumentDefinition>,
) -> impl IntoResponse {
    if !ledger_maintenance_token_authorized(&headers) {
        return (StatusCode::UNAUTHORIZED, Json(serde_json::json!({"error":"unauthorized"})));
    }
    if let Err(error) = definition.validate() {
        return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({
            "error":"invalid_instrument_definition","detail":error.to_string()
        })));
    }
    if crate::asset_universe::AssetClass::from_market_class(definition.market_class).is_none() {
        return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({
            "error":"unsupported_weight_asset_class",
            "detail":"Only canonical Forex, equity, and derivative definitions enter the shared weight book."
        })));
    }
    let filter = doc! {
        "venue_id": &definition.venue_id,
        "native_symbol": &definition.native_symbol,
    };
    let document = match mongodb::bson::to_document(&definition) {
        Ok(value) => value,
        Err(_) => return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"instrument_definition_serialization_failed"}))),
    };
    match s.market_instrument_definitions.replace_one(
            filter, document, Some(mongodb::options::ReplaceOptions::builder().upsert(true).build()),
    ).await {
        Ok(_) => (StatusCode::OK, Json(serde_json::json!({
            "status":"registered",
            "instrument_id":definition.instrument_id,
            "market_class":definition.market_class,
            "venue_id":definition.venue_id,
            "native_symbol":definition.native_symbol,
            "execution_enabled":false
        }))),
        Err(error) => {
            tracing::error!(error=%error,venue=%definition.venue_id,symbol=%definition.native_symbol,
                "canonical instrument definition persistence failed");
            (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"instrument_registry_unavailable"})))
        }
    }
}


pub(crate) async fn get_asset_universe_weights(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> impl IntoResponse {
    if !ledger_maintenance_token_authorized(&headers) {
        return (StatusCode::UNAUTHORIZED, Json(serde_json::json!({"error":"unauthorized"})));
    }
    match state.weight_book.snapshot() {
        Ok(mut snapshot) => {
            let total_instruments = snapshot.instruments.len();
            snapshot.instruments.truncate(100);
            (StatusCode::OK, Json(serde_json::json!({
                "status":"ok",
                "total_instruments":total_instruments,
                "returned_instruments":snapshot.instruments.len(),
                "active_weighted_instruments":snapshot.active_weighted_instruments,
                "counts_by_asset":snapshot.counts_by_asset,
                "instruments":snapshot.instruments,
                "persistence":"mongodb"
            })))
        }
        Err(error) => {
            tracing::error!(error=%error, "asset universe weight snapshot failed");
            (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"weight_snapshot_unavailable"})))
        }
    }
}

pub(crate) async fn get_instruments(State(state): State<AppState>) -> impl IntoResponse {
    let payload = build_instrument_registry().await;
    let (registered, skipped) = sync_registry_definitions(&state, &payload).await;
    tracing::info!(registered, skipped, "provider instrument catalogue synchronized to canonical MongoDB registry");
    (StatusCode::OK, Json(payload))
}

pub(crate) async fn get_stock_instruments(State(state): State<AppState>) -> impl IntoResponse {
    let mut payload = build_instrument_registry().await;
    let (registered, skipped) = sync_registry_definitions(&state, &payload).await;
    tracing::info!(registered, skipped, "stock instrument catalogue synchronized to canonical MongoDB registry");
    if let Some(items) = payload.get_mut("items").and_then(serde_json::Value::as_array_mut) {
        items.retain(|item| item.get("asset_class").and_then(|v| v.as_str()) == Some("Equities"));
        let count = items.len();
        if let Some(object) = payload.as_object_mut() {
            object.insert("source".into(), serde_json::json!("Qoin equities registry"));
            object.insert("count".into(), serde_json::json!(count));
        }
    }
    (StatusCode::OK, Json(payload))
}
pub(crate) async fn get_calendar()->impl IntoResponse {
    let key=env::var("FINNHUB_API_KEY").unwrap_or_default();
    if key.trim().is_empty() {
        return (StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({
            "source":"Finnhub","status":"not_configured","items":[],
            "message":"Set FINNHUB_API_KEY to load sourced economic-calendar events."
        })));
    }
    let from=chrono::Utc::now().date_naive();
    let to=from+chrono::Duration::days(7);
    let from_text=from.format("%Y-%m-%d").to_string();
    let to_text=to.format("%Y-%m-%d").to_string();
    let response=match reqwest::Client::new().get("https://finnhub.io/api/v1/calendar/economic")
        .query(&[("from",from_text.as_str()),("to",to_text.as_str()),("token",key.as_str())]).send().await {
        Ok(value)=>value,
        Err(error)=>{tracing::warn!(error=%error,"Finnhub economic calendar request failed");
            return (StatusCode::BAD_GATEWAY,Json(serde_json::json!({"source":"Finnhub","status":"provider_unavailable","items":[]}))); }
    };
    if !response.status().is_success() {
        tracing::warn!(status=%response.status(),"Finnhub calendar provider returned non-success");
        return (StatusCode::BAD_GATEWAY,Json(serde_json::json!({"source":"Finnhub","status":"provider_error","items":[]})));
    }
    let payload:serde_json::Value=match response.json().await {
        Ok(value)=>value,
        Err(_)=>return (StatusCode::BAD_GATEWAY,Json(serde_json::json!({"source":"Finnhub","status":"invalid_provider_response","items":[]})))
    };
    let items=payload.get("economicCalendar").and_then(|v|v.get("events")).and_then(|v|v.as_array())
        .cloned().unwrap_or_default().into_iter().map(|event|serde_json::json!({
            "country":event.get("country").and_then(|v|v.as_str()).unwrap_or(""),
            "event":event.get("event").and_then(|v|v.as_str()).unwrap_or(""),
            "impact":event.get("impact").and_then(|v|v.as_str()).unwrap_or(""),
            "actual":event.get("actual").cloned().unwrap_or(serde_json::Value::Null),
            "previous":event.get("prev").cloned().unwrap_or(serde_json::Value::Null),
            "estimate":event.get("estimate").cloned().unwrap_or(serde_json::Value::Null),
            "time":event.get("time").and_then(|v|v.as_str()).unwrap_or(""),
            "unit":event.get("unit").and_then(|v|v.as_str()).unwrap_or("")
        })).collect::<Vec<_>>();
    (StatusCode::OK,Json(serde_json::json!({"source":"Finnhub economic calendar","status":"ok","from":from_text,"to":to_text,"items":items,"count":items.len()})))
}
pub(crate) async fn get_news(Query(query):Query<NewsQuery>)->impl IntoResponse {
    let key=env::var("FINNHUB_API_KEY").unwrap_or_default();
    if key.trim().is_empty() {
        return (StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({
            "source":"Finnhub","status":"not_configured","items":[],
            "message":"Set FINNHUB_API_KEY to load sourced live headlines. No placeholder headlines are generated."
        })));
    }
    let category=query.category.unwrap_or_else(||"general".into());
    if !["general","forex","crypto","merger"].contains(&category.as_str()) {
        return (StatusCode::BAD_REQUEST,Json(serde_json::json!({"error":"category must be general, forex, crypto, or merger"})));
    }
    let response=match reqwest::Client::new().get("https://finnhub.io/api/v1/news")
        .query(&[("category",category.as_str()),("token",key.as_str())]).send().await {
        Ok(value)=>value,
        Err(error)=>{tracing::warn!(error=%error,"Finnhub news request failed");
            return (StatusCode::BAD_GATEWAY,Json(serde_json::json!({"source":"Finnhub","status":"provider_unavailable","items":[],"message":"News provider request failed."}))); }
    };
    if !response.status().is_success() {
        let status=response.status();
        tracing::warn!(status=%status,"Finnhub news provider returned non-success");
        return (StatusCode::BAD_GATEWAY,Json(serde_json::json!({"source":"Finnhub","status":"provider_error","items":[],"message":"News provider rejected the request."})));
    }
    let payload:serde_json::Value=match response.json().await {
        Ok(value)=>value,
        Err(_)=>return (StatusCode::BAD_GATEWAY,Json(serde_json::json!({"source":"Finnhub","status":"invalid_provider_response","items":[]})))
    };
    let items=payload.as_array().cloned().unwrap_or_default().into_iter().filter_map(|item|{
        let headline=item.get("headline")?.as_str()?.trim();
        let url=item.get("url")?.as_str()?.trim();
        if headline.is_empty()||!url.starts_with("https://"){return None;}
        Some(serde_json::json!({
            "id":item.get("id").cloned().unwrap_or(serde_json::Value::Null),
            "headline":headline,"summary":item.get("summary").and_then(|v|v.as_str()).unwrap_or(""),
            "source":item.get("source").and_then(|v|v.as_str()).unwrap_or("Finnhub"),
            "url":url,"image":item.get("image").and_then(|v|v.as_str()).unwrap_or(""),
            "published_at_ms":item.get("datetime").and_then(|v|v.as_i64()).unwrap_or(0)*1000,
            "related":item.get("related").and_then(|v|v.as_str()).unwrap_or(""),
            "category":item.get("category").and_then(|v|v.as_str()).unwrap_or(category.as_str())
        }))
    }).collect::<Vec<_>>();
    (StatusCode::OK,Json(serde_json::json!({"source":"Finnhub","status":"ok","items":items,"count":items.len()})))
}

pub(crate) fn subscription_set(symbol: Option<String>, symbols: Option<String>) -> HashSet<String> {
    symbols.or(symbol).unwrap_or_default().split(',').map(str::trim)
        .filter(|v| !v.is_empty()).map(|v| v.to_ascii_uppercase()).collect()
}
pub(crate) async fn stream_ws(State(state): State<AppState>, Query(query): Query<StreamQuery>, ws: WebSocketUpgrade) -> impl IntoResponse {
    let symbols = subscription_set(query.symbol, query.symbols);
    ws.on_upgrade(move |socket| stream_connection(socket, state, symbols))
}
pub(crate) async fn stream_connection(mut socket: WebSocket, state: AppState, mut symbols: HashSet<String>) {
    let hello = serde_json::json!({"type":"stream.ready","protocol_version":1,
        "subscribed_symbols":symbols,"server_ts_ms":chrono::Utc::now().timestamp_millis(),
        "note":"Read-only market observations and research vectors; no order execution."});
    if socket.send(Message::Text(hello.to_string())).await.is_err() { return; }
    let mut updates = state.stream.subscribe();
    loop {
        tokio::select! {
            incoming = socket.recv() => match incoming {
                Some(Ok(Message::Text(text))) => {
                    if let Ok(command) = serde_json::from_str::<serde_json::Value>(&text) {
                        if command.get("type").and_then(|v|v.as_str()) == Some("subscribe") {
                            let requested = command.get("symbols").and_then(|v|v.as_array())
                                .map(|items| items.iter().filter_map(|v|v.as_str())
                                    .map(|v|v.trim().to_ascii_uppercase()).filter(|v|!v.is_empty()).collect::<HashSet<_>>())
                                .or_else(||command.get("symbol").and_then(|v|v.as_str())
                                    .map(|v|[v.trim().to_ascii_uppercase()].into_iter().collect()));
                            if let Some(next)=requested { symbols=next;
                                let ack=serde_json::json!({"type":"stream.subscribed","subscribed_symbols":symbols,
                                    "server_ts_ms":chrono::Utc::now().timestamp_millis()});
                                if socket.send(Message::Text(ack.to_string())).await.is_err(){break;}
                            }
                        }
                    }
                }
                Some(Ok(Message::Ping(payload))) => if socket.send(Message::Pong(payload)).await.is_err(){break;},
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                _ => {}
            },
            update = updates.recv() => match update {
                Ok(value) => {
                    let symbol=value.get("symbol").and_then(|v|v.as_str()).unwrap_or_default().to_ascii_uppercase();
                    let archive_update=value.get("type").and_then(|v|v.as_str())
                        .is_some_and(|kind|kind.starts_with("archive."));
                    // Archive invalidations contain no owner/account data and must
                    // reach clients even when the new instrument is outside their
                    // current market-symbol subscription. The client reloads only
                    // its own authenticated Archive records.
                    if !archive_update && !symbols.is_empty() && !symbols.contains(&symbol) {continue;}
                    if socket.send(Message::Text(value.to_string())).await.is_err(){break;}
                }
                Err(broadcast::error::RecvError::Lagged(missed)) => {
                    let gap=serde_json::json!({"type":"stream.gap","missed_updates":missed,
                        "server_ts_ms":chrono::Utc::now().timestamp_millis(),
                        "note":"Backpressure dropped updates. Refresh REST snapshots before trusting the live view."});
                    if socket.send(Message::Text(gap.to_string())).await.is_err(){break;}
                }
                Err(broadcast::error::RecvError::Closed) => break,
            }
        }
    }
}
pub(crate) fn stream_number(value: Option<&serde_json::Value>) -> Option<f64> {
    value.and_then(|v|v.as_f64().or_else(||v.as_str().and_then(|s|s.parse::<f64>().ok())))
}
pub(crate) async fn submit_market_event(client: &reqwest::Client, endpoint: &str, event: &MarketEvent, provider: &str) {
    let maintenance_token = match env::var("QOIN_LEDGER_MAINTENANCE_TOKEN") {
        Ok(token) if token.len() >= 32 && !token.trim().is_empty() => token,
        _ => {
            tracing::error!(provider, "market event submission disabled: QOIN_LEDGER_MAINTENANCE_TOKEN is missing or too short");
            return;
        }
    };
    match client.post(endpoint)
        .header("x-qoin-ledger-maintenance-token", maintenance_token)
        .json(event).send().await {
        Ok(response) if !response.status().is_success() => {
            let status=response.status();
            let body=response.text().await.unwrap_or_default();
            tracing::warn!(provider=%provider,symbol=%event.symbol,event_id=%event.event_id,status=%status,
                response=%body.chars().take(300).collect::<String>(),"provider observation rejected by engine ingestion");
        }
        Ok(_) => {}
        Err(error) => tracing::warn!(provider=%provider,symbol=%event.symbol,event_id=%event.event_id,
            error=%error,"provider observation could not reach engine ingestion"),
    }
}


pub(crate) async fn submit_market_instrument_definition(
    client: &reqwest::Client,
    endpoint: &str,
    definition: &crate::market_instrument::InstrumentDefinition,
    provider: &str,
) {
    if let Err(error) = definition.validate() {
        tracing::warn!(provider, venue=%definition.venue_id, symbol=%definition.native_symbol,
            error=%error, "provider instrument definition failed canonical validation");
        return;
    }
    let maintenance_token = match env::var("QOIN_LEDGER_MAINTENANCE_TOKEN") {
        Ok(token) if token.len() >= 32 && !token.trim().is_empty() => token,
        _ => {
            tracing::error!(provider, "instrument registration disabled: QOIN_LEDGER_MAINTENANCE_TOKEN is missing or too short");
            return;
        }
    };
    for attempt in 0..3_u32 {
        match client.post(endpoint)
            .header("x-qoin-ledger-maintenance-token", maintenance_token.as_str())
            .json(definition).send().await {
            Ok(response) if response.status().is_success() => {
                tracing::debug!(provider, venue=%definition.venue_id,
                    symbol=%definition.native_symbol, "provider instrument registered in canonical registry");
                return;
            }
            Ok(response) => {
                let status = response.status();
                let retryable = status.is_server_error() || status == reqwest::StatusCode::TOO_MANY_REQUESTS;
                let body = response.text().await.unwrap_or_default();
                tracing::warn!(provider, venue=%definition.venue_id, symbol=%definition.native_symbol,
                    status=%status, attempt=attempt+1,
                    response=%body.chars().take(300).collect::<String>(),
                    "provider instrument registration request rejected");
                if !retryable || attempt == 2 { return; }
            }
            Err(error) => {
                tracing::warn!(provider, venue=%definition.venue_id, symbol=%definition.native_symbol,
                    attempt=attempt+1, error=%error,
                    "provider instrument registration request failed");
                if attempt == 2 { return; }
            }
        }
        tokio::time::sleep(Duration::from_secs(1_u64 << attempt)).await;
    }
}

/// Exness account-scoped tick ingestion. Each account resolves its own access point,
/// discovers its available instruments, and reconnects with bounded backoff.
fn exness_condition_decimal(
    conditions: &serde_json::Value,
    keys: &[&str],
) -> Option<rust_decimal::Decimal> {
    let nested = conditions.get("conditions").unwrap_or(conditions);
    keys.iter().find_map(|key| {
        let value = nested.get(*key).or_else(|| conditions.get(*key))?;
        let raw = value.as_str().map(str::to_owned).unwrap_or_else(|| value.to_string());
        rust_decimal::Decimal::from_str_exact(&raw).ok()
    }).filter(|value| *value > rust_decimal::Decimal::ZERO)
}

fn is_supported_fx_currency(code: &str) -> bool {
    const CURRENCIES: &[&str] = &[
        "USD", "EUR", "GBP", "JPY", "CHF", "AUD", "NZD", "CAD", "SEK", "NOK",
        "DKK", "PLN", "CZK", "HUF", "TRY", "ZAR", "MXN", "SGD", "HKD", "CNY",
        "CNH", "THB", "INR", "KRW", "BRL", "ILS", "AED", "SAR", "QAR", "KWD",
        "BHD", "OMR", "JOD", "EGP", "PKR", "MYR", "IDR", "PHP", "TWD", "CLP",
        "COP", "PEN", "ARS", "NGN", "KES", "GHS",
    ];
    CURRENCIES.contains(&code)
}

fn is_exness_forex_candidate(symbol: &str) -> bool {
    let symbol = symbol.trim().to_ascii_uppercase();
    symbol.len() == 6 && symbol.bytes().all(|byte| byte.is_ascii_alphabetic())
        && is_supported_fx_currency(&symbol[..3])
        && is_supported_fx_currency(&symbol[3..])
}

fn exness_forex_instrument_definition(
    symbol: &str,
    conditions: &serde_json::Value,
) -> Option<crate::market_instrument::InstrumentDefinition> {
    let symbol = symbol.trim().to_ascii_uppercase();
    if !is_exness_forex_candidate(&symbol) {
        return None;
    }
    let definition = crate::market_instrument::InstrumentDefinition {
        instrument_id: format!("exness:{symbol}"),
        market_class: crate::market_instrument::MarketClass::Forex,
        venue_id: "exness".to_owned(),
        native_symbol: format!("{symbol}_EXNESS"),
        underlying_instrument_id: None,
        base_currency: Some(symbol[..3].to_owned()),
        quote_currency: symbol[3..].to_owned(),
        settlement_currency: symbol[3..].to_owned(),
        contract_multiplier: exness_condition_decimal(conditions,
            &["contract_size", "contractSize", "contract_multiplier", "contractMultiplier"])?,
        tick_size: exness_condition_decimal(conditions,
            &["tick_size", "tickSize", "price_step", "priceStep", "min_price_step", "minPriceStep"])?,
        quantity_step: exness_condition_decimal(conditions,
            &["lot_step", "lotStep", "volume_step", "volumeStep", "min_volume_step", "minVolumeStep"])?,
        activity_threshold: None,
        expiry_ts_ms: None,
        strike_price: None,
        option_right: None,
        settlement_type: None,
        exercise_style: None,
        margin_currency: None,
        inverse: false,
        contract_value: None,
        funding_interval_ms: None,
        last_trade_ts_ms: None,
        delivery_ts_ms: None,
    };
    definition.validate().ok().map(|_| definition)
}

#[cfg(test)]
mod exness_registry_definition_tests {
    use super::exness_forex_instrument_definition;
    use serde_json::json;

    #[test]
    fn exness_forex_registration_requires_verified_currency_and_contract_steps() {
        let conditions = json!({
            "contract_size": 100_000,
            "tick_size": 0.00001,
            "lot_step": 0.01
        });
        let definition = exness_forex_instrument_definition("EURUSD", &conditions)
            .expect("complete EURUSD conditions should produce a canonical Forex definition");
        assert_eq!(definition.instrument_id, "exness:EURUSD");
        assert_eq!(definition.native_symbol, "EURUSD_EXNESS");
        assert_eq!(definition.market_class, crate::market_instrument::MarketClass::Forex);
        assert!(exness_forex_instrument_definition("XAUUSD", &conditions).is_none());
        assert!(exness_forex_instrument_definition("BTCUSD", &conditions).is_none());
        assert!(exness_forex_instrument_definition("EURUSD", &json!({
            "contract_size": 100_000,
            "lot_step": 0.01
        })).is_none());
    }
}

pub(crate) async fn spawn_exness_stream(
    axum_addr: String,
    environment: Arc<crate::broker_env::BrokerEnvironment>,
) {
    let Some(credentials) = environment.credentials("exness") else {
        tracing::info!("Exness live tick stream enabled but no Exness credentials are configured");
        return;
    };
    let account_ids = credentials.account_ids().to_vec();
    if account_ids.is_empty() { return; }
    let endpoint = format!("http://{axum_addr}/internal/events");
    let registry_endpoint = format!("http://{axum_addr}/internal/instrument-definitions");
    let http = reqwest::Client::new();
    let mut account_tasks = tokio::task::JoinSet::new();
    for account_id in account_ids {
        let client = match crate::exness_api::ExnessApiClient::from_credentials(credentials, &account_id) {
            Ok(client) => client,
            Err(error) => {
                tracing::warn!(account_id=%account_id,error=%error,"Exness stream credentials rejected");
                continue;
            }
        };
        let stream_endpoint = endpoint.clone();
        let stream_registry_endpoint = registry_endpoint.clone();
        let stream_http = http.clone();
        let stream_account_id = account_id.clone();
        account_tasks.spawn(async move {
            let mut discovery_backoff = 5_u64;
            loop {
                match client.get_account_details().await {
                    Ok(account) => {
                        let trade_mode = account.get("settings").and_then(|value| value.get("trade_mode"))
                            .and_then(serde_json::Value::as_str).unwrap_or("");
                        if trade_mode == "trading_disabled" {
                            tracing::warn!(account_id=%stream_account_id,"Exness account has trading_disabled mode; live tick subscription is unavailable");
                            return;
                        }
                        break;
                    }
                    Err(error) => {
                        tracing::warn!(account_id=%stream_account_id,error=%error,retry_seconds=discovery_backoff,"Exness account preflight failed");
                        tokio::time::sleep(Duration::from_secs(discovery_backoff)).await;
                        discovery_backoff = (discovery_backoff * 2).min(60);
                    }
                }
            }
            let instruments = loop {
                match client.get_instruments().await {
                    Ok(values) if !values.is_empty() => break values,
                    Ok(_) => tracing::warn!(account_id=%stream_account_id,"Exness returned an empty instrument directory"),
                    Err(error) => tracing::warn!(account_id=%stream_account_id,error=%error,retry_seconds=discovery_backoff,"Exness instrument discovery failed"),
                }
                tokio::time::sleep(Duration::from_secs(discovery_backoff)).await;
                discovery_backoff = (discovery_backoff * 2).min(60);
            };
            // Exness symbols are account-scoped. Register only Forex pairs for
            // which the broker returns complete contract increments; never guess
            // tick size, quantity step or contract multiplier from the symbol.
            for (index, instrument) in instruments.iter().enumerate() {
                if !is_exness_forex_candidate(instrument) { continue; }
                match client.get_instrument_conditions(instrument).await {
                    Ok(conditions) => {
                        if let Some(definition) = exness_forex_instrument_definition(instrument, &conditions) {
                            submit_market_instrument_definition(
                                &stream_http, &stream_registry_endpoint, &definition, "exness",
                            ).await;
                        } else {
                            tracing::warn!(account_id=%stream_account_id, instrument,
                                "Exness Forex contract conditions omit valid contract size, tick size or lot step; canonical registration skipped");
                        }
                    }
                    Err(error) => tracing::debug!(account_id=%stream_account_id, instrument,
                        error=%error, "Exness instrument conditions unavailable; canonical registration skipped"),
                }
                if index + 1 < instruments.len() {
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
            }
            let (max_connections, min_reconnect_seconds) = match client.get_limits().await {
                Ok(limits) => {
                    let websocket = limits.get("limits").and_then(|value| value.get("websocket"));
                    let max_connections = websocket.and_then(|value| value.get("global_account_limits"))
                        .and_then(|value| value.get("max_active_connections"))
                        .and_then(serde_json::Value::as_u64)
                        .map(|value| value.clamp(1, 10) as usize).unwrap_or(1);
                    let connection_rate = websocket.and_then(|value| value.get("connection_rate"));
                    let connection_wait = connection_rate.and_then(|value| {
                        let limit = value.get("limit")?.as_f64()?;
                        let window = value.get("window_seconds")?.as_f64()?;
                        (limit > 0.0 && window > 0.0).then_some((window / limit).ceil() as u64)
                    }).unwrap_or(1);
                    let tick_endpoint = websocket.and_then(|value| value.get("endpoints"))
                        .and_then(serde_json::Value::as_array)
                        .and_then(|items| items.iter().find(|item| item.get("path").and_then(serde_json::Value::as_str)
                            .is_some_and(|path| path.ends_with("/ws/ticks"))));
                    let subscription_wait = tick_endpoint.and_then(|endpoint| endpoint.get("subscription_operation_rate"))
                        .and_then(serde_json::Value::as_object)
                        .map(|rates| rates.values().filter_map(|value| {
                            let limit = value.get("limit")?.as_f64()?;
                            let window = value.get("window_seconds")?.as_f64()?;
                            (limit > 0.0 && window > 0.0).then_some((window / limit).ceil() as u64)
                        }).max().unwrap_or(1))
                        .unwrap_or(1);
                    (max_connections, connection_wait.max(subscription_wait).clamp(1, 60))
                }
                Err(error) => {
                    tracing::warn!(account_id=%stream_account_id,error=%error,"Exness WebSocket limits unavailable; using one connection");
                    (1, 1)
                }
            };
            let needed_connections = instruments.len().div_ceil(100);
            let connection_count = max_connections.min(needed_connections).max(1);
            let chunk_size = instruments.len().div_ceil(connection_count);
            if chunk_size > 100 {
                tracing::error!(account_id=%stream_account_id,instruments=instruments.len(),max_connections,
                    "Exness instrument set exceeds the safe per-connection subscription size; stream not started");
                return;
            }
            let mut chunk_tasks = tokio::task::JoinSet::new();
            for (chunk_index, instrument_chunk) in instruments.chunks(chunk_size.max(1)).enumerate() {
                let launch_delay = Duration::from_secs(min_reconnect_seconds.saturating_mul(chunk_index as u64));
                let stream_symbols = instrument_chunk.to_vec();
                let stream_client_base = client.clone();
                let stream_endpoint = stream_endpoint.clone();
                let stream_http = stream_http.clone();
                let stream_account_id = stream_account_id.clone();
                chunk_tasks.spawn(async move {
                    tokio::time::sleep(launch_delay).await;
                    let mut backoff = min_reconnect_seconds;
                    loop {
                        let (sender, mut receiver) = tokio::sync::mpsc::channel(512);
                        let stream_client = stream_client_base.clone();
                        let stream_symbols = stream_symbols.clone();
                        let mut stream_tasks = tokio::task::JoinSet::new();
                        stream_tasks.spawn(async move {
                            stream_client.stream_ticks_once(&stream_symbols, sender).await
                        });
                        while let Some(tick) = receiver.recv().await {
                            let ts_ms = tick.observed_at_ms;
                            let midpoint = (tick.bid + tick.ask) / 2.0;
                            let event = MarketEvent {
                                event_id: format!("exness_tick:{}:{}:{}:{}", tick.instrument, ts_ms, tick.bid, tick.ask),
                                venue: "exness".into(),
                                symbol: format!("{}_EXNESS", tick.instrument.to_ascii_uppercase()),
                                event_type: "book".into(), ts_ms,
                                price: Some(midpoint), size: None, side: None,
                                bid: Some(tick.bid), ask: Some(tick.ask),
                                bid_size: None, ask_size: None, funding_rate: None,
                                open_interest: None, liquidation_side: None,
                            };
                            if validate_event(&event).is_ok() {
                                submit_market_event(&stream_http, &stream_endpoint, &event, "exness").await;
                            }
                        }
                        let outcome = stream_tasks.join_next().await;
                        stream_client_base.invalidate_access_point().await;
                        match outcome {
                            Some(Ok(Ok(()))) => tracing::info!(account_id=%stream_account_id,"Exness tick stream ended"),
                            Some(Ok(Err(error))) => tracing::warn!(account_id=%stream_account_id,error=%error,retry_seconds=backoff,"Exness tick stream disconnected"),
                            Some(Err(error)) => tracing::warn!(account_id=%stream_account_id,error=%error,retry_seconds=backoff,"Exness tick task failed"),
                            None => tracing::warn!(account_id=%stream_account_id,"Exness tick stream task exited without a result"),
                        }
                        tokio::time::sleep(Duration::from_secs(backoff)).await;
                        backoff = (backoff * 2).min(60).max(min_reconnect_seconds);
                    }
                });
            }
            while let Some(result) = chunk_tasks.join_next().await {
                if let Err(error) = result {
                    tracing::error!(account_id=%stream_account_id,error=%error,
                        "Exness account stream connection task failed");
                }
            }
        });
    }
    while let Some(result) = account_tasks.join_next().await {
        if let Err(error) = result {
            tracing::error!(error=%error, "Exness account worker task failed");
        }
    }
}

#[derive(Clone)]
pub(crate) enum RegistryStreamProvider {
    Finnhub,
    BinanceUsdm,
    BinanceCoinm,
    BinanceOptions,
}

fn rotate_registry_subscription_window(
    requested: Vec<String>,
    discovered: Vec<String>,
    limit: usize,
    offset: usize,
) -> Vec<String> {
    if limit == 0 { return Vec::new(); }
    let mut seen = std::collections::HashSet::new();
    let mut universe = requested.into_iter().chain(discovered)
        .map(|symbol| symbol.trim().to_owned())
        .filter(|symbol| !symbol.is_empty() && seen.insert(symbol.to_ascii_uppercase()))
        .collect::<Vec<_>>();
    if universe.is_empty() { return universe; }
    if universe.len() > limit {
        let start = offset % universe.len();
        universe.rotate_left(start);
    }
    universe.truncate(limit);
    universe
}

fn registry_stream_symbols(
    catalogue: &serde_json::Value,
    provider: &RegistryStreamProvider,
    offset: usize,
) -> Vec<String> {
    if matches!(&provider, RegistryStreamProvider::Finnhub)
        && env::var("FINNHUB_API_KEY").map(|value| value.trim().is_empty()).unwrap_or(true) {
        return Vec::new();
    }
    let (venue, override_name, limit) = match provider {
        RegistryStreamProvider::Finnhub => ("finnhub", "QOIN_FINNHUB_STREAM_SYMBOLS",
            env::var("QOIN_FINNHUB_MAX_SUBSCRIPTIONS").ok()
                .and_then(|value| value.parse::<usize>().ok()).unwrap_or(50).clamp(1, 10_000)),
        RegistryStreamProvider::BinanceUsdm => ("binance_usdm", "QOIN_BINANCE_STREAM_SYMBOLS", usize::MAX),
        RegistryStreamProvider::BinanceCoinm => ("binance_coinm", "QOIN_BINANCE_COINM_STREAM_SYMBOLS", usize::MAX),
        RegistryStreamProvider::BinanceOptions => ("binance_options", "QOIN_BINANCE_OPTIONS_STREAM_SYMBOLS", usize::MAX),
    };
    let discovered = catalogue.get("items").and_then(|items| items.as_array())
        .map(|items| items.iter()
            .filter(|item| item.get("venue_id").and_then(|value| value.as_str()) == Some(venue))
            .filter(|item| match provider {
                RegistryStreamProvider::Finnhub => matches!(
                    item.get("asset_class").and_then(|value| value.as_str()),
                    Some("Equities" | "FX")
                ),
                _ => true,
            })
            .filter_map(|item| item.get("engine_symbol").and_then(|value| value.as_str()).map(str::to_owned))
            .collect::<Vec<_>>())
        .unwrap_or_default();
    let requested = env::var(override_name).ok()
        .map(|value| value.split(',').map(str::trim).filter(|value| !value.is_empty())
            .map(str::to_owned).collect::<Vec<_>>())
        .unwrap_or_default();
    rotate_registry_subscription_window(requested, discovered, limit, offset)
}

#[cfg(test)]
mod registry_subscription_tests {
    use super::rotate_registry_subscription_window;

    #[test]
    fn configured_symbols_do_not_suppress_newly_discovered_catalogue_symbols() {
        let symbols = rotate_registry_subscription_window(
            vec!["CUSTOM".into()],
            vec!["AAPL".into(), "MSFT".into()],
            3,
            0,
        );
        assert_eq!(symbols, vec!["CUSTOM", "AAPL", "MSFT"]);
    }

    #[test]
    fn capped_provider_subscriptions_rotate_through_the_full_catalogue() {
        let universe = (0..7).map(|index| format!("SYM{index}")).collect::<Vec<_>>();
        let first = rotate_registry_subscription_window(Vec::new(), universe.clone(), 3, 0);
        let second = rotate_registry_subscription_window(Vec::new(), universe.clone(), 3, 3);
        let third = rotate_registry_subscription_window(Vec::new(), universe, 3, 6);
        let covered = first.into_iter().chain(second).chain(third).collect::<std::collections::HashSet<_>>();
        assert_eq!(covered.len(), 7, "rotating capped subscriptions must eventually cover every discovered instrument");
    }

    #[test]
    fn subscription_rotation_deduplicates_case_insensitively_and_handles_empty_catalogues() {
        assert_eq!(
            rotate_registry_subscription_window(
                vec!["eurusd".into(), "EURUSD".into()],
                vec!["GBPUSD".into()],
                2,
                0,
            ),
            vec!["eurusd", "GBPUSD"],
        );
        assert!(rotate_registry_subscription_window(Vec::new(), Vec::new(), 10, 0).is_empty());
    }
}

/// Refresh provider subscriptions from the same canonical registry exposed to
/// the clients. The registry itself is cached for five minutes; this supervisor
/// checks every minute and restarts its child stream only when the universe changes.
/// JoinSet ownership ensures a lost MongoDB lease cancels the provider connection.
pub(crate) async fn spawn_registry_market_stream(
    axum_addr: String,
    provider: RegistryStreamProvider,
) {
    let mut active_symbols = Vec::<String>::new();
    let mut tasks = tokio::task::JoinSet::new();
    let mut subscription_offset = 0usize;
    loop {
        let catalogue = build_instrument_registry().await;
        let symbols = registry_stream_symbols(&catalogue, &provider, subscription_offset);
        if symbols != active_symbols {
            tasks.abort_all();
            while tasks.join_next().await.is_some() {}
            if !symbols.is_empty() {
                let address = axum_addr.clone();
                let subscribed = symbols.clone();
                match &provider {
                    RegistryStreamProvider::Finnhub => {
                        match env::var("FINNHUB_API_KEY") {
                            Ok(token) if !token.trim().is_empty() => {
                                tasks.spawn(async move { spawn_finnhub_stream(address, token, subscribed).await; });
                            }
                            _ => tracing::info!("Finnhub registry stream is not configured; FINNHUB_API_KEY is empty"),
                        }
                    }
                    RegistryStreamProvider::BinanceUsdm => {
                        let oi_address = address.clone();
                        let oi_symbols = subscribed.clone();
                        tasks.spawn(async move { spawn_binance_stream(address, subscribed).await; });
                        tasks.spawn(async move { spawn_binance_open_interest(oi_address, oi_symbols).await; });
                    }
                    RegistryStreamProvider::BinanceCoinm => {
                        let oi_address = address.clone();
                        let oi_symbols = subscribed.clone();
                        tasks.spawn(async move { spawn_binance_coinm_stream(address, subscribed).await; });
                        tasks.spawn(async move { spawn_binance_coinm_open_interest(oi_address, oi_symbols).await; });
                    }
                    RegistryStreamProvider::BinanceOptions => {
                        tasks.spawn(async move { spawn_binance_options_stream(address, subscribed).await; });
                    }
                }
                tracing::info!(provider=?std::mem::discriminant(&provider),
                    subscription_count=symbols.len(),
                    "provider subscriptions refreshed from canonical instrument registry");
            } else {
                tracing::warn!(provider=?std::mem::discriminant(&provider),
                    "provider registry contains no eligible instruments; no subscriptions were fabricated");
            }
            active_symbols = symbols;
        }
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_secs(60)) => {
                // Finnhub limits each connection to a bounded subscription set.
                // Rotate the window so every discovered catalogue symbol receives
                // live coverage over successive intervals instead of starving after
                // the first page of a large provider catalogue.
                if matches!(&provider, RegistryStreamProvider::Finnhub) {
                    subscription_offset = subscription_offset.saturating_add(
                        env::var("QOIN_FINNHUB_MAX_SUBSCRIPTIONS").ok()
                            .and_then(|value| value.parse::<usize>().ok())
                            .unwrap_or(50).clamp(1, 10_000)
                    );
                }
            }
            result = tasks.join_next(), if !tasks.is_empty() => {
                tracing::warn!(?result, "registry-driven provider stream task exited; it will be restarted");
                active_symbols.clear();
            }
        }
    }
}

fn binance_subscription_chunks(symbols: Vec<String>, chunk_size: usize) -> Vec<Vec<String>> {
    if chunk_size == 0 { return Vec::new(); }
    let mut unique = std::collections::HashSet::new();
    let normalized = symbols.into_iter()
        .map(|symbol| symbol.trim().to_ascii_uppercase())
        .filter(|symbol| !symbol.is_empty() && unique.insert(symbol.clone()))
        .collect::<Vec<_>>();
    normalized.chunks(chunk_size).map(|chunk| chunk.to_vec()).collect()
}

/// Bound futures subscriptions to 100 contracts per combined-stream connection.
/// Each chunk reconnects independently and the JoinSet is cancelled if the leased
/// provider worker is stopped or any child task fails.
async fn spawn_binance_futures_chunks(
    axum_addr: String,
    symbols: Vec<String>,
    venue: &'static str,
    websocket_base: &'static str,
    provider_source: &'static str,
) {
    if symbols.is_empty() { return; }
    let chunks = binance_subscription_chunks(symbols, 100);
    let contract_count = chunks.iter().map(Vec::len).sum::<usize>();
    tracing::info!(venue, contracts=contract_count, connections=chunks.len(),
        "Binance futures subscriptions partitioned into bounded combined-stream connections");
    let mut tasks = tokio::task::JoinSet::new();
    for chunk in chunks {
        let address = axum_addr.clone();
        tasks.spawn(async move {
            spawn_binance_derivatives_stream(
                address, chunk, venue, websocket_base, provider_source, false,
            ).await;
        });
    }
    while let Some(result) = tasks.join_next().await {
        if let Err(error) = result {
            tracing::error!(venue, error=%error,
                "Binance futures subscription chunk failed; restarting leased provider worker");
            return;
        }
    }
}

static BINANCE_SPOT_STREAM_SEQUENCE: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(1);

fn next_binance_spot_stream_sequence() -> u64 {
    BINANCE_SPOT_STREAM_SEQUENCE.fetch_add(1,std::sync::atomic::Ordering::Relaxed)
}

fn parse_binance_spot_book_ticker(
    payload: &serde_json::Value,
    received_at_ms: i64,
) -> Option<MarketEvent> {
    let symbol=payload.get("s").and_then(|value|value.as_str())?
        .trim().to_ascii_uppercase();
    let bid=stream_number(payload.get("b"))?;
    let ask=stream_number(payload.get("a"))?;
    let bid_size=stream_number(payload.get("B"))?;
    let ask_size=stream_number(payload.get("A"))?;
    if symbol.is_empty() || bid<=0.0 || ask<bid || received_at_ms<=0 { return None; }
    let update_id=payload.get("u").map(|value|value.to_string())
        .unwrap_or_else(||received_at_ms.to_string());
    Some(MarketEvent {
        event_id:format!("spot_stream:{:020}:{symbol}:book:{update_id}",next_binance_spot_stream_sequence()),
        venue:"binance_spot".into(),symbol,event_type:"book".into(),
        ts_ms:received_at_ms,price:Some((bid+ask)/2.0),size:None,side:None,
        bid:Some(bid),ask:Some(ask),bid_size:Some(bid_size),ask_size:Some(ask_size),
        funding_rate:None,open_interest:None,liquidation_side:None,
    })
}

async fn load_binance_spot_trade_symbols(database: &mongodb::Database) -> Result<Vec<String>, String> {
    use futures_util::TryStreamExt;
    let collection=database.collection::<Document>("market_instrument_definitions");
    let options=FindOptions::builder().projection(doc!{"native_symbol":1}).batch_size(500).build();
    let mut cursor=collection.find(doc!{"provider_id":"binance_spot","catalogue_status":"TRADING"},
        Some(options)).await.map_err(|error|error.to_string())?;
    let mut symbols=std::collections::HashSet::new();
    while let Some(document)=cursor.try_next().await.map_err(|error|error.to_string())? {
        let Some(symbol)=document.get_str("native_symbol").ok().map(str::trim)
            .filter(|value|!value.is_empty() && value.len()<=64
                && value.chars().all(|ch|ch.is_ascii_alphanumeric())) else { continue; };
        symbols.insert(symbol.to_ascii_uppercase());
    }
    let mut result=symbols.into_iter().collect::<Vec<_>>();
    result.sort();
    Ok(result)
}

async fn spawn_binance_spot_trade_chunk(axum_addr: String, symbols: Vec<String>) {
    if symbols.is_empty(){return;}
    let streams=symbols.iter().map(|symbol|format!("{}@trade",symbol.to_ascii_lowercase()))
        .collect::<Vec<_>>().join("/");
    let url=format!("wss://stream.binance.com:9443/stream?streams={streams}");
    let client=reqwest::Client::new();
    let endpoint=format!("http://{axum_addr}/internal/events");
    let mut backoff=1_u64;
    loop {
        match connect_async(&url).await {
            Ok((mut socket,_))=>{
                tracing::info!(symbols=symbols.len(),"connected to Binance Spot instrument trade chunk");
                backoff=1;
                while let Some(message)=socket.next().await {
                    let message=match message {
                        Ok(value)=>value,
                        Err(error)=>{
                            tracing::warn!(error=%error,"Binance Spot trade chunk disconnected");
                            break;
                        }
                    };
                    let text=match message.to_text(){Ok(value)=>value,Err(_)=>continue};
                    let envelope:serde_json::Value=match serde_json::from_str(text) {
                        Ok(value)=>value,
                        Err(error)=>{
                            tracing::debug!(error=%error,"invalid Binance Spot trade JSON");
                            continue;
                        }
                    };
                    if let Some(mut event)=parse_binance_derivatives_message(&envelope,"binance_spot") {
                        // The all-market book stream has receive-time timestamps.
                        // Normalize Spot trade observations to the same local clock
                        // so a later-arriving exchange event cannot be discarded as
                        // older than a more recently received book update.
                        event.ts_ms=chrono::Utc::now().timestamp_millis();
                        event.event_id=format!("spot_stream:{:020}:{}",
                            next_binance_spot_stream_sequence(),event.event_id);
                        submit_market_event(&client,&endpoint,&event,"binance_spot").await;
                    }
                }
            }
            Err(error)=>tracing::warn!(error=%error,retry_seconds=backoff,
                "Binance Spot trade chunk connection failed"),
        }
        tokio::time::sleep(Duration::from_secs(backoff)).await;
        backoff=(backoff*2).min(30);
    }
}

fn spawn_binance_spot_trade_tasks(
    tasks: &mut tokio::task::JoinSet<()>,
    axum_addr: &str,
    symbols: Vec<String>,
) {
    for chunk in symbols.chunks(400) {
        let address=axum_addr.to_owned();
        let chunk=chunk.to_vec();
        tasks.spawn(async move { spawn_binance_spot_trade_chunk(address,chunk).await; });
    }
}

/// One public all-market book-ticker stream covers newly listed Spot symbols
/// automatically. It runs only while at least one owner has explicitly selected
/// a healthy Binance Spot account for market_data.
pub(crate) async fn spawn_binance_spot_market_stream(
    axum_addr: String,
    database: mongodb::Database,
) {
    let client=reqwest::Client::new();
    let endpoint=format!("http://{axum_addr}/internal/events");
    let url="wss://stream.binance.com:9443/ws/!bookTicker";
    let mut backoff=1_u64;
    loop {
        let active=crate::scanner_catalogue::active_broker_ids(&database).await
            .map(|providers|providers.contains("binance_spot")).unwrap_or(false);
        if !active {
            tokio::time::sleep(Duration::from_secs(5)).await;
            continue;
        }
        match connect_async(url).await {
            Ok((mut socket,_))=>{
                tracing::info!("connected to Binance Spot all-market book-ticker stream");
                backoff=1;
                let mut authorization_check=tokio::time::interval(Duration::from_secs(5));
                authorization_check.tick().await;
                let mut catalogue_refresh=tokio::time::interval(Duration::from_secs(60));
                catalogue_refresh.tick().await;
                let mut trade_tasks=tokio::task::JoinSet::new();
                let mut active_symbols=match load_binance_spot_trade_symbols(&database).await {
                    Ok(symbols)=>symbols,
                    Err(error)=>{
                        tracing::warn!(%error,"Binance Spot trade subscriptions could not load canonical symbols");
                        Vec::new()
                    }
                };
                spawn_binance_spot_trade_tasks(&mut trade_tasks,&axum_addr,active_symbols.clone());
                let mut active_symbol_set=active_symbols.iter().cloned().collect::<std::collections::HashSet<_>>();
                let event_semaphore=Arc::new(tokio::sync::Semaphore::new(32));
                loop {
                    tokio::select! {
                        message=socket.next()=>{
                            let Some(message)=message else { break; };
                            let message=match message {
                                Ok(value)=>value,
                                Err(error)=>{
                                    tracing::warn!(error=%error,"Binance Spot all-market stream disconnected");
                                    break;
                                }
                            };
                            let text=match message.to_text(){Ok(value)=>value,Err(_)=>continue};
                            let payload:serde_json::Value=match serde_json::from_str(text){
                                Ok(value)=>value,
                                Err(error)=>{
                                    tracing::debug!(error=%error,"invalid Binance Spot book-ticker JSON");
                                    continue;
                                }
                            };
                            let received_at=chrono::Utc::now().timestamp_millis();
                            if let Some(event)=parse_binance_spot_book_ticker(&payload,received_at) {
                                if active_symbol_set.contains(&event.symbol) {
                                    let permit=match event_semaphore.clone().acquire_owned().await {
                                        Ok(value)=>value,
                                        Err(_)=>break,
                                    };
                                    let event_client=client.clone();
                                    let event_endpoint=endpoint.clone();
                                    tokio::spawn(async move {
                                        let _permit=permit;
                                        submit_market_event(&event_client,&event_endpoint,&event,"binance_spot").await;
                                    });
                                }
                            }
                        }
                        _=authorization_check.tick()=>{
                            let still_selected=crate::scanner_catalogue::active_broker_ids(&database).await
                                .map(|providers|providers.contains("binance_spot")).unwrap_or(false);
                            if !still_selected {
                                tracing::info!("Binance Spot market-data selection revoked; closing public stream");
                                break;
                            }
                        }
                        _=catalogue_refresh.tick()=>{
                            match load_binance_spot_trade_symbols(&database).await {
                                Ok(symbols)=>{
                                    trade_tasks.abort_all();
                                    while trade_tasks.join_next().await.is_some() {}
                                    active_symbols=symbols;
                                    active_symbol_set=active_symbols.iter().cloned()
                                        .collect::<std::collections::HashSet<_>>();
                                    spawn_binance_spot_trade_tasks(&mut trade_tasks,&axum_addr,active_symbols.clone());
                                }
                                Err(error)=>tracing::warn!(%error,
                                    "Binance Spot trade subscriptions retain their last valid catalogue"),
                            }
                        }
                        result=trade_tasks.join_next(), if !trade_tasks.is_empty()=>{
                            if let Some(Err(error))=result {
                                tracing::warn!(%error,"Binance Spot trade subscription task failed");
                                break;
                            }
                        }
                    }
                }
            }
            Err(error)=>tracing::warn!(error=%error,retry_seconds=backoff,
                "Binance Spot all-market stream connection failed"),
        }
        tokio::time::sleep(Duration::from_secs(backoff)).await;
        backoff=(backoff*2).min(30);
    }
}

#[cfg(test)]
mod binance_spot_all_market_stream_tests {
    use super::{parse_binance_spot_book_ticker,parse_binance_derivatives_message};
    use serde_json::json;

    #[test]
    fn spot_all_market_book_ticker_becomes_a_timestamped_canonical_quote() {
        let event=parse_binance_spot_book_ticker(&json!({
            "u":123456,"s":"BTCUSDT","b":"65000.0","B":"1.25","a":"65001.0","A":"2.5"
        }),1_800_000_000_000).expect("valid all-market book ticker");
        assert_eq!(event.venue,"binance_spot");
        assert_eq!(event.symbol,"BTCUSDT");
        assert_eq!(event.event_type,"book");
        assert_eq!(event.price,Some(65000.5));
        assert_eq!(event.bid,Some(65000.0));
        assert_eq!(event.ask,Some(65001.0));
        assert_eq!(event.bid_size,Some(1.25));
    }

    #[test]
    fn spot_trade_stream_events_feed_the_same_canonical_engine() {
        let event=parse_binance_derivatives_message(&json!({
            "stream":"btcusdt@trade",
            "data":{"e":"trade","E":1_800_000_000_000_i64,"s":"BTCUSDT",
                "t":987654,"p":"65000.5","q":"0.01","m":true}
        }),"binance_spot").expect("valid Binance Spot trade event");
        assert_eq!(event.venue,"binance_spot");
        assert_eq!(event.symbol,"BTCUSDT");
        assert_eq!(event.event_type,"trade");
        assert_eq!(event.price,Some(65000.5));
        assert_eq!(event.side.as_deref(),Some("sell"));
    }

    #[test]
    fn spot_all_market_book_ticker_rejects_invalid_prices_and_symbols() {
        assert!(parse_binance_spot_book_ticker(&json!({
            "s":"BTCUSDT","b":"0","B":"1","a":"1","A":"1"
        }),1_800_000_000_000).is_none());
        assert!(parse_binance_spot_book_ticker(&json!({
            "s":"BTCUSDT","b":"2","B":"1","a":"1","A":"1"
        }),1_800_000_000_000).is_none());
        assert!(parse_binance_spot_book_ticker(&json!({
            "s":"","b":"2","B":"1","a":"3","A":"1"
        }),1_800_000_000_000).is_none());
    }
}

pub(crate) async fn spawn_binance_stream(axum_addr: String, symbols: Vec<String>) {
    spawn_binance_futures_chunks(
        axum_addr, symbols, "binance_usdm", "wss://fstream.binance.com", "binance_usdm",
    ).await;
}

pub(crate) async fn spawn_binance_coinm_stream(axum_addr: String, symbols: Vec<String>) {
    spawn_binance_futures_chunks(
        axum_addr, symbols, "binance_coinm", "wss://dstream.binance.com", "binance_coinm",
    ).await;
}

/// Binance Options can expose thousands of contracts. Keep each combined stream
/// below the venue's per-connection subscription limit and tie all child tasks to
/// this future so loss of the distributed worker lease cancels every connection.
pub(crate) async fn spawn_binance_options_stream(axum_addr: String, symbols: Vec<String>) {
    if symbols.is_empty() { return; }
    let chunks = symbols.chunks(100).map(|chunk| chunk.to_vec()).collect::<Vec<_>>();
    let mut tasks = tokio::task::JoinSet::new();
    for chunk in chunks {
        let address = axum_addr.clone();
        tasks.spawn(async move {
            spawn_binance_derivatives_stream(
                address, chunk, "binance_options", "wss://fstream.binance.com/public",
                "binance_options", true,
            ).await;
        });
    }
    while let Some(result) = tasks.join_next().await {
        if let Err(error) = result {
            tracing::error!(error=%error, "Binance Options market stream chunk failed; restarting the leased worker");
            return;
        }
    }
}

fn parse_binance_derivatives_message(
    envelope: &serde_json::Value,
    venue: &str,
) -> Option<MarketEvent> {
    let data = envelope.get("data").unwrap_or(envelope);
    let event_name = data.get("e").and_then(|value| value.as_str()).unwrap_or_default();
    let symbol = data.get("s").and_then(|value| value.as_str())
        .or_else(|| envelope.get("stream").and_then(|value| value.as_str())
            .and_then(|stream| stream.split('@').next()))
        .unwrap_or_default().to_ascii_uppercase();
    if symbol.is_empty() { return None; }
    let timestamp = data.get("E").and_then(|value| value.as_i64())
        .or_else(|| data.get("T").and_then(|value| value.as_i64()))?;
    let depth_side = |levels: Option<&Vec<serde_json::Value>>| -> Option<(f64, f64)> {
        let levels = levels?;
        let mut total = 0.0_f64;
        let mut best = None;
        for level in levels {
            let pair = level.as_array()?;
            let price = stream_number(pair.first())?;
            let quantity = stream_number(pair.get(1))?;
            if price <= 0.0 || quantity < 0.0 { return None; }
            if best.is_none() { best = Some(price); }
            total += quantity;
        }
        best.filter(|price| *price > 0.0).map(|price| (price, total))
    };
    if data.get("b").and_then(|value| value.as_array()).is_some()
        && data.get("a").and_then(|value| value.as_array()).is_some() {
        let (bid, bid_depth) = depth_side(data.get("b").and_then(|value| value.as_array()))?;
        let (ask, ask_depth) = depth_side(data.get("a").and_then(|value| value.as_array()))?;
        let update_id = data.get("u").or_else(|| data.get("lastUpdateId"))
            .map(|value| value.to_string()).unwrap_or_else(|| timestamp.to_string());
        return Some(MarketEvent {
            event_id: format!("depth20:{symbol}:{update_id}"), venue: venue.into(), symbol,
            event_type: "book".into(), ts_ms: timestamp, price: None, size: None, side: None,
            bid: Some(bid), ask: Some(ask), bid_size: Some(bid_depth), ask_size: Some(ask_depth),
            funding_rate: None, open_interest: None, liquidation_side: None,
        });
    }
    if event_name == "24hrTicker" {
        return Some(MarketEvent {
            event_id: format!("ticker:{symbol}:{timestamp}"), venue: venue.into(), symbol,
            event_type: "ticker".into(), ts_ms: timestamp, price: stream_number(data.get("c")),
            size: stream_number(data.get("Q")), side: None,
            bid: None, ask: None, bid_size: None, ask_size: None,
            funding_rate: None, open_interest: None, liquidation_side: None,
        });
    }
    if event_name == "trade" {
        let id = data.get("t").map(|value| value.to_string()).unwrap_or_else(|| timestamp.to_string());
        return Some(MarketEvent {
            event_id: format!("trade:{symbol}:{id}"), venue: venue.into(), symbol,
            event_type: "trade".into(), ts_ms: timestamp, price: stream_number(data.get("p")),
            size: stream_number(data.get("q")),
            side: Some(if data.get("m").and_then(|value| value.as_bool()).unwrap_or(false) { "sell" } else { "buy" }.into()),
            bid: None, ask: None, bid_size: None, ask_size: None,
            funding_rate: None, open_interest: None, liquidation_side: None,
        });
    }
    if data.get("b").is_some() && data.get("a").is_some() && data.get("u").is_some() {
        let id = data.get("u").map(|value| value.to_string()).unwrap_or_else(|| timestamp.to_string());
        return Some(MarketEvent {
            event_id: format!("book:{symbol}:{id}"), venue: venue.into(), symbol,
            event_type: "book".into(), ts_ms: timestamp, price: None, size: None, side: None,
            bid: stream_number(data.get("b")), ask: stream_number(data.get("a")),
            bid_size: stream_number(data.get("B")), ask_size: stream_number(data.get("A")),
            funding_rate: None, open_interest: None, liquidation_side: None,
        });
    }
    if event_name == "markPriceUpdate" {
        return Some(MarketEvent {
            event_id: format!("funding:{symbol}:{timestamp}"), venue: venue.into(), symbol,
            event_type: "mark_price".into(), ts_ms: timestamp, price: stream_number(data.get("p")),
            size: None, side: None, bid: None, ask: None, bid_size: None, ask_size: None,
            funding_rate: stream_number(data.get("r")), open_interest: None, liquidation_side: None,
        });
    }
    if event_name == "forceOrder" {
        let order = data.get("o").unwrap_or(data);
        let side = order.get("S").and_then(|value| value.as_str()).unwrap_or_default();
        let liquidation_side = match side { "SELL" => Some("long"), "BUY" => Some("short"), _ => None };
        let id = format!(
            "{}:{}:{}:{}",
            order.get("T").map(|value| value.to_string()).unwrap_or_else(|| timestamp.to_string()),
            side,
            order.get("p").and_then(|value| value.as_str()).unwrap_or(""),
            order.get("q").and_then(|value| value.as_str()).unwrap_or("")
        );
        return Some(MarketEvent {
            event_id: format!("liquidation:{symbol}:{id}"), venue: venue.into(), symbol,
            event_type: "liquidation".into(),
            ts_ms: order.get("T").and_then(|value| value.as_i64()).unwrap_or(timestamp),
            price: stream_number(order.get("p")), size: stream_number(order.get("q")), side: None,
            bid: None, ask: None, bid_size: None, ask_size: None, funding_rate: None,
            open_interest: None, liquidation_side: liquidation_side.map(str::to_owned),
        });
    }
    None
}

#[cfg(test)]
mod binance_options_stream_tests {
    use super::parse_binance_derivatives_message;
    use serde_json::json;

    #[test]
    fn options_ticker_updates_last_contract_price() {
        let envelope = json!({
            "stream": "btc-261225-100000-c@ticker",
            "data": {
                "e": "24hrTicker", "E": 1_800_000_000_000_i64,
                "s": "BTC-261225-100000-C", "c": "1250.5", "Q": "0.2"
            }
        });
        let event = parse_binance_derivatives_message(&envelope, "binance_options")
            .expect("options ticker should become a market event");
        assert_eq!(event.event_type, "ticker");
        assert_eq!(event.symbol, "BTC-261225-100000-C");
        assert_eq!(event.price, Some(1250.5));
    }
}

async fn spawn_binance_derivatives_stream(
    axum_addr: String,
    symbols: Vec<String>,
    venue: &'static str,
    websocket_base: &'static str,
    provider_source: &'static str,
    options_market: bool,
) {
    if symbols.is_empty() { return; }
    let mut stream_names = Vec::new();
    for symbol in &symbols {
        let symbol = symbol.to_ascii_lowercase();
        if options_market {
            // Binance European options use optionTrade rather than the
            // USD-M/COIN-M trade stream name. Ticker and book streams are
            // contract-specific and remain on the public derivatives endpoint.
            stream_names.push(format!("{symbol}@optionTrade"));
            stream_names.push(format!("{symbol}@depth20@100ms"));
            stream_names.push(format!("{symbol}@bookTicker"));
            stream_names.push(format!("{symbol}@ticker"));
        } else {
            stream_names.push(format!("{symbol}@trade"));
            stream_names.push(format!("{symbol}@depth20@100ms"));
            stream_names.push(format!("{symbol}@bookTicker"));
            stream_names.push(format!("{symbol}@markPrice@1s"));
            stream_names.push(format!("{symbol}@forceOrder"));
        }
    }
    let streams = stream_names.join("/");
    let url = format!("{websocket_base}/stream?streams={streams}");
    let client = reqwest::Client::new();
    let endpoint = format!("http://{axum_addr}/internal/events");
    let mut backoff = 1_u64;
    loop {
        match connect_async(&url).await {
            Ok((mut socket, _)) => {
                tracing::info!(venue, symbols=?symbols, "connected to Binance derivative public market streams");
                backoff = 1;
                while let Some(message) = socket.next().await {
                    let message = match message {
                        Ok(value) => value,
                        Err(error) => {
                            tracing::warn!(venue, error=%error, "Binance derivative stream disconnected");
                            break;
                        }
                    };
                    let text = match message.to_text() { Ok(value) => value, Err(_) => continue };
                    let envelope: serde_json::Value = match serde_json::from_str(text) {
                        Ok(value) => value,
                        Err(error) => {
                            tracing::warn!(venue, error=%error, "invalid Binance derivative stream JSON");
                            continue;
                        }
                    };
                    if let Some(event) = parse_binance_derivatives_message(&envelope, venue) {
                        submit_market_event(&client, &endpoint, &event, provider_source).await;
                    }
                }
            }
            Err(error) => tracing::warn!(error=%error, venue, retry_seconds=backoff, "Binance derivative stream connection failed"),
        }
        tokio::time::sleep(Duration::from_secs(backoff)).await;
        backoff = (backoff * 2).min(30);
    }
}
pub(crate) async fn get_strategy(State(s):State<AppState>)->impl IntoResponse{
    match s.active_strategy.read(){Ok(v)=>(StatusCode::OK,Json(serde_json::to_value(&*v).unwrap_or_default())),
        Err(_)=>(StatusCode::INTERNAL_SERVER_ERROR,Json(serde_json::json!({"error":"strategy lock poisoned"})))}
}
pub(crate) async fn put_strategy(State(s):State<AppState>, headers: HeaderMap, Json(strategy):Json<EdgeStrategy>)->impl IntoResponse{
    if !ledger_maintenance_token_authorized(&headers) {
        return (StatusCode::UNAUTHORIZED, Json(serde_json::json!({"error":"unauthorized"})));
    }
    if let Err(message)=strategy.validate(){return(StatusCode::BAD_REQUEST,Json(serde_json::json!({"error":message})));}
    let mut stored=strategy.clone();
    stored.updated_at_ms=chrono::Utc::now().timestamp_millis();
    let doc=match mongodb::bson::to_document(&stored){Ok(v)=>v,Err(_)=>return(StatusCode::BAD_REQUEST,Json(serde_json::json!({"error":"strategy serialization failed"})))};
    let options=UpdateOptions::builder().upsert(true).build();
    if let Err(e)=s.strategies.update_one(doc!{"strategy_key":STRATEGY_KEY},doc!{"$set":doc},Some(options)).await{
        tracing::error!(error=%e,"strategy map persistence failed");
        return(StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"strategy map persistence failed"})));
    }
    match s.active_strategy.write(){Ok(mut current)=>*current=stored.clone(),Err(_)=>return(StatusCode::INTERNAL_SERVER_ERROR,Json(serde_json::json!({"error":"strategy lock poisoned after persistence"})))}
    (StatusCode::OK,Json(serde_json::json!({"status":"legacy_strategy_updated","legacy_only":true,"applies_to_active_vector_engine":false,"strategy":stored,"live_trading":false})))
}

#[cfg(test)]
mod market_stream_tests {
    use super::*;

    #[test]
    fn kraken_trade_messages_normalize_into_canonical_events() {
        let payload=serde_json::json!({
            "channel":"trade","type":"update","data":[{
                "symbol":"BTC/USD","side":"buy","price":65000.25,"qty":0.01,
                "trade_id":123456,"timestamp":"2026-11-09T12:00:00.123Z"
            }]
        });
        let events=parse_kraken_trade_message(&payload);
        assert_eq!(events.len(),1);
        assert_eq!(events[0].venue,"kraken_spot");
        assert_eq!(events[0].symbol,"BTCUSD_KRAKEN");
        assert_eq!(events[0].event_id,"kraken_trade:123456");
        assert_eq!(events[0].side.as_deref(),Some("buy"));
        assert_eq!(events[0].ts_ms,1_794_225_600_123);
    }

    #[test]
    fn kraken_parser_rejects_snapshots_and_malformed_trades() {
        assert!(parse_kraken_trade_message(&serde_json::json!({"channel":"trade","type":"snapshot","data":[]})).is_empty());
        let payload=serde_json::json!({"channel":"trade","type":"update","data":[{
            "symbol":"BTC/USD","side":"unknown","price":"1","qty":"1",
            "trade_id":1,"timestamp":"not-a-time"
        }]});
        assert!(parse_kraken_trade_message(&payload).is_empty());
    }

    #[test]
    fn coinbase_market_trade_messages_normalize_into_canonical_events() {
        let payload=serde_json::json!({
            "channel":"market_trades",
            "events":[{"type":"update","trades":[{
                "trade_id":"12345","product_id":"BTC-USD","price":"65000.25",
                "size":"0.012","side":"BUY","time":"2026-11-09T12:00:00.123Z"
            }]}]
        });
        let events=parse_coinbase_trade_message(&payload);
        assert_eq!(events.len(),1);
        assert_eq!(events[0].venue,"coinbase_advanced_trade");
        assert_eq!(events[0].symbol,"BTCUSD_COINBASE");
        assert_eq!(events[0].event_id,"coinbase_trade:12345");
        assert_eq!(events[0].side.as_deref(),Some("buy"));
        assert_eq!(events[0].ts_ms,1_794_225_600_123);
    }

    #[test]
    fn coinbase_parser_rejects_wrong_channels_and_malformed_trades() {
        assert!(parse_coinbase_trade_message(&serde_json::json!({"channel":"ticker","events":[]})).is_empty());
        let payload=serde_json::json!({
            "channel":"market_trades",
            "events":[{"trades":[{"trade_id":"bad","product_id":"BTC-USD","side":"BUY",
                "time":"not-a-time","price":"NaN","size":"1"}]}]
        });
        assert!(parse_coinbase_trade_message(&payload).is_empty());
    }

    #[test]
    fn websocket_symbol_subscriptions_are_trimmed_uppercase_and_deduplicated() {
        let symbols = subscription_set(None, Some(" btcusdt, ETHUSDT,btcusdt, ,solusdt ".into()));
        assert_eq!(symbols.len(), 3);
        assert!(symbols.contains("BTCUSDT"));
        assert!(symbols.contains("ETHUSDT"));
        assert!(symbols.contains("SOLUSDT"));
    }

    #[test]
    fn stream_numbers_accept_provider_string_and_numeric_values() {
        assert_eq!(stream_number(Some(&serde_json::json!("123.45"))), Some(123.45));
        assert_eq!(stream_number(Some(&serde_json::json!(0.25))), Some(0.25));
        assert_eq!(stream_number(Some(&serde_json::json!("not-a-number"))), None);
        assert_eq!(stream_number(None), None);
    }

    #[test]
    fn market_event_validation_rejects_unknown_types_and_invalid_sides() {
        let base = MarketEvent {
            event_id: "test-1".into(), venue: "test".into(), symbol: "BTCUSDT".into(),
            event_type: "trade".into(), ts_ms: 1_700_000_000_000, price: Some(100.0),
            size: Some(1.0), side: Some("buy".into()), bid: None, ask: None,
            bid_size: None, ask_size: None, funding_rate: None, open_interest: None,
            liquidation_side: None,
        };
        assert!(validate_event(&base).is_ok());
        let mut unknown = base.clone();
        unknown.event_type = "order".into();
        assert!(validate_event(&unknown).is_err());
        let mut invalid_side = base.clone();
        invalid_side.side = Some("BUY".into());
        assert!(validate_event(&invalid_side).is_err());
        let mut invalid_liquidation = base;
        invalid_liquidation.liquidation_side = Some("up".into());
        assert!(validate_event(&invalid_liquidation).is_err());
    }

    #[test]
    fn market_event_validation_rejects_non_finite_and_crossed_book_data() {
        let base = MarketEvent {
            event_id: "test-1".into(), venue: "test".into(), symbol: "BTCUSDT".into(),
            event_type: "trade".into(), ts_ms: 1_700_000_000_000, price: Some(100.0),
            size: Some(1.0), side: Some("buy".into()), bid: None, ask: None,
            bid_size: None, ask_size: None, funding_rate: None, open_interest: None,
            liquidation_side: None,
        };
        assert!(validate_event(&base).is_ok());
        let mut non_finite = base.clone();
        non_finite.price = Some(f64::NAN);
        assert!(validate_event(&non_finite).is_err());
        let mut crossed = base;
        crossed.bid = Some(101.0);
        crossed.ask = Some(100.0);
        assert!(validate_event(&crossed).is_err());
    }

    #[test]
    fn live_state_tracks_aggregated_depth_and_quote_volume() {
        let mut state=SymbolState::default();
        let trade=MarketEvent{
            event_id:"trade-1".into(),venue:"binance_usdm".into(),symbol:"BTCUSDT".into(),
            event_type:"trade".into(),ts_ms:1_700_000_000_000,price:Some(100.0),size:Some(2.0),
            side:Some("buy".into()),bid:None,ask:None,bid_size:None,ask_size:None,
            funding_rate:None,open_interest:None,liquidation_side:None,
        };
        apply(&mut state,&trade);
        assert_eq!(state.total_trade_quote_volume,200.0);
        assert_eq!(state.signed_quote_flow,200.0);
        assert_eq!(state.trade_count,1);
        let book=MarketEvent{
            event_id:"depth-1".into(),venue:"binance_usdm".into(),symbol:"BTCUSDT".into(),
            event_type:"book".into(),ts_ms:1_700_000_000_100,price:None,size:None,side:None,
            bid:Some(99.0),ask:Some(101.0),bid_size:Some(12.0),ask_size:Some(8.0),
            funding_rate:None,open_interest:None,liquidation_side:None,
        };
        apply(&mut state,&book);
        assert_eq!(state.best_bid,Some(99.0));
        assert_eq!(state.best_ask,Some(101.0));
        assert_eq!(state.bid_depth_size,Some(12.0));
        assert_eq!(state.ask_depth_size,Some(8.0));
        assert!((state.liquidity_imbalance-0.2).abs()<1.0e-12);
    }

}


#[cfg(test)]
mod execution_route_auth_tests {
    use super::{constant_time_token_match, market_ingestion_token_is_valid};

    #[test]
    fn market_ingestion_requires_a_32_character_secret() {
        assert!(!market_ingestion_token_is_valid(None));
        assert!(!market_ingestion_token_is_valid(Some("true")));
        assert!(!market_ingestion_token_is_valid(Some("1234567890123456789012345678901")));
        assert!(market_ingestion_token_is_valid(Some("12345678901234567890123456789012")));
    }

    #[test]
    fn accepts_only_exact_execution_tokens() {
        assert!(constant_time_token_match(b"operator-token-123", b"operator-token-123"));
        assert!(!constant_time_token_match(b"operator-token-123", b"operator-token-124"));
        assert!(!constant_time_token_match(b"operator-token-123", b"operator-token-1234"));
        assert!(!constant_time_token_match(b"operator-token-123", b""));
    }
}


#[cfg(test)]
mod vector_ingestion_tests {
    use super::*;

    fn event(event_id: &str, event_type: &str, ts_ms: i64) -> MarketEvent {
        MarketEvent {
            event_id: event_id.into(),
            venue: "test".into(),
            symbol: "BTCUSDT".into(),
            event_type: event_type.into(),
            ts_ms,
            price: None,
            size: None,
            side: None,
            bid: None,
            ask: None,
            bid_size: None,
            ask_size: None,
            funding_rate: None,
            open_interest: None,
            liquidation_side: None,
        }
    }

    #[test]
    fn edge_outcome_checkpoint_requires_exactly_one_persisted_observation() {
        assert!(require_single_edge_outcome_match(1).is_ok());
        assert!(require_single_edge_outcome_match(0).is_err());
        assert!(require_single_edge_outcome_match(2).is_err());
    }

    #[test]
    fn live_event_order_matches_deterministic_recovery_order() {
        let mut state = SymbolState::default();
        let current = event("b", "trade", 10_000);
        apply(&mut state, &current);

        let older_timestamp = event("z", "trade", 9_999);
        let earlier_same_timestamp = event("a", "trade", 10_000);
        let later_same_timestamp = event("c", "trade", 10_000);

        assert!(!event_follows_state(&older_timestamp, &state));
        assert!(!event_follows_state(&earlier_same_timestamp, &state));
        assert!(event_follows_state(&later_same_timestamp, &state));
    }

    #[test]
    fn mark_price_does_not_overwrite_last_trade_and_derives_basis() {
        let mut state = SymbolState::default();
        let mut trade = event("trade-1", "trade", 1_000);
        trade.price = Some(100.0);
        trade.size = Some(1.0);
        trade.side = Some("buy".into());
        apply(&mut state, &trade);

        let mut mark = event("mark-1", "mark_price", 2_000);
        mark.price = Some(101.0);
        mark.funding_rate = Some(0.001);
        apply(&mut state, &mark);

        assert_eq!(state.last_price, Some(100.0));
        assert_eq!(state.mark_price, Some(101.0));
        assert_eq!(state.basis_bps, Some(100.0));
        assert_eq!(state.funding_rate, Some(0.001));
        assert_eq!(state.last_funding_ts_ms, Some(2_000));
    }

    #[test]
    fn trades_without_aggressor_side_do_not_fabricate_directional_order_flow() {
        let mut state = SymbolState::default();
        let mut trade = event("unclassified-trade", "trade", 1_000);
        trade.price = Some(100.0);
        trade.size = Some(5.0);
        apply(&mut state, &trade);

        assert_eq!(state.trade_count, 1);
        assert_eq!(state.total_trade_size, 5.0);
        assert_eq!(state.classified_trade_size, 0.0);
        assert_eq!(state.last_signed_trade_ts_ms, None);
        assert_eq!(state.order_flow_imbalance, 0.0);
    }

    #[test]
    fn book_depth_is_separate_from_decayed_trade_flow() {
        let mut state = SymbolState::default();
        let mut trade = event("trade-1", "trade", 1_000);
        trade.price = Some(100.0);
        trade.size = Some(10.0);
        trade.side = Some("buy".into());
        apply(&mut state, &trade);
        assert_eq!(state.order_flow_imbalance, 1.0);

        let mut book = event("book-1", "book", 61_000);
        book.bid = Some(100.0);
        book.ask = Some(100.02);
        book.bid_size = Some(30.0);
        book.ask_size = Some(10.0);
        apply(&mut state, &book);

        assert!((state.signed_flow - 5.0).abs() < 1e-12);
        assert!((state.total_trade_size - 5.0).abs() < 1e-12);
        assert!((state.order_flow_imbalance - 1.0).abs() < 1e-12);
        assert!((state.liquidity_imbalance - 0.5).abs() < 1e-12);
        let stale = event("stale", "book", 61_001);
        apply(&mut state, &stale);
        assert_eq!(state.order_flow_imbalance, 0.0);
    }

    #[test]
    fn liquidation_pressure_is_signed_and_decays_with_event_time() {
        let mut state = SymbolState::default();
        let mut liquidation = event("liq-1", "liquidation", 1_000);
        liquidation.liquidation_side = Some("long".into());
        apply(&mut state, &liquidation);
        assert_eq!(state.liquidation_pressure, -1.0);
        assert_eq!(state.last_liquidation_ts_ms, Some(1_000));

        let next = event("trade-1", "trade", 61_000);
        apply(&mut state, &next);
        assert!((state.liquidation_pressure + 0.5).abs() < 1e-12);
    }

    #[test]
    fn open_interest_force_is_a_relative_change_not_an_absolute_level() {
        let mut state = SymbolState::default();
        let mut first = event("oi-1", "open_interest", 1_000);
        first.open_interest = Some(1_000.0);
        apply(&mut state, &first);
        assert_eq!(state.last_open_interest_change_ts_ms, None);
        let mut second = event("oi-2", "open_interest", 2_000);
        second.open_interest = Some(1_100.0);
        apply(&mut state, &second);

        assert_eq!(state.open_interest, Some(1_100.0));
        assert_eq!(state.last_open_interest_change_ts_ms, Some(2_000));
        assert!((state.open_interest_change - 0.1).abs() < 1e-12);
    }
}


#[cfg(test)]
mod venue_state_key_tests {
    use super::venue_state_key;
    #[test]
    fn same_symbol_on_distinct_venues_has_independent_state_keys() {
        assert_ne!(venue_state_key("binance_usdm","BTCUSDT"), venue_state_key("coinbase_advanced_trade","BTCUSDT"));
    }
    #[test]
    fn venue_state_keys_normalize_case_and_whitespace() {
        assert_eq!(venue_state_key(" BINANCE_USDM ","btcusdt"), "binance_usdm|BTCUSDT");
    }
}


#[cfg(test)]
mod investment_plan_tests {
    use super::{validate_investment_plan, InvestmentPlanRequest};

    #[test]
    fn accepts_a_kenyan_monthly_savings_intention() {
        let plan = validate_investment_plan(InvestmentPlanRequest {
            goal: "Long-term financial security".into(),
            currency: "KES".into(),
            monthly_contribution_minor: 300_000,
            target_amount_minor: Some(36_000_000),
            horizon_months: 120,
        }).unwrap();
        assert_eq!(plan.goal, "Long-term financial security");
        assert_eq!(plan.currency, "KES");
        assert_eq!(plan.monthly_contribution_minor, 300_000);
        assert_eq!(plan.horizon_months, 120);
    }

    #[test]
    fn rejects_invalid_currency_goal_amount_and_horizon() {
        let base = InvestmentPlanRequest {
            goal: "Security".into(), currency: "KES".into(),
            monthly_contribution_minor: 10_000, target_amount_minor: None, horizon_months: 12,
        };
        let mut invalid = base.clone();
        invalid.currency = "XXX".into();
        assert!(validate_investment_plan(invalid).is_err());
        let mut invalid = base.clone();
        invalid.goal = " ".into();
        assert!(validate_investment_plan(invalid).is_err());
        let mut invalid = base.clone();
        invalid.monthly_contribution_minor = 0;
        assert!(validate_investment_plan(invalid).is_err());
        let mut invalid = base;
        invalid.horizon_months = 0;
        assert!(validate_investment_plan(invalid).is_err());
    }
}

#[cfg(test)]
mod stream_flag_tests {
    use super::parse_env_bool;

    #[test]
    fn public_stream_flags_default_on_and_accept_common_false_values() {
        assert!(parse_env_bool(None, true));
        assert!(parse_env_bool(Some("true"), false));
        assert!(parse_env_bool(Some("TRUE"), false));
        for value in ["false", "FALSE", "0", "off", "no"] {
            assert!(!parse_env_bool(Some(value), true), "{value}");
        }
        assert!(!parse_env_bool(None, false));
    }
}

#[derive(Deserialize)]
pub(crate) struct UserPreferencesPayload { archived_symbols: Option<Vec<String>>, broker_selections: Option<Vec<String>> }
pub(crate) async fn get_qoin_user_preferences(State(s):State<AppState>, headers:HeaderMap)->Result<Json<serde_json::Value>,StatusCode>{
 let uid=qoin_uid_from_headers(s.identity_verifier.as_ref(),&headers).await?;
 ensure_user_record(&s.users,&uid).await?;
 let user=s.users.find_one(doc!{"_id":&uid},None).await.map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?.ok_or(StatusCode::NOT_FOUND)?;
 let strings=|key:&str,limit:usize|user.get_array(key).ok().map(|items|items.iter().filter_map(|v|v.as_str().map(str::to_owned)).take(limit).collect::<Vec<_>>()).unwrap_or_default();
 Ok(Json(serde_json::json!({"archived_symbols":strings("archived_symbols",500),"broker_selections":strings("broker_selections",20)})))
}
pub(crate) async fn update_qoin_user_preferences(State(s):State<AppState>,headers:HeaderMap,Json(p):Json<UserPreferencesPayload>)->Result<Json<serde_json::Value>,StatusCode>{
 let uid=qoin_uid_from_headers(s.identity_verifier.as_ref(),&headers).await?;
 if p.archived_symbols.is_none()&&p.broker_selections.is_none(){return Err(StatusCode::BAD_REQUEST)}
 let mut changes=doc!{"updated_at":mongodb::bson::DateTime::now()};
 if let Some(symbols)=p.archived_symbols{
  if symbols.len()>500||symbols.iter().any(|v|v.trim().is_empty()||v.len()>40){return Err(StatusCode::BAD_REQUEST)}
  let archived=symbols.into_iter().map(|v|v.trim().to_ascii_uppercase()).collect::<std::collections::HashSet<_>>().into_iter().collect::<Vec<_>>();
  changes.insert("archived_symbols",archived);
 }
 if let Some(selections)=p.broker_selections{
  if selections.len()>20||selections.iter().any(|v|v.trim().is_empty()||v.len()>80){return Err(StatusCode::BAD_REQUEST)}
  let brokers=selections.into_iter().collect::<std::collections::HashSet<_>>().into_iter().collect::<Vec<_>>();
  changes.insert("broker_selections",brokers);
 }
 ensure_user_record(&s.users,&uid).await?;
 s.users.update_one(doc!{"_id":&uid},doc!{"$set":changes},None).await.map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
 Ok(Json(serde_json::json!({"success":true})))
}

#[cfg(test)]
mod state_paced_decision_view_tests {
    use super::*;

    #[test]
    fn broker_book_midpoints_update_price_and_volatility_without_fabricating_trades() {
        let mut state = SymbolState {
            symbol: "EURUSD".into(),
            venue: "exness".into(),
            ..SymbolState::default()
        };
        let first = MarketEvent {
            event_id:"quote-1".into(), venue:"exness".into(), symbol:"EURUSD".into(),
            event_type:"book".into(), ts_ms:1_000, price:Some(1.1000), size:None, side:None,
            bid:Some(1.0999), ask:Some(1.1001), bid_size:None, ask_size:None,
            funding_rate:None, open_interest:None, liquidation_side:None,
        };
        apply(&mut state, &first);
        let second = MarketEvent {
            event_id:"quote-2".into(), venue:"exness".into(), symbol:"EURUSD".into(),
            event_type:"book".into(), ts_ms:2_000, price:Some(1.1002), size:None, side:None,
            bid:Some(1.1001), ask:Some(1.1003), bid_size:None, ask_size:None,
            funding_rate:None, open_interest:None, liquidation_side:None,
        };
        apply(&mut state, &second);
        assert_eq!(state.last_price, Some(1.1002));
        assert!(state.ewma_abs_return > 0.0);
        assert_eq!(state.trade_count, 0);
        assert_eq!(state.total_trade_size, 0.0);
    }

    #[test]
    fn account_decision_query_pattern_matches_provider_symbol_aliases() {
        let pattern = canonical_account_instrument_regex("FX:EUR_USD").unwrap();
        assert!(pattern.starts_with("^(?:[^:]+:)?E"));
        assert!(pattern.ends_with("D$"));
        assert!(canonical_account_instrument_regex("BTC-USDT").unwrap().contains("B[^A-Za-z0-9]*T"));
        assert!(canonical_account_instrument_regex(":::").is_none());
    }

    #[test]
    fn completed_bar_closes_update_price_features_without_fabricating_trades() {
        let mut state = SymbolState {
            symbol: "AAPL".into(),
            venue: "alpaca".into(),
            ..SymbolState::default()
        };
        let first = MarketEvent {
            event_id: "bar-1".into(),
            venue: "alpaca".into(),
            symbol: "AAPL".into(),
            event_type: "bar".into(),
            ts_ms: 60_000,
            price: Some(200.0),
            size: Some(10_000.0),
            side: None,
            bid: None,
            ask: None,
            bid_size: None,
            ask_size: None,
            funding_rate: None,
            open_interest: None,
            liquidation_side: None,
        };
        apply(&mut state, &first);
        let second = MarketEvent {
            event_id: "bar-2".into(),
            ts_ms: 120_000,
            price: Some(201.0),
            ..first.clone()
        };
        apply(&mut state, &second);
        assert_eq!(state.last_price, Some(201.0));
        assert!(state.ewma_abs_return > 0.0);
        assert_eq!(state.trade_count, 0);
        assert_eq!(state.total_trade_size, 0.0);
    }

    #[test]
    fn vector_trace_unsigned_counts_are_normalized_before_bson_persistence() {
        let mut trace = serde_json::json!({
            "active_force_count": 7_usize,
            "diagnostics": {"active_force_count": 7_u64},
            "nested": [{"count": 3_u64}],
            "decision_vector": [0.7, 0.2]
        });
        crate::state_paced::normalize_bson_json_numbers(&mut trace).unwrap();
        let document = mongodb::bson::to_document(&trace)
            .expect("normalized vector trace must serialize to BSON");
        assert_eq!(document.get_i64("active_force_count").unwrap(), 7);
        assert_eq!(document.get_document("diagnostics").unwrap().get_i64("active_force_count").unwrap(), 7);
        assert_eq!(document.get_array("nested").unwrap()[0].as_document().unwrap().get_i64("count").unwrap(), 3);
    }

    #[test]
    fn vector_trace_integer_overflow_fails_closed_before_bson_persistence() {
        let mut trace = serde_json::json!({"count": u64::MAX});
        assert!(crate::state_paced::normalize_bson_json_numbers(&mut trace).is_err());
    }

    #[test]
    fn algorithm_decision_view_uses_state_paced_record_and_never_authorizes_orders() {
        let document = doc! {
            "decision_id":"decision-1",
            "session_id":"live:binance_usdm:BTCUSDT",
            "venue":"binance_usdm",
            "symbol":"BTCUSDT",
            "window_start_ms":1_i64,
            "window_end_ms":2_i64,
            "model_version":"qoin-state-paced-v1",
            "strategy_key":"qoin-vector-baseline",
            "decision":"BUY",
            "size":0.0,
            "trigger_angle":0.25,
            "entry_trace":{"entry_score":0.42},
            "risk_results":{"daily_realized_loss_bps_available":false,"execution_authorized":false,"broker_order_submitted":false}
        };
        let payload = state_paced_decision_payload(document, "qoin-vector-baseline", "edge-map-v1").unwrap();
        assert_eq!(payload["decision"], "BUY");
        assert_eq!(payload["action"], "buy");
        assert_eq!(payload["decision_id"], "decision-1");
        assert_eq!(payload["model_version"], "qoin-state-paced-v1");
        assert_eq!(payload["strategy_version"], "qoin-state-paced-v1");
        assert_eq!(payload["state_paced_authoritative"], false);
        assert_eq!(payload["live_decision_authority"], false);
        assert_eq!(payload["execution_authorized"], false);
        assert_eq!(payload["orders_authorized"], false);
        assert_eq!(payload["research_only"], false);
        assert_eq!(payload["score"], 0.42);
        assert_eq!(payload["angle_radians"], 0.25);
    }

    #[test]
    fn mechanics_payload_promotes_real_vector_trace_without_overriding_exit_decision() {
        let document = doc! {
            "decision_id":"decision-vector-close",
            "session_id":"live:test-broker:EURUSD",
            "venue":"test-broker",
            "symbol":"EURUSD",
            "window_start_ms":1_i64,
            "window_end_ms":2_i64,
            "model_version":"qoin-state-paced-v1",
            "decision":"CLOSE_HARD_RISK",
            "risk_results":{"execution_authorized":false,"broker_order_submitted":false},
            "vector_trace":{
                "decision":"BUY",
                "feature_names":["order_flow_imbalance","liquidity_imbalance"],
                "raw_inputs":{"order_flow_imbalance":0.4},
                "attention":[[0.6,0.4],[0.3,0.7]],
                "attended_features":[0.8,-0.2],
                "decision_vector":[0.7,0.1],
                "feature_trace":[{"name":"order_flow_imbalance","directional_contribution":0.3}],
                "diagnostics":{"alignment_passed":true}
            }
        };
        let payload = state_paced_decision_payload(
            document, "qoin-vector-baseline", "edge-map-v1"
        ).unwrap();
        assert_eq!(payload["decision"], "CLOSE");
        assert_eq!(payload["action"], "close");
        assert_eq!(payload["decision_label"], "CLOSE_HARD_RISK");
        assert_eq!(payload["feature_names"][0], "order_flow_imbalance");
        assert_eq!(payload["raw_inputs"]["order_flow_imbalance"], 0.4);
        assert_eq!(payload["attention"][0][0], 0.6);
        assert_eq!(payload["attended_features"][1], -0.2);
        assert_eq!(payload["decision_vector"][0], 0.7);
        assert_eq!(payload["feature_trace"][0]["directional_contribution"], 0.3);
        assert_eq!(payload["diagnostics"]["alignment_passed"], true);
        assert_eq!(payload["execution_authorized"], false);
        assert_eq!(payload["broker_order_submitted"], false);
    }

    #[test]
    fn state_paced_exit_labels_are_normalized_without_losing_the_original_reason() {
        let document = doc! {
            "decision_id":"decision-close",
            "decision":"CLOSE_HARD_RISK",
            "risk_results":{"execution_authorized":false,"broker_order_submitted":false}
        };
        let payload = state_paced_decision_payload(document, "qoin-vector-baseline", "edge-map-v1").unwrap();
        assert_eq!(payload["decision"], "CLOSE");
        assert_eq!(payload["action"], "close");
        assert_eq!(payload["decision_label"], "CLOSE_HARD_RISK");
        assert_eq!(payload["orders_authorized"], false);
    }

    #[test]
    fn live_ingestion_payload_marks_shared_state_paced_as_non_authoritative_diagnostic() {
        let payload = state_paced_live_decision_payload(serde_json::json!({
            "decision":"BUY",
            "action":"buy",
            "model_version":"qoin-seven-force-vector-v1",
            "strategy_version":"baseline-v2"
        }));
        assert_eq!(payload["model_version"], "qoin-state-paced-v1");
        assert_eq!(payload["input_model_version"], "qoin-seven-force-vector-v1");
        assert_eq!(payload["strategy_version"], "qoin-state-paced-v1");
        assert_eq!(payload["input_strategy_version"], "baseline-v2");
        assert_eq!(payload["state_paced_authoritative"], false);
        assert_eq!(payload["decision_authority"], "shared_market_diagnostic");
        assert_eq!(payload["research_only"], false);
        assert_eq!(payload["live_decision_authority"], false);
        assert_eq!(payload["execution_authorized"], false);
        assert_eq!(payload["orders_authorized"], false);
        assert_eq!(payload["broker_order_submitted"], false);
    }

    #[test]
    fn session_checkpoints_are_throttled_between_decision_transitions() {
        assert!(state_paced_checkpoint_due(0, 1_000));
        assert!(!state_paced_checkpoint_due(1_000, 30_999));
        assert!(state_paced_checkpoint_due(1_000, 31_000));
        assert!(!state_paced_checkpoint_due(31_000, 30_000));
    }
}

#[cfg(test)]
mod finnhub_market_semantics_tests {
    use super::{finnhub_event_type, validate_event};
    use crate::models::MarketEvent;

    #[test]
    fn oanda_fx_and_cfd_ticks_are_not_misclassified_as_executed_trades() {
        for symbol in [
            "OANDA:EUR_USD", "OANDA:GBP_USD", "OANDA:SPX500_USD",
            "OANDA:XAU_USD", "oanda:wtico_usd",
        ] {
            assert_eq!(finnhub_event_type(symbol), "mark_price");
        }
    }

    #[test]
    fn listed_equity_trade_symbols_remain_trade_prints() {
        for symbol in ["AAPL", "MSFT", "NVDA", "AMZN"] {
            assert_eq!(finnhub_event_type(symbol), "trade");
        }
    }

    #[test]
    fn price_only_fx_reference_events_do_not_require_trade_size() {
        let event = MarketEvent {
            event_id: "fx-price-only-1".into(),
            venue: "finnhub".into(),
            symbol: "OANDA:EUR_USD".into(),
            event_type: finnhub_event_type("OANDA:EUR_USD").into(),
            ts_ms: 1_800_000_000_000,
            price: Some(1.08),
            size: None,
            side: None,
            bid: None,
            ask: None,
            bid_size: None,
            ask_size: None,
            funding_rate: None,
            open_interest: None,
            liquidation_side: None,
        };
        assert!(validate_event(&event).is_ok());
    }
}



#[cfg(test)]
mod canonical_registry_mapping_tests {
    use super::canonical_definition_from_registry_item;
    use crate::market_instrument::MarketClass;
    use rust_decimal::Decimal;

    #[test]
    fn provider_catalogue_maps_spot_fx_and_common_equities() {
        let fx = canonical_definition_from_registry_item(&serde_json::json!({
            "asset_class":"FX","symbol":"EUR/USD","engine_symbol":"OANDA:EUR_USD",
            "venue_id":"finnhub","quote_currency":"USD"
        })).unwrap();
        assert_eq!(fx.market_class, MarketClass::Forex);
        assert_eq!(fx.base_currency.as_deref(), Some("EUR"));
        assert!(fx.validate().is_ok());

        let stock = canonical_definition_from_registry_item(&serde_json::json!({
            "asset_class":"Equities","symbol":"AAPL","engine_symbol":"AAPL",
            "venue_id":"finnhub","quote_currency":"USD"
        })).unwrap();
        assert_eq!(stock.market_class, MarketClass::Equity);
        assert!(stock.validate().is_ok());
    }

    #[test]
    fn provider_catalogue_maps_contractual_derivatives_only_with_required_terms() {
        let perpetual = canonical_definition_from_registry_item(&serde_json::json!({
            "asset_class":"Derivatives","symbol":"BTC/USDT PERP","engine_symbol":"BTCUSDT",
            "venue_id":"binance_usdm","quote_currency":"USDT","base_currency":"BTC",
            "settlement_currency":"USDT","margin_currency":"USDT","inverse":false,
            "funding_interval_ms":28_800_000_i64,"contract_type":"PERPETUAL",
            "tick_size":"0.1","quantity_step":"0.001","contract_multiplier":"1"
        })).unwrap();
        assert_eq!(perpetual.market_class, MarketClass::PerpetualSwap);
        assert!(perpetual.validate().is_ok());
        let mut missing_multiplier = serde_json::json!({
            "asset_class":"Derivatives","symbol":"BTC/USDT PERP","engine_symbol":"BTCUSDT",
            "venue_id":"binance_usdm","quote_currency":"USDT","base_currency":"BTC",
            "settlement_currency":"USDT","margin_currency":"USDT","inverse":false,
            "funding_interval_ms":28_800_000_i64,"contract_type":"PERPETUAL",
            "tick_size":"0.1","quantity_step":"0.001"
        });
        assert!(canonical_definition_from_registry_item(&missing_multiplier).is_none());
        missing_multiplier["contract_multiplier"] = serde_json::json!("1");
        assert!(canonical_definition_from_registry_item(&missing_multiplier).is_some());

        let future = canonical_definition_from_registry_item(&serde_json::json!({
            "asset_class":"Derivatives","symbol":"BTC/USDT CURRENT_QUARTER","engine_symbol":"BTCUSDT_20261225",
            "venue_id":"binance_usdm","quote_currency":"USDT","base_currency":"BTC",
            "settlement_currency":"USDT","contract_type":"CURRENT_QUARTER",
            "expiry_ts_ms":1_900_000_000_000_i64,"margin_currency":"USDT","inverse":false,
            "tick_size":"0.1","quantity_step":"0.001","contract_multiplier":"1"
        })).unwrap();
        assert_eq!(future.market_class, MarketClass::Future);
        assert!(future.validate().is_ok());

        let inverse_perpetual = canonical_definition_from_registry_item(&serde_json::json!({
            "asset_class":"Derivatives","symbol":"BTC/USD PERP","engine_symbol":"BTCUSD_PERP",
            "venue_id":"binance_coinm","quote_currency":"USD","base_currency":"BTC",
            "settlement_currency":"BTC","margin_currency":"BTC","inverse":true,
            "contract_type":"PERPETUAL","funding_interval_ms":28_800_000_i64,
            "contract_value":"100","tick_size":"1","quantity_step":"1","contract_multiplier":"100"
        })).unwrap();
        assert_eq!(inverse_perpetual.market_class, MarketClass::PerpetualSwap);
        assert!(inverse_perpetual.inverse);
        assert_eq!(inverse_perpetual.contract_value, Some(Decimal::from(100)));
        assert!(inverse_perpetual.validate().is_ok());

        let option = canonical_definition_from_registry_item(&serde_json::json!({
            "asset_class":"Derivatives","symbol":"BTC-USD-CALL","engine_symbol":"BTC-USD-CALL",
            "venue_id":"binance_options","quote_currency":"USDT","base_currency":"BTC",
            "settlement_currency":"USDT","underlying":"BTCUSDT","contract_type":"CRYPTO_OPTIONS",
            "expiry_ts_ms":1_900_000_000_000_i64,"strike_price":"50000","option_right":"CALL",
            "exercise_style":"EUROPEAN","margin_currency":"USDT","inverse":false,
            "tick_size":"0.00000001","quantity_step":"0.00000001","contract_multiplier":"1"
        })).unwrap();
        assert_eq!(option.market_class, MarketClass::Option);
        assert!(option.validate().is_ok());
    }

    #[test]
    fn unsupported_catalogue_classes_are_not_guessed_into_the_weight_book() {
        let crypto = serde_json::json!({
            "asset_class":"Crypto","symbol":"BTC/USD","engine_symbol":"BTCUSDT",
            "venue_id":"binance_usdm","quote_currency":"USDT"
        });
        assert!(canonical_definition_from_registry_item(&crypto).is_none());
        let index = serde_json::json!({
            "asset_class":"Indices","symbol":"SPX500","engine_symbol":"OANDA:SPX500_USD",
            "venue_id":"finnhub","quote_currency":"USD"
        });
        assert!(canonical_definition_from_registry_item(&index).is_none());
    }
}


/// Durable scanner intent is separate from the paper operating cycle.
/// It controls discovery only; it never authorizes broker orders or moves funds.
fn scanner_lease_expired(document: &Document, now_ms: i64) -> bool {
    document.get_i64("lease_expires_at_ms").unwrap_or(0) <= now_ms
}

/// Suppress the live opportunity count whenever a worker that had entered an
/// active lifecycle state loses its lease. Workers in the initial "requested"
/// state have not acquired a lease yet and must remain visibly pending.
fn scanner_lease_should_suppress_live_count(document: &Document, now_ms: i64) -> bool {
    document.get_str("desired_state").ok() == Some("running")
        && matches!(
            document.get_str("status").unwrap_or_default(),
            "starting" | "running" | "scanning" | "active"
        )
        && scanner_lease_expired(document, now_ms)
}

#[cfg(test)]
mod scanner_lease_tests {
    use super::{scanner_lease_expired, scanner_lease_should_suppress_live_count};
    use mongodb::bson::doc;

    #[test]
    fn expired_or_missing_lease_is_not_treated_as_live() {
        assert!(scanner_lease_expired(&doc! { "lease_expires_at_ms": 99_i64 }, 100));
        assert!(scanner_lease_expired(&doc! {}, 100));
    }

    #[test]
    fn unexpired_lease_remains_live() {
        assert!(!scanner_lease_expired(&doc! { "lease_expires_at_ms": 101_i64 }, 100));
    }

    #[test]
    fn expired_lease_suppresses_live_count_for_every_active_worker_state() {
        for status in ["starting", "running", "scanning", "active"] {
            let state = doc! {
                "desired_state": "running",
                "status": status,
                "lease_expires_at_ms": 99_i64
            };
            assert!(scanner_lease_should_suppress_live_count(&state, 100), "{status}");
        }
    }

    #[test]
    fn requested_or_stopped_scanner_is_not_misreported_as_a_crashed_worker() {
        let requested = doc! {
            "desired_state": "running",
            "status": "requested",
            "lease_expires_at_ms": 0_i64
        };
        let stopped = doc! {
            "desired_state": "stopped",
            "status": "stopped",
            "lease_expires_at_ms": 0_i64
        };
        assert!(!scanner_lease_should_suppress_live_count(&requested, 100));
        assert!(!scanner_lease_should_suppress_live_count(&stopped, 100));
    }
}

pub(crate) async fn get_scanner_state(
    State(s): State<AppState>,
    headers: HeaderMap,
) -> impl IntoResponse {
    let owner_uid = match authenticated_owner_uid(&s, &headers).await {
        Ok(uid) => uid,
        Err(status) => return (status, Json(serde_json::json!({"error":"valid sign-in is required"}))),
    };
    let kill_switch_state = read_owner_kill_switch_state(&s, &owner_uid).await
        .unwrap_or_else(|_| serde_json::json!({"engaged":true,"unavailable":true}));
    let controls: Collection<Document> = s.database.collection("scanner_controls");
    match controls.find_one(doc!{"owner_uid":&owner_uid}, None).await {
        Ok(Some(mut document)) => {
            document.remove("_id");
            document.remove("owner_uid");
            let now_ms = chrono::Utc::now().timestamp_millis();
            let suppress_live_count = scanner_lease_should_suppress_live_count(&document, now_ms);
            let mut state = serde_json::to_value(document).unwrap_or_default();
            if let Some(object) = state.as_object_mut() {
                object.insert("kill_switch".into(), kill_switch_state.clone());
            }
            // A crashed or disconnected worker must never leave a stale Live N
            // visible indefinitely. Keep desired_state intact so a recovered
            // supervisor can reclaim the generation, but suppress live counts.
            if suppress_live_count {
                if let Some(object) = state.as_object_mut() {
                    object.insert("status".into(), serde_json::Value::String("stale".into()));
                    object.insert("scanner_worker".into(), serde_json::Value::String("lease_expired".into()));
                    object.insert("active_opportunities".into(), serde_json::Value::from(0));
                    object.insert("lease_expired".into(), serde_json::Value::Bool(true));
                    object.insert("message".into(), serde_json::Value::String(
                        "Scanner heartbeat expired. No active opportunities are being reported until a worker reacquires its lease.".into()
                    ));
                }
            }
            (StatusCode::OK, Json(state))
        }
        Ok(None) => (StatusCode::OK, Json(serde_json::json!({
            "desired_state":"stopped",
            "status":"stopped",
            "active_opportunities":0,
            "instruments_observed":0,
            "directional_signals_observed":0,
            "scanner_worker":"not_started",
            "execution_enabled":false,
            "execution_mode":"disabled",
            "live_session_state":"inactive",
            "live_session_status":"stopped",
            "kill_switch":kill_switch_state,
            "message":"Scanner is stopped. No worker lease is held."
        }))),
        Err(error) => {
            tracing::error!(error=%error, "scanner state read failed");
            (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"scanner state unavailable"})))
        }
    }
}

pub(crate) async fn get_scanner_opportunities(
    State(s): State<AppState>,
    headers: HeaderMap,
) -> impl IntoResponse {
    let owner_uid = match authenticated_owner_uid(&s, &headers).await {
        Ok(uid) => uid,
        Err(status) => return (status, Json(serde_json::json!({"error":"valid sign-in is required"}))),
    };
    let now_ms = chrono::Utc::now().timestamp_millis();
    let fresh_cutoff_ms = now_ms.saturating_sub(120_000);
    let opportunities: Collection<Document> = s.database.collection("instrument_opportunities");
    let signal_history: Collection<Document> = s.database.collection("market_signal_history");
    let mut cursor = match opportunities.find(
        doc! {
            "owner_uid": &owner_uid,
            "status": "active",
            "validation_state": "validated",
            "edge_validated": true,
            "cost_model_verified": true,
            "risk_approved": true,
            "net_edge_bps": { "$gt": 0.0 },
            "signal_ts_ms": { "$gte": fresh_cutoff_ms, "$lte": now_ms + 5_000_i64 },
            "validation_evidence_observed_at_ms": {
                "$gte": fresh_cutoff_ms,
                "$lte": now_ms
            },
            "validation_evidence_expires_at_ms": { "$gt": now_ms },
            "expires_at_ms": { "$gt": now_ms },
            "execution_authorized": false
        },
        Some(FindOptions::builder().sort(doc! {"signal_ts_ms": -1}).limit(100).build()),
    ).await {
        Ok(cursor) => cursor,
        Err(error) => {
            tracing::error!(error=%error, owner_uid=%owner_uid, "validated scanner archive query failed");
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"validated opportunities are unavailable"})));
        }
    };
    let mut items = Vec::new();
    loop {
        match cursor.try_next().await {
            Ok(Some(document)) => {
                let signal_id = match document.get_object_id("signal_snapshot_id") {
                    Ok(value) => value,
                    Err(error) => {
                        tracing::warn!(error=%error, owner_uid=%owner_uid,
                            "validated Archive row has no immutable source signal id");
                        continue;
                    }
                };
                let mut signal = match signal_history.find_one(doc! { "_id": signal_id }, None).await {
                    Ok(Some(value)) => value,
                    Ok(None) => {
                        tracing::warn!(owner_uid=%owner_uid, signal_id=%signal_id,
                            "validated Archive row source signal is missing; hiding incomplete row");
                        continue;
                    }
                    Err(error) => {
                        tracing::error!(error=%error, owner_uid=%owner_uid,
                            "validated Archive source signal lookup failed");
                        return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"validated opportunity measurements are unavailable"})));
                    }
                };
                signal.remove("_id");
                signal.insert("symbol", document.get_str("native_symbol").unwrap_or_default());
                signal.insert("venue", document.get_str("venue_id").unwrap_or_default());
                signal.insert("execution_authorized", false);
                signal.insert("orders_authorized", false);
                let saved_decision = match mongodb::bson::from_document::<serde_json::Value>(signal) {
                    Ok(value) => value,
                    Err(error) => {
                        tracing::warn!(error=%error, owner_uid=%owner_uid,
                            "validated Archive source signal could not be serialized");
                        continue;
                    }
                };
                items.push(serde_json::json!({
                    "instrument_id": document.get_str("instrument_id").unwrap_or_default(),
                    "signal_snapshot_id": signal_id.to_hex(),
                    "saved_decision": saved_decision,
                    "validation_evidence_id": document.get_object_id("validation_evidence_id").map(|value| value.to_hex()).unwrap_or_default(),
                    "validation_evidence_observed_at_ms": document.get_i64("validation_evidence_observed_at_ms").unwrap_or_default(),
                    "validation_evidence_expires_at_ms": document.get_i64("validation_evidence_expires_at_ms").unwrap_or_default(),
                    "portfolio_risk_snapshot_id": document.get_str("portfolio_risk_snapshot_id").unwrap_or_default(),
                    "venue_id": document.get_str("venue_id").unwrap_or_default(),
                    "native_symbol": document.get_str("native_symbol").unwrap_or_default(),
                    "market_class": document.get("market_class").cloned().unwrap_or(mongodb::bson::Bson::Null),
                    "decision": document.get_str("decision").unwrap_or_default(),
                    "strategy_version": document.get_str("strategy_version").unwrap_or_default(),
                    "signal_ts_ms": document.get_i64("signal_ts_ms").unwrap_or_default(),
                    "gross_edge_bps": document.get_f64("gross_edge_bps").unwrap_or_default(),
                    "spread_cost_bps": document.get_f64("spread_cost_bps").unwrap_or_default(),
                    "commission_cost_bps": document.get_f64("commission_cost_bps").unwrap_or_default(),
                    "slippage_cost_bps": document.get_f64("slippage_cost_bps").unwrap_or_default(),
                    "net_edge_bps": document.get_f64("net_edge_bps").unwrap_or_default(),
                    "adaptive_temporal_estimate": document.get_document("adaptive_temporal_estimate").ok()
                        .and_then(|value|mongodb::bson::from_document::<serde_json::Value>(value.clone()).ok())
                        .unwrap_or(serde_json::Value::Null),
                    "entry_timing_state": document.get_str("entry_timing_state").unwrap_or("pending_full_entry_exit_contract"),
                    "exit_timing_state": document.get_str("exit_timing_state").unwrap_or("pending_full_entry_exit_contract"),
                    "live_timing_eligible": document.get_bool("live_timing_eligible").unwrap_or(false),
                    "validated_at_ms": document.get_i64("validated_at_ms").unwrap_or_default(),
                    "expires_at_ms": document.get_i64("expires_at_ms").unwrap_or_default(),
                    "validation_state": "validated"
                }));
            }
            Ok(None) => break,
            Err(error) => {
                tracing::error!(error=%error, owner_uid=%owner_uid, "validated scanner archive cursor failed");
                return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"validated opportunities are unavailable"})));
            }
        }
    }
    let count = items.len();
    (StatusCode::OK, Json(serde_json::json!({"items":items,"count":count,"as_of_ms":now_ms})))
}

fn scanner_start_request_filter(owner_uid: &str) -> Document {
    // A repeated Start must not increment the fencing generation while an
    // existing worker is healthy. The unique owner index turns a concurrent
    // upsert race into a duplicate-key result, which the handler treats as
    // an idempotent already-running request.
    doc! { "owner_uid": owner_uid, "desired_state": { "$ne": "running" } }
}

#[cfg(test)]
mod scanner_start_idempotency_tests {
    use super::scanner_start_request_filter;

    #[test]
    fn start_filter_does_not_match_an_already_running_scanner() {
        let filter = scanner_start_request_filter("owner-a");
        assert_eq!(filter.get_str("owner_uid").unwrap(), "owner-a");
        assert_eq!(
            filter.get_document("desired_state").unwrap().get_str("$ne").unwrap(),
            "running"
        );
    }
}

pub(crate) async fn start_scanner(
    State(s): State<AppState>,
    headers: HeaderMap,
) -> impl IntoResponse {
    let owner_uid = match authenticated_owner_uid(&s, &headers).await {
        Ok(uid) => uid,
        Err(status) => return (status, Json(serde_json::json!({"error":"valid sign-in is required"}))),
    };
    let preferences: Collection<Document> = s.database.collection("trading_preferences");
    let Some(saved_preferences) = (match preferences.find_one(doc!{"owner_uid":&owner_uid}, None).await {
        Ok(value) => value,
        Err(error) => {
            tracing::error!(error=%error, owner_uid=%owner_uid, "scanner preferences lookup failed");
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"scanner settings could not be loaded"})));
        }
    }) else {
        return (StatusCode::CONFLICT, Json(serde_json::json!({"error":"Configure brokers, instruments and learning phases in Settings before starting the scanner."})));
    };
    if !saved_preferences.get_bool("scanner_enabled").unwrap_or(false) {
        return (StatusCode::CONFLICT, Json(serde_json::json!({"error":"Scanner is disabled in Trading Settings. Enable it before starting."})));
    }
    let selected_instruments = saved_preferences.get_array("selected_instruments").cloned().unwrap_or_default();
    let phase_durations = saved_preferences.get_array("phase_durations_minutes").cloned().unwrap_or_default();
    if selected_instruments.is_empty() || phase_durations.is_empty() {
        return (StatusCode::CONFLICT, Json(serde_json::json!({"error":"Trading Settings must include at least one instrument and learning phase."})));
    }
    let scope = saved_preferences.get_str("scanner_instrument_scope").unwrap_or("selected_only");

    // Scanner discovery uses the independent read-only market_data account purpose.
    // Live trading selection and dealing permission are not prerequisites for scanning.
    let purpose_selections: Collection<Document> = s.database.collection("broker_account_purpose_selections");
    let market_data_selection = match purpose_selections.find_one(
        doc!{"owner_uid":&owner_uid,"purpose":"market_data","configured":true}, None
    ).await {
        Ok(Some(document)) => document,
        Ok(None) => return (StatusCode::CONFLICT, Json(serde_json::json!({
            "error":"Select at least one verified market-data account in the Market Data account selection before starting the scanner."
        }))),
        Err(error) => {
            tracing::error!(error=%error, owner_uid=%owner_uid, "market data account selection lookup failed");
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"market data account selection is unavailable"})));
        }
    };
    let selected_pairs = market_data_selection.get_array("accounts").cloned().unwrap_or_default();
    if selected_pairs.is_empty() || selected_pairs.len() > 50 {
        return (StatusCode::CONFLICT, Json(serde_json::json!({"error":"Market Data requires between 1 and 50 explicitly selected broker accounts."})));
    }
    let mut selected_market_data_brokers: Vec<String> = Vec::new();
    let mut selected_market_data_account_ids: Vec<String> = Vec::new();
    for pair in selected_pairs {
        let Some(pair) = pair.as_document() else {
            return (StatusCode::CONFLICT, Json(serde_json::json!({"error":"Saved market-data account selection is malformed; save it again."})));
        };
        let broker_id = pair.get_str("broker_id").unwrap_or_default().trim().to_ascii_lowercase();
        let account_id = pair.get_str("account_id").unwrap_or_default().trim().to_owned();
        if broker_id.is_empty() || account_id.is_empty() {
            return (StatusCode::CONFLICT, Json(serde_json::json!({"error":"Saved market-data account selection contains an invalid account key."})));
        }
        let selected_for_market_data = match crate::broker_account_management::account_is_selected_for_purpose(
            &s.database, &owner_uid, "market_data", &broker_id, &account_id,
        ).await {
            Ok(value) => value,
            Err(error) => {
                tracing::error!(error=%error,owner_uid=%owner_uid,broker_id=%broker_id,
                    "market-data purpose selection revalidation failed");
                return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"market-data purpose selection is unavailable"})));
            }
        };
        if !selected_for_market_data {
            return (StatusCode::FORBIDDEN, Json(serde_json::json!({"error":"A selected account is no longer authorized for market data."})));
        }
        let eligible = match s.broker_accounts.find_one(doc!{
            "owner_uid":&owner_uid,
            "broker_id":&broker_id,
            "account_id":&account_id,
            "$or":[
                {"market_data_verified":true,"status":{"$in":["active","pending_verification"]}},
                {"status":"active","account_verified":true,"provider_account_healthy":true}
            ]
        }, None).await {
            Ok(Some(_)) => true,
            Ok(None) => false,
            Err(error) => {
                tracing::error!(error=%error, owner_uid=%owner_uid, broker_id=%broker_id, account_id, "market-data account eligibility revalidation failed");
                return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"market-data account eligibility could not be revalidated"})));
            }
        };
        if !eligible {
            return (StatusCode::CONFLICT, Json(serde_json::json!({
                "error":"A selected account is no longer authorized for market data. Refresh market-data verification and selection.",
                "broker_id":broker_id,
                "account_id":account_id
            })));
        }
        if !selected_market_data_brokers.iter().any(|value| value == &broker_id) {
            selected_market_data_brokers.push(broker_id.clone());
        }
        selected_market_data_account_ids.push(format!("{broker_id}:{account_id}"));
    }
    // Optional Live-account selection enables owner-specific cost/risk validation
    // and Archive promotion, but does not activate Live execution. The independent
    // Live session flag remains inactive until the user explicitly starts Live.
    let mut selected_live_brokers: Vec<String> = Vec::new();
    let mut selected_live_account_ids: Vec<String> = Vec::new();
    let live_selection = match purpose_selections.find_one(
        doc!{"owner_uid":&owner_uid,"purpose":"live_trading","configured":true},None
    ).await {
        Ok(value)=>value,
        Err(error)=>{
            tracing::error!(error=%error,owner_uid=%owner_uid,"optional Live account selection lookup failed");
            return (StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"Live account selection could not be loaded"})));
        }
    };
    if let Some(live_selection)=live_selection {
        let pairs=live_selection.get_array("accounts").cloned().unwrap_or_default();
        if pairs.len()>50 {
            return (StatusCode::CONFLICT,Json(serde_json::json!({"error":"Live account selection exceeds the 50-account limit."})));
        }
        for pair in pairs {
            let Some(pair)=pair.as_document() else {
                return (StatusCode::CONFLICT,Json(serde_json::json!({"error":"Saved Live account selection is malformed."})));
            };
            let broker_id=pair.get_str("broker_id").unwrap_or_default().trim().to_ascii_lowercase();
            let account_id=pair.get_str("account_id").unwrap_or_default().trim().to_owned();
            if broker_id.is_empty()||account_id.is_empty() {
                return (StatusCode::CONFLICT,Json(serde_json::json!({"error":"Saved Live account selection contains an invalid account key."})));
            }
            let selected=match crate::broker_account_management::account_is_selected_for_purpose(
                &s.database,&owner_uid,"live_trading",&broker_id,&account_id,
            ).await {
                Ok(value)=>value,
                Err(error)=>{
                    tracing::error!(error=%error,owner_uid=%owner_uid,broker_id=%broker_id,
                        "optional Live purpose selection revalidation failed");
                    return (StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"Live purpose selection could not be revalidated"})));
                }
            };
            if !selected { continue; }
            let eligible=match s.broker_accounts.find_one(doc!{
                "owner_uid":&owner_uid,"broker_id":&broker_id,"account_id":&account_id,
                "account_type":"live","status":"active","account_verified":true,
                "provider_account_healthy":true,"trading_enabled":true
            },None).await {
                Ok(Some(_))=>true,
                Ok(None)=>false,
                Err(error)=>{
                    tracing::error!(error=%error,owner_uid=%owner_uid,broker_id=%broker_id,
                        "optional Live account eligibility lookup failed");
                    return (StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"Live account eligibility could not be checked"})));
                }
            };
            if !eligible {
                tracing::warn!(owner_uid=%owner_uid,broker_id=%broker_id,account_id,
                    "excluding stale or non-trading Live account from scanner validation scope");
                continue;
            }
            if !selected_live_brokers.contains(&broker_id){selected_live_brokers.push(broker_id.clone());}
            selected_live_account_ids.push(format!("{broker_id}:{account_id}"));
        }
    }

    let controls: Collection<Document> = s.database.collection("scanner_controls");
    let now_ms = chrono::Utc::now().timestamp_millis();
    let scanner_set_fields = doc!{
        "desired_state":"running",
        "status":"requested",
        "scanner_worker":"requested",
        "updated_at_ms":now_ms,
        "last_error":mongodb::bson::Bson::Null,
        "active_opportunities":0,
        "instruments_observed":0,
        "directional_signals_observed":0,
        "live_scanner_enabled":true,
        "live_trading_enabled":false,
        "live_session_state":"inactive",
        "live_session_status":"inactive",
        "selected_broker_ids":selected_live_brokers,
        "selected_account_ids":selected_live_account_ids,
        "selected_market_data_broker_ids":selected_market_data_brokers,
        "selected_market_data_account_ids":selected_market_data_account_ids,
        "selected_instruments":&selected_instruments,
        "phase_durations_minutes":&phase_durations,
        "phase_count":phase_durations.len() as i64,
        "total_duration_minutes":phase_durations.iter().filter_map(|value| value.as_i64()).sum::<i64>(),
        "scanner_instrument_scope":scope,
        "execution_enabled":false,
        "execution_mode":"disabled",
        "scanner_version":"multi-asset-v1"
    };
    let update = doc!{"$set": scanner_set_fields, "$setOnInsert":{
        "created_at_ms":now_ms,
        "lease_owner":mongodb::bson::Bson::Null,
        "lease_expires_at_ms":0_i64,
        "lease_generation":0_i64,
        "heartbeat_at_ms":0_i64
    },"$inc":{"generation":1_i64}};
    let start_result = controls.update_one(
        scanner_start_request_filter(&owner_uid),
        update,
        Some(UpdateOptions::builder().upsert(true).build()),
    ).await;
    if let Err(error) = start_result {
        // Concurrent or repeated Start while already running can hit the unique
        // owner index during the conditional upsert. Confirm durable running
        // state before treating that race as idempotent.
        match controls.find_one(doc!{"owner_uid":&owner_uid,"desired_state":"running"}, None).await {
            Ok(Some(existing)) => {
                return (StatusCode::ACCEPTED, Json(serde_json::json!({
                    "desired_state":"running",
                    "status":"already_running",
                    "execution_enabled":existing.get_bool("execution_enabled").unwrap_or(false),
                    "execution_mode":existing.get_str("execution_mode").unwrap_or("disabled"),
                    "message":"Scanner discovery is already requested or running; Live authorization remains separate."
                })));
            }
            Ok(None) => {
                tracing::error!(error=%error, "scanner start request persistence failed");
                return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"scanner start request could not be saved"})));
            }
            Err(read_error) => {
                tracing::error!(error=%error, read_error=%read_error, "scanner start idempotency check failed");
                return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"scanner start state could not be verified"})));
            }
        }
    }
    (StatusCode::ACCEPTED, Json(serde_json::json!({
        "desired_state":"running",
        "status":"requested",
        "active_opportunities":0,
        "instruments_observed":0,
        "directional_signals_observed":0,
        "scanner_worker":"requested",
        "execution_enabled":false,
        "execution_mode":"disabled",
        "message":"Scanner discovery requested. This does not activate Live trading or authorize broker orders; a separate Live session is required."
    })))
}

pub(crate) async fn stop_scanner(
    State(s): State<AppState>,
    headers: HeaderMap,
) -> impl IntoResponse {
    let owner_uid = match authenticated_owner_uid(&s, &headers).await {
        Ok(uid) => uid,
        Err(status) => return (status, Json(serde_json::json!({"error":"valid sign-in is required"}))),
    };
    let controls: Collection<Document> = s.database.collection("scanner_controls");
    let now_ms = chrono::Utc::now().timestamp_millis();
    match controls.update_one(doc!{"owner_uid":&owner_uid},
        doc!{"$set":{
            "desired_state":"stopped",
            "status":"stop_requested",
            "scanner_worker":"stop_requested",
            "updated_at_ms":now_ms,
            "active_opportunities":0,
            "instruments_observed":0,
            "directional_signals_observed":0,
            "execution_enabled":false,
            "execution_mode":"disabled",
            "live_session_state":"stopped",
            "live_session_status":"stopped"
        }}, None).await {
        Ok(result) => {
            let sessions = s.database.collection::<Document>("live_account_execution_sessions");
            if let Err(error) = sessions.update_many(
                doc! { "owner_uid": &owner_uid },
                doc! { "$set": {
                    "session_state": "stopped",
                    "updated_at_ms": now_ms,
                    "last_command": "scanner_stop",
                }},
                None,
            ).await {
                tracing::error!(error=%error, owner_uid=%owner_uid,
                    "per-account live sessions could not be marked stopped");
                return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                    "error":"scanner stopped but per-account session status could not be persisted"
                })));
            }
            if result.matched_count == 0 {
                (StatusCode::OK, Json(serde_json::json!({
                    "desired_state":"stopped","status":"stopped","active_opportunities":0,
                    "instruments_observed":0,"directional_signals_observed":0,
                    "execution_enabled":false,"execution_mode":"disabled",
                    "live_session_state":"stopped","live_session_status":"stopped",
                    "message":"Scanner was already stopped."
                })))
            } else {
                (StatusCode::ACCEPTED, Json(serde_json::json!({
                    "desired_state":"stopped",
                    "status":"stop_requested",
                    "scanner_worker":"stop_requested",
                    "active_opportunities":0,
                    "instruments_observed":0,
                    "directional_signals_observed":0,
                    "execution_enabled":false,
                    "execution_mode":"disabled",
                    "live_session_state":"stopped",
                    "message":"Stop requested. Existing positions are not force-closed; no new entries are authorized."
                })))
            }
        }
        Err(error) => {
            tracing::error!(error=%error, "scanner stop request persistence failed");
            (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"scanner stop request could not be saved"})))
        }
    }
}


#[cfg(test)]
mod binance_derivatives_stream_tests {
    use super::*;

    #[test]
    fn futures_subscription_chunks_are_unique_normalized_and_bounded() {
        let symbols = vec![
            "btcusdt".to_owned(), " ETHUSDT ".to_owned(), "BTCUSDT".to_owned(),
            "".to_owned(), "solusdt".to_owned(),
        ];
        let chunks = binance_subscription_chunks(symbols, 2);
        assert_eq!(chunks, vec![
            vec!["BTCUSDT".to_owned(), "ETHUSDT".to_owned()],
            vec!["SOLUSDT".to_owned()],
        ]);
        assert!(binance_subscription_chunks(vec!["BTCUSDT".into()], 0).is_empty());
    }

    #[test]
    fn coinm_trade_event_keeps_venue_and_contract_identity() {
        let payload = serde_json::json!({
            "stream": "btcusd_perp@trade",
            "data": {
                "e": "trade", "E": 1_800_000_000_123_i64, "T": 1_800_000_000_122_i64,
                "s": "BTCUSD_PERP", "t": 77, "p": "65000.5", "q": "2", "m": false
            }
        });
        let event = parse_binance_derivatives_message(&payload, "binance_coinm").unwrap();
        assert_eq!(event.venue, "binance_coinm");
        assert_eq!(event.symbol, "BTCUSD_PERP");
        assert_eq!(event.event_type, "trade");
        assert_eq!(event.side.as_deref(), Some("buy"));
        assert_eq!(event.event_id, "trade:BTCUSD_PERP:77");
        assert_eq!(event.price, Some(65000.5));
        assert_eq!(event.size, Some(2.0));
    }

    #[test]
    fn options_depth_event_preserves_real_bid_ask_and_sequence() {
        let payload = serde_json::json!({
            "stream": "btc-270101-100000-c@depth20@100ms",
            "data": {
                "e": "depthUpdate", "E": 1_800_000_000_123_i64, "T": 1_800_000_000_122_i64,
                "s": "BTC-270101-100000-C", "u": 987,
                "b": [["125.5", "4"], ["125.0", "6"]],
                "a": [["126.0", "3"], ["126.5", "5"]]
            }
        });
        let event = parse_binance_derivatives_message(&payload, "binance_options").unwrap();
        assert_eq!(event.venue, "binance_options");
        assert_eq!(event.symbol, "BTC-270101-100000-C");
        assert_eq!(event.event_type, "book");
        assert_eq!(event.event_id, "depth20:BTC-270101-100000-C:987");
        assert_eq!(event.bid, Some(125.5));
        assert_eq!(event.ask, Some(126.0));
        assert_eq!(event.bid_size, Some(10.0));
        assert_eq!(event.ask_size, Some(8.0));
    }

    #[test]
    fn derivative_event_without_provider_timestamp_is_rejected() {
        let payload = serde_json::json!({
            "data": { "e": "trade", "s": "BTCUSD_PERP", "p": "65000", "q": "1", "t": 5 }
        });
        assert!(parse_binance_derivatives_message(&payload, "binance_coinm").is_none());
    }
}


#[derive(Debug, Clone, Deserialize, Serialize)]
pub(crate) struct TradingPreferencesInput {
    #[serde(default)]
    pub selected_broker_ids: Vec<String>,
    #[serde(default)]
    pub selected_instruments: Vec<String>,
    #[serde(default)]
    pub phase_durations_minutes: Vec<i64>,
    #[serde(default)]
    pub scanner_enabled: bool,
    #[serde(default)]
    pub scanner_instrument_scope: String,
    #[serde(default)]
    pub selected_account_ids: Option<Vec<String>>,
}

fn validate_trading_preferences(input: &TradingPreferencesInput) -> Result<(), &'static str> {
    if input.selected_broker_ids.is_empty() {
        return Err("Select at least one broker.");
    }
    if input.selected_broker_ids.iter().any(|id| {
        id.trim().is_empty() || id.len() > 64 ||
        !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    }) {
        return Err("Broker identifiers must be valid provider IDs.");
    }
    if input.selected_instruments.is_empty() || input.selected_instruments.len() > 250 {
        return Err("Select between 1 and 250 instruments.");
    }
    if input.selected_instruments.iter().any(|symbol| {
        symbol.trim().is_empty() || symbol.len() > 64 ||
        !symbol.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '/' ))
    }) {
        return Err("Instrument symbols must be valid and no longer than 64 characters.");
    }
    if input.phase_durations_minutes.is_empty() || input.phase_durations_minutes.len() > 24 ||
       input.phase_durations_minutes.iter().any(|minutes| !(1..=720).contains(minutes)) {
        return Err("Configure 1 to 24 phases, each between 1 and 720 minutes.");
    }
    if !matches!(input.scanner_instrument_scope.as_str(), "selected_only" | "discover_more") {
        return Err("scanner_instrument_scope must be selected_only or discover_more.");
    }
    if input.selected_account_ids.is_none() {
        return Err("Select at least one verified live broker account for scanner execution.");
    }
    if input.selected_account_ids.as_ref().is_some_and(|ids| {
        let mut unique = HashSet::new();
        ids.is_empty() || ids.len() > 50 || ids.iter().any(|id| {
            let Some((broker_id, account_id)) = id.split_once(':') else { return true; };
            broker_id.is_empty() || broker_id.len() > 64
                || !broker_id.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
                || account_id.trim().is_empty() || account_id.len() > 256
                || account_id.chars().any(char::is_control)
                || !unique.insert(id)
        })
    }) {
        return Err("Select between 1 and 50 unique broker:account subaccounts.");
    }
    Ok(())
}

pub(crate) async fn get_trading_preferences(
    State(s): State<AppState>,
    headers: HeaderMap,
) -> impl IntoResponse {
    let owner_uid = match authenticated_owner_uid(&s, &headers).await {
        Ok(uid) => uid,
        Err(status) => return (status, Json(serde_json::json!({"error":"valid sign-in is required"}))),
    };
    let preferences: Collection<Document> = s.database.collection("trading_preferences");
    match preferences.find_one(doc!{"owner_uid":&owner_uid}, None).await {
        Ok(Some(mut document)) => {
            document.remove("_id");
            document.remove("owner_uid");
            (StatusCode::OK, Json(serde_json::to_value(document).unwrap_or_default()))
        }
        Ok(None) => (StatusCode::OK, Json(serde_json::json!({
            "selected_broker_ids":[],
            "selected_instruments":[],
            "phase_durations_minutes":[10,20,30],
            "scanner_enabled":false,
            "scanner_instrument_scope":"selected_only",
            "configured":false
        }))),
        Err(error) => {
            tracing::error!(error=%error, owner_uid=%owner_uid, "trading preferences read failed");
            (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"trading preferences are unavailable"})))
        }
    }
}

pub(crate) async fn put_trading_preferences(
    State(s): State<AppState>,
    headers: HeaderMap,
    Json(input): Json<TradingPreferencesInput>,
) -> impl IntoResponse {
    let owner_uid = match authenticated_owner_uid(&s, &headers).await {
        Ok(uid) => uid,
        Err(status) => return (status, Json(serde_json::json!({"error":"valid sign-in is required"}))),
    };
    if let Err(message) = validate_trading_preferences(&input) {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":message})));
    }
    let mut authorized_brokers = Vec::new();
    let mut authorized_accounts: Vec<(String, String)> = Vec::new();
    let mut broker_cursor = match s.broker_accounts.find(
        doc!{
            "owner_uid":&owner_uid,
            "status":"active",
            "account_type":"live",
            "account_verified":true,
            "provider_account_healthy":true,
            "trading_enabled":true
        },
        Some(FindOptions::builder().limit(250).build())
    ).await {
        Ok(cursor) => cursor,
        Err(error) => {
            tracing::error!(error=%error, owner_uid=%owner_uid, "authorized broker selection lookup failed");
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"authorized broker accounts could not be verified"})));
        }
    };
    loop {
        match broker_cursor.try_next().await {
            Ok(Some(document)) => {
                // Account discovery alone is not enough for scanner selection.
                // Require the explicit provider snapshot verification step first.
                if !document.get_bool("account_verified").unwrap_or(false) {
                    continue;
                }
                if let Ok(id) = document.get_str("broker_id") {
                    authorized_brokers.push(id.to_ascii_lowercase());
                }
                if let (Ok(broker_id), Ok(account_id)) = (document.get_str("broker_id"), document.get_str("account_id")) {
                    authorized_accounts.push((broker_id.to_ascii_lowercase(), account_id.to_owned()));
                }
            }
            Ok(None) => break,
            Err(error) => {
                tracing::error!(error=%error, owner_uid=%owner_uid, "authorized broker cursor failed");
                return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"authorized broker accounts could not be verified"})));
            }
        }
    }
    if input.selected_broker_ids.iter().any(|id| !authorized_brokers.iter().any(|authorized| authorized == &id.trim().to_ascii_lowercase())) {
        return (StatusCode::FORBIDDEN, Json(serde_json::json!({"error":"Every selected broker must have an active, trading-enabled account linked to this user."})));
    }
    if input.selected_account_ids.as_ref().is_some_and(|ids| {
        ids.iter().any(|id| {
            let Some((selected_broker, selected_account)) = id.split_once(':') else { return true; };
            authorized_accounts.iter().filter(|(broker_id, authorized_id)| {
                broker_id.eq_ignore_ascii_case(selected_broker)
                    && authorized_id == selected_account
                    && input.selected_broker_ids.iter()
                        .any(|selected| selected.trim().eq_ignore_ascii_case(broker_id))
            }).count() != 1
        })
    }) {
        return (StatusCode::FORBIDDEN, Json(serde_json::json!({"error":"Every selected broker:account pair must resolve to exactly one active, trading-enabled account linked to this user."})));
    }
    let now_ms = chrono::Utc::now().timestamp_millis();
    let preferences: Collection<Document> = s.database.collection("trading_preferences");
    let selected_broker_ids: Vec<String> = input.selected_broker_ids.iter()
        .map(|value| value.trim().to_ascii_lowercase()).collect();
    let selected_instruments: Vec<String> = input.selected_instruments.iter()
        .map(|value| value.trim().to_ascii_uppercase()).collect();
    let mut preference_fields = doc! {
        "selected_broker_ids":&selected_broker_ids,
        "selected_instruments":&selected_instruments,
        "phase_durations_minutes":input.phase_durations_minutes.clone(),
        "phase_count":input.phase_durations_minutes.len() as i64,
        "total_duration_minutes":input.phase_durations_minutes.iter().sum::<i64>(),
        "scanner_enabled":input.scanner_enabled,
        "scanner_instrument_scope":&input.scanner_instrument_scope,
        "updated_at_ms":now_ms
    };
    if let Some(account_ids) = input.selected_account_ids.as_ref() {
        preference_fields.insert("selected_account_ids", account_ids.clone());
    }
    let mut update = doc! {
        "$set": preference_fields,
        "$setOnInsert":{"owner_uid":&owner_uid,"created_at_ms":now_ms}
    };
    if input.selected_account_ids.is_none() {
        update.insert("$unset", doc! { "selected_account_ids": "" });
    }
    match preferences.update_one(doc!{"owner_uid":&owner_uid}, update,
        Some(UpdateOptions::builder().upsert(true).build())).await {
        Ok(_) => (StatusCode::OK, Json(serde_json::json!({
            "selected_broker_ids":selected_broker_ids,
            "selected_instruments":selected_instruments,
            "phase_durations_minutes":input.phase_durations_minutes,
            "phase_count":input.phase_durations_minutes.len(),
            "total_duration_minutes":input.phase_durations_minutes.iter().sum::<i64>(),
            "scanner_enabled":input.scanner_enabled,
            "scanner_instrument_scope":input.scanner_instrument_scope,
            "selected_account_ids":input.selected_account_ids.clone().unwrap_or_default(),
            "configured":true,
            "updated_at_ms":now_ms
        }))),
        Err(error) => {
            tracing::error!(error=%error, owner_uid=%owner_uid, "trading preferences persistence failed");
            (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"trading preferences could not be saved"})))
        }
    }
}

#[cfg(test)]
mod trading_preferences_validation_tests {
    use super::{validate_trading_preferences, TradingPreferencesInput};

    fn valid() -> TradingPreferencesInput {
        TradingPreferencesInput {
            selected_broker_ids: vec!["oanda".into()],
            selected_instruments: vec!["EURUSD".into(), "GBPUSD".into()],
            phase_durations_minutes: vec![10, 20, 30],
            scanner_enabled: true,
            scanner_instrument_scope: "selected_only".into(),
            selected_account_ids: Some(vec!["oanda:account-123".into()]),
        }
    }

    #[test]
    fn accepts_multiple_phases_and_instruments() {
        assert!(validate_trading_preferences(&valid()).is_ok());
    }

    #[test]
    fn rejects_missing_explicit_live_account_selection() {
        let mut input = valid();
        input.selected_account_ids = None;
        assert!(validate_trading_preferences(&input).is_err());
    }

    #[test]
    fn rejects_empty_broker_instrument_and_phase_selections() {
        let mut input = valid();
        input.selected_broker_ids.clear();
        assert!(validate_trading_preferences(&input).is_err());
        let mut input = valid();
        input.selected_instruments.clear();
        assert!(validate_trading_preferences(&input).is_err());
        let mut input = valid();
        input.phase_durations_minutes.clear();
        assert!(validate_trading_preferences(&input).is_err());
    }

    #[test]
    fn accepts_exact_broker_account_keys() {
        let mut input = valid();
        input.selected_account_ids = Some(vec!["oanda:account-123".into()]);
        assert!(validate_trading_preferences(&input).is_ok());
    }

    #[test]
    fn accepts_provider_account_ids_up_to_the_discovery_contract_limit() {
        let mut input = valid();
        input.selected_account_ids = Some(vec![format!("oanda:{}", "a".repeat(200))]);
        assert!(validate_trading_preferences(&input).is_ok());
        input.selected_account_ids = Some(vec![format!("oanda:{}", "a".repeat(257))]);
        assert!(validate_trading_preferences(&input).is_err());
    }

    #[test]
    fn rejects_ambiguous_plain_account_ids_and_duplicate_keys() {
        let mut input = valid();
        input.selected_account_ids = Some(vec!["12345".into()]);
        assert!(validate_trading_preferences(&input).is_err());
        let mut input = valid();
        input.selected_account_ids = Some(vec!["oanda:12345".into(), "oanda:12345".into()]);
        assert!(validate_trading_preferences(&input).is_err());
    }

    #[test]
    fn rejects_invalid_durations_and_scanner_scope() {
        let mut input = valid();
        input.phase_durations_minutes = vec![0, 721];
        assert!(validate_trading_preferences(&input).is_err());
        let mut input = valid();
        input.scanner_instrument_scope = "everything".into();
        assert!(validate_trading_preferences(&input).is_err());
    }
}


#[cfg(test)]
mod confirmed_live_timing_association_tests {
    use super::*;
    use crate::broker_contract::{BrokerPositionSnapshot, OrderSide};

    fn position() -> BrokerPositionSnapshot {
        BrokerPositionSnapshot {
            broker_id: "broker-a".into(), account_id: "account-a".into(),
            position_id: "provider-position-1".into(), instrument_id: "EURUSD".into(),
            side: OrderSide::Buy, quantity: "0.4".parse().unwrap(),
            entry_price: "1.08".parse().unwrap(), mark_price: "1.09".parse().unwrap(),
            unrealized_pnl: Decimal::ZERO, stop_loss: Some("1.07".parse().unwrap()),
            take_profit: None, observed_at_ms: 10_000,
        }
    }

    fn report(position_id: Option<&str>, execution_id: &str) -> broker_contract::BrokerExecutionReport {
        broker_contract::BrokerExecutionReport {
            broker_id: "exness".into(), account_id: "account-a".into(),
            broker_order_id: "order-a".into(), execution_id: execution_id.into(),
            cumulative_quantity: "0.4".parse().unwrap(),
            last_fill_quantity: "0.2".parse().unwrap(),
            last_fill_price: "1.08".parse().unwrap(),
            fee_amount: None, fee_currency: None, realized_pnl: None,
            provider_position_id: position_id.map(str::to_owned),
            event_time_ms: 10_000,
        }
    }

    #[test]
    fn every_fill_must_name_the_same_native_provider_position() {
        assert_eq!(
            exact_provider_position_id_for_reports(&[report(Some("p-1"), "f-1"), report(Some("p-1"), "f-2")]),
            Some("p-1"),
        );
        assert_eq!(
            exact_provider_position_id_for_reports(&[report(Some("p-1"), "f-1"), report(Some("p-2"), "f-2")]),
            None,
        );
        assert_eq!(exact_provider_position_id_for_reports(&[report(None, "f-1")]), None);
        assert_eq!(exact_provider_position_id_for_reports(&[]), None);
        assert_eq!(exact_provider_position_id_for_reports(&[report(Some(" "), "f-1")]), None);
    }

    #[test]
    fn absent_position_completion_waits_for_close_settlement() {
        let settled = doc! {
            "status":"settled", "reconciliation_status":"settled",
            "accounting_status":"settled",
            "execution_reconciliation":{
                "accounting_status":"settled","position_converged":true,
                "fill_count":1_i64,"settlement":{"settlement_id":"test-settlement"}
            }
        };
        let rejected = doc! { "status":"rejected", "reconciliation_status":"provider_rejected" };
        let unresolved = doc! { "status":"incomplete", "accounting_status":"pending" };
        assert!(live_timing_absent_position_can_complete(None));
        assert!(live_timing_absent_position_can_complete(Some(&settled)));
        assert!(live_timing_absent_position_can_complete(Some(&rejected)));
        assert!(!live_timing_absent_position_can_complete(Some(&unresolved)));
    }

    #[test]
    fn residual_close_requires_settled_prior_operation_and_fresh_open_position() {
        let settled = doc! {
            "status":"settled", "reconciliation_status":"settled",
            "accounting_status":"settled",
            "execution_reconciliation":{
                "accounting_status":"settled","position_converged":true,
                "fill_count":1_i64,"settlement":{"settlement_id":"test-settlement"}
            }
        };
        let unresolved = doc! {
            "status":"incomplete", "reconciliation_status":"accounting_pending",
            "accounting_status":"pending",
            "execution_reconciliation":{"accounting_status":"pending"}
        };
        assert!(live_timing_residual_retry_is_safe(Some(&settled), true));
        assert!(!live_timing_residual_retry_is_safe(Some(&settled), false));
        assert!(!live_timing_residual_retry_is_safe(Some(&unresolved), true));
        assert!(!live_timing_residual_retry_is_safe(None, true));
    }

    #[test]
    fn close_instruction_requires_execution_and_settlement_confirmation() {
        let pending = doc! {
            "status":"incomplete", "reconciliation_status":"accounting_pending",
            "accounting_status":"pending",
            "execution_reconciliation":{"accounting_status":"pending"}
        };
        let provider_absent_only = doc! {
            "status":"incomplete", "reconciliation_status":"confirmed_closed",
            "accounting_status":"pending",
            "execution_reconciliation":{"accounting_status":"pending"}
        };
        let settled = doc! {
            "status":"settled", "reconciliation_status":"settled",
            "accounting_status":"settled",
            "execution_reconciliation":{
                "accounting_status":"settled","position_converged":true,
                "fill_count":1_i64,"settlement":{"settlement_id":"test-settlement"}
            }
        };
        assert!(!live_timing_close_operation_is_settled(None));
        assert!(!live_timing_close_operation_is_settled(Some(&pending)));
        assert!(!live_timing_close_operation_is_settled(Some(&provider_absent_only)));
        assert!(live_timing_close_operation_is_settled(Some(&settled)));
        let missing_fill_evidence = doc! {
            "status":"settled","reconciliation_status":"settled","accounting_status":"settled",
            "execution_reconciliation":{
                "accounting_status":"settled","position_converged":true,
                "fill_count":0_i64,"settlement":{"settlement_id":"test"}
            }
        };
        let missing_settlement_ledger = doc! {
            "status":"settled","reconciliation_status":"settled","accounting_status":"settled",
            "execution_reconciliation":{
                "accounting_status":"settled","position_converged":true,"fill_count":1_i64
            }
        };
        let unverified_position = doc! {
            "status":"settled","reconciliation_status":"settled","accounting_status":"settled",
            "execution_reconciliation":{
                "accounting_status":"settled","position_converged":false,
                "fill_count":1_i64,"settlement":{"settlement_id":"test"}
            }
        };
        assert!(!live_timing_close_operation_is_settled(Some(&missing_fill_evidence)));
        assert!(!live_timing_close_operation_is_settled(Some(&missing_settlement_ledger)));
        assert!(!live_timing_close_operation_is_settled(Some(&unverified_position)));
    }

    #[test]
    fn missing_position_before_timing_dispatch_is_classified_as_external_close() {
        assert_eq!(
            live_timing_close_http_outcome(StatusCode::NOT_FOUND),
            ("completed", Some("closed_external")),
        );
        assert_eq!(
            live_timing_close_http_outcome(StatusCode::OK),
            ("accepted_unconfirmed", None),
        );
        assert_eq!(
            live_timing_close_http_outcome(StatusCode::CONFLICT),
            ("reconciliation_required", None),
        );
        assert_eq!(
            live_timing_close_http_outcome(StatusCode::BAD_REQUEST),
            ("reconciliation_required", None),
        );
        assert_eq!(
            live_timing_close_http_outcome(StatusCode::FORBIDDEN),
            ("reconciliation_required", None),
        );
    }

    #[test]
    fn prior_close_blocks_new_dispatch_until_settled_or_proven_not_sent() {
        let pending = doc! { "status":"accepted" };
        let unknown = doc! { "status":"unknown" };
        let incomplete = doc! { "status":"incomplete", "accounting_status":"pending" };
        let rejected = doc! { "status":"rejected" };
        let pre_dispatch = doc! { "status":"accounting_snapshot_unavailable" };
        let settled = doc! {
            "status":"settled", "reconciliation_status":"settled",
            "accounting_status":"settled",
            "execution_reconciliation":{
                "accounting_status":"settled","position_converged":true,
                "fill_count":1_i64,"settlement":{"settlement_id":"test-settlement"}
            }
        };
        assert!(!live_timing_prior_close_blocks_new_dispatch(None));
        assert!(live_timing_prior_close_blocks_new_dispatch(Some(&pending)));
        assert!(live_timing_prior_close_blocks_new_dispatch(Some(&unknown)));
        assert!(live_timing_prior_close_blocks_new_dispatch(Some(&incomplete)));
        assert!(!live_timing_prior_close_blocks_new_dispatch(Some(&rejected)));
        assert!(!live_timing_prior_close_blocks_new_dispatch(Some(&pre_dispatch)));
        assert!(!live_timing_prior_close_blocks_new_dispatch(Some(&settled)));
    }

    #[test]
    fn timing_close_retry_requires_definitive_no_dispatch_or_rejection() {
        assert!(live_timing_close_operation_allows_fresh_retry(Some(
            &doc! { "status": "accounting_snapshot_unavailable" }
        )));
        assert!(live_timing_close_operation_allows_fresh_retry(Some(
            &doc! { "status": "rejected" }
        )));
        for status in ["dispatching", "accepted", "unknown", "settled", "unsupported"] {
            assert!(!live_timing_close_operation_allows_fresh_retry(Some(
                &doc! { "status": status }
            )));
        }
        assert!(live_timing_close_operation_allows_fresh_retry(None));
    }

    #[test]
    fn timing_dispatch_claim_is_leased_and_preserves_idempotency_on_recovery() {
        let now = 10_000_i64;
        let claim_filter = doc! {
            "_id": "instruction-1",
            "status": "dispatching",
            "$or": [
                { "dispatch_lease_expires_at_ms": { "$lte": now } },
                { "dispatch_lease_expires_at_ms": { "$exists": false } },
            ],
        };
        assert!(claim_filter.get_document("$or").is_ok());
        let active_lease = doc! { "dispatch_lease_expires_at_ms": now + 30_000 };
        assert!(active_lease.get_i64("dispatch_lease_expires_at_ms").unwrap() > now);
        let expired_lease = doc! { "dispatch_lease_expires_at_ms": now - 1 };
        assert!(expired_lease.get_i64("dispatch_lease_expires_at_ms").unwrap() <= now);
        assert_eq!(
            live_timing_exit_idempotency_key("owner", "broker", "account", "position", "edge", 0),
            live_timing_exit_idempotency_key("owner", "broker", "account", "position", "edge", 0),
        );
    }

    #[test]
    fn timing_exit_instruction_cannot_cross_same_instrument_account_associations() {
        let association = doc! {
            "owner_uid":"owner-1","broker_id":"exness","account_id":"account-a",
            "provider_position_id":"position-1","instrument_id":"EURUSD",
            "opening_edge_id":"edge-a","opening_pattern_key":"pattern-a",
            "opening_model_version":"qoin-adaptive-temporal-v1","account_mechanics_decision_id":"decision-a",
            "account_risk_plan_id":"decision-a","schema_fingerprint":"schema-a",
            "edge_generation":4_i64,"session_generation":7_i64,
            "worker_fencing_generation":11_i64,"association_fencing_generation":3_i64
        };
        let instruction = doc! {
            "owner_uid":"owner-1","broker_id":"exness","account_id":"account-a",
            "provider_position_id":"position-1","instrument_id":"EURUSD",
            "opening_edge_id":"edge-a","opening_pattern_key":"pattern-a",
            "opening_model_version":"qoin-adaptive-temporal-v1","account_mechanics_decision_id":"decision-a",
            "account_risk_plan_id":"decision-a","schema_fingerprint":"schema-a",
            "edge_generation":4_i64,"session_generation":7_i64,
            "worker_fencing_generation":11_i64,"association_fencing_generation":3_i64
        };
        assert!(live_timing_exit_instruction_matches_association(&instruction, &association, 3));
        let mut other_account = association.clone();
        other_account.insert("account_id", "account-b");
        assert!(!live_timing_exit_instruction_matches_association(&instruction, &other_account, 3));
        let mut other_decision = association.clone();
        other_decision.insert("account_mechanics_decision_id", "decision-b");
        assert!(!live_timing_exit_instruction_matches_association(&instruction, &other_decision, 3));
        let mut stale_generation = association.clone();
        stale_generation.insert("association_fencing_generation", 4_i64);
        assert!(!live_timing_exit_instruction_matches_association(&instruction, &stale_generation, 3));
    }

    #[test]
    fn timing_exit_idempotency_is_stable_and_scoped_to_edge_and_retry() {
        let first = live_timing_exit_idempotency_key("owner", "broker", "account", "position", "edge", 0);
        assert_eq!(first, live_timing_exit_idempotency_key("owner", "broker", "account", "position", "edge", 0));
        assert_ne!(first, live_timing_exit_idempotency_key("owner", "broker", "account", "position", "other-edge", 0));
        assert_ne!(first, live_timing_exit_idempotency_key("owner", "broker", "account", "position", "edge", 1));
    }

    #[test]
    fn timing_association_requires_fresh_exact_provider_position_identity() {
        let value = position();
        assert!(fresh_position_matches_confirmed_opening_fill(
            &value, "broker-a", "account-a", "EURUSD", OrderSide::Buy, 9_500, 11_000,
        ));
        assert!(!fresh_position_matches_confirmed_opening_fill(
            &value, "broker-b", "account-a", "EURUSD", OrderSide::Buy, 9_500, 11_000,
        ));
        assert!(!fresh_position_matches_confirmed_opening_fill(
            &value, "broker-a", "account-b", "EURUSD", OrderSide::Buy, 9_500, 11_000,
        ));
        assert!(!fresh_position_matches_confirmed_opening_fill(
            &value, "broker-a", "account-a", "GBPUSD", OrderSide::Buy, 9_500, 11_000,
        ));
        assert!(!fresh_position_matches_confirmed_opening_fill(
            &value, "broker-a", "account-a", "EURUSD", OrderSide::Sell, 9_500, 11_000,
        ));
        assert!(!fresh_position_matches_confirmed_opening_fill(
            &value, "broker-a", "account-a", "EURUSD", OrderSide::Buy, 9_500, 20_001,
        ));
        let mut no_stop = value.clone();
        no_stop.stop_loss = None;
        assert!(!fresh_position_matches_confirmed_opening_fill(
            &no_stop, "broker-a", "account-a", "EURUSD", OrderSide::Buy, 9_500, 11_000,
        ));
        let mut no_quantity = value;
        no_quantity.quantity = Decimal::ZERO;
        assert!(!fresh_position_matches_confirmed_opening_fill(
            &no_quantity, "broker-a", "account-a", "EURUSD", OrderSide::Buy, 9_500, 11_000,
        ));
    }
    #[tokio::test]
    #[ignore = "requires disposable QOIN_TEST_MONGODB_URI; validates real MongoDB unique identity, fencing and restart reads"]
    async fn live_timing_association_identity_and_fencing_survive_restart() {
        let uri = std::env::var("QOIN_TEST_MONGODB_URI").expect("MongoDB integration URI");
        let client = mongodb::Client::with_uri_str(&uri).await.unwrap();
        let database_name = format!("qoin_live_timing_test_{}", mongodb::bson::oid::ObjectId::new().to_hex());
        let database = client.database(&database_name);
        let associations = database.collection::<Document>("live_position_timing_associations");
        associations.create_index(
            mongodb::IndexModel::builder()
                .keys(doc! { "owner_uid":1, "broker_id":1, "account_id":1, "provider_position_id":1 })
                .options(IndexOptions::builder().unique(true).name("uq_test_owner_broker_account_position".to_owned()).build())
                .build(),
            None,
        ).await.unwrap();
        let identity = doc! {
            "owner_uid":"owner-a", "broker_id":"exness", "account_id":"account-a",
            "provider_position_id":"provider-position-1"
        };
        associations.insert_one(doc! {
            "owner_uid":"owner-a", "broker_id":"exness", "account_id":"account-a",
            "provider_position_id":"provider-position-1", "opening_edge_id":"edge-a",
            "association_fencing_generation":1_i64, "lifecycle_status":"active"
        }, None).await.unwrap();
        assert!(associations.insert_one(doc! {
            "owner_uid":"owner-a", "broker_id":"exness", "account_id":"account-a",
            "provider_position_id":"provider-position-1", "opening_edge_id":"edge-b",
            "association_fencing_generation":1_i64, "lifecycle_status":"active"
        }, None).await.is_err());
        associations.insert_one(doc! {
            "owner_uid":"owner-a", "broker_id":"exness", "account_id":"account-b",
            "provider_position_id":"provider-position-1", "opening_edge_id":"edge-a",
            "association_fencing_generation":1_i64, "lifecycle_status":"active"
        }, None).await.unwrap();
        let race_tasks = (0..8).map(|index| {
            let collection = associations.clone();
            tokio::spawn(async move {
                collection.insert_one(doc! {
                    "owner_uid":"owner-race", "broker_id":"exness", "account_id":"account-race",
                    "provider_position_id":"provider-position-race",
                    "opening_edge_id":format!("edge-{index}"),
                    "association_fencing_generation":1_i64, "lifecycle_status":"active"
                }, None).await.is_ok()
            })
        }).collect::<Vec<_>>();
        let mut race_winners = 0;
        for task in race_tasks {
            if task.await.unwrap() { race_winners += 1; }
        }
        assert_eq!(race_winners, 1, "unique provider-position identity must serialize concurrent registrations");
        let fenced = associations.update_one(
            doc! { "$and":[identity.clone(), {"opening_edge_id":"edge-a"}, {"association_fencing_generation":1_i64}] },
            doc! { "$inc":{"association_fencing_generation":1_i64}, "$set":{"provider_observed_at_ms":1_700_000_000_000_i64} },
            None,
        ).await.unwrap();
        assert_eq!(fenced.matched_count, 1);
        let stale_writer = associations.update_one(
            doc! { "$and":[identity.clone(), {"opening_edge_id":"edge-a"}, {"association_fencing_generation":1_i64}] },
            doc! { "$inc":{"association_fencing_generation":1_i64} },
            None,
        ).await.unwrap();
        assert_eq!(stale_writer.matched_count, 0);
        let restarted_client = mongodb::Client::with_uri_str(&uri).await.unwrap();
        let restored = restarted_client.database(&database_name)
            .collection::<Document>("live_position_timing_associations")
            .find_one(identity, None).await.unwrap().unwrap();
        assert_eq!(restored.get_i64("association_fencing_generation").unwrap(), 2);
        assert_eq!(restored.get_str("opening_edge_id").unwrap(), "edge-a");

        // Two independent supervisor replicas contend for one dispatch lease.
        // Only one can move the pending instruction into dispatching.
        let instructions = database.collection::<Document>("live_timing_exit_instructions");
        instructions.insert_one(doc! {
            "_id":"owner-a|exness|account-a|provider-position-1|edge-a",
            "owner_uid":"owner-a","broker_id":"exness","account_id":"account-a",
            "provider_position_id":"provider-position-1","opening_edge_id":"edge-a",
            "idempotency_key":"qoin-timing-exit-stable","status":"pending","attempts":0_i64
        }, None).await.unwrap();
        let claim_at = chrono::Utc::now().timestamp_millis();
        let claim_tasks = (0..2).map(|replica| {
            let collection = instructions.clone();
            tokio::spawn(async move {
                collection.update_one(
                    doc! {
                        "_id":"owner-a|exness|account-a|provider-position-1|edge-a",
                        "status":"pending",
                        "$or":[
                            {"dispatch_lease_expires_at_ms":{"$lte":claim_at}},
                            {"dispatch_lease_expires_at_ms":{"$exists":false}}
                        ]
                    },
                    doc! { "$set":{
                        "status":"dispatching",
                        "dispatch_lease_owner":format!("replica-{replica}"),
                        "dispatch_claimed_at_ms":claim_at,
                        "dispatch_lease_expires_at_ms":claim_at + 30_000
                    }, "$inc":{"attempts":1_i64,"dispatch_generation":1_i64} },
                    None,
                ).await.unwrap().matched_count
            })
        }).collect::<Vec<_>>();
        let mut claim_winners = 0_u64;
        for task in claim_tasks { claim_winners += task.await.unwrap(); }
        assert_eq!(claim_winners,1,"only one replica may reserve a timing close dispatch");
        assert!(instructions.insert_one(doc! {
            "_id":"owner-a|exness|account-a|provider-position-1|edge-a",
            "status":"pending"
        }, None).await.is_err(),"duplicate timing exits must reuse the durable identity");

        // The same immutable execution ID cannot be counted twice for one
        // owner/provider/account, while a different account remains isolated.
        let execution_events = database.collection::<Document>("broker_execution_events");
        execution_events.create_index(
            mongodb::IndexModel::builder()
                .keys(doc!{"owner_uid":1,"broker_id":1,"account_id":1,"execution_id":1})
                .options(IndexOptions::builder().unique(true)
                    .name("uq_test_execution_owner_account_identity".to_owned()).build())
                .build(),
            None,
        ).await.unwrap();
        let execution_identity = doc!{
            "owner_uid":"owner-a","broker_id":"exness","account_id":"account-a","execution_id":"deal-1"
        };
        execution_events.insert_one(execution_identity.clone(),None).await.unwrap();
        assert!(execution_events.insert_one(execution_identity.clone(),None).await.is_err(),
            "duplicate execution reports must not be counted twice");
        execution_events.insert_one(doc!{
            "owner_uid":"owner-a","broker_id":"exness","account_id":"account-b","execution_id":"deal-1"
        },None).await.unwrap();

        // Persisted close accounting remains ineligible for a residual retry
        // while fills, position convergence or settlement are incomplete.
        let close_operations = database.collection::<Document>("broker_position_operations");
        let partial_close = doc!{
            "owner_uid":"owner-a","broker_id":"exness","account_id":"account-a",
            "position_id":"provider-position-1","operation":"position_close",
            "idempotency_key":"qoin-close-partial","status":"incomplete",
            "reconciliation_status":"partial_close_incomplete","accounting_status":"pending",
            "execution_reconciliation":{
                "fill_count":1_i64,"filled_quantity":"0.4","requested_quantity":"1.0",
                "position_converged":true,"accounting_status":"pending"
            }
        };
        close_operations.insert_one(partial_close.clone(),None).await.unwrap();
        let partial_record = close_operations.find_one(
            doc!{"idempotency_key":"qoin-close-partial"},None
        ).await.unwrap().unwrap();
        assert!(!live_timing_close_operation_is_settled(Some(&partial_record)));
        assert!(!live_timing_residual_retry_is_safe(Some(&partial_record),true));

        let settlement_failure = doc!{
            "owner_uid":"owner-a","broker_id":"exness","account_id":"account-a",
            "position_id":"provider-position-1","operation":"position_close",
            "idempotency_key":"qoin-close-settlement-failure","status":"incomplete",
            "reconciliation_status":"accounting_pending","accounting_status":"pending",
            "execution_reconciliation":{
                "fill_count":1_i64,"filled_quantity":"1.0","requested_quantity":"1.0",
                "position_converged":true,"accounting_status":"pending"
            }
        };
        close_operations.insert_one(settlement_failure.clone(),None).await.unwrap();
        let settlement_failure_record = close_operations.find_one(
            doc!{"idempotency_key":"qoin-close-settlement-failure"},None
        ).await.unwrap().unwrap();
        assert!(!live_timing_close_operation_is_settled(Some(&settlement_failure_record)));
        assert!(live_timing_prior_close_blocks_new_dispatch(Some(&settlement_failure_record)));

        let settled_residual = doc!{
            "owner_uid":"owner-a","broker_id":"exness","account_id":"account-a",
            "position_id":"provider-position-1","operation":"position_close",
            "idempotency_key":"qoin-close-settled","status":"settled",
            "reconciliation_status":"settled","accounting_status":"settled",
            "execution_reconciliation":{
                "fill_count":1_i64,"filled_quantity":"0.4","requested_quantity":"0.4",
                "position_converged":true,"accounting_status":"settled",
                "settlement":{"settlement_id":"durable-test-settlement"}
            }
        };
        close_operations.insert_one(settled_residual.clone(),None).await.unwrap();
        let settled_record = close_operations.find_one(
            doc!{"idempotency_key":"qoin-close-settled"},None
        ).await.unwrap().unwrap();
        assert!(live_timing_close_operation_is_settled(Some(&settled_record)));
        assert!(live_timing_residual_retry_is_safe(Some(&settled_record),true));
        assert!(!live_timing_residual_retry_is_safe(Some(&settled_record),false));

        // Simulate a crashed replica: a successor can take over only after the
        // persisted lease expires, preserving the same idempotency key.
        let takeover_at = claim_at + 30_001;
        let takeover = instructions.update_one(
            doc! {
                "_id":"owner-a|exness|account-a|provider-position-1|edge-a",
                "status":"dispatching",
                "dispatch_lease_expires_at_ms":{"$lte":takeover_at}
            },
            doc! { "$set":{
                "dispatch_lease_owner":"replica-recovery",
                "dispatch_claimed_at_ms":takeover_at,
                "dispatch_lease_expires_at_ms":takeover_at + 30_000
            }, "$inc":{"dispatch_generation":1_i64}},
            None,
        ).await.unwrap();
        assert_eq!(takeover.matched_count,1);
        let stale_replica_write = instructions.update_one(
            doc! {
                "_id":"owner-a|exness|account-a|provider-position-1|edge-a",
                "dispatch_generation":1_i64
            },
            doc! { "$set":{"status":"completed","stale_replica_write":true}},
            None,
        ).await.unwrap();
        assert_eq!(stale_replica_write.matched_count,0,
            "a stale replica must not overwrite the successor's dispatch state");
        let after_restart = restarted_client.database(&database_name)
            .collection::<Document>("live_timing_exit_instructions")
            .find_one(doc!{"_id":"owner-a|exness|account-a|provider-position-1|edge-a"},None)
            .await.unwrap().unwrap();
        assert_eq!(after_restart.get_str("idempotency_key").unwrap(),"qoin-timing-exit-stable");
        assert_eq!(after_restart.get_str("dispatch_lease_owner").unwrap(),"replica-recovery");
        assert_eq!(after_restart.get_i64("dispatch_generation").unwrap(),2);

        // The checkpoint fallback is callable with no worker actor/lease and
        // no scanner state. Missing timing state fails closed for risk reduction.
        let worker_supervisor = crate::instrument_workers::InstrumentWorkerSupervisor::new_with_database(
            restarted_client.database(&database_name),
        );
        let worker_key = crate::instrument_workers::InstrumentWorkerKey {
            owner:"owner-a".into(), broker:"exness".into(),
            account:"account-a".into(), instrument:"EURUSD".into(),
        };
        assert!(worker_supervisor.timing_exit_required_from_checkpoint(&worker_key,60_000).await.unwrap());

        restarted_client.database(&database_name).drop(None).await.unwrap();
    }

}

#[cfg(test)]
mod broker_execution_pnl_audit_tests {
    use super::*;

    #[test]
    fn opening_fill_position_correlation_requires_one_explicit_native_id_on_every_fill() {
        let report = |execution_id: &str, native_id: Option<&str>, cumulative: i64| {
            broker_contract::BrokerExecutionReport {
                broker_id: "alpaca".into(),
                account_id: "account-1".into(),
                broker_order_id: "order-1".into(),
                execution_id: execution_id.into(),
                cumulative_quantity: rust_decimal::Decimal::from(cumulative),
                last_fill_quantity: rust_decimal::Decimal::ONE,
                last_fill_price: rust_decimal::Decimal::from(100),
                fee_amount: None,
                fee_currency: None,
                realized_pnl: None,
                provider_position_id: native_id.map(str::to_owned),
                event_time_ms: 1_700_000_000_000 + cumulative,
            }
        };

        let linked = vec![
            report("fill-1", Some("native-position-1"), 1),
            report("fill-2", Some("native-position-1"), 2),
        ];
        assert_eq!(
            exact_provider_position_id_for_reports(&linked),
            Some("native-position-1"),
        );

        let mixed_native_ids = vec![
            report("fill-1", Some("native-position-1"), 1),
            report("fill-2", Some("native-position-2"), 2),
        ];
        assert_eq!(exact_provider_position_id_for_reports(&mixed_native_ids), None);

        let partially_unlinked = vec![
            report("fill-1", Some("native-position-1"), 1),
            report("fill-2", None, 2),
        ];
        assert_eq!(exact_provider_position_id_for_reports(&partially_unlinked), None);

        let blank_native_id = vec![report("fill-1", Some("  "), 1)];
        assert_eq!(exact_provider_position_id_for_reports(&blank_native_id), None);
    }

    #[test]
    fn realized_pnl_is_part_of_durable_execution_event_identity() {
        let mut report = broker_contract::BrokerExecutionReport {
            broker_id: "binance_usdm".into(),
            account_id: "account-1".into(),
            broker_order_id: "order-1".into(),
            execution_id: "fill-1".into(),
            cumulative_quantity: rust_decimal::Decimal::ONE,
            last_fill_quantity: rust_decimal::Decimal::ONE,
            last_fill_price: rust_decimal::Decimal::from(100),
            fee_amount: Some(rust_decimal::Decimal::new(1, 2)),
            fee_currency: Some("USDT".into()),
            realized_pnl: None,
            provider_position_id: None,
            event_time_ms: 1_700_000_000_000,
        };
        let without_pnl = broker_execution_fingerprint(
            &report, "client-1", rust_decimal::Decimal::ONE,
        );
        report.realized_pnl = Some(rust_decimal::Decimal::from(-7));
        let with_pnl = broker_execution_fingerprint(
            &report, "client-1", rust_decimal::Decimal::ONE,
        );
        assert_ne!(without_pnl, with_pnl);
        report.realized_pnl = None;
        report.provider_position_id = Some("provider-position-7".into());
        let with_native_position = broker_execution_fingerprint(
            &report, "client-1", rust_decimal::Decimal::ONE,
        );
        report.provider_position_id = None;
        let without_native_position = broker_execution_fingerprint(
            &report, "client-1", rust_decimal::Decimal::ONE,
        );
        assert_ne!(with_native_position, without_native_position);
    }
}

#[cfg(test)]
mod evidence_readiness_replay_tests {
    use super::ensure_evidence_readiness_payload;

    #[test]
    fn legacy_live_replay_records_receive_explicit_not_ready_evidence() {
        let mut payload = serde_json::json!({
            "decision":"WAIT",
            "vector_trace":null
        });
        ensure_evidence_readiness_payload(&mut payload);
        assert_eq!(payload["evidence_readiness"]["ready"], false);
        assert_eq!(payload["evidence_readiness"]["independent_observations"], 0);
        assert_eq!(
            payload["evidence_readiness"]["reasons"][0],
            "insufficient_observations"
        );
    }

    #[test]
    fn live_replay_prefers_the_readiness_saved_with_the_decision() {
        let mut payload = serde_json::json!({
            "decision":"BUY",
            "evidence_readiness":{
                "independent_observations":24,
                "maximum_pairwise_uncertainty":0.42,
                "relationship_stability":0.91,
                "stability_observations":8,
                "feature_coverage":1.0,
                "data_fresh":true,
                "ready":true,
                "pairwise_relationships":[],
                "reasons":[]
            }
        });
        ensure_evidence_readiness_payload(&mut payload);
        assert_eq!(payload["evidence_readiness"]["ready"], true);
        assert_eq!(payload["evidence_readiness"]["independent_observations"], 24);
    }
}


#[derive(Debug, Clone, Deserialize)]
pub(crate) struct InstrumentPokeRequest {
    pub symbol: String,
    pub venue: String,
}
fn card_poke_identity(owner_uid: &str, venue: &str, symbol: &str) -> (String, String) {
    let venue = venue.trim().to_ascii_lowercase();
    let symbol = symbol.trim().to_ascii_uppercase();
    let key = format!("{owner_uid}|{venue}|{symbol}");
    let session_key = format!("card:{venue}:{symbol}");
    (key, session_key)
}

async fn process_card_poke_market_event(
    s: &AppState, event: &MarketEvent,
    owned_worker_keys: &[crate::instrument_workers::InstrumentWorkerKey],
    completed_worker_keys: &[(crate::instrument_workers::InstrumentWorkerKey, crate::instrument_workers::ProviderActivityResult)],
    adaptive_decisions: &BTreeMap<String, crate::adaptive_mechanics::AdaptiveMechanicsDecision>,
) -> Result<(), String> {
    // Capture identities only. The per-event session snapshot is taken while
    // holding the cache lock below, so concurrent provider callbacks cannot
    // clone the same prior ledger and overwrite one another's sibling events.
    let matching = {
        let sessions = s.card_poke_sessions.lock().await;
        sessions.iter().filter_map(|(key, paper)| {
            if !paper.is_running() { return None; }
            let owner = key.split('|').next()?.to_owned();
            let workers = paper.instrument_worker_keys(&owner);
            workers.iter().any(|worker| worker.broker.eq_ignore_ascii_case(&event.venue)
                && worker.instrument.eq_ignore_ascii_case(&event.symbol)
                && owned_worker_keys.contains(worker))
                .then(|| (key.clone(), owner))
        }).collect::<Vec<_>>()
    };
    for (key, owner) in matching {
        // Serialize card-session mutation, decision persistence and account
        // checkpointing. This is intentionally owner/card scoped at the cache
        // boundary; no second callback can process from the same old snapshot.
        let mut sessions = s.card_poke_sessions.lock().await;
        let Some(mut paper) = sessions.get(&key).cloned() else { continue; };
        if !paper.is_running() { continue; }
        let worker_keys = paper.instrument_worker_keys(&owner);
        let adaptive_decision = adaptive_decisions.get(&key).cloned()
            .or_else(|| paper.adaptive_decision_for_event(event));
        let scanner_decision = paper.scanner_decision_for_event(
            &owner, event, adaptive_decision.as_ref(),
        );
        let timing_draft = adaptive_decision.as_ref().and_then(|adaptive| {
            worker_keys.iter().find_map(|worker_key| {
                let completed = completed_worker_keys.iter().find(|(completed_key, result)|
                    completed_key == worker_key && result.bar_completed && result.closed_at_ms == event.ts_ms
                )?;
                paper.poke_timing_prediction_draft(event, adaptive, completed.1.bar_sequence)
                    .map(|draft| ((*worker_key).clone(), draft))
            })
        });
        let suffix = key.splitn(2, '|').nth(1).unwrap_or_default();
        let mut parts = suffix.splitn(2, '|');
        let venue = parts.next().unwrap_or_default();
        let symbol = parts.next().unwrap_or_default();
        let session_key = format!("card:{venue}:{symbol}");
        let cycle_id = paper.cycle_id_owned().ok_or_else(||
            "instrument-card Poke event has no cycle identity".to_owned())?;
        if !claim_poke_adaptive_event(s, &owner, &session_key, &cycle_id,
            "paper_event", event).await? {
            continue;
        }
        let Some((decision, trade)) = paper.process_event_with_scanner_decision(
            &owner, event, scanner_decision.as_ref(),
        ) else {
            finish_poke_adaptive_event(s, &owner, &session_key, &cycle_id,
                "paper_event", event, "skipped").await?;
            continue;
        };
        persist_poke_decision_once(s, &owner, &decision).await?;
        if let Some(trade) = trade.as_ref() {
            persist_poke_trade_once(s, &owner, trade).await?;
        }
        // Persist the owning card ledger before publishing the new cache state
        // or attaching its prediction to the exact virtual worker.
        persist_card_poke_event_session(s, &owner, &session_key, &paper, event).await?;
        finish_poke_adaptive_event(s, &owner, &session_key, &cycle_id,
            "paper_event", event, "applied").await?;
        sessions.insert(key.clone(), paper);
        drop(sessions);
        if let Some((worker_key, draft)) = timing_draft {
            match s.instrument_workers.record_mechanics_timing_draft(&worker_key, draft).await {
                Ok(true) => {}
                Ok(false) => tracing::debug!(
                    owner=%worker_key.owner, broker=%worker_key.broker,
                    account=%worker_key.account, instrument=%worker_key.instrument,
                    "instrument-card Poke timing prediction was not attached to its exact completed activity bar"
                ),
                Err(error) => tracing::warn!(
                    owner=%worker_key.owner, broker=%worker_key.broker,
                    account=%worker_key.account, instrument=%worker_key.instrument,
                    %error, "instrument-card Poke timing prediction checkpoint failed"
                ),
            }
        }
    }
    Ok(())
}
async fn persist_card_poke_session(
    s: &AppState, owner_uid: &str, session_key: &str, session: &PaperSession, expected_paused: bool,
) -> Result<(), String> {
    let mut document = mongodb::bson::to_document(session).map_err(|e| e.to_string())?;
    document.insert("owner_uid", owner_uid);
    document.insert("session_key", session_key);
    let cycle_id = document.get("cycle_id").cloned().unwrap_or(mongodb::bson::Bson::Null);
    let result = s.paper_sessions.replace_one(
        doc! {"owner_uid":owner_uid,"session_key":session_key,"cycle_id":cycle_id.clone(),"active":true,"paused":expected_paused},
        document,
        None,
    ).await.map_err(|e| format!("instrument Poke session persistence failed: {e}"))?;
    if result.matched_count != 1 {
        return Err("instrument Poke session generation was fenced".to_owned());
    }
    Ok(())
}

async fn persist_card_poke_adaptive_checkpoint(
    s: &AppState, owner_uid: &str, session_key: &str,
    session: &PaperSession, event: &MarketEvent,
) -> Result<(), String> {
    let cycle_id = session.cycle_id_owned()
        .ok_or_else(|| "instrument Poke adaptive checkpoint has no cycle identity".to_owned())?;
    if !claim_poke_adaptive_event(s, owner_uid, session_key, &cycle_id, "adaptive_checkpoint", event).await? {
        return Ok(());
    }
    let account_key = format!("{}::{}", event.venue, event.symbol);
    let serialized = mongodb::bson::to_document(session)
        .map_err(|error| format!("instrument Poke adaptive checkpoint serialization failed: {error}"))?;
    let account = serialized.get_document("accounts")
        .and_then(|accounts| accounts.get_document(&account_key))
        .map_err(|error| format!("instrument Poke adaptive checkpoint is missing its account: {error}"))?;
    let adaptive_fields = [
        "adaptive_schema", "adaptive_learner", "adaptive_edge", "adaptive_edge_history",
        "latest_adaptive_summary", "latest_adaptive_decision", "latest_adaptive_decision_ts_ms",
        "latest_adaptive_decision_event_id", "last_adaptive_checkpoint_ts_ms",
        "last_adaptive_tick_event_time_ms", "last_adaptive_price",
    ];
    let mut fields = Document::new();
    for field in adaptive_fields {
        if let Some(value) = account.get(field) {
            fields.insert(format!("accounts.{account_key}.{field}"), value.clone());
        }
    }
    fields.insert(
        format!("accounts.{account_key}.last_adaptive_checkpoint_event_id"),
        event.event_id.clone(),
    );
    let tick_path = format!("accounts.{account_key}.last_adaptive_tick_event_time_ms");
    let checkpoint_path = format!("accounts.{account_key}.last_adaptive_checkpoint_ts_ms");
    let mut missing_tick = Document::new();
    missing_tick.insert(tick_path.clone(), doc! {"$exists": false});
    let mut older_tick = Document::new();
    older_tick.insert(tick_path.clone(), doc! {"$lt": event.ts_ms});
    // A same-timestamp sibling may be the first callback that reaches the
    // configured checkpoint interval. Permit it to persist the already
    // evaluated tick if the durable checkpoint watermark still lags.
    let mut same_tick_uncheckpointed = Document::new();
    same_tick_uncheckpointed.insert(tick_path, event.ts_ms);
    let mut checkpoint_older = Document::new();
    checkpoint_older.insert(checkpoint_path.clone(), doc! {"$lt": event.ts_ms});
    let mut checkpoint_missing = Document::new();
    checkpoint_missing.insert(checkpoint_path.clone(), doc! {"$exists": false});
    // A checkpoint at this timestamp is already authoritative. Allowing a
    // second same-timestamp writer through this branch lets a stale in-memory
    // learner snapshot replace the first writer's newer state. Event identity
    // is not an ordering relation, so only a strictly older/missing durable
    // checkpoint may be advanced here.
    same_tick_uncheckpointed.insert("$or", mongodb::bson::Bson::Array(vec![
        mongodb::bson::Bson::Document(checkpoint_older),
        mongodb::bson::Bson::Document(checkpoint_missing),
    ]));
    let filter = doc! {
        "owner_uid": owner_uid, "session_key": session_key,
        "cycle_id": &cycle_id, "active": true, "paused": session.is_paused(),
        "$or": [missing_tick, older_tick, same_tick_uncheckpointed],
    };
    let mut update = doc! {"$set": fields};
    let result = s.paper_sessions.update_one(filter, update, None)
        .await.map_err(|error| format!("instrument Poke adaptive checkpoint failed: {error}"))?;
    if result.matched_count == 1 {
        finish_poke_adaptive_event(s, owner_uid, session_key, &cycle_id, "adaptive_checkpoint", event, "applied").await?;
        return Ok(());
    }
    let stored = s.paper_sessions.find_one(
        doc! {"owner_uid":owner_uid,"session_key":session_key,"cycle_id":&cycle_id}, None,
    ).await.map_err(|error| format!("instrument Poke adaptive checkpoint reconciliation failed: {error}"))?;
    let already_applied = stored.as_ref()
        .and_then(|document| document.get_document("accounts").ok())
        .and_then(|accounts| accounts.get_document(&account_key).ok())
        .is_some_and(|account| {
            account.get_i64("last_adaptive_checkpoint_ts_ms").ok() == Some(event.ts_ms)
                && ((account.get_str("last_adaptive_checkpoint_event_id").ok()
                    == Some(event.event_id.as_str()))
)
        });
    if already_applied {
        finish_poke_adaptive_event(s, owner_uid, session_key, &cycle_id, "adaptive_checkpoint", event, "applied").await?;
        Ok(())
    } else {
        if stored.as_ref().and_then(|document| document.get_document("accounts").ok())
            .and_then(|accounts| accounts.get_document(&account_key).ok())
            .and_then(|account| account.get_i64("last_adaptive_checkpoint_ts_ms").ok())
            .is_some_and(|watermark| watermark >= event.ts_ms) {
            finish_poke_adaptive_event(s, owner_uid, session_key, &cycle_id, "adaptive_checkpoint", event, "skipped").await?;
        }
        Err("instrument Poke adaptive checkpoint was fenced by a newer tick or lifecycle change".to_owned())
    }
}

async fn persist_card_poke_event_session(
    s: &AppState, owner_uid: &str, session_key: &str,
    session: &PaperSession, event: &MarketEvent,
) -> Result<(), String> {
    let mut document = mongodb::bson::to_document(session).map_err(|e| e.to_string())?;
    document.insert("owner_uid", owner_uid);
    document.insert("session_key", session_key);
    let cycle_id = document.get("cycle_id").cloned().unwrap_or(mongodb::bson::Bson::Null);
    let paused = session.is_paused();
    let account_key = format!("{}::{}", event.venue, event.symbol);
    let account_path = format!("accounts.{account_key}");
    let timestamp_path = format!("{account_path}.last_event_ts_ms");
    let last_id_path = format!("{account_path}.last_event_id");
    let mut missing = Document::new();
    missing.insert(timestamp_path.clone(), doc! {"$exists":false});
    let mut older = Document::new();
    older.insert(timestamp_path.clone(), doc! {"$lt":event.ts_ms});
    let mut sibling = Document::new();
    sibling.insert(timestamp_path, event.ts_ms);
    let mut filter = doc! {
        "owner_uid":owner_uid,"session_key":session_key,"cycle_id":&cycle_id,
        "active":true,"paused":paused,
    };
    filter.insert(last_id_path, doc! {"$ne":&event.event_id});
    filter.insert("$or", mongodb::bson::Bson::Array(vec![
        mongodb::bson::Bson::Document(missing),
        mongodb::bson::Bson::Document(older),
        mongodb::bson::Bson::Document(sibling),
    ]));
    let result = s.paper_sessions.replace_one(filter, document, None).await;
    if matches!(&result, Ok(write) if write.matched_count == 1) { return Ok(()); }
    // Resolve ambiguous network failures by the exact durable event identity.
    // A newer watermark is never accepted as proof that this sibling committed.
    let stored = s.paper_sessions.find_one(
        doc! {"owner_uid":owner_uid,"session_key":session_key,"cycle_id":&cycle_id}, None,
    ).await.map_err(|e| format!("instrument Poke event checkpoint reconciliation failed: {e}"))?;
    let already_applied = stored.as_ref()
        .and_then(|document| document.get_document("accounts").ok())
        .and_then(|accounts| accounts.get_document(&account_key).ok())
        .is_some_and(|account| {
            account.get_str("last_event_id").ok() == Some(event.event_id.as_str())
        });
    if already_applied { return Ok(()); }
    if stored.as_ref().and_then(|document| document.get_document("accounts").ok())
        .and_then(|accounts| accounts.get_document(&account_key).ok())
        .and_then(|account| account.get_i64("last_adaptive_checkpoint_ts_ms").ok())
        .is_some_and(|watermark| watermark >= event.ts_ms) {
    }
    match result {
        Err(error) => Err(format!(
            "instrument Poke event checkpoint write is ambiguous ({error}); exact event was not confirmed"
        )),
        Ok(_) => Err("instrument Poke event was fenced by a newer event, duplicate delivery, or lifecycle change".to_owned()),
    }
}

pub(crate) async fn restore_active_card_poke_sessions(s: &AppState) -> Result<usize, String> {
    let mut cursor = s.paper_sessions.find(
        doc! {"session_key":{"$regex":"^card:"},"active":true,"owner_uid":{"$type":"string"}},
        None,
    ).await.map_err(|e| format!("instrument Poke recovery query failed: {e}"))?;
    let mut restored = Vec::new();
    while let Some(mut document) = cursor.try_next().await.map_err(|e| format!("instrument Poke recovery cursor failed: {e}"))? {
        let owner = document.get_str("owner_uid").map_err(|e| e.to_string())?.to_owned();
        let session_key = document.get_str("session_key").map_err(|e| e.to_string())?.to_owned();
        document.remove("_id"); document.remove("owner_uid"); document.remove("session_key");
        let session: PaperSession = mongodb::bson::from_document(document)
            .map_err(|e| format!("instrument Poke recovery decode failed: {e}"))?;
        restored.push((owner, session_key, session));
    }
    let count = restored.len();
    {
        let mut sessions = s.card_poke_sessions.lock().await;
        for (owner, session_key, session) in restored {
            let suffix = session_key.trim_start_matches("card:");
            let mut parts = suffix.splitn(2, ':');
            let venue = parts.next().unwrap_or_default();
            let symbol = parts.next().unwrap_or_default();
            let key = format!("{owner}|{venue}|{symbol}");
            sessions.entry(key).or_insert(session);
        }
    }
    let active = s.card_poke_sessions.lock().await.iter()
        .map(|(key, session)| (key.clone(), session.clone())).collect::<Vec<_>>();
    for (key, session) in active {
        let owner = key.split('|').next().unwrap_or_default();
        if session.is_running() {
            // Paused card sessions retain their worker for protective exits;
            // their own Scanner authorization remains disabled until resume.
            ensure_poke_worker_leases(s, owner, &session).await?;
        } else {
            stop_poke_worker_leases(s, owner, session.cycle_id_owned().as_deref()).await?;
        }
    }
    Ok(count)
}
async fn reconcile_card_poke_session_cache(s: &AppState) -> Result<(), String> {
    let mut cursor = s.paper_sessions.find(
        doc! {"session_key":{"$regex":"^card:"},"owner_uid":{"$type":"string"}},
        None,
    ).await.map_err(|e| format!("instrument-card Poke reconciliation query failed: {e}"))?;
    let mut authoritative = Vec::new();
    while let Some(mut document) = cursor.try_next().await
        .map_err(|e| format!("instrument-card Poke reconciliation cursor failed: {e}"))? {
        let owner = document.get_str("owner_uid").map_err(|e| e.to_string())?.to_owned();
        let session_key = document.get_str("session_key").map_err(|e| e.to_string())?.to_owned();
        document.remove("_id"); document.remove("owner_uid"); document.remove("session_key");
        let paper: PaperSession = mongodb::bson::from_document(document)
            .map_err(|e| format!("instrument-card Poke reconciliation decode failed: {e}"))?;
        let suffix = session_key.trim_start_matches("card:");
        let mut parts = suffix.splitn(2, ':');
        let venue = parts.next().unwrap_or_default();
        let symbol = parts.next().unwrap_or_default();
        authoritative.push((format!("{owner}|{venue}|{symbol}"), paper));
    }
    let mut sessions = s.card_poke_sessions.lock().await;
    let mut authoritative_keys = std::collections::HashSet::new();
    for (key, persisted) in authoritative {
        authoritative_keys.insert(key.clone());
        let replace = match sessions.get(&key) {
            None => persisted.is_active() || persisted.is_paused(),
            Some(current) => {
                let lifecycle_changed = current.cycle_id_owned() != persisted.cycle_id_owned()
                    || current.is_active() != persisted.is_active()
                    || current.is_paused() != persisted.is_paused();
                lifecycle_changed || !current.persisted_state_is_newer_than(&persisted)
            }
        };
        if persisted.is_active() || persisted.is_paused() {
            if replace { sessions.insert(key, persisted); }
        } else {
            sessions.remove(&key);
        }
    }
    sessions.retain(|key, _| authoritative_keys.contains(key));
    Ok(())
}

fn card_poke_response(symbol: &str, venue: &str, paper: &PaperSession) -> serde_json::Value {
    let snapshot = paper.snapshot();
    serde_json::json!({
        "session_id":snapshot.cycle_id, "symbol":symbol, "venue":venue,
        "cycle_id":snapshot.cycle_id, "active":snapshot.active, "paused":snapshot.paused,
        "account":snapshot.accounts.first(), "note":"Independent, server-persisted simulated execution. No broker orders are submitted."
    })
}
pub(crate) async fn list_instrument_poke_sessions(
    State(s): State<AppState>, headers: HeaderMap,
) -> impl IntoResponse {
    let owner = match authenticated_owner_uid(&s, &headers).await {
        Ok(value) => value,
        Err(status) => return (status, Json(serde_json::json!({"error":"valid Qoin sign-in is required"}))),
    };
    let mut cursor = match s.paper_sessions.find(
        doc! {
            "owner_uid": &owner,
            "session_key": {"$regex":"^card:"},
            "$or": [{"active":true},{"paused":true}]
        }, None,
    ).await {
        Ok(cursor) => cursor,
        Err(error) => {
            tracing::error!(%error, owner_uid=%owner, "instrument Poke list lookup failed");
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"instrument Poke status unavailable"})));
        }
    };
    let mut items = Vec::new();
    while let Some(mut document) = match cursor.try_next().await {
        Ok(value) => value,
        Err(error) => {
            tracing::error!(%error, owner_uid=%owner, "instrument Poke list cursor failed");
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"instrument Poke status unavailable"})));
        }
    } {
        let session_key = match document.get_str("session_key") {
            Ok(value) => value.to_owned(),
            Err(_) => continue,
        };
        let Some(identity) = session_key.strip_prefix("card:") else { continue; };
        let Some((venue, symbol)) = identity.split_once(':') else { continue; };
        document.remove("_id");
        document.remove("owner_uid");
        document.remove("session_key");
        let paper = match mongodb::bson::from_document::<PaperSession>(document) {
            Ok(value) => value,
            Err(error) => {
                tracing::error!(%error, owner_uid=%owner, %session_key, "instrument Poke list item invalid");
                return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"instrument Poke status invalid"})));
            }
        };
        items.push(card_poke_response(symbol, venue, &paper));
    }
    (StatusCode::OK, Json(serde_json::json!({"items":items})))
}

pub(crate) async fn get_instrument_poke(
    State(s): State<AppState>, headers: HeaderMap, Query(query): Query<InstrumentPokeRequest>,
) -> impl IntoResponse {
    let owner = match authenticated_owner_uid(&s, &headers).await {
        Ok(value) => value, Err(status) => return (status, Json(serde_json::json!({"error":"valid Qoin sign-in is required"}))),
    };
    let symbol = query.symbol.trim().to_ascii_uppercase();
    let venue = query.venue.trim().to_ascii_lowercase();
    if symbol.is_empty() || venue.is_empty() || symbol.len()>64 || venue.len()>64
        || symbol.contains("::") || venue.contains("::") || symbol.contains('.') || symbol.contains('$')
        || venue.contains('.') || venue.contains('$') {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"a valid exact symbol and canonical venue are required"})));
    }
    let (key, session_key) = card_poke_identity(&owner, &venue, &symbol);
    let persisted = match s.paper_sessions.find_one(doc! {"owner_uid":&owner,"session_key":&session_key},None).await {
        Ok(value)=>value, Err(error)=>{tracing::error!(%error,"instrument Poke lookup failed");return (StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"instrument Poke state unavailable"}))); }
    };
    let paper = if let Some(mut document)=persisted {
        document.remove("_id");document.remove("owner_uid");document.remove("session_key");
        match mongodb::bson::from_document::<PaperSession>(document) {
            Ok(value)=>value,Err(error)=>{tracing::error!(%error,"instrument Poke state decode failed");return (StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"instrument Poke state invalid"}))); }
        }
    } else { PaperSession::default() };
    {
        let mut sessions = s.card_poke_sessions.lock().await;
        if paper.is_active() || paper.is_paused() { sessions.insert(key.clone(), paper.clone()); }
        else { sessions.remove(&key); }
    }
    (StatusCode::OK,Json(card_poke_response(&symbol,&venue,&paper)))
}
pub(crate) async fn start_instrument_poke(
    State(s): State<AppState>, headers: HeaderMap, Json(request): Json<InstrumentPokeRequest>,
) -> impl IntoResponse {
    let owner = match authenticated_owner_uid(&s,&headers).await {
        Ok(value)=>value,Err(status)=>return (status,Json(serde_json::json!({"error":"valid Qoin sign-in is required"}))),
    };
    let symbol=request.symbol.trim().to_ascii_uppercase();
    let venue=request.venue.trim().to_ascii_lowercase();
    if symbol.is_empty()||venue.is_empty()||symbol.len()>64||venue.len()>64
        ||symbol.contains("::")||venue.contains("::")||symbol.contains('.')||symbol.contains('$')
        ||venue.contains('.')||venue.contains('$') {
        return (StatusCode::BAD_REQUEST,Json(serde_json::json!({"error":"a valid exact symbol and canonical venue are required"})));
    }
    // The startup paper_sessions owner/session_key unique index also fences card starts.
    let (key,session_key)=card_poke_identity(&owner,&venue,&symbol);
    let existing=match s.paper_sessions.find_one(doc!{"owner_uid":&owner,"session_key":&session_key},None).await {
        Ok(value)=>value,Err(error)=>{tracing::error!(%error,"instrument Poke generation lookup failed");return (StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"instrument Poke state unavailable"})));}
    };
    if let Some(document)=existing.as_ref() {
        if document.get_bool("active").unwrap_or(false) {
            return (StatusCode::CONFLICT,Json(serde_json::json!({"error":"this instrument already has an active Poke session; resume or stop it"})));
        }
    }
    if let Err(status) = ensure_paper_state_loaded(&s, &owner).await {
        return (status, Json(serde_json::json!({"error":"owner Poke configuration could not be loaded"})));
    }
    let configured = {
        let cycles = s.active_cycles.lock().await;
        cycles.get(&owner).and_then(|cycle| {
            cycle.snapshot().config.paper_accounts.into_iter().find(|account|
                account.venue.eq_ignore_ascii_case(&venue)
                    && account.symbol.eq_ignore_ascii_case(&symbol)
            )
        })
    };
    let Some(configured) = configured else {
        return (StatusCode::CONFLICT, Json(serde_json::json!({
            "error":"configure and save this exact provider/instrument paper account in Poke before starting its independent card session",
            "execution_blocked":true
        })));
    };
    let config = match resolve_owner_paper_account_config(&s, &configured).await {
        Ok(value) => value,
        Err(message) => return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({"error":message,"execution_blocked":true}))),
    };
    let cycle_id=format!("card-{}-{:032x}",chrono::Utc::now().timestamp_millis(),rand::random::<u128>());
    let paper=match PaperSession::start(cycle_id,&[config]) {
        Ok(value)=>value,Err(error)=>return (StatusCode::BAD_REQUEST,Json(serde_json::json!({"error":error}))),
    };
    let mut document=match mongodb::bson::to_document(&paper) {
        Ok(value)=>value,Err(error)=>return (StatusCode::INTERNAL_SERVER_ERROR,Json(serde_json::json!({"error":error.to_string()}))),
    };
    document.insert("owner_uid",&owner);document.insert("session_key",&session_key);
    let result=match s.paper_sessions.replace_one(doc!{"owner_uid":&owner,"session_key":&session_key,"$or":[{"active":false},{"active":{"$exists":false}}]},document,Some(mongodb::options::ReplaceOptions::builder().upsert(true).build())).await {
        Ok(value)=>value,Err(error)=>{tracing::error!(%error,"instrument Poke start persistence failed");return (StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"instrument Poke could not be persisted"})));}
    };
    if result.matched_count==0 && result.upserted_id.is_none() {
        return (StatusCode::CONFLICT,Json(serde_json::json!({"error":"instrument Poke start was fenced"})));
    }
    s.card_poke_sessions.lock().await.insert(key.clone(),paper.clone());
    if let Err(error)=ensure_poke_worker_leases(&s,&owner,&paper).await {
        let mut stopped=paper.clone();stopped.stop();
        let _=persist_card_poke_session(&s,&owner,&session_key,&stopped,false).await;
        s.card_poke_sessions.lock().await.remove(&key);
        tracing::error!(%error,"instrument Poke worker leases unavailable");
        return (StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":format!("instrument Poke workers could not be leased: {error}"),"execution_blocked":true})));
    }
    (StatusCode::OK,Json(card_poke_response(&symbol,&venue,&paper)))
}
async fn control_instrument_poke(
    s: &AppState, headers: &HeaderMap, request: InstrumentPokeRequest, action: &str,
) -> (StatusCode, Json<serde_json::Value>) {
    let owner=match authenticated_owner_uid(s,headers).await {
        Ok(value)=>value,Err(status)=>return (status,Json(serde_json::json!({"error":"valid Qoin sign-in is required"}))),
    };
    let symbol=request.symbol.trim().to_ascii_uppercase();let venue=request.venue.trim().to_ascii_lowercase();
    if symbol.is_empty()||venue.is_empty() {return (StatusCode::BAD_REQUEST,Json(serde_json::json!({"error":"symbol and venue are required"})));}
    let (key,session_key)=card_poke_identity(&owner,&venue,&symbol);
    let mut paper=match s.paper_sessions.find_one(doc!{"owner_uid":&owner,"session_key":&session_key},None).await {
        Ok(Some(mut doc))=>{doc.remove("_id");doc.remove("owner_uid");doc.remove("session_key");match mongodb::bson::from_document::<PaperSession>(doc){Ok(v)=>v,Err(e)=>return (StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":e.to_string()})))}},
        Ok(None)=>return (StatusCode::NOT_FOUND,Json(serde_json::json!({"error":"this instrument has no Poke session"}))),
        Err(e)=>return (StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":e.to_string()}))),
    };
    let expected_paused = paper.is_paused();
    match action {
        "pause" if paper.is_active()=>paper.pause(),
        "resume" if paper.is_paused()=>paper.resume(),
        "stop" if paper.is_active()||paper.is_paused()=>paper.stop(),
        _=>return (StatusCode::CONFLICT,Json(serde_json::json!({"error":format!("instrument Poke cannot {action} from its current state")}))),
    }
    if let Err(error)=persist_card_poke_session(s,&owner,&session_key,&paper,expected_paused).await {
        tracing::error!(%error,"instrument Poke lifecycle persistence failed");
        return (StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"instrument Poke lifecycle could not be persisted"})));
    }
    if action == "pause" {
        // Preserve the worker lease so the paused card can still receive quotes
        // and execute protective/reduce-only exits; its learner remains frozen.
        if let Err(error)=ensure_poke_worker_leases(s,&owner,&paper).await {
            tracing::error!(%error,"instrument Poke paused worker could not be retained for protective exits");
            return (StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"instrument Poke protective-exit worker could not be retained"})));
        }
    } else if action == "resume" {
        if let Err(error)=ensure_poke_worker_leases(s,&owner,&paper).await {
            tracing::error!(%error,"instrument Poke resume worker lease failed; restoring paused state");
            paper.pause();
            if let Err(persist_error)=persist_card_poke_session(s,&owner,&session_key,&paper,false).await {
                tracing::error!(error=%persist_error,owner_uid=%owner,session_key=%session_key,
                    "instrument Poke resume rollback could not be persisted");
            }
            let _ = stop_poke_worker_leases(s,&owner,paper.cycle_id_owned().as_deref()).await;
            s.card_poke_sessions.lock().await.insert(key.clone(),paper.clone());
            return (StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":format!("instrument Poke workers could not resume: {error}"),"execution_blocked":true,"lifecycle_rolled_back":true})));
        }
    } else if action == "stop" {
        if let Err(error)=stop_poke_worker_leases(s,&owner,paper.cycle_id_owned().as_deref()).await {
            tracing::error!(%error,"instrument Poke worker fencing failed");
            return (StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"instrument Poke workers could not be fenced"})));
        }
    }
    {
        let mut sessions = s.card_poke_sessions.lock().await;
        if paper.is_active() || paper.is_paused() { sessions.insert(key.clone(), paper.clone()); }
        else { sessions.remove(&key); }
    }
    (StatusCode::OK,Json(card_poke_response(&symbol,&venue,&paper)))
}
pub(crate) async fn pause_instrument_poke(State(s):State<AppState>,headers:HeaderMap,Json(request):Json<InstrumentPokeRequest>)->impl IntoResponse {
    control_instrument_poke(&s,&headers,request,"pause").await
}
pub(crate) async fn resume_instrument_poke(State(s):State<AppState>,headers:HeaderMap,Json(request):Json<InstrumentPokeRequest>)->impl IntoResponse {
    control_instrument_poke(&s,&headers,request,"resume").await
}
pub(crate) async fn stop_instrument_poke(State(s):State<AppState>,headers:HeaderMap,Json(request):Json<InstrumentPokeRequest>)->impl IntoResponse {
    control_instrument_poke(&s,&headers,request,"stop").await
}


#[cfg(test)]
mod account_hierarchy_window_isolation_tests {
    use super::{adaptive_tick_from_hierarchy, adaptive_window_from_hierarchy};
    use crate::adaptive_mechanics::{AdaptiveVariableDefinition, AdaptiveVariableSchema};
    use crate::adaptive_vector_hierarchy::{HierarchicalVectorSnapshot, MainstreamVectorValue};
    use std::collections::BTreeMap;

    fn schema() -> AdaptiveVariableSchema {
        AdaptiveVariableSchema {
            instrument_id: "EURUSD".into(),
            venue_id: "exness".into(),
            market_type: "forex".into(),
            variables: vec![AdaptiveVariableDefinition {
                key: "volatility".into(),
                label: "Volatility".into(),
                source: "provider-volatility".into(),
                prior_directional_weight: 1.0,
            }],
            schema_fingerprint: "same-instrument-static-schema".into(),
        }
    }

    fn account_snapshot(directional_value: f64) -> HierarchicalVectorSnapshot {
        HierarchicalVectorSnapshot {
            instrument_id: "EURUSD".into(),
            venue_id: "exness".into(),
            event_time_ms: 600_000,
            source_event_time_ms: None,
            source_layer_values: BTreeMap::new(),
            feeders: Vec::new(),
            mainstreams: vec![MainstreamVectorValue {
                key: "volatility".into(),
                normalized_value: Some((directional_value + 1.0) / 2.0),
                directional_value: Some(directional_value),
                base_normalized_value: Some((directional_value + 1.0) / 2.0),
                base_directional_value: Some(directional_value),
                coverage: 1.0,
                feeder_keys: Vec::new(),
                direct_source: Some("provider-volatility".into()),
                event_time_ms: Some(599_000),
                available_at_ms: Some(599_500),
            }],
            market_vector: Vec::new(),
            normalized_market_vector: Vec::new(),
            market_normalized_value: None,
            market_directional_value: None,
            cross_mainstream_relationships: Vec::new(),
            layer_keys: Vec::new(),
            all_layer_relationships: Vec::new(),
            feeder_relationship_states: Vec::new(),
            mainstream_relationship_states: Vec::new(),
        }
    }

    #[test]
    fn same_instrument_account_hierarchies_produce_independent_window_and_tick_inputs() {
        let schema = schema();
        let account_a = account_snapshot(0.75);
        let account_b = account_snapshot(-0.60);

        let window_a = adaptive_window_from_hierarchy(&schema, &account_a, None, None).unwrap();
        let window_b = adaptive_window_from_hierarchy(&schema, &account_b, None, None).unwrap();
        assert_eq!(window_a.instrument_id, window_b.instrument_id);
        assert_eq!(window_a.venue_id, window_b.venue_id);
        assert_eq!(window_a.variables[0].value, Some(0.75));
        assert_eq!(window_b.variables[0].value, Some(-0.60));
        assert_ne!(window_a.variables[0].value, window_b.variables[0].value);

        let tick_a = adaptive_tick_from_hierarchy(&schema, &account_a, None, None).unwrap();
        let tick_b = adaptive_tick_from_hierarchy(&schema, &account_b, None, None).unwrap();
        assert_eq!(tick_a.event_time_ms, tick_b.event_time_ms);
        assert_eq!(tick_a.variables[0].value, Some(0.75));
        assert_eq!(tick_b.variables[0].value, Some(-0.60));
        assert_ne!(tick_a.variables[0].value, tick_b.variables[0].value);
    }
}


#[cfg(test)]
mod poke_cost_schedule_fingerprint_tests {
    use super::paper_account_metadata_matches;
    use crate::{
        adaptive_timing::ActivityUnit,
        paper_session::PaperAccountConfig,
        providers::cost_schedule::ProviderCostSchedule,
    };

    fn config() -> PaperAccountConfig {
        PaperAccountConfig {
            symbol: "BTCUSDT".into(),
            venue: "binance_usdm".into(),
            quote_currency: "USDT".into(),
            initial_cash: 20_000.0,
            notional_per_trade: 2_000.0,
            contract_multiplier: 1.0,
            quantity_step: 0.001,
            reinvest_profits: true,
            fee_bps: 10.0,
            slippage_bps: 5.0,
            stop_loss_bps: None,
            take_profit_bps: None,
            trailing_stop_bps: None,
            max_drawdown_pct_limit: None,
            execution_latency_ms: 0,
            max_order_age_ms: 60_000,
            activity_unit: ActivityUnit::Volume,
            activity_threshold: Some(0.001),
            provider_metadata_fingerprint: Some("canonical-definition-fingerprint".into()),
            funding_interval_ms: Some(28_800_000),
            cost_overrides: Default::default(),
            cost_schedule: Some(ProviderCostSchedule::conservative_assumed(
                "binance_usdm", "binance_usdm:BTCUSDT", None, true,
            )),
        }
    }

    #[test]
    fn observed_published_funding_rate_does_not_invalidate_worker_metadata() {
        let resolved = config();
        let mut saved = resolved.clone();
        saved.cost_schedule.as_mut().unwrap().apply_published_funding_observations(
            &[0.0005],
            "https://fapi.binance.com/fapi/v1/fundingRate; provider event binance_usdm:BTCUSDT:funding:28800000 at 28800000",
        ).unwrap();
        assert!(paper_account_metadata_matches(&saved, &resolved));
    }

    #[test]
    fn owner_cost_override_change_invalidates_saved_poke_configuration() {
        let saved = config();
        let mut resolved = config();
        resolved.cost_overrides.commission_bps = Some(1.0);
        assert!(!paper_account_metadata_matches(&saved, &resolved));
    }
}
