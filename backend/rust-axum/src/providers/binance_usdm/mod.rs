//! Binance USD-M derivatives provider.
pub mod broker_adapter;
pub mod config;
pub mod historical_stream;

/// Features backed by the adapter's aggregate trades, funding history and
/// open-interest history. Liquidation and options-chain history are not emitted.
pub fn adaptive_feature_keys() -> &'static [&'static str] {
    &["open_interest_change", "funding_pressure", "derivative_order_flow"]
}
