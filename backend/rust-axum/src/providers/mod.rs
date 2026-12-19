//! Provider-neutral capability catalogue and startup configuration policy.
//!
//! Provider-specific implementations live below this module. Descriptors are
//! metadata only: a provider is never live-ready merely because it is listed.

use crate::{broker_contract::AssetClass, broker_env::BrokerEnvironment};
use axum::Json;
use serde::Serialize;

pub mod binance_usdm;
pub mod alpaca;
pub mod exness;
pub mod binance_spot;
pub mod binance_coinm;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ProviderDescriptor {
    pub id: &'static str,
    pub display_name: &'static str,
    pub asset_classes: &'static [AssetClass],
    pub requires_account: bool,
    pub live_ready: bool,
    pub historical: bool,
    /// Maximum events accepted by the historical stream. None when history is unsupported.
    pub historical_max_events: Option<u64>,
    /// Human-readable historical source mode, owned by the backend catalogue.
    pub historical_data_mode: Option<&'static str>,
    /// Whether historical access requires a linked user account (distinct from provider credentials).
    pub historical_requires_account: bool,
    pub live: bool,
}

const CRYPTO_SPOT: &[AssetClass] = &[AssetClass::Crypto];
const CRYPTO_DERIVATIVES: &[AssetClass] = &[AssetClass::Crypto, AssetClass::Derivative];
const FOREX: &[AssetClass] = &[AssetClass::Forex];
const EQUITIES: &[AssetClass] = &[AssetClass::Equity, AssetClass::Etf];
const MULTI_ASSET: &[AssetClass] = &[AssetClass::Forex, AssetClass::Equity, AssetClass::Etf, AssetClass::Commodity, AssetClass::Index];

