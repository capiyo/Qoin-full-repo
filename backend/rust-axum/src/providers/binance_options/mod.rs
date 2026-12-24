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
/// Parse the native EAPI depth payload, retaining only finite positive
/// price/quantity levels and the exchange event timestamp.
pub fn parse_depth_book(book:&serde_json::Value)->(Option<f64>,Option<f64>,Option<f64>,Option<f64>,i64){
    let best_level=|name:&str,highest:bool| -> Option<(f64,f64)> {
        let levels=book.get(name)?.as_array()?;
        levels.iter().filter_map(|level| {
            let pair=level.as_array()?;
            let price=pair.first()?.as_str()?.parse::<f64>().ok()?;
            let quantity=pair.get(1)?.as_str()?.parse::<f64>().ok()?;
            (price.is_finite() && price>0.0 && quantity.is_finite() && quantity>0.0)
                .then_some((price,quantity))
        }).reduce(|best,next|if (highest && next.0>best.0)||(!highest && next.0<best.0){next}else{best})
    };
    let bid=best_level("bids",true);
    let ask=best_level("asks",false);
    (bid.map(|value|value.0),ask.map(|value|value.0),
        bid.map(|value|value.1),ask.map(|value|value.1),
        book.get("T").and_then(|value|value.as_i64()).unwrap_or_default())
}

