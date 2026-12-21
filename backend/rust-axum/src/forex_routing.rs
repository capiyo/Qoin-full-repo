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
    let normalized = raw.trim().to_ascii_uppercase();
    let pair = normalized.strip_prefix("FX:").unwrap_or(&normalized);
    let compact = pair.replace('/', "").replace('_', "");
    if compact.len() != 6 || !compact.bytes().all(|b| b.is_ascii_uppercase())
        || compact[0..3] == compact[3..6] {
        return Err(StatusCode::BAD_REQUEST);
    }
    let base = compact[0..3].to_owned();
    let quote = compact[3..6].to_owned();
    Ok((format!("FX:{compact}"), base, quote))
}

fn quote_age_ms(observed_at_ms: i64, now_ms: i64) -> Option<i64> {
    let age_ms = now_ms.saturating_sub(observed_at_ms);
    (0..=MAX_QUOTE_AGE_MS).contains(&age_ms).then_some(age_ms)
}

fn account_snapshot_eligible(
    account: &crate::broker_contract::BrokerAccountSnapshot,
    broker_id: &str,
    account_id: &str,
) -> bool {
    account.broker_id.eq_ignore_ascii_case(broker_id)
        && account.account_id == account_id
        && account.trading_enabled
        && account.validate().is_ok()
}

fn fx_capabilities_eligible(capabilities: &crate::broker_contract::BrokerCapabilities) -> bool {
    capabilities.market_orders && capabilities.native_protective_orders
}

fn fx_instrument_matches(
    asset_class: AssetClass,
    spec_base: Option<&str>,
    spec_quote: &str,
    base: &str,
    quote_currency: &str,
) -> bool {
    asset_class == AssetClass::Forex
        && spec_base.is_some_and(|value| value.eq_ignore_ascii_case(base))
        && spec_quote.eq_ignore_ascii_case(quote_currency)
}

fn fx_spec_eligible(
    spec: &crate::broker_contract::InstrumentSpec,
    broker_id: &str,
    instrument_id: &str,
    base: &str,
    quote_currency: &str,
) -> bool {
    spec.broker_id.eq_ignore_ascii_case(broker_id)
        && spec.instrument_id == instrument_id
        && fx_instrument_matches(spec.asset_class, spec.base_currency.as_deref(), &spec.quote_currency, base, quote_currency)
        && spec.validate().is_ok()
}

fn quote_spread_bps(bid: Decimal, ask: Decimal) -> Option<Decimal> {
    if bid <= Decimal::ZERO || ask < bid { return None; }
    let midpoint = bid.checked_add(ask)?.checked_div(Decimal::from(2u32))?;
    if midpoint <= Decimal::ZERO { return None; }
    let spread = ask.checked_sub(bid)?
        .checked_mul(Decimal::from(10_000u32))?
        .checked_div(midpoint)?;
    (spread >= Decimal::ZERO).then_some(spread)
}