/// The single provider metadata registry. Capability flags describe verified
/// code in this repository, not marketing claims or account availability.
pub static PROVIDERS: &[ProviderDescriptor] = &[
    ProviderDescriptor { id: "binance_spot", display_name: "Binance Spot", asset_classes: CRYPTO_SPOT, requires_account: true, live_ready: false, historical: true, historical_max_events: Some(1_000_000), historical_data_mode: Some("Aggregate trades"), historical_requires_account: false, live: false },
    ProviderDescriptor { id: "binance_usdm", display_name: "Binance USD-M", asset_classes: CRYPTO_DERIVATIVES, requires_account: true, live_ready: false, historical: true, historical_max_events: Some(1_000_000), historical_data_mode: Some("Trade-level aggregate trades"), historical_requires_account: false, live: false },
    ProviderDescriptor { id: "binance_coinm", display_name: "Binance COIN-M", asset_classes: CRYPTO_DERIVATIVES, requires_account: true, live_ready: false, historical: true, historical_max_events: Some(1_000_000), historical_data_mode: Some("Inverse-contract aggregate trades with base-asset settlement"), historical_requires_account: false, live: false },
    ProviderDescriptor { id: "coinbase_advanced_trade", display_name: "Coinbase Advanced Trade", asset_classes: CRYPTO_SPOT, requires_account: true, live_ready: false, historical: false, historical_max_events: None, historical_data_mode: None, historical_requires_account: false, live: false },
    ProviderDescriptor { id: "kraken_spot", display_name: "Kraken Spot", asset_classes: CRYPTO_SPOT, requires_account: true, live_ready: false, historical: false, historical_max_events: None, historical_data_mode: None, historical_requires_account: false, live: false },
    ProviderDescriptor { id: "bybit", display_name: "Bybit", asset_classes: CRYPTO_DERIVATIVES, requires_account: true, live_ready: false, historical: false, historical_max_events: None, historical_data_mode: None, historical_requires_account: false, live: false },
    ProviderDescriptor { id: "okx", display_name: "OKX", asset_classes: CRYPTO_DERIVATIVES, requires_account: true, live_ready: false, historical: false, historical_max_events: None, historical_data_mode: None, historical_requires_account: false, live: false },
    ProviderDescriptor { id: "bitget", display_name: "Bitget", asset_classes: CRYPTO_DERIVATIVES, requires_account: true, live_ready: false, historical: false, historical_max_events: None, historical_data_mode: None, historical_requires_account: false, live: false },
    ProviderDescriptor { id: "gate_io", display_name: "Gate.io", asset_classes: CRYPTO_DERIVATIVES, requires_account: true, live_ready: false, historical: false, historical_max_events: None, historical_data_mode: None, historical_requires_account: false, live: false },
    ProviderDescriptor { id: "kucoin", display_name: "KuCoin", asset_classes: CRYPTO_SPOT, requires_account: true, live_ready: false, historical: false, historical_max_events: None, historical_data_mode: None, historical_requires_account: false, live: false },
    ProviderDescriptor { id: "deribit", display_name: "Deribit", asset_classes: CRYPTO_DERIVATIVES, requires_account: true, live_ready: false, historical: false, historical_max_events: None, historical_data_mode: None, historical_requires_account: false, live: false },
    ProviderDescriptor { id: "hyperliquid", display_name: "Hyperliquid", asset_classes: CRYPTO_DERIVATIVES, requires_account: true, live_ready: false, historical: false, historical_max_events: None, historical_data_mode: None, historical_requires_account: false, live: false },
    ProviderDescriptor { id: "oanda", display_name: "OANDA", asset_classes: FOREX, requires_account: true, live_ready: false, historical: false, historical_max_events: None, historical_data_mode: None, historical_requires_account: false, live: false },
    ProviderDescriptor { id: "ig", display_name: "IG", asset_classes: MULTI_ASSET, requires_account: true, live_ready: false, historical: false, historical_max_events: None, historical_data_mode: None, historical_requires_account: false, live: false },
    ProviderDescriptor { id: "fxcm", display_name: "FXCM", asset_classes: FOREX, requires_account: true, live_ready: false, historical: false, historical_max_events: None, historical_data_mode: None, historical_requires_account: false, live: false },
    ProviderDescriptor { id: "capital_com", display_name: "Capital.com", asset_classes: MULTI_ASSET, requires_account: true, live_ready: false, historical: false, historical_max_events: None, historical_data_mode: None, historical_requires_account: false, live: false },
    ProviderDescriptor { id: "deriv", display_name: "Deriv", asset_classes: MULTI_ASSET, requires_account: true, live_ready: false, historical: false, historical_max_events: None, historical_data_mode: None, historical_requires_account: false, live: false },
    ProviderDescriptor { id: "xtb", display_name: "XTB", asset_classes: MULTI_ASSET, requires_account: true, live_ready: false, historical: false, historical_max_events: None, historical_data_mode: None, historical_requires_account: false, live: false },
    ProviderDescriptor { id: "ctrader", display_name: "cTrader Open API", asset_classes: MULTI_ASSET, requires_account: true, live_ready: false, historical: false, historical_max_events: None, historical_data_mode: None, historical_requires_account: false, live: false },
    ProviderDescriptor { id: "forex_com", display_name: "FOREX.com", asset_classes: FOREX, requires_account: true, live_ready: false, historical: false, historical_max_events: None, historical_data_mode: None, historical_requires_account: false, live: false },
    ProviderDescriptor { id: "cmc_markets", display_name: "CMC Markets", asset_classes: MULTI_ASSET, requires_account: true, live_ready: false, historical: false, historical_max_events: None, historical_data_mode: None, historical_requires_account: false, live: false },
    ProviderDescriptor { id: "exness", display_name: "Exness", asset_classes: FOREX, requires_account: true, live_ready: false, historical: true, historical_max_events: Some(250_000), historical_data_mode: Some("Provider candle history"), historical_requires_account: true, live: false },
    ProviderDescriptor { id: "alpaca", display_name: "Alpaca", asset_classes: EQUITIES, requires_account: true, live_ready: false, historical: true, historical_max_events: Some(1_000_000), historical_data_mode: Some("Five-minute OHLCV bars (proxy observations)"), historical_requires_account: false, live: false },
];


