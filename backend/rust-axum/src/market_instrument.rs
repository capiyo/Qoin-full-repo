//! Provider-neutral instrument master contract for Qoin's multi-market engine.
//!
//! This contract keeps market identity and native contract semantics separate
//! from provider symbols. It covers spot instruments and listed/OTC derivatives;
//! it does not imply that a quote source or execution adapter is connected.

use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MarketClass {
    Forex,
    Equity,
    Etf,
    Index,
    Commodity,
    FixedIncome,
    CryptoSpot,
    Future,
    Option,
    Forward,
    PerpetualSwap,
}

impl MarketClass {
    pub fn is_derivative(self) -> bool {
        matches!(self, Self::Future | Self::Option | Self::Forward | Self::PerpetualSwap)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OptionRight {
    Call,
    Put,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SettlementType {
    Cash,
    Physical,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OptionExerciseStyle {
    European,
    American,
    Bermudan,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InstrumentDefinition {
    /// Stable Qoin identity. Must not be a broker's display symbol.
    pub instrument_id: String,
    pub market_class: MarketClass,
    /// Exchange, OTC venue, broker venue, or data-source venue namespace.
    pub venue_id: String,
    /// Provider-native symbol retained for adapter lookups and provenance.
    pub native_symbol: String,
    pub underlying_instrument_id: Option<String>,
    pub base_currency: Option<String>,
    pub quote_currency: String,
    pub settlement_currency: String,
    /// Linear underlying units per native quantity unit; inverse face value conversion
    /// is represented separately by contract_value.
    pub contract_multiplier: Decimal,
    pub tick_size: Decimal,
    pub quantity_step: Decimal,
    /// Provider-published minimum completed-bar volume; never inferred from order quantity_step.
    #[serde(default)]
    pub activity_threshold: Option<Decimal>,
    pub expiry_ts_ms: Option<i64>,
    pub strike_price: Option<Decimal>,
    pub option_right: Option<OptionRight>,
    pub settlement_type: Option<SettlementType>,
    pub exercise_style: Option<OptionExerciseStyle>,
    pub margin_currency: Option<String>,
    pub inverse: bool,
    /// Face value per contract for inverse contracts, denominated in quote currency.
    pub contract_value: Option<Decimal>,
    /// Funding cadence for perpetual swaps; required for perpetual contracts.
    pub funding_interval_ms: Option<i64>,
    pub last_trade_ts_ms: Option<i64>,
    pub delivery_ts_ms: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstrumentDefinitionError {
    InvalidIdentifier(&'static str),
    InvalidCurrency(&'static str),
    InvalidIncrement(&'static str),
    MissingDerivativeField(&'static str),
    UnexpectedDerivativeField(&'static str),
    InvalidExpiry,
    InvalidStrike,
    MissingActivityThreshold,
    ExecutionMappingMismatch(&'static str),
}

impl std::fmt::Display for InstrumentDefinitionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidIdentifier(field) => write!(f, "invalid instrument {field}"),
            Self::InvalidCurrency(field) => write!(f, "invalid instrument {field}"),
            Self::InvalidIncrement(field) => write!(f, "instrument {field} must be positive"),
            Self::MissingDerivativeField(field) => write!(f, "derivative instrument requires {field}"),
            Self::UnexpectedDerivativeField(field) => write!(f, "non-applicable derivative field {field} was supplied"),
            Self::InvalidExpiry => write!(f, "derivative expiry must be a positive Unix-millisecond timestamp"),
            Self::InvalidStrike => write!(f, "option strike must be positive"),
            Self::MissingActivityThreshold => write!(f, "volume activity threshold is missing from provider instrument metadata"),
            Self::ExecutionMappingMismatch(field) => write!(f, "market and execution instrument disagree on {field}"),
        }
    }
}

impl std::error::Error for InstrumentDefinitionError {}

fn valid_identifier(value: &str) -> bool {
    !value.trim().is_empty()
        && value.len() <= 128
        && !value.chars().any(char::is_control)
}

fn valid_currency(value: &str) -> bool {
    (3..=12).contains(&value.len())
        && value.bytes().all(|byte| byte.is_ascii_alphanumeric())
}

impl InstrumentDefinition {
    pub fn validate(&self) -> Result<(), InstrumentDefinitionError> {
        for (field, value) in [
            ("instrument_id", self.instrument_id.as_str()),
            ("venue_id", self.venue_id.as_str()),
            ("native_symbol", self.native_symbol.as_str()),
        ] {
            if !valid_identifier(value) {
                return Err(InstrumentDefinitionError::InvalidIdentifier(field));
            }
        }

        for (field, value) in [
            ("quote_currency", self.quote_currency.as_str()),
            ("settlement_currency", self.settlement_currency.as_str()),
        ] {
            if !valid_currency(value) {
                return Err(InstrumentDefinitionError::InvalidCurrency(field));
            }
        }
        if self.base_currency.as_deref().is_some_and(|value| !valid_currency(value)) {
            return Err(InstrumentDefinitionError::InvalidCurrency("base_currency"));
        }
        if matches!(self.market_class, MarketClass::Forex | MarketClass::CryptoSpot)
            && self.base_currency.is_none() {
            return Err(InstrumentDefinitionError::InvalidCurrency("base_currency"));
        }

        for (field, value) in [
            ("contract_multiplier", self.contract_multiplier),
            ("tick_size", self.tick_size),
            ("quantity_step", self.quantity_step),
        ] {
            if value <= Decimal::ZERO {
                return Err(InstrumentDefinitionError::InvalidIncrement(field));
            }
        }
        if self.activity_threshold.is_some_and(|value| value <= Decimal::ZERO) {
            return Err(InstrumentDefinitionError::InvalidIncrement("activity_threshold"));
        }

        if let Some(underlying) = self.underlying_instrument_id.as_deref() {
            if !valid_identifier(underlying) {
                return Err(InstrumentDefinitionError::InvalidIdentifier("underlying_instrument_id"));
            }
        }

        if self.market_class.is_derivative() {
            let margin = self.margin_currency.as_deref()
                .ok_or(InstrumentDefinitionError::MissingDerivativeField("margin_currency"))?;
            if !valid_currency(margin) {
                return Err(InstrumentDefinitionError::InvalidCurrency("margin_currency"));
            }
            if self.inverse && self.contract_value.is_none_or(|value| value <= Decimal::ZERO) {
                return Err(InstrumentDefinitionError::MissingDerivativeField("positive_inverse_contract_value"));
            }
            if !self.inverse && self.contract_value.is_some() {
                return Err(InstrumentDefinitionError::UnexpectedDerivativeField("contract_value"));
            }
            if self.last_trade_ts_ms.is_some_and(|time| time <= 0)
                || self.delivery_ts_ms.is_some_and(|time| time <= 0) {
                return Err(InstrumentDefinitionError::InvalidExpiry);
            }
            if let Some(expiry) = self.expiry_ts_ms {
                if self.last_trade_ts_ms.is_some_and(|time| time > expiry)
                    || self.delivery_ts_ms.is_some_and(|time| time > expiry) {
                    return Err(InstrumentDefinitionError::InvalidExpiry);
                }
            }
        }

        match self.market_class {
            MarketClass::Option => {
                if self.funding_interval_ms.is_some() {
                    return Err(InstrumentDefinitionError::UnexpectedDerivativeField("funding_interval_ms"));
                }
                if self.underlying_instrument_id.is_none() {
                    return Err(InstrumentDefinitionError::MissingDerivativeField("underlying_instrument_id"));
                }
                if self.expiry_ts_ms.is_none() {
                    return Err(InstrumentDefinitionError::MissingDerivativeField("expiry_ts_ms"));
                }
                if self.strike_price.is_none() {
                    return Err(InstrumentDefinitionError::MissingDerivativeField("strike_price"));
                }
                if self.option_right.is_none() {
                    return Err(InstrumentDefinitionError::MissingDerivativeField("option_right"));
                }
                if self.settlement_type.is_none() {
                    return Err(InstrumentDefinitionError::MissingDerivativeField("settlement_type"));
                }
                if self.exercise_style.is_none() {
                    return Err(InstrumentDefinitionError::MissingDerivativeField("exercise_style"));
                }
                if self.strike_price.is_some_and(|strike| strike <= Decimal::ZERO) {
                    return Err(InstrumentDefinitionError::InvalidStrike);
                }
                if self.expiry_ts_ms.is_some_and(|expiry| expiry <= 0) {
                    return Err(InstrumentDefinitionError::InvalidExpiry);
                }
            }
            MarketClass::Future | MarketClass::Forward => {
                if self.funding_interval_ms.is_some() {
                    return Err(InstrumentDefinitionError::UnexpectedDerivativeField("funding_interval_ms"));
                }
                if self.exercise_style.is_some() {
                    return Err(InstrumentDefinitionError::UnexpectedDerivativeField("exercise_style"));
                }
                if self.settlement_type.is_none() {
                    return Err(InstrumentDefinitionError::MissingDerivativeField("settlement_type"));
                }
                if self.underlying_instrument_id.is_none() {
                    return Err(InstrumentDefinitionError::MissingDerivativeField("underlying_instrument_id"));
                }
                if self.expiry_ts_ms.is_none() {
                    return Err(InstrumentDefinitionError::MissingDerivativeField("expiry_ts_ms"));
                }
                if self.expiry_ts_ms.is_some_and(|expiry| expiry <= 0) {
                    return Err(InstrumentDefinitionError::InvalidExpiry);
                }
                if self.strike_price.is_some() {
                    return Err(InstrumentDefinitionError::UnexpectedDerivativeField("strike_price"));
                }
                if self.option_right.is_some() {
                    return Err(InstrumentDefinitionError::UnexpectedDerivativeField("option_right"));
                }
            }
            MarketClass::PerpetualSwap => {
                if self.exercise_style.is_some() || self.last_trade_ts_ms.is_some() || self.delivery_ts_ms.is_some() {
                    return Err(InstrumentDefinitionError::UnexpectedDerivativeField("perpetual_expiry_or_exercise_terms"));
                }
                if self.funding_interval_ms.is_none_or(|interval| interval <= 0) {
                    return Err(InstrumentDefinitionError::MissingDerivativeField("funding_interval_ms"));
                }
                if self.settlement_type.is_none() {
                    return Err(InstrumentDefinitionError::MissingDerivativeField("settlement_type"));
                }
                if self.underlying_instrument_id.is_none() {
                    return Err(InstrumentDefinitionError::MissingDerivativeField("underlying_instrument_id"));
                }
                if self.expiry_ts_ms.is_some() {
                    return Err(InstrumentDefinitionError::UnexpectedDerivativeField("expiry_ts_ms"));
                }
                if self.strike_price.is_some() || self.option_right.is_some() {
                    return Err(InstrumentDefinitionError::UnexpectedDerivativeField("option_terms"));
                }
            }
            _ => {
                if self.expiry_ts_ms.is_some() || self.strike_price.is_some() || self.option_right.is_some()
                    || self.settlement_type.is_some() || self.exercise_style.is_some()
                    || self.margin_currency.is_some() || self.inverse || self.contract_value.is_some()
                    || self.funding_interval_ms.is_some() || self.last_trade_ts_ms.is_some()
                    || self.delivery_ts_ms.is_some() {
                    return Err(InstrumentDefinitionError::UnexpectedDerivativeField("derivative_terms"));
                }
                if self.underlying_instrument_id.is_some() {
                    return Err(InstrumentDefinitionError::UnexpectedDerivativeField("underlying_instrument_id"));
                }
            }
        }

        Ok(())
    }

    /// Reject derivative contracts that have passed their final executable
    /// timestamp. The caller supplies the engine's clock so live execution and
    /// historical simulation can evaluate the same contract deterministically.
    /// Return the activity clock and threshold permitted by validated provider metadata.
    /// Forex uses provider tick events. Other markets require a provider-published volume threshold.
    pub fn activity_config(&self) -> Result<(crate::adaptive_timing::ActivityUnit, Option<f64>), InstrumentDefinitionError> {
        if self.market_class == MarketClass::Forex {
            return Ok((crate::adaptive_timing::ActivityUnit::Ticks, None));
        }
        let threshold = self.activity_threshold.ok_or(InstrumentDefinitionError::MissingActivityThreshold)?;
        let threshold = threshold.to_string().parse::<f64>()
            .ok().filter(|value| value.is_finite() && *value > 0.0)
            .ok_or(InstrumentDefinitionError::InvalidIncrement("activity_threshold"))?;
        Ok((crate::adaptive_timing::ActivityUnit::Volume, Some(threshold)))
    }

    pub fn validate_tradable_at(&self, now_ms: i64) -> Result<(), InstrumentDefinitionError> {
        self.validate()?;
        if now_ms <= 0 {
            return Err(InstrumentDefinitionError::InvalidExpiry);
        }
        if self.market_class.is_derivative() {
            for cutoff in [self.last_trade_ts_ms, self.expiry_ts_ms, self.delivery_ts_ms]
                .into_iter().flatten()
            {
                if cutoff <= now_ms {
                    return Err(InstrumentDefinitionError::InvalidExpiry);
                }
            }
        }
        Ok(())
    }

    /// Verify that a broker execution specification refers to this exact
    /// market instrument. This prevents routing a quote or order against a
    /// different venue symbol, currency or contract multiplier.
    pub fn validate_execution_mapping(
        &self,
        execution: &crate::broker_contract::InstrumentSpec,
    ) -> Result<(), InstrumentDefinitionError> {
        self.validate().map_err(|_| InstrumentDefinitionError::ExecutionMappingMismatch("market_definition"))?;
        // The caller validates the execution spec before invoking this mapping
        // check. Calling execution.validate() here would recurse when the
        // canonical contract is used by InstrumentSpec::validate().

        let expected_asset_class = match self.market_class {
            MarketClass::Forex => crate::broker_contract::AssetClass::Forex,
            MarketClass::Equity => crate::broker_contract::AssetClass::Equity,
            MarketClass::Etf => crate::broker_contract::AssetClass::Etf,
            MarketClass::Index => crate::broker_contract::AssetClass::Index,
            MarketClass::Commodity => crate::broker_contract::AssetClass::Commodity,
            MarketClass::FixedIncome => crate::broker_contract::AssetClass::FixedIncome,
            MarketClass::CryptoSpot => crate::broker_contract::AssetClass::Crypto,
            MarketClass::Future | MarketClass::Option | MarketClass::Forward | MarketClass::PerpetualSwap =>
                crate::broker_contract::AssetClass::Derivative,
        };
        if execution.asset_class != expected_asset_class {
            return Err(InstrumentDefinitionError::ExecutionMappingMismatch("asset_class"));
        }
        for (matches, field) in [
            (execution.instrument_id == self.instrument_id, "instrument_id"),
            (execution.venue_id == self.venue_id, "venue_id"),
            (execution.broker_symbol == self.native_symbol, "native_symbol"),
            (execution.base_currency == self.base_currency, "base_currency"),
            (execution.quote_currency == self.quote_currency, "quote_currency"),
            (execution.settlement_currency == self.settlement_currency, "settlement_currency"),
            (execution.contract_multiplier == self.contract_multiplier, "contract_multiplier"),
            (execution.tick_size == self.tick_size, "tick_size"),
            (execution.quantity_step == self.quantity_step, "quantity_step"),
        ] {
            if !matches {
                return Err(InstrumentDefinitionError::ExecutionMappingMismatch(field));
            }
        }
        if self.market_class.is_derivative() {
            if execution.derivative_definition.as_ref() != Some(self) {
                return Err(InstrumentDefinitionError::ExecutionMappingMismatch("derivative_contract_terms"));
            }
        } else if execution.derivative_definition.is_some() {
            return Err(InstrumentDefinitionError::ExecutionMappingMismatch("unexpected_derivative_contract_terms"));
        }
        Ok(())
    }

}

#[cfg(test)]
mod tests {
    use super::*;

    fn definition(market_class: MarketClass) -> InstrumentDefinition {
        InstrumentDefinition {
            instrument_id: "qoin:EURUSD".into(),
            market_class,
            venue_id: "test_venue".into(),
            native_symbol: "EURUSD".into(),
            underlying_instrument_id: None,
            base_currency: Some("EUR".into()),
            quote_currency: "USD".into(),
            settlement_currency: "USD".into(),
            contract_multiplier: Decimal::from(1u32),
            tick_size: Decimal::new(1, 4),
            quantity_step: Decimal::new(1, 2),
            activity_threshold: None,
            expiry_ts_ms: None,
            strike_price: None,
            option_right: None,
            settlement_type: None,
            exercise_style: None,
            margin_currency: None,
            inverse: false,
            contract_value: None,
            funding_interval_ms: None,
            last_trade_ts_ms: None,
            delivery_ts_ms: None,
        }
    }

    #[test]
    fn spot_forex_and_equity_are_valid_first_class_market_instruments() {
        let fx = definition(MarketClass::Forex);
        let mut equity = definition(MarketClass::Equity);
        equity.instrument_id = "qoin:AAPL".into();
        equity.native_symbol = "AAPL".into();
        equity.base_currency = None;
        assert!(fx.validate().is_ok());
        assert!(equity.validate().is_ok());
    }

    #[test]
    fn crypto_spot_requires_a_canonical_base_and_quote_currency() {
        let mut crypto=definition(MarketClass::CryptoSpot);
        crypto.instrument_id="binance_spot:BTCUSDT".into();
        crypto.venue_id="binance_spot".into();
        crypto.native_symbol="BTCUSDT".into();
        crypto.base_currency=Some("BTC".into());
        crypto.quote_currency="USDT".into();
        crypto.settlement_currency="USDT".into();
        assert!(crypto.validate().is_ok());
        crypto.base_currency=None;
        assert_eq!(crypto.validate(),Err(InstrumentDefinitionError::InvalidCurrency("base_currency")));
    }

    #[test]
    fn futures_require_underlying_and_expiry_without_option_terms() {
        let mut future = definition(MarketClass::Future);
        future.instrument_id = "qoin:ES:202703".into();
        future.native_symbol = "ESH27".into();
        future.underlying_instrument_id = Some("qoin:SPX".into());
        future.expiry_ts_ms = Some(1_800_000_000_000);
        future.settlement_type = Some(SettlementType::Cash);
        future.margin_currency = Some("USD".into());
        assert!(future.validate().is_ok());
        future.expiry_ts_ms = None;
        assert_eq!(future.validate(), Err(InstrumentDefinitionError::MissingDerivativeField("expiry_ts_ms")));
    }

    #[test]
    fn options_require_underlying_expiry_strike_right_and_settlement() {
        let mut option = definition(MarketClass::Option);
        option.instrument_id = "qoin:AAPL:20270115:C:250".into();
        option.native_symbol = "AAPL270115C00250000".into();
        option.underlying_instrument_id = Some("qoin:AAPL".into());
        option.expiry_ts_ms = Some(1_800_000_000_000);
        option.strike_price = Some(Decimal::from(250u32));
        option.option_right = Some(OptionRight::Call);
        option.settlement_type = Some(SettlementType::Physical);
        option.exercise_style = Some(OptionExerciseStyle::American);
        option.margin_currency = Some("USD".into());
        assert!(option.validate().is_ok());
        option.strike_price = None;
        assert_eq!(option.validate(), Err(InstrumentDefinitionError::MissingDerivativeField("strike_price")));
    }

    #[test]
    fn perpetual_swaps_must_not_have_an_expiry() {
        let mut perpetual = definition(MarketClass::PerpetualSwap);
        perpetual.instrument_id = "qoin:BTCUSDT:PERP".into();
        perpetual.native_symbol = "BTCUSDT".into();
        perpetual.underlying_instrument_id = Some("qoin:BTC".into());
        perpetual.settlement_type = Some(SettlementType::Cash);
        perpetual.margin_currency = Some("USD".into());
        perpetual.funding_interval_ms = Some(28_800_000);
        assert!(perpetual.validate().is_ok());
        perpetual.expiry_ts_ms = Some(1_800_000_000_000);
        assert_eq!(perpetual.validate(), Err(InstrumentDefinitionError::UnexpectedDerivativeField("expiry_ts_ms")));
    }

    #[test]
    fn activity_threshold_is_provider_metadata_not_order_quantity_step() {
        let forex = definition(MarketClass::Forex);
        assert_eq!(forex.activity_config().unwrap().0, crate::adaptive_timing::ActivityUnit::Ticks);
        assert_eq!(forex.activity_config().unwrap().1, None);
        let mut equity = definition(MarketClass::Equity);
        assert_eq!(equity.activity_config(), Err(InstrumentDefinitionError::MissingActivityThreshold));
        equity.activity_threshold = Some(Decimal::from(250));
        assert_eq!(equity.activity_config().unwrap().0, crate::adaptive_timing::ActivityUnit::Volume);
        assert_eq!(equity.activity_config().unwrap().1, Some(250.0));
        equity.activity_threshold = Some(Decimal::ZERO);
        assert_eq!(equity.validate(), Err(InstrumentDefinitionError::InvalidIncrement("activity_threshold")));
    }

    #[test]
    fn execution_binding_must_match_market_identity_and_contract_terms() {
        let market = definition(MarketClass::Forex);
        let execution = crate::broker_contract::InstrumentSpec {
            instrument_id: market.instrument_id.clone(),
            broker_id: "broker".into(),
            venue_id: market.venue_id.clone(),
            broker_symbol: market.native_symbol.clone(),
            asset_class: crate::broker_contract::AssetClass::Forex,
            base_currency: market.base_currency.clone(),
            quote_currency: market.quote_currency.clone(),
            settlement_currency: market.settlement_currency.clone(),
            quantity_unit: crate::broker_contract::QuantityUnit::Units,
            contract_multiplier: market.contract_multiplier,
            tick_size: market.tick_size,
            quantity_step: market.quantity_step,
            minimum_quantity: Decimal::new(1, 2),
            minimum_notional: None,
            price_currency_to_account_rate: Decimal::ONE,
            conversion_rate_observed_at_ms: 1,
            derivative_definition: None,
        };
        assert!(market.validate_execution_mapping(&execution).is_ok());
        let mut mismatched = execution;
        mismatched.venue_id = "different_venue".into();
        assert_eq!(
            market.validate_execution_mapping(&mismatched),
            Err(InstrumentDefinitionError::ExecutionMappingMismatch("venue_id"))
        );
    }

    #[test]
    fn derivative_definition_cannot_bind_to_execution_spec_without_contract_terms() {
        let mut future = definition(MarketClass::Future);
        future.underlying_instrument_id = Some("qoin:SPX".into());
        future.expiry_ts_ms = Some(1_800_000_000_000);
        future.settlement_type = Some(SettlementType::Cash);
        future.margin_currency = Some("USD".into());
        let execution = crate::broker_contract::InstrumentSpec {
            instrument_id: future.instrument_id.clone(),
            broker_id: "broker".into(),
            venue_id: future.venue_id.clone(),
            broker_symbol: future.native_symbol.clone(),
            asset_class: crate::broker_contract::AssetClass::Derivative,
            base_currency: future.base_currency.clone(),
            quote_currency: future.quote_currency.clone(),
            settlement_currency: future.settlement_currency.clone(),
            quantity_unit: crate::broker_contract::QuantityUnit::Contracts,
            contract_multiplier: future.contract_multiplier,
            tick_size: future.tick_size,
            quantity_step: future.quantity_step,
            minimum_quantity: Decimal::ONE,
            minimum_notional: None,
            price_currency_to_account_rate: Decimal::ONE,
            conversion_rate_observed_at_ms: 1,
            derivative_definition: Some(future.clone()),
        };
        assert!(future.validate_execution_mapping(&execution).is_ok());
        let mut mismatched = execution;
        mismatched.derivative_definition.as_mut().unwrap().expiry_ts_ms = Some(1_900_000_000_000);
        assert_eq!(
            future.validate_execution_mapping(&mismatched),
            Err(InstrumentDefinitionError::ExecutionMappingMismatch("derivative_contract_terms"))
        );
    }


    #[test]
    fn derivative_contracts_stop_being_tradable_at_last_trade_expiry_or_delivery() {
        let mut future = definition(MarketClass::Future);
        future.underlying_instrument_id = Some("qoin:SPX".into());
        future.expiry_ts_ms = Some(30_000);
        future.last_trade_ts_ms = Some(20_000);
        future.delivery_ts_ms = Some(29_000);
        future.settlement_type = Some(SettlementType::Cash);
        future.margin_currency = Some("USD".into());
        assert!(future.validate_tradable_at(19_999).is_ok());
        assert_eq!(future.validate_tradable_at(20_000), Err(InstrumentDefinitionError::InvalidExpiry));
        future.last_trade_ts_ms = None;
        assert!(future.validate_tradable_at(20_000).is_ok());
        assert_eq!(future.validate_tradable_at(29_000), Err(InstrumentDefinitionError::InvalidExpiry));
        assert_eq!(future.validate_tradable_at(30_000), Err(InstrumentDefinitionError::InvalidExpiry));
    }

    #[test]
    fn rejects_invalid_tick_size_and_non_derivative_expiry() {
        let mut equity = definition(MarketClass::Equity);
        equity.tick_size = Decimal::ZERO;
        assert_eq!(equity.validate(), Err(InstrumentDefinitionError::InvalidIncrement("tick_size")));
        equity.tick_size = Decimal::new(1, 2);
        equity.expiry_ts_ms = Some(1_800_000_000_000);
        assert_eq!(equity.validate(), Err(InstrumentDefinitionError::UnexpectedDerivativeField("derivative_terms")));
    }
}
