//! Provider-neutral capability catalogue and startup configuration policy.
//!
//! Provider-specific implementations live below this module. Descriptors are
//! metadata only: a provider is never live-ready merely because it is listed.

use crate::{broker_contract::AssetClass, broker_env::BrokerEnvironment};
use axum::{http::{HeaderMap,StatusCode}, response::{IntoResponse,Response}, Json};
use std::{future::Future,pin::Pin};
use serde::Serialize;

pub mod cost_schedule;
pub mod binance_usdm;
pub mod alpaca;
pub mod exness;
pub mod binance_spot;
pub mod binance_coinm;
pub mod binance_options;
pub mod oanda;
pub mod ig;
pub mod ctrader;

/// Runtime capability contract exposed by a concrete provider adapter.
/// The adapter owns the feature list; market profiles cannot manufacture data
/// capabilities. This registry is deliberately limited to implemented adapters.
/// Runtime capability contract for one concrete market-data adapter.
/// Registrations are owned data so an adapter can publish or refresh its
/// supported features without editing a central provider-ID match statement.
#[derive(Clone, Debug)]
struct AdaptiveCapabilityRegistration {
    market_types: std::collections::BTreeSet<String>,
    feature_keys: std::collections::BTreeSet<String>,
}

fn adaptive_capability_registry(
) -> &'static std::sync::RwLock<std::collections::BTreeMap<String, AdaptiveCapabilityRegistration>> {
    static REGISTRY: std::sync::OnceLock<
        std::sync::RwLock<std::collections::BTreeMap<String, AdaptiveCapabilityRegistration>>
    > = std::sync::OnceLock::new();
    REGISTRY.get_or_init(|| {
        let mut registrations = std::collections::BTreeMap::new();
        type BuiltinAdaptiveRegistration = (
            &'static str,
            &'static [&'static str],
            fn() -> &'static [&'static str],
        );
        let builtins: &[BuiltinAdaptiveRegistration] = &[
            ("exness", &["forex"], exness::adaptive_feature_keys),
            ("alpaca", &["stocks"], alpaca::adaptive_feature_keys),
            ("binance_usdm", &["derivatives"], binance_usdm::adaptive_feature_keys),
            ("binance_coinm", &["derivatives"], binance_coinm::adaptive_feature_keys),
            ("binance_options", &["derivatives"], binance_options::adaptive_feature_keys),
            ("binance_spot", &["crypto", "crypto_spot"], binance_spot::adaptive_feature_keys),
        ];
        for (provider_id, market_types, feature_keys) in builtins {
            registrations.insert(
                (*provider_id).to_owned(),
                AdaptiveCapabilityRegistration {
                    market_types: market_types.iter().map(|value| (*value).to_owned()).collect(),
                    feature_keys: feature_keys().iter().map(|value| (*value).to_string()).collect(),
                },
            );
        }
        std::sync::RwLock::new(registrations)
    })
}