/// Publicly serializable historical provider catalogue. Capability metadata is
/// sourced exclusively from the provider registry; unsupported providers remain
/// visible with historical=false so clients can explain their availability.
/// Provider-neutral historical replay entry point. The provider identifier is
/// removed before deserializing the provider-specific request, so adapters retain
/// their existing strict request contracts and validation.
pub async fn run_backtest(
    axum::extract::State(state): axum::extract::State<crate::models::AppState>,
    headers: axum::http::HeaderMap,
    axum::Json(mut input): axum::Json<serde_json::Value>,
) -> axum::response::Response {
    use axum::response::IntoResponse;
    let provider = input.get("provider").and_then(serde_json::Value::as_str)
        .map(str::trim).map(str::to_ascii_lowercase);
    let Some(provider) = provider.filter(|value| !value.is_empty()) else {
        return (axum::http::StatusCode::BAD_REQUEST, axum::Json(serde_json::json!({
            "error":"provider is required and must identify a historical provider"
        }))).into_response();
    };
    if !descriptor(&provider).is_some_and(|descriptor| descriptor.historical) {
        return (axum::http::StatusCode::UNPROCESSABLE_ENTITY, axum::Json(serde_json::json!({
            "error":"provider does not currently support historical backtesting",
            "provider":provider
        }))).into_response();
    }
    if let Some(object) = input.as_object_mut() { object.remove("provider"); }
    dispatch_backtest_provider(state, headers, &provider, input).await
}

/// Single backend dispatch point shared by synchronous requests and autonomous sessions.
pub(crate) async fn dispatch_backtest_provider(
    state: crate::models::AppState,
    headers: axum::http::HeaderMap,
    provider: &str,
    input: serde_json::Value,
) -> axum::response::Response {
    use axum::response::IntoResponse;
    match provider.trim().to_ascii_lowercase().as_str() {
        "alpaca" => match serde_json::from_value::<crate::providers::alpaca::historical_stream::AlpacaStatePacedBacktestRequest>(input) {
            Ok(request) => crate::providers::alpaca::historical_stream::run_alpaca_state_paced_backtest(
                axum::extract::State(state), headers, axum::Json(request),
            ).await.into_response(),
            Err(error) => (axum::http::StatusCode::BAD_REQUEST, axum::Json(serde_json::json!({
                "error":"invalid Alpaca backtest request", "details":error.to_string()
            }))).into_response(),
        },
        "exness" => match serde_json::from_value::<crate::providers::exness::historical_stream::ExnessStatePacedBacktestRequest>(input) {
            Ok(request) => crate::providers::exness::historical_stream::run_exness_state_paced_backtest(
                axum::extract::State(state), headers, axum::Json(request),
            ).await.into_response(),
            Err(error) => (axum::http::StatusCode::BAD_REQUEST, axum::Json(serde_json::json!({
                "error":"invalid Exness backtest request", "details":error.to_string()
            }))).into_response(),
        },
        "binance_usdm" => match serde_json::from_value::<crate::providers::binance_usdm::historical_stream::BinanceUsdMStatePacedBacktestRequest>(input) {
            Ok(request) => crate::providers::binance_usdm::historical_stream::run_binance_usdm_state_paced_backtest(
                axum::extract::State(state), headers, axum::Json(request),
            ).await.into_response(),
            Err(error) => (axum::http::StatusCode::BAD_REQUEST, axum::Json(serde_json::json!({
                "error":"invalid Binance USD-M backtest request", "details":error.to_string()
            }))).into_response(),
        },
        "binance_spot" => match serde_json::from_value::<crate::providers::binance_spot::config::BinanceSpotStatePacedBacktestRequest>(input) {
            Ok(request) => crate::providers::binance_spot::historical_stream::run_binance_spot_state_paced_backtest(
                axum::extract::State(state), headers, axum::Json(request),
            ).await.into_response(),
            Err(error) => (axum::http::StatusCode::BAD_REQUEST, axum::Json(serde_json::json!({
                "error":"invalid Binance Spot backtest request", "details":error.to_string()
            }))).into_response(),
        },
        "binance_coinm" => match serde_json::from_value::<crate::providers::binance_coinm::config::BinanceCoinMStatePacedBacktestRequest>(input) {
            Ok(request) => crate::providers::binance_coinm::historical_stream::run_binance_coinm_state_paced_backtest(
                axum::extract::State(state), headers, axum::Json(request),
            ).await.into_response(),
            Err(error) => (axum::http::StatusCode::BAD_REQUEST, axum::Json(serde_json::json!({
                "error":"invalid Binance COIN-M backtest request", "details":error.to_string()
            }))).into_response(),
        },
        _ => (axum::http::StatusCode::UNPROCESSABLE_ENTITY, axum::Json(serde_json::json!({
            "error":"historical provider has no registered replay handler", "provider":provider
        }))).into_response(),
    }
}

