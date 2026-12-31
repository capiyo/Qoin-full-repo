//! Binance Spot historical provider.
pub mod cost_schedule;
#[allow(dead_code)]
pub mod config;
pub mod historical_stream;

/// Spot aggregate trades provide signed flow; prices provide realized volatility.
pub fn adaptive_feature_keys() -> &'static [&'static str] {
    &["order_flow_imbalance", "realized_volatility"]
}

pub mod broker_adapter;
pub use broker_adapter::BinanceSpotBrokerAdapter;
