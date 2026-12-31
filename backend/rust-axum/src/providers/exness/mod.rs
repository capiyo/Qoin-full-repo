//! Exness historical provider implementation.
pub mod cost_schedule;
pub mod config;
pub mod historical_stream;
pub mod broker_adapter;

/// Canonical features backed by Exness candle-close and bid/ask quote events.
pub fn adaptive_feature_keys() -> &'static [&'static str] {
    &["liquidity_spread", "realized_volatility", "session_momentum"]
}

/// Validate the account identity and active status returned by Exness.
pub fn validate_account_snapshot(
    expected_account_id: &str,
    _snapshot: &serde_json::Value,
    data: &serde_json::Value,
) -> Result<(), String> {
    let settings = data.get("settings").unwrap_or(data);
    let actual = ["account_id", "accountId", "id"].iter().find_map(|key|
        data.get(*key).or_else(|| settings.get(*key)).and_then(serde_json::Value::as_str)
    ).unwrap_or_default();
    if actual != expected_account_id {
        return Err("Exness account identity does not match the submitted account ID".into());
    }
    let status = ["account_status", "status"].iter().find_map(|key|
        settings.get(*key).or_else(|| data.get(*key)).and_then(serde_json::Value::as_str)
    ).unwrap_or_default().to_ascii_lowercase();
    if !matches!(status.as_str(), "active" | "enabled" | "open") {
        return Err("Exness account is not active".into());
    }
    // Credential linking proves owner/account identity and read access.
    // Trading permission is verified separately by the broker adapter.
    Ok(())
}
