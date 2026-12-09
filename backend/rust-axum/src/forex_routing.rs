//! Quote-ranked, authenticated FX route discovery. This endpoint never submits orders.
use axum::{extract::{Query, State}, http::{HeaderMap, StatusCode}, Json};
use futures_util::TryStreamExt;
use mongodb::{bson::doc, options::FindOptions};
use rust_decimal::Decimal;
use serde::Deserialize;
use serde_json::{json, Value};
use crate::{
    broker_contract::{AssetClass, OrderSide},
    handlers::authenticated_owner_uid,
    models::AppState,
};

const MAX_ACCOUNTS: i64 = 30;
const MAX_QUOTE_AGE_MS: i64 = 5_000;

#[derive(Debug, Deserialize)]
pub(super) struct ForexRouteQuery {
    pub symbol: Option<String>,
}

fn normalize_pair(raw: &str) -> Result<(String, String, String), StatusCode> {
    let compact = raw.trim().replace('/', "").replace('_', "").to_ascii_uppercase();
    if compact.len() != 6 || !compact.bytes().all(|b| b.is_ascii_uppercase())
        || &compact[0..3] == &compact[3..6] {
        return Err(StatusCode::BAD_REQUEST);
    }
    let base = compact[0..3].to_owned();
    let quote = compact[3..6].to_owned();
    Ok((format!("FX:{compact}"), base, quote))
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

    let now_ms = chrono::Utc::now().timestamp_millis();
    let mut candidates: Vec<(Decimal, i64, Value)> = Vec::new();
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
        let spec = match adapter.instrument_spec(&owner_uid, &account_id, &instrument_id).await {
            Ok(spec) if spec.asset_class == AssetClass::Forex
                && spec.base_currency.as_deref().is_some_and(|v| v.eq_ignore_ascii_case(&base))
                && spec.quote_currency.eq_ignore_ascii_case(&quote_currency)
                && spec.validate().is_ok() => spec,
            _ => { unavailable_accounts += 1; continue; }
        };
        let quote = match adapter.latest_quote(&owner_uid, &account_id, &instrument_id).await {
            Ok(quote) => quote,
            Err(_) => { unavailable_accounts += 1; continue; }
        };
        if quote.execution_price(OrderSide::Buy).is_err()
            || quote.execution_price(OrderSide::Sell).is_err()
            || quote.broker_id != broker_id
            || quote.account_id != account_id
            || quote.instrument_id != instrument_id {
            unavailable_accounts += 1;
            continue;
        }
        let age_ms = now_ms.saturating_sub(quote.observed_at_ms);
        if !(0..=MAX_QUOTE_AGE_MS).contains(&age_ms) {
            unavailable_accounts += 1;
            continue;
        }
        let midpoint = (quote.bid + quote.ask) / Decimal::from(2u32);
        if midpoint <= Decimal::ZERO { unavailable_accounts += 1; continue; }
        let spread_bps = match (quote.ask - quote.bid)
            .checked_mul(Decimal::from(10_000u32))
            .and_then(|value| value.checked_div(midpoint)) {
            Some(value) if value >= Decimal::ZERO => value,
            _ => { unavailable_accounts += 1; continue; }
        };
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
            "execution_authorized": false
        });
        candidates.push((spread_bps, age_ms, item));
    }

    candidates.sort_by(|a,b| a.0.cmp(&b.0).then_with(||a.1.cmp(&b.1)));
    let routes: Vec<Value> = candidates.iter().map(|(_,_,item)| item.clone()).collect();
    let best_route = routes.first().cloned();
    Ok(Json(json!({
        "instrument_id": instrument_id,
        "symbol": format!("{base}/{quote_currency}"),
        "routing_policy": "freshest_valid_quote_then_lowest_spread",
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
