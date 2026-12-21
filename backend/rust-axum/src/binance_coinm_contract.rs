//! Binance COIN-M inverse-contract arithmetic.
//!
//! COIN-M contracts have a fixed quote-currency face value and settle P&L in
//! the underlying/base asset. These formulas are deliberately separate from
//! linear USD-M arithmetic. They are pure accounting primitives, not an
//! execution adapter or authorization to submit orders.
use rust_decimal::Decimal;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum InverseSide {
    Long,
    Short,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct CoinmContractTerms {
    /// Fixed face value of one contract, denominated in quote currency (USD).
    pub contract_value_quote: Decimal,
    /// Leverage used only for an initial-margin estimate.
    pub leverage: Decimal,
}

impl CoinmContractTerms {
    pub(crate) fn validate(self) -> Result<(), &'static str> {
        if self.contract_value_quote <= Decimal::ZERO {
            return Err("COIN-M contract face value must be positive");
        }
        if self.leverage < Decimal::ONE {
            return Err("COIN-M leverage must be at least one");
        }
        Ok(())
    }
}

/// Returns the signed realized P&L in settlement/base currency.
///
/// Long:  N * face_value * (1/entry - 1/exit)
/// Short: N * face_value * (1/exit - 1/entry)
///
/// Positive values are profit; negative values are loss. Fees and funding are
/// intentionally excluded and must be accounted for as separate ledger items.
pub(crate) fn inverse_realized_pnl(
    side: InverseSide,
    contracts: Decimal,
    entry_price: Decimal,
    exit_price: Decimal,
    terms: CoinmContractTerms,
) -> Result<Decimal, &'static str> {
    terms.validate()?;
    if contracts <= Decimal::ZERO || entry_price <= Decimal::ZERO || exit_price <= Decimal::ZERO {
        return Err("COIN-M contracts and prices must be positive");
    }
    let inverse_entry = Decimal::ONE.checked_div(entry_price)
        .ok_or("COIN-M entry reciprocal overflow")?;
    let inverse_exit = Decimal::ONE.checked_div(exit_price)
        .ok_or("COIN-M exit reciprocal overflow")?;
    let price_delta = match side {
        InverseSide::Long => inverse_entry.checked_sub(inverse_exit),
        InverseSide::Short => inverse_exit.checked_sub(inverse_entry),
    }.ok_or("COIN-M inverse price delta overflow")?;
    contracts.checked_mul(terms.contract_value_quote)
        .and_then(|face| face.checked_mul(price_delta))
        .ok_or("COIN-M realized P&L overflow")
}

/// Returns quote-currency face value divided by mark price and leverage,
/// denominated in the base/settlement asset. This is an estimate only; provider
/// margin brackets, risk tiers, fees and portfolio offsets can increase it.
pub(crate) fn inverse_initial_margin(
    contracts: Decimal,
    mark_price: Decimal,
    terms: CoinmContractTerms,
) -> Result<Decimal, &'static str> {
    terms.validate()?;
    if contracts <= Decimal::ZERO || mark_price <= Decimal::ZERO {
        return Err("COIN-M contracts and mark price must be positive");
    }
    contracts.checked_mul(terms.contract_value_quote)
        .and_then(|face| face.checked_div(mark_price))
        .and_then(|base_notional| base_notional.checked_div(terms.leverage))
        .ok_or("COIN-M initial margin arithmetic overflow")
}

/// Mark-to-market unrealized P&L in the contract's base-asset settlement currency.
pub(crate) fn inverse_unrealized_pnl(
    side: InverseSide,
    contracts: Decimal,
    entry_price: Decimal,
    mark_price: Decimal,
    terms: CoinmContractTerms,
) -> Result<Decimal, &'static str> {
    inverse_realized_pnl(side, contracts, entry_price, mark_price, terms)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::str::FromStr;

    fn d(value: &str) -> Decimal { Decimal::from_str(value).unwrap() }
    fn terms() -> CoinmContractTerms {
        CoinmContractTerms { contract_value_quote: d("100"), leverage: d("10") }
    }

    #[test]
    fn inverse_long_profit_settles_in_base_asset() {
        let pnl = inverse_realized_pnl(InverseSide::Long, d("10"), d("20000"), d("25000"), terms()).unwrap();
        assert_eq!(pnl, d("0.01"));
    }

    #[test]
    fn inverse_long_loss_and_short_profit_have_correct_sign() {
        let long = inverse_realized_pnl(InverseSide::Long, d("10"), d("25000"), d("20000"), terms()).unwrap();
        let short = inverse_realized_pnl(InverseSide::Short, d("10"), d("25000"), d("20000"), terms()).unwrap();
        assert_eq!(long, d("-0.01"));
        assert_eq!(short, d("0.01"));
    }

    #[test]
    fn inverse_pnl_is_not_linear_quote_currency_pnl() {
        let pnl = inverse_realized_pnl(InverseSide::Long, d("100"), d("20000"), d("40000"), terms()).unwrap();
        // 100 contracts × $100 face value × (1/20,000 − 1/40,000)
        // settles to 0.25 BTC, not quote-currency linear P&L.
        assert_eq!(pnl, d("0.25"));
        assert_ne!(pnl, d("200000"));
    }

    #[test]
    fn inverse_initial_margin_uses_base_asset_settlement() {
        let margin = inverse_initial_margin(d("10"), d("20000"), terms()).unwrap();
        assert_eq!(margin, d("0.005"));
    }

    #[test]
    fn unrealized_pnl_uses_mark_price_and_same_inverse_formula() {
        let unrealized = inverse_unrealized_pnl(InverseSide::Short, d("10"), d("20000"), d("25000"), terms()).unwrap();
        assert_eq!(unrealized, d("-0.01"));
    }

    #[test]
    fn rejects_invalid_contract_terms_quantities_and_prices() {
        assert!(inverse_realized_pnl(InverseSide::Long, d("1"), d("0"), d("2"), terms()).is_err());
        assert!(inverse_realized_pnl(InverseSide::Long, d("0"), d("1"), d("2"), terms()).is_err());
        assert!(inverse_initial_margin(d("1"), d("2"), CoinmContractTerms {
            contract_value_quote: Decimal::ZERO, leverage: Decimal::ONE,
        }).is_err());
        assert!(inverse_initial_margin(d("1"), d("2"), CoinmContractTerms {
            contract_value_quote: d("100"), leverage: d("0.5"),
        }).is_err());
    }
}