/// Register or refresh the capability contract published by a provider adapter.
/// Keys and market types are normalized; invalid or empty contracts are rejected.
/// This changes research feature discovery only and never grants execution authority.
pub fn register_adaptive_capabilities(
    provider_id: &str,
    market_types: &[&str],
    feature_keys: &[&str],
) -> Result<(), String> {
    let provider_id = provider_id.trim().to_ascii_lowercase();
    if provider_id.is_empty()
        || provider_id.len() > 64
        || !provider_id.chars().all(|value| value.is_ascii_alphanumeric() || matches!(value, '_' | '-'))
        || market_types.is_empty()
        || feature_keys.is_empty()
    {
        return Err("provider capability registration identity or contract is invalid".to_owned());
    }
    let normalized_markets = market_types.iter()
        .map(|value| value.trim().to_ascii_lowercase())
        .collect::<std::collections::BTreeSet<_>>();
    let normalized_features = feature_keys.iter()
        .map(|value| value.trim().to_ascii_lowercase())
        .collect::<std::collections::BTreeSet<_>>();
    // A set would otherwise silently collapse identifiers that differ only by
    // case or whitespace. Reject the contract so adapter mistakes are visible
    // at registration time rather than changing the published feature count.
    if normalized_markets.len() != market_types.len()
        || normalized_features.len() != feature_keys.len()
        || normalized_markets.iter().any(|value| value.is_empty() || value.len() > 48)
        || normalized_features.iter().any(|value| {
            value.is_empty() || value.len() > 96
                || !value.chars().all(|character| character.is_ascii_alphanumeric() || matches!(character, '_' | '-'))
        })
    {
        return Err("provider capability registration contains duplicate or invalid market types or feature keys".to_owned());
    }
    // Capability discovery must at least reference a versioned engine factor
    // definition. This does not claim that every factor has a live feeder:
    // unavailable observations remain missing until an adapter supplies them.
    let executable_features = qoin_vector_engine::all_market_variables()
        .into_iter()
        .map(|definition| definition.key)
        .collect::<std::collections::BTreeSet<_>>();
    if let Some(unknown) = normalized_features.iter()
        .find(|key| !executable_features.contains(key.as_str()))
    {
        return Err(format!(
            "provider capability {unknown} has no registered engine factor definition"
        ));
    }
    let mut registry = adaptive_capability_registry().write()
        .map_err(|_| "provider capability registry is unavailable".to_owned())?;
    registry.insert(provider_id, AdaptiveCapabilityRegistration {
        market_types: normalized_markets,
        feature_keys: normalized_features,
    });
    Ok(())
}

/// Discover the currently registered adapter's capabilities at request time.
/// Unsupported providers and market types return an empty feature contract.
pub fn adaptive_feature_keys(provider_id: &str, market_type: &str) -> Vec<String> {
    let provider_id = provider_id.trim().to_ascii_lowercase();
    let market_type = market_type.trim().to_ascii_lowercase();
    if matches!(provider_id.as_str(), "synthetic_fixture" | "fixture" | "test-venue") {
        return [
            "order_flow_imbalance", "liquidity_spread", "realized_volatility",
            "rate_differential", "macro_divergence", "session_momentum",
            "currency_risk_pressure", "equity_order_flow", "market_depth_liquidity",
            "earnings_revisions", "valuation_pressure", "sector_relative_strength",
            "institutional_short_flow", "open_interest_change", "funding_pressure",
            "liquidation_pressure", "options_implied_volatility", "put_call_pressure",
            "futures_basis_carry", "derivative_order_flow",
        ].iter().map(|value| (*value).to_owned()).collect();
    }
    adaptive_capability_registry().read().ok()
        .and_then(|registry| registry.get(&provider_id).cloned())
        .filter(|registration| registration.market_types.contains(&market_type))
        .map(|registration| registration.feature_keys.into_iter().collect())
        .unwrap_or_default()
}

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
#[derive(Debug, Clone, Copy, Serialize)]
pub struct CredentialFieldDescriptor {
    pub key: &'static str,
    pub label: &'static str,
    pub input_type: &'static str,
    pub required: bool,
    pub secret: bool,
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct ProviderCredentialDescriptor {
    pub provider_id: &'static str,
    pub display_name: &'static str,
    pub fields: &'static [CredentialFieldDescriptor],
    pub environments: &'static [&'static str],
}

