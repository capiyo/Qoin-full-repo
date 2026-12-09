//! Quote-ranked, authenticated FX route discovery. This endpoint never submits orders.
use axum::{extract::{Query, State}, http::{HeaderMap, StatusCode}, Json};
use futures_util::{future::join_all, TryStreamExt};
use mongodb::{bson::doc, options::FindOptions};
use rust_decimal::Decimal;
use serde::Deserialize;
use serde_json::{json, Value};
use std::{sync::Arc, time::Duration};
use crate::{
    broker_contract::{AssetClass, BrokerAdapter, OrderSide},
    handlers::authenticated_owner_uid,
    models::AppState,
};

const MAX_ACCOUNTS: i64 = 16;
const MAX_QUOTE_AGE_MS: i64 = 5_000;
const PROVIDER_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Deserialize)]
pub(super) struct ForexRouteQuery {
    pub symbol: Option<String>,
}

fn normalize_pair(raw: &str) -> Result<(String, String, String), StatusCode> {
    let compact = raw.trim().replace('/', "").replace('_', "").to_ascii_uppercase();
    if compact.len() != 6 || !compact.bytes().all(|b| b.is_ascii_uppercase())
        || compact[0..3] == compact[3..6] {
        return Err(StatusCode::BAD_REQUEST);
    }
    let base = compact[0..3].to_owned();
    let quote = compact[3..6].to_owned();
    Ok((format!("FX:{compact}"), base, quote))
}

async fn inspect_candidate(
    adapter: Arc<dyn BrokerAdapter>,
    owner_uid: String,
    broker_id: String,
    account_id: String,
    instrument_id: String,
    base: String,
    quote_currency: String,
) -> Option<(Decimal, i64, Value)> {
    let (account_result, capability_result) = tokio::join!(
        tokio::time::timeout(PROVIDER_TIMEOUT, adapter.account_snapshot(&owner_uid, &account_id)),
        tokio::time::timeout(PROVIDER_TIMEOUT, adapter.capabilities(&owner_uid, &account_id, &instrument_id)),
    );
    let account = account_result.ok()?.ok()?;
    let capabilities = capability_result.ok()?.ok()?;
    if account.broker_id != broker_id || account.account_id != account_id || account.validate().is_err()
        || !capabilities.market_orders || !capabilities.native_protective_orders {
        return None;
    }
    let spec = tokio::time::timeout(
        PROVIDER_TIMEOUT,
        adapter.instrument_spec(&owner_uid, &account_id, &instrument_id),
    ).await.ok()?.ok()?;
    if spec.asset_class != AssetClass::Forex
        || !spec.base_currency.as_deref().is_some_and(|v| v.eq_ignore_ascii_case(&base))
        || !spec.quote_currency.eq_ignore_ascii_case(&quote_currency)
        || spec.validate().is_err() {
        return None;
    }
    let quote = tokio::time::timeout(
        PROVIDER_TIMEOUT,
        adapter.latest_quote(&owner_uid, &account_id, &instrument_id),
    ).await.ok()?.ok()?;
    if quote.execution_price(OrderSide::Buy).is_err()
        || quote.execution_price(OrderSide::Sell).is_err()
        || quote.broker_id != broker_id
        || quote.account_id != account_id
        || quote.instrument_id != instrument_id {
        return None;
    }
    // Measure freshness after the provider call completes, not before it starts.
    let now_ms = chrono::Utc::now().timestamp_millis();
    let age_ms = now_ms.saturating_sub(quote.observed_at_ms);
    if !(0..=MAX_QUOTE_AGE_MS).contains(&age_ms) { return None; }
    let midpoint = (quote.bid + quote.ask) / Decimal::from(2u32);
    if midpoint <= Decimal::ZERO { return None; }
    let spread_bps = (quote.ask - quote.bid)
        .checked_mul(Decimal::from(10_000u32))
        .and_then(|value| value.checked_div(midpoint))?;
    if spread_bps < Decimal::ZERO { return None; }
    let item = json!({
        "broker_id": broker_id,
        "account_id": account_id,
        "instrument_id": instrument_id,
        "broker_symbol": spec.broker_symbol,
        "asset_class": "forex",
        "base_currency": base,
        "quote_currency": quote_currency,
        "bid": quote.bid.to_string(),
        "ask": quote.ask.to_string(),
        "spread_bps": spread_bps.to_string(),
        "quote_age_ms": age_ms,
        "quote_observed_at_ms": quote.observed_at_ms,
        "quote_ready": true,
        "account_healthy": true,
        "market_order_supported": true,
        "native_protective_orders": true,
        "execution_authorized": false
    });
    Some((spread_bps, age_ms, item))
}

