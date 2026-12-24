//! Binance European options public market-data capability contract.
//!
//! The catalogue and live child scanner currently provide contract metadata,
//! signed trades and top-of-book snapshots. Do not advertise implied volatility,
//! put/call pressure or other chain-derived features until those calculations
//! have a validated underlying/chain data feeder.
pub fn adaptive_feature_keys() -> &'static [&'static str] {
    &["derivative_order_flow", "liquidity_spread", "realized_volatility"]
}