const BINANCE_CREDENTIAL_FIELDS: &[CredentialFieldDescriptor] = &[
    CredentialFieldDescriptor { key: "api_key", label: "API key", input_type: "password", required: true, secret: true },
    CredentialFieldDescriptor { key: "api_secret", label: "API secret", input_type: "password", required: true, secret: true },
    CredentialFieldDescriptor { key: "account_id", label: "Account reference", input_type: "text", required: true, secret: false },
];
const EXNESS_CREDENTIAL_FIELDS: &[CredentialFieldDescriptor] = &[
    CredentialFieldDescriptor { key: "api_key", label: "API key identifier", input_type: "password", required: true, secret: true },
    CredentialFieldDescriptor { key: "private_signing_key", label: "Private signing key", input_type: "password", required: true, secret: true },
    CredentialFieldDescriptor { key: "account_id", label: "Platform account number", input_type: "text", required: true, secret: false },
    CredentialFieldDescriptor { key: "trader_gateway", label: "Trader API Gateway origin", input_type: "url", required: true, secret: false },
    CredentialFieldDescriptor { key: "payments_api_host", label: "Payments API origin", input_type: "url", required: true, secret: false },
];
const OANDA_CREDENTIAL_FIELDS: &[CredentialFieldDescriptor] = &[
    CredentialFieldDescriptor { key: "api_token", label: "OANDA personal API token", input_type: "password", required: true, secret: true },
];
const OANDA_ENVIRONMENTS: &[&str] = &["practice", "live"];
const NO_ENVIRONMENT: &[&str] = &[];
const BINANCE_ENVIRONMENTS: &[&str] = &["testnet", "mainnet"];
const ALPACA_CREDENTIAL_FIELDS: &[CredentialFieldDescriptor] = &[
    CredentialFieldDescriptor { key: "api_key", label: "Alpaca API key", input_type: "password", required: true, secret: true },
    CredentialFieldDescriptor { key: "api_secret", label: "Alpaca API secret", input_type: "password", required: true, secret: true },
    CredentialFieldDescriptor { key: "account_id", label: "Alpaca account ID (verified from API)", input_type: "text", required: true, secret: false },
];
const ALPACA_ENVIRONMENTS: &[&str] = &["paper", "live"];


pub fn credential_descriptors() -> Vec<ProviderCredentialDescriptor> {
    PROVIDERS.iter().filter_map(|provider| {
        let (fields, environments) = match provider.id {
            "binance_usdm" => (BINANCE_CREDENTIAL_FIELDS, BINANCE_ENVIRONMENTS),
            "binance_spot" => (BINANCE_CREDENTIAL_FIELDS, NO_ENVIRONMENT),
            "exness" => (EXNESS_CREDENTIAL_FIELDS, NO_ENVIRONMENT),
            "alpaca" => (ALPACA_CREDENTIAL_FIELDS, ALPACA_ENVIRONMENTS),
            "oanda" => (OANDA_CREDENTIAL_FIELDS, OANDA_ENVIRONMENTS),
            _ => return None,
        };
        Some(ProviderCredentialDescriptor {
            provider_id: provider.id,
            display_name: provider.display_name,
            fields,
            environments,
        })
    }).collect()
}


/// The single provider metadata registry. Capability flags describe verified
/// code in this repository, not marketing claims or account availability.
pub static PROVIDERS: &[ProviderDescriptor] = &[
    ProviderDescriptor { id: "binance_spot", display_name: "Binance Spot", asset_classes: CRYPTO_SPOT, requires_account: true, live_ready: false, historical: true, historical_max_events: Some(1_000_000), historical_data_mode: Some("Aggregate trades"), historical_requires_account: false, live: false },
    ProviderDescriptor { id: "binance_usdm", display_name: "Binance USD-M", asset_classes: CRYPTO_DERIVATIVES, requires_account: true, live_ready: false, historical: true, historical_max_events: Some(1_000_000), historical_data_mode: Some("Trade-level aggregate trades"), historical_requires_account: false, live: true },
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
    ProviderDescriptor { id: "exness", display_name: "Exness", asset_classes: FOREX, requires_account: true, live_ready: false, historical: true, historical_max_events: Some(250_000), historical_data_mode: Some("Provider candle history"), historical_requires_account: true, live: true },
    ProviderDescriptor { id: "alpaca", display_name: "Alpaca", asset_classes: EQUITIES, requires_account: true, live_ready: false, historical: true, historical_max_events: Some(1_000_000), historical_data_mode: Some("Five-minute OHLCV bars (proxy observations)"), historical_requires_account: false, live: true },
];


