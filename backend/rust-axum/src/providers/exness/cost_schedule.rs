//! Exness provider-owned cost schedule defaults.
//! Financing/rollover is unavailable until an instrument-specific provider schedule is verified.

pub fn default_schedule(instrument_id: &str, account_id: Option<&str>) -> crate::providers::cost_schedule::ProviderCostSchedule {
    let mut schedule = crate::providers::cost_schedule::ProviderCostSchedule::conservative_assumed(
        "exness", instrument_id, account_id, true,
    );
    schedule.mark_funding_unavailable(
        "Exness financing/rollover depends on instrument, account, direction and rollover date; this replay source has no verified provider schedule, so no financing amount is fabricated.",
    );
    schedule
}
