//! Deterministic broker-fill accounting primitives.
//!
//! This module is deliberately independent of broker APIs. It consumes verified
//! executions and explicit fee-currency conversion rates; callers must persist
//! the returned position and journal with durable idempotency before settlement.
//! No order submission or balance mutation occurs here.

use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FillFee {
    pub amount: Decimal,
    pub currency: String,
    /// Units of account currency for one unit of fee currency.
    pub to_account_rate: Decimal,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct VerifiedFill {
    pub execution_id: String,
    pub account_id: String,
    pub instrument_id: String,
    pub side: FillSide,
    pub quantity: Decimal,
    pub price: Decimal,
    pub account_currency: String,
    pub fee: Option<FillFee>,
    pub observed_at_ms: i64,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum FillSide { Buy, Sell }

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct OpenLot {
    /// Positive for long inventory, negative for short inventory.
    pub signed_quantity: Decimal,
    pub unit_cost: Decimal,
    pub opened_by_execution_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct PositionBook {
    pub account_id: String,
    pub instrument_id: String,
    pub account_currency: String,
    pub lots: Vec<OpenLot>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FillJournal {
    pub execution_id: String,
    pub account_id: String,
    pub instrument_id: String,
    pub signed_quantity: Decimal,
    pub fill_notional_account: Decimal,
    pub cash_delta_account: Decimal,
    pub gross_realized_pnl_account: Decimal,
    pub fee_account: Decimal,
    pub net_realized_pnl_account: Decimal,
    pub resulting_position_quantity: Decimal,
    pub account_currency: String,
    pub observed_at_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AccountingError {
    InvalidIdentity,
    InvalidFill,
    InvalidFee,
    CurrencyMismatch,
    Arithmetic,
    DuplicateExecution,
}
impl std::fmt::Display for AccountingError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { write!(f, "{self:?}") }
}
impl std::error::Error for AccountingError {}

impl PositionBook {
    pub fn quantity(&self) -> Result<Decimal, AccountingError> {
        self.lots.iter().try_fold(Decimal::ZERO, |total, lot| {
            total.checked_add(lot.signed_quantity).ok_or(AccountingError::Arithmetic)
        })
    }

    /// Apply one already-verified execution using FIFO inventory matching.
    /// Exact replay detection is expected to be enforced by the durable
    /// execution_id unique index before this pure state transition is saved.
    pub fn apply_fill(&mut self, fill: &VerifiedFill) -> Result<FillJournal, AccountingError> {
        if fill.execution_id.trim().is_empty() || fill.execution_id.len() > 192
            || fill.account_id.trim().is_empty() || fill.instrument_id.trim().is_empty()
            || fill.account_currency.trim().is_empty() || fill.observed_at_ms <= 0
        { return Err(AccountingError::InvalidIdentity); }
        if fill.quantity <= Decimal::ZERO || fill.price <= Decimal::ZERO {
            return Err(AccountingError::InvalidFill);
        }
        if self.lots.iter().any(|lot| lot.opened_by_execution_id == fill.execution_id) {
            return Err(AccountingError::DuplicateExecution);
        }
        if (!self.account_id.is_empty() && self.account_id != fill.account_id)
            || (!self.instrument_id.is_empty() && self.instrument_id != fill.instrument_id)
            || (!self.account_currency.is_empty() && !self.account_currency.eq_ignore_ascii_case(&fill.account_currency))
        { return Err(AccountingError::CurrencyMismatch); }

        let fee_account = match &fill.fee {
            Some(fee) => {
                if fee.amount < Decimal::ZERO || fee.to_account_rate <= Decimal::ZERO
                    || fee.currency.trim().is_empty()
                { return Err(AccountingError::InvalidFee); }
                fee.amount.checked_mul(fee.to_account_rate).ok_or(AccountingError::Arithmetic)?
            }
            None => Decimal::ZERO,
        };
        let signed_quantity = match fill.side {
            FillSide::Buy => fill.quantity,
            FillSide::Sell => -fill.quantity,
        };
        let notional = fill.quantity.checked_mul(fill.price).ok_or(AccountingError::Arithmetic)?;
        let cash_delta = match fill.side {
            FillSide::Buy => -notional,
            FillSide::Sell => notional,
        }.checked_sub(fee_account).ok_or(AccountingError::Arithmetic)?;

        let mut remaining = signed_quantity;
        let mut gross_realized = Decimal::ZERO;
        while !remaining.is_zero() && !self.lots.is_empty() {
            let lot = self.lots.front_mut().ok_or(AccountingError::Arithmetic)?;
            if lot.signed_quantity.is_sign_positive() == remaining.is_sign_positive() { break; }
            let close_quantity = lot.signed_quantity.abs().min(remaining.abs());
            let per_unit = if lot.signed_quantity.is_sign_positive() {
                fill.price.checked_sub(lot.unit_cost).ok_or(AccountingError::Arithmetic)?
            } else {
                lot.unit_cost.checked_sub(fill.price).ok_or(AccountingError::Arithmetic)?
            };
            let realized = per_unit.checked_mul(close_quantity).ok_or(AccountingError::Arithmetic)?;
            gross_realized = gross_realized.checked_add(realized).ok_or(AccountingError::Arithmetic)?;
            if lot.signed_quantity.is_sign_positive() {
                lot.signed_quantity = lot.signed_quantity.checked_sub(close_quantity).ok_or(AccountingError::Arithmetic)?;
                remaining = remaining.checked_add(close_quantity).ok_or(AccountingError::Arithmetic)?;
            } else {
                lot.signed_quantity = lot.signed_quantity.checked_add(close_quantity).ok_or(AccountingError::Arithmetic)?;
                remaining = remaining.checked_sub(close_quantity).ok_or(AccountingError::Arithmetic)?;
            }
            if lot.signed_quantity.is_zero() { self.lots.pop_front(); }
        }
        if !remaining.is_zero() {
            self.lots.push_back(OpenLot {
                signed_quantity: remaining,
                unit_cost: fill.price,
                opened_by_execution_id: fill.execution_id.clone(),
            });
        }
        self.account_id = fill.account_id.clone();
        self.instrument_id = fill.instrument_id.clone();
        self.account_currency = fill.account_currency.to_ascii_uppercase();
        let net_realized = gross_realized.checked_sub(fee_account).ok_or(AccountingError::Arithmetic)?;
        let resulting_quantity = self.quantity()?;
        Ok(FillJournal {
            execution_id: fill.execution_id.clone(),
            account_id: fill.account_id.clone(),
            instrument_id: fill.instrument_id.clone(),
            signed_quantity,
            fill_notional_account: notional,
            cash_delta_account: cash_delta,
            gross_realized_pnl_account: gross_realized,
            fee_account,
            net_realized_pnl_account: net_realized,
            resulting_position_quantity: resulting_quantity,
            account_currency: self.account_currency.clone(),
            observed_at_ms: fill.observed_at_ms,
        })
    }
}


/// Outcome of an immutable execution-journal append.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JournalAppendOutcome { Inserted, ExactReplay }

/// Append one verified broker execution to MongoDB. The execution identity is
/// unique per account. Replays with identical economics are harmless; reuse of
/// an execution ID with changed economics is rejected. The journal is the
/// durable source of truth; positions are rebuilt from its ordered events.
pub async fn persist_verified_fill(
    collection: &mongodb::Collection<mongodb::bson::Document>,
    fill: &VerifiedFill,
) -> Result<JournalAppendOutcome, AccountingError> {
    use mongodb::bson::{doc, to_document};
    use mongodb::options::IndexOptions;
    use mongodb::IndexModel;

    // Validate the complete event before it can enter the durable journal.
    let mut validation = PositionBook::default();
    validation.apply_fill(fill)?;

    let index = IndexModel::builder()
        .keys(doc! { "account_id": 1, "execution_id": 1 })
        .options(IndexOptions::builder().unique(true).name("uq_execution_account_id".into()).build())
        .build();
    collection.create_index(index, None).await
        .map_err(|_| AccountingError::Arithmetic)?;

    let existing = collection.find_one(doc! {
        "account_id": &fill.account_id,
        "execution_id": &fill.execution_id,
    }, None).await.map_err(|_| AccountingError::Arithmetic)?;
    let document = to_document(fill).map_err(|_| AccountingError::InvalidFill)?;
    if let Some(existing) = existing {
        return if existing == document {
            Ok(JournalAppendOutcome::ExactReplay)
        } else {
            Err(AccountingError::DuplicateExecution)
        };
    }

    let mut document = document;
    document.insert("_id", format!("{}|{}", fill.account_id, fill.execution_id));
    match collection.insert_one(document.clone(), None).await {
        Ok(_) => Ok(JournalAppendOutcome::Inserted),
        Err(_) => {
            // Resolve a concurrent duplicate-key race by comparing the
            // persisted economics, never by assuming the first write matched.
            let existing = collection.find_one(doc! {
                "account_id": &fill.account_id,
                "execution_id": &fill.execution_id,
            }, None).await.map_err(|_| AccountingError::Arithmetic)?;
            match existing {
                Some(existing) if existing.get_document("fee").ok() == document.get_document("fee").ok()
                    && existing.get_str("instrument_id").ok() == document.get_str("instrument_id").ok()
                    && existing.get_str("side").ok() == document.get_str("side").ok()
                    && existing.get_str("quantity").ok() == document.get_str("quantity").ok()
                    && existing.get_str("price").ok() == document.get_str("price").ok()
                    && existing.get_str("account_currency").ok() == document.get_str("account_currency").ok()
                    && existing.get_i64("observed_at_ms").ok() == document.get_i64("observed_at_ms").ok() =>
                        Ok(JournalAppendOutcome::ExactReplay),
                Some(_) => Err(AccountingError::DuplicateExecution),
                None => Err(AccountingError::Arithmetic),
            }
        }
    }
}

/// Rebuild an account/instrument FIFO position from the immutable execution
/// journal. Stable ordering makes recovery deterministic across restarts.
pub async fn rebuild_position_from_journal(
    collection: &mongodb::Collection<mongodb::bson::Document>,
    account_id: &str,
    instrument_id: &str,
) -> Result<PositionBook, AccountingError> {
    use futures_util::TryStreamExt;
    use mongodb::bson::doc;
    if account_id.trim().is_empty() || instrument_id.trim().is_empty() {
        return Err(AccountingError::InvalidIdentity);
    }
    let mut cursor = collection.find(doc! {
        "account_id": account_id,
        "instrument_id": instrument_id,
    }, mongodb::options::FindOptions::builder()
        .sort(doc! { "observed_at_ms": 1, "execution_id": 1 })
        .build()).await.map_err(|_| AccountingError::Arithmetic)?;
    let mut fills: Vec<VerifiedFill> = Vec::new();
    while let Some(document) = cursor.try_next().await.map_err(|_| AccountingError::Arithmetic)? {
        fills.push(mongodb::bson::from_document(document).map_err(|_| AccountingError::InvalidFill)?);
    }
    let mut book = PositionBook::default();
    for fill in fills { book.apply_fill(&fill)?; }
    Ok(book)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn d(v: &str) -> Decimal { v.parse().unwrap() }
    fn fill(id: &str, side: FillSide, qty: &str, price: &str) -> VerifiedFill {
        VerifiedFill {
            execution_id:id.into(), account_id:"acct-1".into(), instrument_id:"EURUSD".into(),
            side, quantity:d(qty), price:d(price), account_currency:"USD".into(),
            fee:None, observed_at_ms:1_700_000_000_000,
        }
    }

    #[test]
    fn fifo_partial_close_realizes_only_closed_inventory() {
        let mut book=PositionBook::default();
        book.apply_fill(&fill("buy-1",FillSide::Buy,"2","1.10")).unwrap();
        book.apply_fill(&fill("buy-2",FillSide::Buy,"1","1.20")).unwrap();
        let journal=book.apply_fill(&fill("sell-1",FillSide::Sell,"2.5","1.30")).unwrap();
        assert_eq!(journal.gross_realized_pnl_account,d("0.45"));
        assert_eq!(journal.resulting_position_quantity,d("0.5"));
        assert_eq!(book.lots.len(),1);
        assert_eq!(book.lots[0].unit_cost,d("1.20"));
    }

    #[test]
    fn short_cover_and_reversal_preserve_signed_inventory() {
        let mut book=PositionBook::default();
        book.apply_fill(&fill("sell-1",FillSide::Sell,"3","10")).unwrap();
        let close=book.apply_fill(&fill("buy-1",FillSide::Buy,"1","8")).unwrap();
        assert_eq!(close.gross_realized_pnl_account,d("2"));
        assert_eq!(close.resulting_position_quantity,d("-2"));
        let reverse=book.apply_fill(&fill("buy-2",FillSide::Buy,"3","7")).unwrap();
        assert_eq!(reverse.gross_realized_pnl_account,d("6"));
        assert_eq!(reverse.resulting_position_quantity,d("1"));
        assert_eq!(book.lots[0].unit_cost,d("7"));
    }

    #[test]
    fn fees_are_converted_and_deducted_from_net_realized_and_cash() {
        let mut book=PositionBook::default();
        book.apply_fill(&fill("buy-1",FillSide::Buy,"1","10")).unwrap();
        let mut closing=fill("sell-1",FillSide::Sell,"1","12");
        closing.fee=Some(FillFee{amount:d("0.5"),currency:"EUR".into(),to_account_rate:d("1.1")});
        let journal=book.apply_fill(&closing).unwrap();
        assert_eq!(journal.gross_realized_pnl_account,d("2"));
        assert_eq!(journal.fee_account,d("0.55"));
        assert_eq!(journal.net_realized_pnl_account,d("1.45"));
        assert_eq!(journal.cash_delta_account,d("11.45"));
        assert_eq!(journal.resulting_position_quantity,Decimal::ZERO);
    }

    #[test]
    fn rejects_duplicate_fill_ids_and_mismatched_account_scope() {
        let mut book=PositionBook::default();
        book.apply_fill(&fill("buy-1",FillSide::Buy,"1","10")).unwrap();
        assert_eq!(book.apply_fill(&fill("buy-1",FillSide::Buy,"1","10")),Err(AccountingError::DuplicateExecution));
        let mut other=fill("sell-1",FillSide::Sell,"1","11");
        other.account_id="other-account".into();
        assert_eq!(book.apply_fill(&other),Err(AccountingError::CurrencyMismatch));
    }

    #[test]
    fn invalid_fee_conversion_fails_closed() {
        let mut book=PositionBook::default();
        let mut bad=fill("buy-1",FillSide::Buy,"1","10");
        bad.fee=Some(FillFee{amount:d("1"),currency:"EUR".into(),to_account_rate:Decimal::ZERO});
        assert_eq!(book.apply_fill(&bad),Err(AccountingError::InvalidFee));
    }
}
