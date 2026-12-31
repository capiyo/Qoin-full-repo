//! Alpaca historical market-data provider.
pub mod cost_schedule;
pub mod calendar;
pub mod historical_stream;
pub mod broker_adapter;

/// Alpaca's current adapter emits completed stock bars, not aggressor-side
/// trades, level-two depth, fundamentals, or sector constituents.
pub fn adaptive_feature_keys() -> &'static [&'static str] {
    &["realized_volatility"]
}

/// Validate the read-only account identity and status returned by Alpaca.
pub fn validate_account_snapshot(
    expected_account_id: &str,
    _snapshot: &serde_json::Value,
    data: &serde_json::Value,
) -> Result<(), String> {
    let actual = data.get("id").and_then(serde_json::Value::as_str).unwrap_or_default();
    if actual != expected_account_id {
        return Err("Alpaca account identity does not match the submitted account ID".into());
    }
    if data.get("status").and_then(serde_json::Value::as_str) != Some("ACTIVE")
        || data.get("account_blocked").and_then(serde_json::Value::as_bool) != Some(false)
    {
        return Err("Alpaca account is not active or is blocked".into());
    }
    // Credential linking proves account identity/read access. A
    // trading_blocked account can still be useful for market data.
    Ok(())
}
