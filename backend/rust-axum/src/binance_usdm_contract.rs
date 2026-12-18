//! Binance USD-M linear-contract arithmetic.
//!
//! USD-M contracts use linear quote-currency P&L and margin calculations.
//! Kept separate from COIN-M inverse/base-settled formulas to prevent mixing
//! contract conventions in risk and reconciliation code.
use rust_decimal::Decimal;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LinearSide { Long, Short }

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct UsdmContractTerms {
    /// Base units represented by one contract. For Binance USD-M quantity
    /// this is normally one; it remains explicit for normalized instruments.
    pub base_units_per_contract: Decimal,
    pub leverage: Decimal,
}

impl UsdmContractTerms {
    pub(crate) fn validate(self) -> Result<(), &'static str> {
        if self.base_units_per_contract <= Decimal::ZERO {
            return Err("USD-M base units per contract must be positive");
        }
        if self.leverage < Decimal::ONE {
            return Err("USD-M leverage must be at least one");
        }
        Ok(())
    }
}

/// Linear realized P&L in quote/settlement currency, before fees and funding.
pub(crate) fn linear_realized_pnl(
    side: LinearSide,
    quantity: Decimal,
    entry_price: Decimal,
    exit_price: Decimal,
    terms: UsdmContractTerms,
) -> Result<Decimal, &'static str> {
    terms.validate()?;
    if quantity <= Decimal::ZERO || entry_price <= Decimal::ZERO || exit_price <= Decimal::ZERO {
        return Err("USD-M quantity and prices must be positive");
    }
    let price_delta = match side {
        LinearSide::Long => exit_price.checked_sub(entry_price),
        LinearSide::Short => entry_price.checked_sub(exit_price),
    }.ok_or("USD-M price delta overflow")?;
    quantity.checked_mul(terms.base_units_per_contract)
        .and_then(|units| units.checked_mul(price_delta))
        .ok_or("USD-M realized P&L overflow")
}

/// Simplified initial margin estimate in quote currency. Provider risk tiers,
/// maintenance margin, fees, portfolio offsets and leverage brackets are not
/// represented; never substitute this for Binance's account-specific margin API.
pub(crate) fn linear_initial_margin(
    quantity: Decimal,
    mark_price: Decimal,
    terms: UsdmContractTerms,
) -> Result<Decimal, &'static str> {
    terms.validate()?;
    if quantity <= Decimal::ZERO || mark_price <= Decimal::ZERO {
        return Err("USD-M quantity and mark price must be positive");
    }
    quantity.checked_mul(terms.base_units_per_contract)
        .and_then(|units| units.checked_mul(mark_price))
        .and_then(|notional| notional.checked_div(terms.leverage))
        .ok_or("USD-M initial margin arithmetic overflow")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::str::FromStr;
    fn d(value: &str) -> Decimal { Decimal::from_str(value).unwrap() }
    fn terms() -> UsdmContractTerms {
        UsdmContractTerms { base_units_per_contract: Decimal::ONE, leverage: d("10") }
    }

    #[test]
    fn linear_long_and_short_pnl_settle_in_quote_currency() {
        assert_eq!(linear_realized_pnl(LinearSide::Long,d("2"),d("20000"),d("21000"),terms()).unwrap(),d("2000"));
        assert_eq!(linear_realized_pnl(LinearSide::Short,d("2"),d("20000"),d("19000"),terms()).unwrap(),d("2000"));
    }

    #[test]
    fn linear_loss_is_negative() {
        assert_eq!(linear_realized_pnl(LinearSide::Long,d("2"),d("20000"),d("19000"),terms()).unwrap(),d("-2000"));
    }

    #[test]
    fn initial_margin_is_quote_currency_not_base_asset() {
        assert_eq!(linear_initial_margin(d("2"),d("20000"),terms()).unwrap(),d("4000"));
    }

    #[test]
    fn supports_explicit_contract_multiplier() {
        let multiplier=UsdmContractTerms{base_units_per_contract:d("0.01"),leverage:d("5")};
        assert_eq!(linear_realized_pnl(LinearSide::Long,d("10"),d("100"),d("110"),multiplier).unwrap(),d("1"));
    }

    #[test]
    fn rejects_non_positive_inputs_and_invalid_terms() {
        assert!(linear_realized_pnl(LinearSide::Long,d("0"),d("1"),d("2"),terms()).is_err());
        assert!(linear_initial_margin(d("1"),d("0"),terms()).is_err());
        assert!(linear_initial_margin(d("1"),d("1"),UsdmContractTerms{base_units_per_contract:Decimal::ZERO,leverage:Decimal::ONE}).is_err());
    }
}
