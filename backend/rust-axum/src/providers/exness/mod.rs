//! Exness historical provider implementation.
pub mod config;
pub mod historical_stream;
pub mod broker_adapter;

/// Canonical features backed by Exness candle-close and bid/ask quote events.
pub fn adaptive_feature_keys() -> &'static [&'static str] {
    &["liquidity_spread", "realized_volatility", "session_momentum"]
}
