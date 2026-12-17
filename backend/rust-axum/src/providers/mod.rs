//! Provider-neutral capability catalogue and startup configuration policy.
//!
//! Provider-specific implementations live below this module. Descriptors are
//! metadata only: a provider is never live-ready merely because it is listed.

use crate::{broker_contract::AssetClass, broker_env::BrokerEnvironment};

pub mod binance_usdm;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProviderDescriptor {
    pub id: &'static str,
    pub display_name: &'static str,
    pub asset_classes: &'static [AssetClass],
    pub requires_account: bool,
    pub live_ready: bool,
    pub historical: bool,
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
    ProviderDescriptor { id: "binance_spot", display_name: "Binance Spot", asset_classes: CRYPTO_SPOT, requires_account: true, live_ready: false, historical: true, live: false },
    ProviderDescriptor { id: "binance_usdm", display_name: "Binance USD-M", asset_classes: CRYPTO_DERIVATIVES, requires_account: true, live_ready: false, historical: true, live: false },
    ProviderDescriptor { id: "binance_coinm", display_name: "Binance COIN-M", asset_classes: CRYPTO_DERIVATIVES, requires_account: true, live_ready: false, historical: false, live: false },
    ProviderDescriptor { id: "coinbase_advanced_trade", display_name: "Coinbase Advanced Trade", asset_classes: CRYPTO_SPOT, requires_account: true, live_ready: false, historical: false, live: false },
    ProviderDescriptor { id: "kraken_spot", display_name: "Kraken Spot", asset_classes: CRYPTO_SPOT, requires_account: true, live_ready: false, historical: false, live: false },
    ProviderDescriptor { id: "bybit", display_name: "Bybit", asset_classes: CRYPTO_DERIVATIVES, requires_account: true, live_ready: false, historical: false, live: false },
    ProviderDescriptor { id: "okx", display_name: "OKX", asset_classes: CRYPTO_DERIVATIVES, requires_account: true, live_ready: false, historical: false, live: false },
    ProviderDescriptor { id: "bitget", display_name: "Bitget", asset_classes: CRYPTO_DERIVATIVES, requires_account: true, live_ready: false, historical: false, live: false },
    ProviderDescriptor { id: "gate_io", display_name: "Gate.io", asset_classes: CRYPTO_DERIVATIVES, requires_account: true, live_ready: false, historical: false, live: false },
    ProviderDescriptor { id: "kucoin", display_name: "KuCoin", asset_classes: CRYPTO_SPOT, requires_account: true, live_ready: false, historical: false, live: false },
    ProviderDescriptor { id: "deribit", display_name: "Deribit", asset_classes: CRYPTO_DERIVATIVES, requires_account: true, live_ready: false, historical: false, live: false },
    ProviderDescriptor { id: "hyperliquid", display_name: "Hyperliquid", asset_classes: CRYPTO_DERIVATIVES, requires_account: true, live_ready: false, historical: false, live: false },
    ProviderDescriptor { id: "oanda", display_name: "OANDA", asset_classes: FOREX, requires_account: true, live_ready: false, historical: false, live: false },
    ProviderDescriptor { id: "ig", display_name: "IG", asset_classes: MULTI_ASSET, requires_account: true, live_ready: false, historical: false, live: false },
    ProviderDescriptor { id: "fxcm", display_name: "FXCM", asset_classes: FOREX, requires_account: true, live_ready: false, historical: false, live: false },
    ProviderDescriptor { id: "capital_com", display_name: "Capital.com", asset_classes: MULTI_ASSET, requires_account: true, live_ready: false, historical: false, live: false },
    ProviderDescriptor { id: "deriv", display_name: "Deriv", asset_classes: MULTI_ASSET, requires_account: true, live_ready: false, historical: false, live: false },
    ProviderDescriptor { id: "xtb", display_name: "XTB", asset_classes: MULTI_ASSET, requires_account: true, live_ready: false, historical: false, live: false },
    ProviderDescriptor { id: "ctrader", display_name: "cTrader Open API", asset_classes: MULTI_ASSET, requires_account: true, live_ready: false, historical: false, live: false },
    ProviderDescriptor { id: "forex_com", display_name: "FOREX.com", asset_classes: FOREX, requires_account: true, live_ready: false, historical: false, live: false },
    ProviderDescriptor { id: "cmc_markets", display_name: "CMC Markets", asset_classes: MULTI_ASSET, requires_account: true, live_ready: false, historical: false, live: false },
    ProviderDescriptor { id: "exness", display_name: "Exness", asset_classes: FOREX, requires_account: true, live_ready: false, historical: true, live: false },
    ProviderDescriptor { id: "alpaca", display_name: "Alpaca", asset_classes: EQUITIES, requires_account: true, live_ready: false, historical: false, live: false },
];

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