pub async fn backtest_catalogue() -> Json<serde_json::Value> {
    let providers: Vec<_> = PROVIDERS.iter().map(|provider| serde_json::json!({
        "id": provider.id,
        "name": provider.display_name,
        "asset_classes": provider.asset_classes,
        "requires_account": provider.historical_requires_account,
        "max_events": provider.historical_max_events,
        "data_mode": provider.historical_data_mode,
        "historical": provider.historical,
    })).collect();
    Json(serde_json::json!({ "providers": providers, "count": providers.len() }))
}

pub fn descriptor(id: &str) -> Option<&'static ProviderDescriptor> {
    PROVIDERS.iter().find(|provider| provider.id.eq_ignore_ascii_case(id.trim()))
}

/// Credentials or an OAuth client configuration must exist before a concrete
/// adapter is inserted into the runtime registry. Metadata alone never registers it.
pub fn is_configured(id: &str, environment: &BrokerEnvironment) -> bool {
    let Some(provider) = descriptor(id) else { return false; };
    if !provider.requires_account { return true; }
    environment.credentials(provider.id)
        .is_some_and(|credentials| !credentials.account_ids().is_empty())
        || crate::broker_oauth::has_provider(provider.id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn historical_catalogue_limits_match_stream_enforcement() {
        let exness = descriptor("exness").unwrap();
        assert!(exness.historical);
        assert_eq!(exness.historical_max_events, Some(250_000));
        assert_eq!(exness.historical_data_mode, Some("Provider candle history"));
        assert!(exness.historical_requires_account);
        let usdm = descriptor("binance_usdm").unwrap();
        assert_eq!(usdm.historical_max_events, Some(1_000_000));
        assert_eq!(usdm.historical_data_mode, Some("Trade-level aggregate trades"));
        assert!(!usdm.historical_requires_account);
        let coinm = descriptor("binance_coinm").unwrap();
        assert!(coinm.historical);
        assert_eq!(coinm.historical_max_events, Some(1_000_000));
        assert_eq!(coinm.historical_data_mode, Some("Inverse-contract aggregate trades with base-asset settlement"));
        assert!(!coinm.historical_requires_account);
        let alpaca = descriptor("alpaca").unwrap();
        assert!(!alpaca.historical);
        assert_eq!(alpaca.historical_max_events, None);
        assert_eq!(alpaca.historical_data_mode, None);
    }

    #[test]
    fn descriptor_ids_are_unique_and_names_are_nonempty() {
        let mut ids = std::collections::HashSet::new();
        for provider in PROVIDERS {
            assert!(!provider.id.is_empty());
            assert!(!provider.display_name.is_empty());
            assert!(ids.insert(provider.id));
            assert!(provider.requires_account);
        }
    }

    #[test]
    fn providers_are_not_live_ready_without_conformance_evidence() {
        assert!(PROVIDERS.iter().all(|provider| !provider.live_ready && !provider.live));
        assert_eq!(descriptor("BINANCE_USDM").map(|provider| provider.id), Some("binance_usdm"));
        assert_eq!(descriptor("alpaca").map(|provider| provider.live_ready), Some(false));
    }

    #[test]
    fn provider_registry_covers_the_remaining_scaffolds_and_planned_stock_provider() {
        for id in crate::broker_adapter_skeleton::PROVIDER_ADAPTER_IDS {
            assert!(descriptor(id).is_some(), "missing provider descriptor for {id}");
        }
        assert!(descriptor("alpaca").is_some());
        for retired in ["pepperstone", "ic_markets", "hfm", "xm", "fxpesa", "fxtm", "windsor", "ingot_ke", "admirals", "fp_markets", "ava_trade_kenya"] {
            assert!(descriptor(retired).is_none(), "retired bridge provider {retired} remains registered");
        }
    }

    #[test]
    fn default_runtime_registry_is_empty() {
        let registry = crate::broker_contract::BrokerRegistry::default();
        assert!(registry.configured_brokers().unwrap().is_empty());
    }
}