fn sort_candidates(candidates: &mut [(Decimal, i64, Value)]) {
    candidates.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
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
    if !account_snapshot_eligible(&account, &broker_id, &account_id)
        || !fx_capabilities_eligible(&capabilities) {
        return None;
    }
    let spec = tokio::time::timeout(
        PROVIDER_TIMEOUT,
        adapter.instrument_spec(&owner_uid, &account_id, &instrument_id),
    ).await.ok()?.ok()?;
    if !fx_spec_eligible(&spec, &broker_id, &instrument_id, &base, &quote_currency) {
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
    let age_ms = quote_age_ms(quote.observed_at_ms, now_ms)?;
    let spread_bps = quote_spread_bps(quote.bid, quote.ask)?;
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

async fn build_preview(
    owner_uid: &str,
    raw_symbol: &str,
    accounts: Vec<mongodb::bson::Document>,
    registry: &crate::broker_contract::BrokerRegistry,
) -> Result<Value, StatusCode> {
    let (instrument_id, base, quote_currency) = normalize_pair(raw_symbol)?;
    let mut tasks = Vec::new();
    let mut checked_accounts = 0usize;
    let mut unavailable_accounts = 0usize;
    for account in accounts {
        let broker_id = match account.get_str("broker_id") {
            Ok(value) if !value.trim().is_empty() => value.to_ascii_lowercase(),
            _ => { unavailable_accounts += 1; continue; }
        };
        let account_id = match account.get_str("account_id") {
            Ok(value) if !value.trim().is_empty() => value.to_owned(),
            _ => { unavailable_accounts += 1; continue; }
        };
        checked_accounts += 1;
        let adapter = match registry.resolve(&broker_id) {
            Ok(adapter) => adapter,
            Err(_) => { unavailable_accounts += 1; continue; }
        };
        tasks.push(inspect_candidate(
            adapter, owner_uid.to_owned(), broker_id, account_id, instrument_id.clone(),
            base.clone(), quote_currency.clone(),
        ));
    }

    let results = join_all(tasks).await;
    let mut candidates: Vec<(Decimal, i64, Value)> = Vec::new();
    for result in results {
        if let Some(candidate) = result { candidates.push(candidate); }
        else { unavailable_accounts += 1; }
    }
    sort_candidates(&mut candidates);
    let routes: Vec<Value> = candidates.iter().map(|(_, _, item)| item.clone()).collect();
    let best_route = routes.first().cloned();
    Ok(json!({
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
    }))
}

pub(super) async fn preview(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<ForexRouteQuery>,
) -> Result<Json<Value>, StatusCode> {
    let owner_uid = authenticated_owner_uid(&state, &headers).await?;
    let raw_symbol = query.symbol.unwrap_or_default();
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
    let mut accounts = Vec::new();
    while let Some(account) = cursor.try_next().await.map_err(|_| StatusCode::SERVICE_UNAVAILABLE)? {
        accounts.push(account);
    }
    let result = build_preview(&owner_uid, &raw_symbol, accounts, &state.broker_registry).await?;
    Ok(Json(result))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_stale_and_future_quotes() {
        let now = 1_000_000;
        assert_eq!(quote_age_ms(now - 5_000, now), Some(5_000));
        assert_eq!(quote_age_ms(now - 5_001, now), None);
        assert_eq!(quote_age_ms(now + 1, now), None);
    }

    #[test]
    fn rejects_unsupported_instrument_classes_and_currency_mismatches() {
        assert!(fx_instrument_matches(AssetClass::Forex, Some("EUR"), "USD", "EUR", "USD"));
        assert!(!fx_instrument_matches(AssetClass::Equity, Some("EUR"), "USD", "EUR", "USD"));
        assert!(!fx_instrument_matches(AssetClass::Forex, Some("GBP"), "USD", "EUR", "USD"));
        assert!(!fx_instrument_matches(AssetClass::Forex, Some("EUR"), "GBP", "EUR", "USD"));
        assert!(!fx_instrument_matches(AssetClass::Forex, None, "USD", "EUR", "USD"));
    }

    #[test]
    fn rejects_invalid_quotes_and_computes_nonnegative_spread() {
        let spread = quote_spread_bps(Decimal::new(10800, 4), Decimal::new(10802, 4)).expect("valid spread");
        assert!(spread > Decimal::ONE && spread < Decimal::from(2u32));
        assert_eq!(quote_spread_bps(Decimal::ZERO, Decimal::ZERO), None);
        assert_eq!(quote_spread_bps(Decimal::ONE, Decimal::ZERO), None);
    }

    #[test]
    fn unhealthy_or_mismatched_accounts_are_rejected() {
        let account = crate::broker_contract::BrokerAccountSnapshot {
            broker_id: "test-fx".into(),
            account_id: "account-1".into(),
            account_currency: "USD".into(),
            balance: None,
            account_healthy: true,
            trading_enabled: true,
            equity: Decimal::from(1000u32),
            available_margin: Decimal::from(800u32),
            gross_exposure: Decimal::ZERO,
            daily_realized_pnl: Decimal::ZERO,
            daily_unrealized_pnl: Decimal::ZERO,
            open_positions: 0,
            pending_orders: 0,
            observed_at_ms: 1,
        };
        assert!(account_snapshot_eligible(&account, "test-fx", "account-1"));
        let mut unhealthy = account.clone();
        unhealthy.account_healthy = false;
        assert!(!account_snapshot_eligible(&unhealthy, "test-fx", "account-1"));
        let mut disabled = account.clone();
        disabled.trading_enabled = false;
        assert!(!account_snapshot_eligible(&disabled, "test-fx", "account-1"));
        assert!(!account_snapshot_eligible(&account, "other-fx", "account-1"));
        assert!(!account_snapshot_eligible(&account, "test-fx", "other-account"));
    }

    #[test]
    fn unknown_broker_is_not_treated_as_a_route_candidate() {
        let registry = crate::broker_contract::BrokerRegistry::default();
        assert!(registry.resolve("unregistered-fx-provider").is_err());
    }

    struct AccountFailureAdapter;

    #[async_trait::async_trait]
    impl BrokerAdapter for AccountFailureAdapter {
        fn broker_id(&self) -> &'static str { "account-failure" }

        async fn capabilities(
            &self, _owner_uid: &str, _account_id: &str, _instrument_id: &str,
        ) -> Result<crate::broker_contract::BrokerCapabilities, crate::broker_contract::ContractError> {
            Ok(crate::broker_contract::BrokerCapabilities {
                market_orders: true, limit_orders: true, stop_orders: true,
                stop_limit_orders: true, native_protective_orders: true,
                amend_orders: false, cancel_orders: true, fractional_quantity: true,
                streaming_execution_reports: false,
                position_inventory: false, close_positions: false, partial_close_positions: false,
                position_protection: false, execution_history: false, commission_schedule: false,
                order_reconciliation: false, position_reconciliation: false, financing_costs: false, account_discovery: false, account_snapshots: false, instrument_discovery: false, instrument_specifications: false, internal_account_transfers: false, wallet_to_broker_funding: false, broker_to_wallet_withdrawals: false,
            })
        }

        async fn account_snapshot(
            &self, _owner_uid: &str, _account_id: &str,
        ) -> Result<crate::broker_contract::BrokerAccountSnapshot, crate::broker_contract::ContractError> {
            Err(crate::broker_contract::ContractError::Broker("account API unavailable".into()))
        }

        async fn instrument_spec(
            &self, _owner_uid: &str, _account_id: &str, _instrument_id: &str,
        ) -> Result<crate::broker_contract::InstrumentSpec, crate::broker_contract::ContractError> {
            Err(crate::broker_contract::ContractError::Unsupported("not reached".into()))
        }

        async fn latest_quote(
            &self, _owner_uid: &str, _account_id: &str, _instrument_id: &str,
        ) -> Result<crate::broker_contract::BrokerQuote, crate::broker_contract::ContractError> {
            Err(crate::broker_contract::ContractError::Unsupported("not reached".into()))
        }

        async fn required_margin_account_currency(
            &self, _owner_uid: &str, _order: &crate::broker_contract::NormalizedOrder, _reference_price: Decimal,
        ) -> Result<Decimal, crate::broker_contract::ContractError> {
            Err(crate::broker_contract::ContractError::Unsupported("not supported".into()))
        }

        async fn submit_order(
            &self, _owner_uid: &str, _order: crate::broker_contract::NormalizedOrder, _protective_stop_price: Option<Decimal>,
        ) -> Result<crate::broker_contract::BrokerOrderReceipt, crate::broker_contract::ContractError> {
            Err(crate::broker_contract::ContractError::Unsupported("not supported".into()))
        }

        async fn order_status(
            &self, _owner_uid: &str, _account_id: &str, _broker_order_id: &str,
        ) -> Result<crate::broker_contract::BrokerOrderReceipt, crate::broker_contract::ContractError> {
            Err(crate::broker_contract::ContractError::Unsupported("not supported".into()))
        }

        async fn cancel_order(
            &self, _owner_uid: &str, _account_id: &str, _broker_order_id: &str,
        ) -> Result<crate::broker_contract::BrokerOrderReceipt, crate::broker_contract::ContractError> {
            Err(crate::broker_contract::ContractError::Unsupported("not supported".into()))
        }
    }

    #[tokio::test]
    async fn provider_account_api_failure_excludes_route_candidate() {
        let result = inspect_candidate(
            Arc::new(AccountFailureAdapter), "owner".into(), "account-failure".into(),
            "account-1".into(), "FX:EURUSD".into(), "EUR".into(), "USD".into(),
        ).await;
        assert!(result.is_none());
    }

    #[tokio::test]
    async fn healthy_fresh_fx_provider_returns_a_preview_only_candidate() {
        let registry = crate::broker_mock::mock_registry().expect("isolated mock registry");
        let adapter = registry.resolve("pepperstone_mock").expect("fresh FX adapter");
        let candidate = inspect_candidate(
            adapter, "owner".into(), "pepperstone_mock".into(), "account-1".into(),
            "FX:EURUSD".into(), "EUR".into(), "USD".into(),
        ).await.expect("eligible quote candidate");
        assert_eq!(candidate.2["broker_id"], "pepperstone_mock");
        assert_eq!(candidate.2["instrument_id"], "FX:EURUSD");
        assert_eq!(candidate.2["quote_ready"], true);
        assert_eq!(candidate.2["execution_authorized"], false);
        assert!(candidate.1 <= MAX_QUOTE_AGE_MS);
        assert!(candidate.0 > Decimal::ZERO);
    }

    #[tokio::test]
    async fn provider_instrument_identity_and_currency_must_match_request() {
        let registry = crate::broker_mock::mock_registry().expect("isolated mock registry");
        let adapter = registry.resolve("pepperstone_mock").expect("FX adapter");
        let spec = adapter.instrument_spec("owner", "account-1", "FX:EURUSD").await.expect("FX spec");
        assert!(fx_spec_eligible(&spec, "pepperstone_mock", "FX:EURUSD", "EUR", "USD"));
        assert!(!fx_spec_eligible(&spec, "other-broker", "FX:EURUSD", "EUR", "USD"));
        assert!(!fx_spec_eligible(&spec, "pepperstone_mock", "FX:GBPUSD", "EUR", "USD"));
        assert!(!fx_spec_eligible(&spec, "pepperstone_mock", "FX:EURUSD", "GBP", "USD"));
    }

    #[test]
    fn native_protective_order_support_is_required_for_candidate_eligibility() {
        let capabilities = crate::broker_contract::BrokerCapabilities {
            market_orders: true, limit_orders: true, stop_orders: true,
            stop_limit_orders: true, native_protective_orders: true,
            amend_orders: false, cancel_orders: true, fractional_quantity: true,
            streaming_execution_reports: false,
            position_inventory: false, close_positions: false, partial_close_positions: false,
            position_protection: false, execution_history: false, commission_schedule: false,
            order_reconciliation: false, position_reconciliation: false, financing_costs: false, account_discovery: false, account_snapshots: false, instrument_discovery: false, instrument_specifications: false, internal_account_transfers: false, wallet_to_broker_funding: false, broker_to_wallet_withdrawals: false,
        };
        assert!(fx_capabilities_eligible(&capabilities));
        let mut unsupported = capabilities;
        unsupported.native_protective_orders = false;
        assert!(!fx_capabilities_eligible(&unsupported));
        unsupported.native_protective_orders = true;
        unsupported.market_orders = false;
        assert!(!fx_capabilities_eligible(&unsupported));
    }

    #[tokio::test]
    async fn stale_mock_quote_is_excluded_after_provider_response() {
        let registry = crate::broker_mock::mock_registry().expect("isolated mock registry");
        let adapter = registry.resolve("pepperstone_stale_mock").expect("stale FX adapter");
        let result = inspect_candidate(
            adapter, "owner".into(), "pepperstone_stale_mock".into(), "account-1".into(),
            "FX:EURUSD".into(), "EUR".into(), "USD".into(),
        ).await;
        assert!(result.is_none());
    }

    #[tokio::test]
    async fn mock_account_api_failure_is_excluded_from_route_candidates() {
        let registry = crate::broker_mock::mock_registry().expect("isolated mock registry");
        let adapter = registry.resolve("account_failure_mock").expect("account failure adapter");
        let result = inspect_candidate(
            adapter, "owner".into(), "account_failure_mock".into(), "account-1".into(),
            "FX:EURUSD".into(), "EUR".into(), "USD".into(),
        ).await;
        assert!(result.is_none());
    }

    #[tokio::test]
    async fn equity_adapter_is_not_accepted_as_a_forex_route() {
        let registry = crate::broker_mock::mock_registry().expect("isolated mock registry");
        let adapter = registry.resolve("interactive_brokers_mock").expect("equity adapter");
        let result = inspect_candidate(
            adapter, "owner".into(), "interactive_brokers_mock".into(), "account-1".into(),
            "FX:EURUSD".into(), "EUR".into(), "USD".into(),
        ).await;
        assert!(result.is_none());
    }

    #[test]
    fn routes_rank_by_lowest_spread_then_freshest_quote() {
        let mut candidates = vec![
            (Decimal::from(2u32), 10, json!({"id":"wide"})),
            (Decimal::ONE, 20, json!({"id":"older"})),
            (Decimal::ONE, 5, json!({"id":"fresher"})),
        ];
        sort_candidates(&mut candidates);
        assert_eq!(candidates[0].2["id"], "fresher");
        assert_eq!(candidates[1].2["id"], "older");
        assert_eq!(candidates[2].2["id"], "wide");
    }

    #[test]
    fn normalizes_slash_and_compact_currency_pairs() {
        assert_eq!(normalize_pair("eur/usd").unwrap(), ("FX:EURUSD".into(), "EUR".into(), "USD".into()));
        assert_eq!(normalize_pair("GBPJPY").unwrap(), ("FX:GBPJPY".into(), "GBP".into(), "JPY".into()));
        assert_eq!(normalize_pair("aud_usd").unwrap(), ("FX:AUDUSD".into(), "AUD".into(), "USD".into()));
        assert_eq!(normalize_pair("fx:EURUSD").unwrap(), ("FX:EURUSD".into(), "EUR".into(), "USD".into()));
        assert_eq!(normalize_pair("FX:EUR/USD").unwrap(), ("FX:EURUSD".into(), "EUR".into(), "USD".into()));
    }
    #[test]
    fn rejects_invalid_or_identical_currency_pairs() {
        assert_eq!(normalize_pair("EUR").unwrap_err(), StatusCode::BAD_REQUEST);
        assert_eq!(normalize_pair("EUR/EUR").unwrap_err(), StatusCode::BAD_REQUEST);
        assert_eq!(normalize_pair("EUR-USD").unwrap_err(), StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn preview_pipeline_keeps_only_fresh_supported_healthy_fx_accounts() {
        use mongodb::bson::doc;
        let registry = crate::broker_mock::mock_registry().expect("isolated mock registry");
        let accounts = vec![
            doc! {"broker_id":"pepperstone_mock", "account_id":"fresh-account"},
            doc! {"broker_id":"oanda_mock", "account_id":"oanda-account"},
            doc! {"broker_id":"pepperstone_stale_mock", "account_id":"stale-account"},
            doc! {"broker_id":"account_failure_mock", "account_id":"failure-account"},
            doc! {"broker_id":"interactive_brokers_mock", "account_id":"equity-account"},
            doc! {"broker_id":"provider_not_configured", "account_id":"unknown-account"},
        ];
        let result = build_preview("test-owner", "EURUSD", accounts, &registry)
            .await.expect("route preview");
        assert_eq!(result["instrument_id"], "FX:EURUSD");
        assert_eq!(result["checked_accounts"], 6);
        assert_eq!(result["unavailable_accounts"], 4);
        assert_eq!(result["candidate_count"], 2);
        assert_eq!(result["routes"][0]["broker_id"], "pepperstone_mock");
        assert_eq!(result["routes"][1]["broker_id"], "oanda_mock");
        assert_eq!(result["dispatch_started"], false);
        assert_eq!(result["execution_authorized"], false);
        assert_eq!(result["routes"][0]["quote_ready"], true);
    }

    #[tokio::test]
    async fn preview_pipeline_rejects_unsupported_pairs_before_provider_calls() {
        let registry = crate::broker_mock::mock_registry().expect("isolated mock registry");
        let accounts = vec![mongodb::bson::doc! {
            "broker_id":"pepperstone_mock", "account_id":"fresh-account"
        }];
        assert_eq!(
            build_preview("test-owner", "EUR", accounts, &registry).await.unwrap_err(),
            StatusCode::BAD_REQUEST
        );
    }
}
