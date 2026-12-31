//! Provider-neutral, immutable cost schedule snapshots for historical replay.
//!
//! Provider defaults are deliberately marked Assumed until a specific account,
//! tier and instrument fee schedule is verified from its provider source.
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CostSource { Published, Assumed }

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CostAvailability { Available, Unavailable, NotApplicable }

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CostOverrideLevel { ProviderInstrumentDefault, Account, Run }

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CostField {
    pub value: Option<f64>,
    pub unit: String,
    pub availability: CostAvailability,
    pub source: Option<CostSource>,
    pub source_reference: Option<String>,
    pub override_level: Option<CostOverrideLevel>,
}

impl CostField {
    fn assumed(value: f64, unit: &str, source_reference: &str, level: CostOverrideLevel) -> Self {
        Self { value: Some(value), unit: unit.to_owned(), availability: CostAvailability::Available,
            source: Some(CostSource::Assumed), source_reference: Some(source_reference.to_owned()),
            override_level: Some(level) }
    }
    fn not_applicable(unit: &str, reason: &str) -> Self {
        Self { value: None, unit: unit.to_owned(), availability: CostAvailability::NotApplicable,
            source: None, source_reference: Some(reason.to_owned()), override_level: None }
    }
    pub fn unavailable(unit: &str, reason: &str) -> Self {
        Self { value: None, unit: unit.to_owned(), availability: CostAvailability::Unavailable,
            source: None, source_reference: Some(reason.to_owned()), override_level: None }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProviderCostOverrides {
    pub commission_bps: Option<f64>,
    pub spread_bps: Option<f64>,
    pub slippage_bps: Option<f64>,
    pub leverage: Option<f64>,
    pub initial_margin_ratio: Option<f64>,
    pub maintenance_margin_ratio: Option<f64>,
    pub funding_bps_per_interval: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProviderCostSchedule {
    pub provider_id: String,
    pub instrument_id: String,
    pub account_id: Option<String>,
    pub commission: CostField,
    pub spread: CostField,
    pub slippage: CostField,
    pub leverage: CostField,
    pub initial_margin: CostField,
    pub maintenance_margin: CostField,
    pub funding: CostField,
}

impl ProviderCostSchedule {
    /// Build a conservative simulation baseline. Values are not provider quotes:
    /// provider account tier, symbol, venue and execution route may change them.
    pub fn conservative_assumed(provider_id: &str, instrument_id: &str, account_id: Option<&str>, funding_applicable: bool) -> Self {
        let source = format!("Qoin conservative simulation assumption for {provider_id}; not a published provider rate. Verify account tier and instrument schedule before relying on it.");
        let level = CostOverrideLevel::ProviderInstrumentDefault;
        Self {
            provider_id: provider_id.to_ascii_lowercase(),
            instrument_id: instrument_id.to_owned(),
            account_id: account_id.map(str::to_owned),
            commission: CostField::assumed(10.0, "basis_points_of_notional", &source, level),
            spread: CostField::assumed(5.0, "basis_points_of_mid_price", &source, level),
            slippage: CostField::assumed(5.0, "basis_points_of_fill_notional", &source, level),
            leverage: CostField::assumed(1.0, "leverage_multiple", &source, level),
            initial_margin: CostField::assumed(1.0, "fraction_of_position_notional", &source, level),
            maintenance_margin: if funding_applicable {
                CostField::assumed(0.5, "fraction_of_position_notional", &source, level)
            } else {
                CostField::not_applicable("fraction_of_position_notional", "Cash equity and spot execution models do not use leveraged maintenance margin.")
            },
            funding: if funding_applicable {
                CostField::assumed(10.0, "basis_points_per_funding_interval", &source, level)
            } else {
                CostField::not_applicable("basis_points_per_funding_interval", "This provider/instrument execution model does not apply periodic funding.")
            },
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.provider_id.trim().is_empty() || self.instrument_id.trim().is_empty() {
            return Err("cost schedule requires provider and instrument identity".into());
        }
        for (name, field, expected_unit) in [
            ("commission", &self.commission, "basis_points_of_notional"),
            ("spread", &self.spread, "basis_points_of_mid_price"),
            ("slippage", &self.slippage, "basis_points_of_fill_notional"),
            ("leverage", &self.leverage, "leverage_multiple"),
            ("initial_margin", &self.initial_margin, "fraction_of_position_notional"),
            ("maintenance_margin", &self.maintenance_margin, "fraction_of_position_notional"),
            ("funding", &self.funding, "basis_points_per_funding_interval"),
        ] {
            if field.unit != expected_unit {
                return Err(format!("{name} has an invalid normalized unit"));
            }
            match field.availability {
                CostAvailability::Available => {
                    let value = field.value.ok_or_else(|| format!("{name} value is missing"))?;
                    let invalid_value = match name {
                        "funding" => !value.is_finite() || value <= -10_000.0 || value >= 10_000.0,
                        "leverage" => !value.is_finite() || value < 1.0 || value > 1_000.0,
                        "initial_margin" => !value.is_finite() || value <= 0.0 || value > 1.0,
                        "maintenance_margin" => !value.is_finite() || value < 0.0 || value >= 1.0,
                        _ => !value.is_finite() || value < 0.0 || value > 10_000.0,
                    };
                    let source_reference = field.source_reference.as_deref().unwrap_or("");
                    let invalid_published_reference = field.source == Some(CostSource::Published)
                        && !source_reference.starts_with("https://");
                    if invalid_value || field.source.is_none() || field.override_level.is_none()
                        || source_reference.is_empty() || invalid_published_reference {
                        return Err(format!("{name} has an invalid value or missing provenance"));
                    }
                }
                CostAvailability::Unavailable | CostAvailability::NotApplicable => {
                    if field.value.is_some() || field.source.is_some() || field.override_level.is_some()
                        || field.source_reference.as_deref().is_none_or(str::is_empty) {
                        return Err(format!("{name} unavailable field has inconsistent provenance"));
                    }
                }
            }
        }
        let leverage = self.leverage.value.ok_or("leverage is unavailable")?;
        let initial = self.initial_margin.value.ok_or("initial margin is unavailable")?;
        let maintenance = self.maintenance_margin.value;
        if leverage < 1.0 || !(0.0 < initial && initial <= 1.0)
            || leverage * initial + 1e-9 < 1.0
            || maintenance.is_some_and(|value| !(0.0 <= value && value < 1.0) || value > initial) {
            return Err("leverage and margin schedule are internally inconsistent".into());
        }
        Ok(())
    }

    /// Summarize the observed provider funding-rate series for this run.
    /// The execution engine still applies each timestamped event individually.
    pub fn apply_published_funding_observations(
        &mut self,
        rates: &[f64],
        source_reference: &str,
    ) -> Result<(), String> {
        if rates.is_empty() || source_reference.trim().is_empty()
            || rates.iter().any(|rate| !rate.is_finite() || *rate <= -1.0 || *rate >= 1.0) {
            return Err("published funding observations require finite rates in (-1, 1) and a source reference".into());
        }
        let mean_rate = rates.iter().sum::<f64>() / rates.len() as f64;
        let mean_bps = mean_rate * 10_000.0;
        if !mean_bps.is_finite() {
            return Err("published funding rate summary is non-finite".into());
        }
        self.funding.value = Some(mean_bps);
        self.funding.availability = CostAvailability::Available;
        self.funding.source = Some(CostSource::Published);
        self.funding.source_reference = Some(format!(
            "{source_reference}; mean of {} observed event rates; per-event rates were applied individually to execution.",
            rates.len()
        ));
        self.funding.override_level = Some(CostOverrideLevel::Run);
        self.validate()
    }

    /// Mark financing unavailable when a provider has no verifiable funding/swap model.
    pub fn mark_funding_unavailable(&mut self, reason: &str) {
        self.funding = CostField::unavailable("basis_points_per_funding_interval", reason);
    }

    /// Cap execution leverage by the initial-margin requirement.
    pub fn execution_leverage(&self) -> f64 {
        self.leverage.value.unwrap_or(1.0)
            .min(1.0 / self.initial_margin.value.unwrap_or(1.0))
    }
}

/// Resolve account settings and per-run overrides without mutating the provider default.
pub fn resolve_for_run_with_account(
    defaults: ProviderCostSchedule,
    account: Option<&ProviderCostOverrides>,
    run: Option<&ProviderCostOverrides>,
    legacy_commission_bps: Option<f64>,
    legacy_slippage_bps: Option<f64>,
) -> Result<ProviderCostSchedule, String> {
    let mut run_values = run.cloned().unwrap_or_default();
    run_values.commission_bps = run_values.commission_bps.or(legacy_commission_bps);
    run_values.slippage_bps = run_values.slippage_bps.or(legacy_slippage_bps);
    resolve_schedule(defaults, account, Some(&run_values))
}

/// Resolve each field independently using run > account > provider/instrument default.
/// Overrides inherit the default's unit and carry explicit assumed provenance.
pub fn resolve_for_run(
    defaults: ProviderCostSchedule,
    overrides: Option<&ProviderCostOverrides>,
    legacy_commission_bps: Option<f64>,
    legacy_slippage_bps: Option<f64>,
) -> Result<ProviderCostSchedule, String> {
    let mut merged = overrides.cloned().unwrap_or_default();
    merged.commission_bps = merged.commission_bps.or(legacy_commission_bps);
    merged.slippage_bps = merged.slippage_bps.or(legacy_slippage_bps);
    resolve_schedule(defaults, None, Some(&merged))
}

pub fn resolve_schedule(
    mut defaults: ProviderCostSchedule,
    account: Option<&ProviderCostOverrides>,
    run: Option<&ProviderCostOverrides>,
) -> Result<ProviderCostSchedule, String> {
    fn apply(field: &mut CostField, value: Option<f64>, level: CostOverrideLevel, name: &str) -> Result<(), String> {
        if let Some(value) = value {
            if field.availability != CostAvailability::Available {
                return Err(format!("{name} is unavailable or inapplicable for this provider/instrument and cannot be overridden"));
            }
            let invalid = !value.is_finite()
                || (value < 0.0 && name != "funding_bps_per_interval")
                || (name == "funding_bps_per_interval" && value <= -10_000.0);
            if invalid { return Err(format!("{name} override is outside its valid finite range")); }
            field.value = Some(value);
            field.availability = CostAvailability::Available;
            field.source = Some(CostSource::Assumed);
            field.source_reference = Some(format!("User-configured {name} override; not a provider-published rate."));
            field.override_level = Some(level);
        }
        Ok(())
    }
    macro_rules! resolve_field {
        ($field:ident, $key:ident) => {{
            if let Some(value) = run.and_then(|v| v.$key) { apply(&mut defaults.$field, Some(value), CostOverrideLevel::Run, stringify!($key))?; }
            else if let Some(value) = account.and_then(|v| v.$key) { apply(&mut defaults.$field, Some(value), CostOverrideLevel::Account, stringify!($key))?; }
        }};
    }
    resolve_field!(commission, commission_bps);
    resolve_field!(spread, spread_bps);
    resolve_field!(slippage, slippage_bps);
    resolve_field!(leverage, leverage);
    resolve_field!(initial_margin, initial_margin_ratio);
    resolve_field!(maintenance_margin, maintenance_margin_ratio);
    resolve_field!(funding, funding_bps_per_interval);
    defaults.validate()?;
    Ok(defaults)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn persisted_schedule_snapshot_round_trips_independently_of_later_defaults() {
        let original = resolve_schedule(
            ProviderCostSchedule::conservative_assumed("binance_usdm", "BTCUSDT", Some("account-1"), true),
            Some(&ProviderCostOverrides { commission_bps: Some(4.0), ..Default::default() }),
            Some(&ProviderCostOverrides { slippage_bps: Some(2.0), ..Default::default() }),
        ).unwrap();
        let encoded = serde_json::to_vec(&original).unwrap();
        let restored: ProviderCostSchedule = serde_json::from_slice(&encoded).unwrap();
        let changed_default = ProviderCostSchedule::conservative_assumed("binance_usdm", "BTCUSDT", Some("account-1"), true);
        assert_eq!(restored, original);
        assert_eq!(restored.commission.value, Some(4.0));
        assert_eq!(restored.slippage.value, Some(2.0));
        assert_ne!(restored.commission.value, changed_default.commission.value);
        assert_eq!(restored.commission.override_level, Some(CostOverrideLevel::Account));
        assert_eq!(restored.slippage.override_level, Some(CostOverrideLevel::Run));
    }

    #[test]
    fn five_historical_provider_defaults_are_explicitly_assumed_and_isolated() {
        let providers = ["alpaca", "exness", "binance_usdm", "binance_spot", "binance_coinm"];
        for provider in providers {
            let schedule = ProviderCostSchedule::conservative_assumed(provider, "BTC-USD", Some("acct-a"), provider.contains("binance_") && provider != "binance_spot");
            schedule.validate().unwrap();
            assert_eq!(schedule.provider_id, provider);
            assert_eq!(schedule.commission.source, Some(CostSource::Assumed));
            assert_ne!(schedule.instrument_id, "BTCUSDT");
        }
    }

    #[test]
    fn provider_owned_defaults_cover_exactly_the_five_historical_handlers() {
        let schedules = [
            crate::providers::alpaca::cost_schedule::default_schedule("AAPL", None),
            crate::providers::exness::cost_schedule::default_schedule("EURUSD", Some("acct")),
            crate::providers::binance_usdm::cost_schedule::default_schedule("BTCUSDT", None),
            crate::providers::binance_spot::cost_schedule::default_schedule("BTCUSDT", None),
            crate::providers::binance_coinm::cost_schedule::default_schedule("BTCUSD_PERP", None),
        ];
        let ids = schedules.iter().map(|schedule| schedule.provider_id.as_str()).collect::<std::collections::BTreeSet<_>>();
        assert_eq!(ids, ["alpaca", "binance_coinm", "binance_spot", "binance_usdm", "exness"].into_iter().collect());
        for schedule in schedules { schedule.validate().unwrap(); }
    }

    #[test]
    fn run_override_precedes_account_and_provider_default() {
        let defaults = ProviderCostSchedule::conservative_assumed("exness", "EURUSD", Some("account-1"), false);
        let account = ProviderCostOverrides { commission_bps: Some(8.0), ..Default::default() };
        let run = ProviderCostOverrides { commission_bps: Some(3.0), ..Default::default() };
        let resolved = resolve_schedule(defaults, Some(&account), Some(&run)).unwrap();
        assert_eq!(resolved.commission.value, Some(3.0));
        assert_eq!(resolved.commission.override_level, Some(CostOverrideLevel::Run));
    }

    #[test]
    fn account_overrides_are_isolated_and_do_not_mutate_provider_defaults() {
        let defaults = ProviderCostSchedule::conservative_assumed("binance_usdm", "BTCUSDT", None, true);
        let account_a_defaults = ProviderCostSchedule::conservative_assumed("binance_usdm", "BTCUSDT", Some("acct-a"), true);
        let account_b_defaults = ProviderCostSchedule::conservative_assumed("binance_usdm", "BTCUSDT", Some("acct-b"), true);
        let account_a = ProviderCostOverrides { commission_bps: Some(2.0), ..Default::default() };
        let account_b = ProviderCostOverrides { commission_bps: Some(7.0), ..Default::default() };
        let a = resolve_schedule(account_a_defaults, Some(&account_a), None).unwrap();
        let b = resolve_schedule(account_b_defaults, Some(&account_b), None).unwrap();
        assert_eq!(a.commission.value, Some(2.0));
        assert_eq!(b.commission.value, Some(7.0));
        assert_eq!(a.account_id.as_deref(), Some("acct-a"));
        assert_eq!(b.account_id.as_deref(), Some("acct-b"));
        assert_eq!(defaults.commission.value, Some(10.0));
        assert_eq!(a.commission.override_level, Some(CostOverrideLevel::Account));
        assert_eq!(b.commission.override_level, Some(CostOverrideLevel::Account));
    }

    #[test]
    fn account_override_precedes_provider_default() {
        let defaults = ProviderCostSchedule::conservative_assumed("alpaca", "AAPL", Some("account-1"), false);
        let account = ProviderCostOverrides { slippage_bps: Some(2.0), ..Default::default() };
        let resolved = resolve_schedule(defaults, Some(&account), None).unwrap();
        assert_eq!(resolved.slippage.value, Some(2.0));
        assert_eq!(resolved.slippage.override_level, Some(CostOverrideLevel::Account));
    }

    #[test]
    fn invalid_and_non_finite_overrides_fail_closed() {
        let defaults = ProviderCostSchedule::conservative_assumed("binance_usdm", "BTCUSDT", None, true);
        for value in [-1.0, f64::NAN, f64::INFINITY] {
            let run = ProviderCostOverrides { commission_bps: Some(value), ..Default::default() };
            assert!(resolve_schedule(defaults.clone(), None, Some(&run)).is_err());
        }
    }

    #[test]
    fn account_override_cannot_turn_non_applicable_funding_on() {
        let defaults = ProviderCostSchedule::conservative_assumed("binance_spot", "BTCUSDT", Some("acct"), false);
        let account = ProviderCostOverrides { funding_bps_per_interval: Some(3.0), ..Default::default() };
        assert!(resolve_schedule(defaults, Some(&account), None).is_err());
    }

    #[test]
    fn schedule_bson_round_trip_preserves_published_provenance_and_account_identity() {
        let mut schedule = crate::providers::binance_usdm::cost_schedule::default_schedule("BTCUSDT", Some("acct-1"));
        schedule.apply_published_funding_observations(
            &[0.0001, -0.0001],
            "https://fapi.binance.com/fapi/v1/fundingRate",
        ).unwrap();
        let document = mongodb::bson::to_document(&schedule).unwrap();
        let restored: ProviderCostSchedule = mongodb::bson::from_document(document).unwrap();
        assert_eq!(restored, schedule);
        assert_eq!(restored.account_id.as_deref(), Some("acct-1"));
        assert_eq!(restored.funding.source, Some(CostSource::Published));
    }

    #[test]
    fn account_override_bson_round_trip_preserves_signed_funding_and_null_inheritance() {
        let overrides = ProviderCostOverrides {
            commission_bps: Some(2.5),
            funding_bps_per_interval: Some(-1.25),
            ..Default::default()
        };
        let document = mongodb::bson::to_document(&overrides).unwrap();
        let restored: ProviderCostOverrides = mongodb::bson::from_document(document).unwrap();
        assert_eq!(restored, overrides);
        assert_eq!(restored.spread_bps, None);
        assert_eq!(restored.funding_bps_per_interval, Some(-1.25));
    }

    #[test]
    fn published_funding_series_is_provenanced_and_summarized() {
        let mut schedule = ProviderCostSchedule::conservative_assumed("binance_usdm", "BTCUSDT", None, true);
        schedule.apply_published_funding_observations(
            &[0.0001, -0.0001],
            "https://fapi.binance.com/fapi/v1/fundingRate",
        ).unwrap();
        assert_eq!(schedule.funding.source, Some(CostSource::Published));
        assert_eq!(schedule.funding.value, Some(0.0));
        assert_eq!(schedule.funding.override_level, Some(CostOverrideLevel::Run));
    }

    #[test]
    fn units_are_validated_and_funding_can_be_signed() {
        let mut schedule = ProviderCostSchedule::conservative_assumed("binance_usdm", "BTCUSDT", None, true);
        schedule.funding.value = Some(-2.5);
        schedule.validate().unwrap();
        schedule.spread.unit = "percent".into();
        assert!(schedule.validate().is_err());
    }

    #[test]
    fn funding_is_explicitly_not_applicable_for_cash_and_equity_models() {
        for provider in ["alpaca", "binance_spot"] {
            let schedule = ProviderCostSchedule::conservative_assumed(provider, "SPOT", None, false);
            assert_eq!(schedule.funding.availability, CostAvailability::NotApplicable);
            assert!(schedule.funding.value.is_none());
        }
    }
}
