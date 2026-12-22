//! Alpaca historical market-data provider.
pub mod calendar;
pub mod historical_stream;
pub mod broker_adapter;

/// Alpaca's current adapter emits completed stock bars, not aggressor-side
/// trades, level-two depth, fundamentals, or sector constituents.
pub fn adaptive_feature_keys() -> &'static [&'static str] {
    &["realized_volatility"]
}