/// Publicly serializable historical provider catalogue. Capability metadata is
/// sourced exclusively from the provider registry; unsupported providers remain
/// visible with historical=false so clients can explain their availability.
/// Provider-neutral historical replay entry point. The provider identifier is
/// removed before deserializing the provider-specific request, so adapters retain
/// their existing strict request contracts and validation.
pub(crate) async fn run_backtest(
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

type ProviderBacktestFuture=Pin<Box<dyn Future<Output=Response>+Send>>;
type ProviderBacktestHandlerFn=fn(crate::models::AppState,HeaderMap,serde_json::Value)->ProviderBacktestFuture;
#[derive(Clone,Copy)]
struct ProviderBacktestRegistration{provider_id:&'static str,handler:ProviderBacktestHandlerFn}

fn dispatch_alpaca(state:crate::models::AppState,headers:HeaderMap,input:serde_json::Value)->ProviderBacktestFuture{
 Box::pin(async move{match serde_json::from_value::<crate::providers::alpaca::historical_stream::AlpacaStatePacedBacktestRequest>(input){
  Ok(request)=>crate::providers::alpaca::historical_stream::run_alpaca_state_paced_backtest(axum::extract::State(state),headers,axum::Json(request)).await.into_response(),
  Err(error)=>(StatusCode::BAD_REQUEST,Json(serde_json::json!({"error":"invalid Alpaca backtest request","details":error.to_string()}))).into_response()
 }})
}
fn dispatch_exness(state:crate::models::AppState,headers:HeaderMap,input:serde_json::Value)->ProviderBacktestFuture{
 Box::pin(async move{match serde_json::from_value::<crate::providers::exness::historical_stream::ExnessStatePacedBacktestRequest>(input){
  Ok(request)=>crate::providers::exness::historical_stream::run_exness_state_paced_backtest(axum::extract::State(state),headers,axum::Json(request)).await.into_response(),
  Err(error)=>(StatusCode::BAD_REQUEST,Json(serde_json::json!({"error":"invalid Exness backtest request","details":error.to_string()}))).into_response()
 }})
}
fn dispatch_binance_usdm(state:crate::models::AppState,headers:HeaderMap,input:serde_json::Value)->ProviderBacktestFuture{
 Box::pin(async move{match serde_json::from_value::<crate::providers::binance_usdm::historical_stream::BinanceUsdMStatePacedBacktestRequest>(input){
  Ok(request)=>crate::providers::binance_usdm::historical_stream::run_binance_usdm_state_paced_backtest(axum::extract::State(state),headers,axum::Json(request)).await.into_response(),
  Err(error)=>(StatusCode::BAD_REQUEST,Json(serde_json::json!({"error":"invalid Binance USD-M backtest request","details":error.to_string()}))).into_response()
 }})
}
fn dispatch_binance_spot(state:crate::models::AppState,headers:HeaderMap,input:serde_json::Value)->ProviderBacktestFuture{
 Box::pin(async move{match serde_json::from_value::<crate::providers::binance_spot::config::BinanceSpotStatePacedBacktestRequest>(input){
  Ok(request)=>crate::providers::binance_spot::historical_stream::run_binance_spot_state_paced_backtest(axum::extract::State(state),headers,axum::Json(request)).await.into_response(),
  Err(error)=>(StatusCode::BAD_REQUEST,Json(serde_json::json!({"error":"invalid Binance Spot backtest request","details":error.to_string()}))).into_response()
 }})
}
fn dispatch_binance_coinm(state:crate::models::AppState,headers:HeaderMap,input:serde_json::Value)->ProviderBacktestFuture{
 Box::pin(async move{match serde_json::from_value::<crate::providers::binance_coinm::config::BinanceCoinMStatePacedBacktestRequest>(input){
  Ok(request)=>crate::providers::binance_coinm::historical_stream::run_binance_coinm_state_paced_backtest(axum::extract::State(state),headers,axum::Json(request)).await.into_response(),
  Err(error)=>(StatusCode::BAD_REQUEST,Json(serde_json::json!({"error":"invalid Binance COIN-M backtest request","details":error.to_string()}))).into_response()
 }})
}

static BACKTEST_HANDLER_REGISTRY:&[ProviderBacktestRegistration]=&[
 ProviderBacktestRegistration{provider_id:"alpaca",handler:dispatch_alpaca},
 ProviderBacktestRegistration{provider_id:"exness",handler:dispatch_exness},
 ProviderBacktestRegistration{provider_id:"binance_usdm",handler:dispatch_binance_usdm},
 ProviderBacktestRegistration{provider_id:"binance_spot",handler:dispatch_binance_spot},
 ProviderBacktestRegistration{provider_id:"binance_coinm",handler:dispatch_binance_coinm},
];

fn find_backtest_handler(registry:&[ProviderBacktestRegistration],provider:&str)->Option<ProviderBacktestHandlerRegistration>{
 registry.iter().find(|item|item.provider_id.eq_ignore_ascii_case(provider.trim())).copied()
}
type ProviderBacktestHandlerRegistration=ProviderBacktestRegistration;

/// Single backend dispatch point shared by synchronous requests and autonomous sessions.
/// Provider-specific handlers are resolved only through BACKTEST_HANDLER_REGISTRY.
pub(crate) async fn dispatch_backtest_provider(
 state:crate::models::AppState,headers:HeaderMap,provider:&str,input:serde_json::Value,
)->Response{
 let provider_id=provider.trim().to_ascii_lowercase();
 if !descriptor(&provider_id).is_some_and(|item|item.historical){
  return (StatusCode::UNPROCESSABLE_ENTITY,Json(serde_json::json!({"error":"provider does not currently support historical backtesting","provider":provider_id}))).into_response()
 }
 let Some(registration)=find_backtest_handler(BACKTEST_HANDLER_REGISTRY,&provider_id)else{
  return (StatusCode::UNPROCESSABLE_ENTITY,Json(serde_json::json!({"error":"historical provider has no registered replay handler","provider":provider_id}))).into_response()
 };
 if descriptor(&provider_id).is_some_and(|item| item.historical_requires_account) {
  let owner_uid = match crate::handlers::authenticated_owner_uid_or_backtest_worker(&state, &headers).await {
   Ok(uid) => uid,
   Err(status) => return (status, Json(serde_json::json!({"error":"valid sign-in is required for this account-scoped historical source"}))).into_response(),
  };
  let Some(account_id) = input.get("account_id").and_then(serde_json::Value::as_str).map(str::trim).filter(|value| !value.is_empty()) else {
   return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"account_id is required for this historical provider"}))).into_response()
  };
  match crate::broker_account_management::account_is_selected_for_purpose(
   &state.database, &owner_uid, "backtest_data", &provider_id, account_id
  ).await {
   Ok(true) => {},
   Ok(false) => return (StatusCode::FORBIDDEN, Json(serde_json::json!({
    "error":"Select this verified provider account for the backtest_data purpose before using it."
   }))).into_response(),
   Err(error) => {
    tracing::error!(error=%error, owner_uid=%owner_uid, provider=%provider_id, account_id, "backtest data account selection lookup failed");
    return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"backtest data account selection could not be verified"}))).into_response()
   }
  }
  match state.broker_accounts.find_one( mongodb::bson::doc!{
   "owner_uid":&owner_uid,
   "broker_id":&provider_id,
   "account_id":account_id,
   "status":"active",
   "$or":[{"market_data_verified":true},{"account_verified":true,"provider_account_healthy":true}]
  }, None).await {
   Ok(Some(_)) => {},
   Ok(None) => return (StatusCode::FORBIDDEN, Json(serde_json::json!({
    "error":"The selected historical data account is no longer active, verified or healthy."
   }))).into_response(),
   Err(error) => {
    tracing::error!(error=%error, owner_uid=%owner_uid, provider=%provider_id, account_id, "backtest data account eligibility lookup failed");
    return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"backtest data account eligibility could not be verified"}))).into_response()
   }
  }
 }
 // Account overrides are never accepted from the caller. They are loaded from the
 // owner-linked Mongo account record and inserted into this request only.
 if let Some(object) = input.as_object_mut() {
  object.remove("account_cost_overrides");
 }
 if let Some(account_id) = input.get("account_id").and_then(serde_json::Value::as_str)
  .map(str::trim).filter(|value| !value.is_empty()).map(str::to_owned) {
  let owner_uid = match crate::handlers::authenticated_owner_uid_or_backtest_worker(&state, &headers).await {
   Ok(uid) => uid,
   Err(status) => return (status, Json(serde_json::json!({"error":"valid sign-in is required for account cost overrides"}))).into_response(),
  };
  let account = match state.broker_accounts.find_one(mongodb::bson::doc!{
   "owner_uid":&owner_uid,
   "broker_id":&provider_id,
   "account_id":&account_id,
   "status":{"$in":["active","pending_verification"]}
  }, None).await {
   Ok(Some(account)) => account,
   Ok(None) => return (StatusCode::FORBIDDEN, Json(serde_json::json!({"error":"cost overrides require an account linked to this user and provider"}))).into_response(),
   Err(error) => {
    tracing::error!(%error, owner_uid, provider=%provider_id, account_id, "account cost override lookup failed");
    return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"account cost overrides could not be loaded"}))).into_response()
   }
  };
  let overrides = match account.get_document("cost_overrides") {
   Ok(document) => match mongodb::bson::from_document::<crate::providers::cost_schedule::ProviderCostOverrides>(document.clone()) {
    Ok(value) => value,
    Err(error) => {
     tracing::error!(%error, owner_uid, provider=%provider_id, account_id, "stored account cost overrides are invalid");
     return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({"error":"stored account cost overrides are invalid"}))).into_response()
    }
   },
   Err(_) => crate::providers::cost_schedule::ProviderCostOverrides::default(),
  };
  if let Some(object) = input.as_object_mut() {
   object.insert("account_cost_overrides".into(), serde_json::to_value(overrides).unwrap_or(serde_json::Value::Null));
  }
 }
 (registration.handler)(state,headers,input).await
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