pub(super) async fn preview(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<ForexRouteQuery>,
) -> Result<Json<Value>, StatusCode> {
    let owner_uid = authenticated_owner_uid(&state, &headers).await?;
    let raw_symbol = query.symbol.unwrap_or_default();
    let (instrument_id, base, quote_currency) = normalize_pair(&raw_symbol)?;
    let options = FindOptions::builder()
        .limit(MAX_ACCOUNTS)
        .sort(doc! {"broker_id": 1, "account_id": 1})
        .build();
    let mut cursor = state.broker_accounts.find(doc! {
        "owner_uid": &owner_uid,
        "account_type": "live",
        "status": "active",
        "trading_enabled": true
    }, options).await.map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;

    let mut tasks = Vec::new();
    let mut checked_accounts = 0usize;
    let mut unavailable_accounts = 0usize;
    while let Some(account) = cursor.try_next().await.map_err(|_| StatusCode::SERVICE_UNAVAILABLE)? {
        let broker_id = match account.get_str("broker_id") {
            Ok(value) if !value.trim().is_empty() => value.to_ascii_lowercase(),
            _ => { unavailable_accounts += 1; continue; }
        };
        let account_id = match account.get_str("account_id") {
            Ok(value) if !value.trim().is_empty() => value.to_owned(),
            _ => { unavailable_accounts += 1; continue; }
        };
        checked_accounts += 1;
        let adapter = match state.broker_registry.resolve(&broker_id) {
            Ok(adapter) => adapter,
            Err(_) => { unavailable_accounts += 1; continue; }
        };
        tasks.push(inspect_candidate(
            adapter, owner_uid.clone(), broker_id, account_id, instrument_id.clone(),
            base.clone(), quote_currency.clone(),
        ));
    }

    let results = join_all(tasks).await;
    let mut candidates: Vec<(Decimal, i64, Value)> = Vec::new();
    for result in results {
        if let Some(candidate) = result { candidates.push(candidate); }
        else { unavailable_accounts += 1; }
    }
    candidates.sort_by(|a,b| a.0.cmp(&b.0).then_with(||a.1.cmp(&b.1)));
    let routes: Vec<Value> = candidates.iter().map(|(_,_,item)| item.clone()).collect();
    let best_route = routes.first().cloned();
    Ok(Json(json!({
        "instrument_id": instrument_id,
        "symbol": format!("{base}/{quote_currency}"),
        "routing_policy": "lowest_spread_then_freshest_quote",
        "quote_max_age_ms": MAX_QUOTE_AGE_MS,
        "checked_accounts": checked_accounts,
        "unavailable_accounts": unavailable_accounts,
        "candidate_count": routes.len(),
        "best_route": best_route,
        "routes": routes,
        "dispatch_started": false,
        "execution_authorized": false,
        "note": "Quote discovery only. Order submission still requires the separate authenticated order, wallet, risk, kill-switch and broker-adapter gates."
    })))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn normalizes_slash_and_compact_currency_pairs() {
        assert_eq!(normalize_pair("eur/usd").unwrap(), ("FX:EURUSD".into(), "EUR".into(), "USD".into()));
        assert_eq!(normalize_pair("GBPJPY").unwrap(), ("FX:GBPJPY".into(), "GBP".into(), "JPY".into()));
        assert_eq!(normalize_pair("aud_usd").unwrap(), ("FX:AUDUSD".into(), "AUD".into(), "USD".into()));
    }
    #[test]
    fn rejects_invalid_or_identical_currency_pairs() {
        assert_eq!(normalize_pair("EUR").unwrap_err(), StatusCode::BAD_REQUEST);
        assert_eq!(normalize_pair("EUR/EUR").unwrap_err(), StatusCode::BAD_REQUEST);
        assert_eq!(normalize_pair("EUR-USD").unwrap_err(), StatusCode::BAD_REQUEST);
    }
}
