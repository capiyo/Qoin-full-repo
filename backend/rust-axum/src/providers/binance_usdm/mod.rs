//! Binance USD-M derivatives provider.
pub mod cost_schedule;
pub mod broker_adapter;
pub mod config;
pub mod historical_stream;

/// Features backed by the adapter's aggregate trades, funding history and
/// open-interest history. Liquidation and options-chain history are not emitted.
pub fn adaptive_feature_keys() -> &'static [&'static str] {
    &["open_interest_change", "funding_pressure", "derivative_order_flow"]
}

/// Validate the permission snapshot returned by Binance USD-M.
pub fn validate_account_snapshot(
    _expected_account_id: &str,
    _snapshot: &serde_json::Value,
    data: &serde_json::Value,
) -> Result<(), String> {
    if data.get("canTrade").and_then(serde_json::Value::as_bool).is_some() {
        // A valid read-only futures key may return canTrade=false. The
        // connection is valid for market data, not live order dispatch.
        Ok(())
    } else {
        Err("Binance USD-M API key did not return an account permission snapshot".into())
    }
}