/// Resolve the provider-owned historical cost baseline through one registry.
/// The actual values and applicability rules remain inside each provider module.
pub fn default_cost_schedule(
    provider_id: &str,
    instrument_id: &str,
    account_id: Option<&str>,
) -> Option<cost_schedule::ProviderCostSchedule> {
    match provider_id.trim().to_ascii_lowercase().as_str() {
        "alpaca" => Some(alpaca::cost_schedule::default_schedule(instrument_id, account_id)),
        "exness" => Some(exness::cost_schedule::default_schedule(instrument_id, account_id)),
        "binance_usdm" => Some(binance_usdm::cost_schedule::default_schedule(instrument_id, account_id)),
        "binance_spot" => Some(binance_spot::cost_schedule::default_schedule(instrument_id, account_id)),
        "binance_coinm" => Some(binance_coinm::cost_schedule::default_schedule(instrument_id, account_id)),
        _ => None,
    }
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
        assert!(alpaca.historical);
        assert_eq!(alpaca.historical_max_events, Some(1_000_000));
        assert_eq!(alpaca.historical_data_mode, Some("Five-minute OHLCV bars (proxy observations)"));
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
    fn runtime_live_adapters_are_not_mistaken_for_conformance_approval() {
        for id in ["binance_usdm", "exness", "alpaca"] {
            let provider = descriptor(id).unwrap();
            assert!(provider.live, "{id} retains its implemented live adapter registration");
            assert!(!provider.live_ready, "{id} must not bypass persistent conformance evidence");
        }
        assert!(PROVIDERS.iter().all(|provider| !provider.live_ready),
            "static descriptors cannot certify account-scoped live execution conformance");
    }

    #[test]
    fn credential_catalogue_is_descriptor_driven_and_exposes_usdm_environment() {
        let catalogue = credential_descriptors();
        let usdm = catalogue.iter().find(|item| item.provider_id == "binance_usdm").unwrap();
        assert_eq!(usdm.environments, &["testnet", "mainnet"]);
        assert!(usdm.fields.iter().any(|field| field.key == "api_secret" && field.secret));
        assert!(catalogue.iter().any(|item| item.provider_id == "exness"));
        assert!(catalogue.iter().any(|item| item.provider_id == "binance_spot"));
        let alpaca = catalogue.iter().find(|item| item.provider_id == "alpaca").unwrap();
        assert_eq!(alpaca.environments, &["paper", "live"]);
        assert!(alpaca.fields.iter().any(|field| field.key == "account_id" && field.required));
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

    fn fake_backtest_handler(_state:crate::models::AppState,_headers:HeaderMap,_input:serde_json::Value)->ProviderBacktestFuture{
        Box::pin(async{(StatusCode::UNPROCESSABLE_ENTITY,Json(serde_json::json!({"error":"fake"}))).into_response()})
    }

    #[test]
    fn dispatch_registry_resolves_a_fake_provider_without_provider_match_arms(){
        let registry=[ProviderBacktestRegistration{provider_id:"fake_provider",handler:fake_backtest_handler}];
        assert!(find_backtest_handler(&registry,"FAKE_PROVIDER").is_some());
        assert!(find_backtest_handler(&registry,"missing").is_none());
    }

    #[test]
    fn default_runtime_registry_is_empty() {
        let registry = crate::broker_contract::BrokerRegistry::default();
        assert!(registry.configured_brokers().unwrap().is_empty());
    }
}

#[cfg(test)]
mod provider_readiness_tests {
    use super::PROVIDERS;

    #[test]
    fn no_static_provider_descriptor_claims_verified_live_readiness() {
        assert!(!PROVIDERS.is_empty());
        assert!(PROVIDERS.iter().all(|provider| !provider.live_ready));
    }

    #[test]
    fn historical_descriptors_have_bounded_stream_contracts() {
        assert!(PROVIDERS.iter().all(|provider| {
            if provider.historical {
                provider.historical_max_events.is_some_and(|limit| limit > 0)
                    && provider.historical_data_mode.is_some_and(|mode| !mode.trim().is_empty())
            } else {
                provider.historical_max_events.is_none()
                    && provider.historical_data_mode.is_none()
            }
        }));
    }
}



#[cfg(test)]
mod adaptive_capability_registry_tests {
    use super::{adaptive_feature_keys, register_adaptive_capabilities};

    #[test]
    fn synthetic_fixture_contract_matches_the_complete_cross_market_catalogue() {
        let mut fixture = adaptive_feature_keys("fixture", "forex");
        fixture.sort();
        let mut catalogue = qoin_vector_engine::all_market_variables()
            .into_iter()
            .map(|item| item.key.to_owned())
            .collect::<Vec<_>>();
        catalogue.sort();
        assert_eq!(fixture, catalogue);
        assert_eq!(fixture.len(), 20);
    }

    #[test]
    fn built_in_adapter_capabilities_are_discovered_case_insensitively() {
        assert!(adaptive_feature_keys(" EXNESS ", " FOREX ")
            .iter().any(|key| key == "session_momentum"));
        assert!(adaptive_feature_keys("binance_usdm", "derivatives")
            .iter().any(|key| key == "funding_pressure"));
        let options=adaptive_feature_keys("binance_options","derivatives");
        assert_eq!(options,vec![
            "derivative_order_flow".to_owned(),
            "liquidity_spread".to_owned(),
            "realized_volatility".to_owned(),
        ]);
        assert!(adaptive_feature_keys("binance_options","forex").is_empty());
        // OANDA currently exposes broker quote snapshots but has no adapter
        // that feeds accepted MarketEvent values into the canonical SymbolState reducer.
        // Do not advertise hierarchy feeders until that event-ingestion path exists.
        assert!(adaptive_feature_keys("oanda","forex").is_empty());
        assert!(adaptive_feature_keys("oanda","stocks").is_empty());
        assert_eq!(adaptive_feature_keys("alpaca","stocks"),vec!["realized_volatility".to_owned()]);
        assert!(adaptive_feature_keys("exness", "stocks").is_empty());
    }

    #[test]
    fn runtime_adapter_registration_can_publish_and_refresh_capabilities() {
        register_adaptive_capabilities(
            "test_dynamic_adapter",
            &["forex"],
            &[" Macro_Divergence ", "RATE_DIFFERENTIAL"],
        ).unwrap();
        let first = adaptive_feature_keys("TEST_DYNAMIC_ADAPTER", "FOREX");
        assert_eq!(first, vec!["macro_divergence", "rate_differential"]);

        register_adaptive_capabilities(
            "test_dynamic_adapter",
            &["stocks"],
            &["earnings_revisions"],
        ).unwrap();
        assert_eq!(
            adaptive_feature_keys("test_dynamic_adapter", "stocks"),
            vec!["earnings_revisions"],
        );
        assert!(adaptive_feature_keys("test_dynamic_adapter", "forex").is_empty());
    }

    #[test]
    fn invalid_dynamic_provider_contracts_are_rejected() {
        assert!(register_adaptive_capabilities("", &["forex"], &["realized_volatility"]).is_err());
        assert!(register_adaptive_capabilities("provider", &[], &["realized_volatility"]).is_err());
        assert!(register_adaptive_capabilities("provider", &["forex"], &["bad key"]).is_err());
        assert!(register_adaptive_capabilities(
            "provider", &["forex"], &["realized_volatility", " REALIZED_VOLATILITY "],
        ).is_err());
        assert!(register_adaptive_capabilities(
            "provider", &["forex", " FOREX "], &["realized_volatility"],
        ).is_err());
        assert!(register_adaptive_capabilities(
            "provider", &["forex"], &["provider_specific_unimplemented_factor"],
        ).is_err());
    }
}

#[cfg(test)]
mod broker_credential_catalogue_tests {
    use super::credential_descriptors;

    #[test]
    fn user_credential_catalogue_exposes_exness_and_oanda_native_fields() {
        let descriptors = credential_descriptors();
        let exness = descriptors.iter().find(|item| item.provider_id == "exness").unwrap();
        assert!(exness.fields.iter().any(|field| field.key == "private_signing_key" && field.required && field.secret));
        assert!(exness.fields.iter().any(|field| field.key == "trader_gateway" && field.required));
        let oanda = descriptors.iter().find(|item| item.provider_id == "oanda").unwrap();
        assert!(oanda.fields.iter().any(|field| field.key == "api_token" && field.required && field.secret));
        assert_eq!(oanda.environments, &["practice", "live"]);
    }

    #[test]
    fn ctrader_broker_accounts_use_the_shared_oauth_connector_not_fake_api_key_fields() {
        let descriptors = credential_descriptors();
        assert!(!descriptors.iter().any(|item| item.provider_id == "pepperstone"));
        assert!(!descriptors.iter().any(|item| item.provider_id == "ic_markets"));
    }
}

/// Provider account-snapshot validation, resolved through the registry. The shared
/// credential code never parses a provider's response itself.
pub(crate) fn validate_account_snapshot(
    provider_id: &str,
    expected_account_id: &str,
    snapshot: &serde_json::Value,
) -> Result<(), String> {
    let data = snapshot.get("payload").or_else(|| snapshot.get("data")).unwrap_or(snapshot);
    match provider_id {
        "alpaca" => alpaca::validate_account_snapshot(expected_account_id, snapshot, data),
        "binance_usdm" => binance_usdm::validate_account_snapshot(expected_account_id, snapshot, data),
        "exness" => exness::validate_account_snapshot(expected_account_id, snapshot, data),
        "oanda" => oanda::validate_account_snapshot(expected_account_id, snapshot, data),
        "ig" => ig::validate_account_snapshot(expected_account_id, snapshot, data),
        _ => Err("provider account snapshot validation is not implemented".into()),
    }
}
