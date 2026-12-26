//! IG provider adapter module. Account-scoped market data is enabled; unsupported execution remains fail-closed.
pub mod broker_adapter;
pub use broker_adapter::IgBrokerAdapter;

/// Validate that the IG login returned the exact requested account identity.
pub fn validate_account_snapshot(
    expected_account_id: &str,
    snapshot: &serde_json::Value,
    _data: &serde_json::Value,
) -> Result<(), String> {
    if snapshot.get("accounts").and_then(serde_json::Value::as_array).is_some_and(|accounts|
        accounts.iter().any(|account|
            account.get("accountId").and_then(serde_json::Value::as_str) == Some(expected_account_id)
        )
    ) {
        Ok(())
    } else {
        Err("IG account identity was not returned for this login".into())
    }
}
