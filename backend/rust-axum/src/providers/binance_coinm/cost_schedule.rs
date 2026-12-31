//! binance_coinm provider-owned cost schedule defaults.
//! Account-tier and instrument-specific fees remain Assumed until verified.

pub fn default_schedule(instrument_id: &str, account_id: Option<&str>) -> crate::providers::cost_schedule::ProviderCostSchedule {
    crate::providers::cost_schedule::ProviderCostSchedule::conservative_assumed(
        "binance_coinm", instrument_id, account_id, true,
    )
}
