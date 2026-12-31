//! Binance COIN-M historical provider.
pub mod cost_schedule;
pub mod config;
pub mod historical_stream;
pub mod broker_adapter;

/// Features backed by the adapter's aggregate trades, funding and open-interest history.
pub fn adaptive_feature_keys() -> &'static [&'static str] {
    &["open_interest_change", "funding_pressure", "derivative_order_flow"]
}
