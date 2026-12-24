//! Binance European options public market-data capability contract.
//!
//! The catalogue and live child scanner currently provide contract metadata,
//! signed trades and top-of-book snapshots. Do not advertise implied volatility,
//! put/call pressure or other chain-derived features until those calculations
//! have a validated underlying/chain data feeder.
pub fn adaptive_feature_keys() -> &'static [&'static str] {
    &["derivative_order_flow", "liquidity_spread", "realized_volatility"]
}
/// Validate a native Binance Options instrument identifier before it is
/// admitted to the shared canonical instrument catalogue.
pub fn valid_native_symbol(value:&str)->bool{
    !value.is_empty() && value.len()<=96
        && value.bytes().all(|byte|byte.is_ascii_alphanumeric() || matches!(byte,b'_'|b'-'))
}

/// Binance asset identifiers are ASCII alphanumeric codes, never display pairs.
pub fn valid_asset_code(value:&str)->bool{
    (2..=12).contains(&value.len())
        && value.bytes().all(|byte|byte.is_ascii_alphanumeric())
}

#[cfg(test)]
mod tests {
    use super::{valid_asset_code,valid_native_symbol};

    #[test]
    fn native_option_identifiers_reject_display_pairs_and_unsafe_symbols() {
        assert!(valid_native_symbol("BTC-260626-100000-C"));
        assert!(valid_native_symbol("ETH_USDT-260626-3000-P"));
        assert!(!valid_native_symbol(""));
        assert!(!valid_native_symbol("BTC/USDT"));
        assert!(!valid_native_symbol("BTC USDT"));
        assert!(valid_asset_code("BTC"));
        assert!(valid_asset_code("USDT"));
        assert!(!valid_asset_code(""));
        assert!(!valid_asset_code("BTC/USD"));
        assert!(!valid_asset_code("BTC USDT"));
    }
}
