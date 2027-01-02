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
    pub conversion_observed_at_ms: i64,
}

fn default_contract_multiplier() -> Decimal { Decimal::ONE }

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct VerifiedFill {
    pub execution_id: String,
    pub account_id: String,
    pub instrument_id: String,
    pub side: FillSide,
    pub quantity: Decimal,
    pub price: Decimal,
    #[serde(default = "default_contract_multiplier")]
    pub contract_multiplier: Decimal,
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
    #[serde(default)]
    pub contract_multiplier: Option<Decimal>,
    pub lots: VecDeque<OpenLot>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FillJournal {
    pub execution_id: String,
    pub account_id: String,
    pub instrument_id: String,
    pub signed_quantity: Decimal,
    pub fill_price: Decimal,
    pub fill_notional_account: Decimal,
    pub contract_multiplier: Decimal,
    pub cash_delta_account: Decimal,
    pub gross_realized_pnl_account: Decimal,
    pub fee_account: Decimal,
    /// Original provider-reported fee; None means unresolved, never an explicit zero.
    #[serde(default)]
    pub fee_amount: Option<Decimal>,
    #[serde(default)]
    pub fee_currency: Option<String>,
    /// Timestamp of the provider execution report carrying the original fee evidence.
    #[serde(default)]
    pub fee_evidence_observed_at_ms: Option<i64>,
    /// Conversion used for the original calculation, retained for audit only.
    #[serde(default)]
    pub fee_conversion_rate: Option<Decimal>,
    #[serde(default)]
    pub fee_conversion_observed_at_ms: Option<i64>,
    /// Actual authenticated source for a foreign-currency fee conversion.
    #[serde(default)]
    pub fee_conversion_source_id: Option<String>,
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
    Persistence(String),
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
        if fill.quantity <= Decimal::ZERO || fill.price <= Decimal::ZERO
            || fill.contract_multiplier <= Decimal::ZERO
        {
            return Err(AccountingError::InvalidFill);
        }
        if self.contract_multiplier.is_some_and(|value| value != fill.contract_multiplier) {
            return Err(AccountingError::InvalidFill);
        }
        self.contract_multiplier = Some(fill.contract_multiplier);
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
                    || fee.currency.trim().is_empty() || fee.conversion_observed_at_ms <= 0
                { return Err(AccountingError::InvalidFee); }
                fee.amount.checked_mul(fee.to_account_rate).ok_or(AccountingError::Arithmetic)?
            }
            None => Decimal::ZERO,
        };
        let signed_quantity = match fill.side {
            FillSide::Buy => fill.quantity,
            FillSide::Sell => -fill.quantity,
        };
        let notional = fill.quantity.checked_mul(fill.price)
            .and_then(|value| value.checked_mul(fill.contract_multiplier))
            .ok_or(AccountingError::Arithmetic)?;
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
            let realized = per_unit.checked_mul(close_quantity)
                .and_then(|value| value.checked_mul(fill.contract_multiplier))
                .ok_or(AccountingError::Arithmetic)?;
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
            fill_price: fill.price,
            fill_notional_account: notional,
            contract_multiplier: fill.contract_multiplier,
            cash_delta_account: cash_delta,
            gross_realized_pnl_account: gross_realized,
            fee_account,
            fee_amount: fill.fee.as_ref().map(|fee| fee.amount),
            fee_currency: fill.fee.as_ref().map(|fee| fee.currency.to_ascii_uppercase()),
            fee_evidence_observed_at_ms: fill.fee.as_ref().map(|_| fill.observed_at_ms),
            fee_conversion_rate: fill.fee.as_ref().map(|fee| fee.to_account_rate),
            fee_conversion_observed_at_ms: fill.fee.as_ref().map(|fee| fee.conversion_observed_at_ms),
            fee_conversion_source_id: None,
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
        .options(IndexOptions::builder().unique(true).name(Some("uq_execution_account_id".to_string())).build())
        .build();
    collection.create_index(index, None).await
        .map_err(|error| AccountingError::Persistence(error.to_string()))?;

    let existing = collection.find_one(doc! {
        "account_id": &fill.account_id,
        "execution_id": &fill.execution_id,
    }, None).await.map_err(|error| AccountingError::Persistence(error.to_string()))?;
    let document = to_document(fill).map_err(|_| AccountingError::InvalidFill)?;
    if let Some(mut existing) = existing {
        existing.remove("_id");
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
            }, None).await.map_err(|error| AccountingError::Persistence(error.to_string()))?;
            match existing {
                Some(mut existing) => {
                    existing.remove("_id");
                    let mut expected = document.clone();
                    expected.remove("_id");
                    if existing == expected {
                        Ok(JournalAppendOutcome::ExactReplay)
                    } else {
                        Err(AccountingError::DuplicateExecution)
                    }
                }
                None => Err(AccountingError::Persistence("duplicate-key race could not be resolved by reading the journal record".into())),
            }
        }
    }
}

/// Append a verified fill to the production Live journal using the full
/// tenant/broker/account execution identity. The canonical BSON document is
/// compared on replay; a reused execution ID with changed economics is fatal.
pub async fn persist_scoped_verified_fill(
    collection: &mongodb::Collection<mongodb::bson::Document>,
    owner_uid: &str,
    broker_id: &str,
    fill: &VerifiedFill,
) -> Result<JournalAppendOutcome, AccountingError> {
    use mongodb::bson::{doc, to_document};
    use mongodb::options::IndexOptions;
    use mongodb::IndexModel;

    if owner_uid.trim().is_empty() || broker_id.trim().is_empty()
        || fill.account_id.trim().is_empty() || fill.execution_id.trim().is_empty()
    {
        return Err(AccountingError::InvalidIdentity);
    }
    let mut validation = PositionBook::default();
    validation.apply_fill(fill)?;
    let index = IndexModel::builder()
        .keys(doc! {
            "owner_uid": 1, "broker_id": 1, "account_id": 1, "execution_id": 1
        })
        .options(IndexOptions::builder().unique(true)
            .name(Some("uq_live_execution_owner_broker_account_id".to_string())).build())
        .build();
    collection.create_index(index, None).await
        .map_err(|error| AccountingError::Persistence(error.to_string()))?;

    let mut document = to_document(fill).map_err(|_| AccountingError::InvalidFill)?;
    document.insert("owner_uid", owner_uid);
    document.insert("broker_id", broker_id);
    document.insert("journal_version", 1_i32);
    let identity = format!("{}|{}|{}|{}", owner_uid, broker_id, fill.account_id, fill.execution_id);
    let filter = doc! {
        "owner_uid": owner_uid,
        "broker_id": broker_id,
        "account_id": &fill.account_id,
        "execution_id": &fill.execution_id,
    };
    if let Some(mut existing) = collection.find_one(filter.clone(), None).await
        .map_err(|error| AccountingError::Persistence(error.to_string()))? {
        existing.remove("_id");
        let mut expected = document.clone();
        expected.remove("_id");
        return if existing == expected { Ok(JournalAppendOutcome::ExactReplay) }
            else { Err(AccountingError::DuplicateExecution) };
    }
    document.insert("_id", identity);
    match collection.insert_one(document.clone(), None).await {
        Ok(_) => Ok(JournalAppendOutcome::Inserted),
        Err(error) => {
            let existing = collection.find_one(filter, None).await
                .map_err(|read_error| AccountingError::Persistence(read_error.to_string()))?;
            match existing {
                Some(mut existing) => {
                    existing.remove("_id");
                    let mut expected = document;
                    expected.remove("_id");
                    if existing == expected { Ok(JournalAppendOutcome::ExactReplay) }
                    else { Err(AccountingError::DuplicateExecution) }
                }
                None => Err(AccountingError::Persistence(format!(
                    "execution journal insert failed and durable replay could not be resolved: {error}"
                ))),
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
        .build()).await.map_err(|error| AccountingError::Persistence(error.to_string()))?;
    let mut fills: Vec<VerifiedFill> = Vec::new();
    while let Some(document) = cursor.try_next().await.map_err(|_| AccountingError::Arithmetic)? {
        fills.push(mongodb::bson::from_document(document).map_err(|_| AccountingError::InvalidFill)?);
    }
    let mut book = PositionBook::default();
    for fill in fills { book.apply_fill(&fill)?; }
    Ok(book)
}


/// Rebuild one tenant/broker/account/instrument FIFO book exclusively from
/// its immutable scoped journal partition.
pub async fn rebuild_scoped_position_from_journal(
    collection: &mongodb::Collection<mongodb::bson::Document>,
    owner_uid: &str,
    broker_id: &str,
    account_id: &str,
    instrument_id: &str,
) -> Result<PositionBook, AccountingError> {
    use futures_util::TryStreamExt;
    use mongodb::bson::doc;
    if owner_uid.trim().is_empty() || broker_id.trim().is_empty()
        || account_id.trim().is_empty() || instrument_id.trim().is_empty()
    {
        return Err(AccountingError::InvalidIdentity);
    }
    let mut cursor = collection.find(doc! {
        "owner_uid": owner_uid,
        "broker_id": broker_id,
        "account_id": account_id,
        "instrument_id": instrument_id,
        "journal_version": 1_i32,
    }, mongodb::options::FindOptions::builder()
        .sort(doc! { "observed_at_ms": 1, "execution_id": 1 })
        .build()).await.map_err(|error| AccountingError::Persistence(error.to_string()))?;
    let mut book = PositionBook::default();
    while let Some(document) = cursor.try_next().await
        .map_err(|error| AccountingError::Persistence(error.to_string()))?
    {
        let fill: VerifiedFill = mongodb::bson::from_document(document)
            .map_err(|_| AccountingError::InvalidFill)?;
        book.apply_fill(&fill)?;
    }
    Ok(book)
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DailyLossReconstruction {
    pub owner_uid: String,
    pub broker_id: String,
    pub account_id: String,
    pub day_start_ms: i64,
    pub day_end_ms: i64,
    pub net_realized_pnl_account: Decimal,
    pub complete: bool,
    pub unresolved_execution_ids: Vec<String>,
}

/// Reconstruct account-wide daily realized P&L from the complete immutable
/// execution stream. The full history is replayed to restore FIFO lots; only
/// events in [day_start_ms, day_end_ms) contribute to the day's result.
/// Missing fees or foreign-currency conversions without independently
/// authenticated provenance make the result incomplete (unknown).
pub async fn reconstruct_scoped_daily_loss(
    collection: &mongodb::Collection<mongodb::bson::Document>,
    owner_uid: &str,
    broker_id: &str,
    account_id: &str,
    account_currency: &str,
    day_start_ms: i64,
    day_end_ms: i64,
) -> Result<DailyLossReconstruction, AccountingError> {
    reconstruct_scoped_daily_loss_internal(
        collection, None, owner_uid, broker_id, account_id, account_currency,
        day_start_ms, day_end_ms,
    ).await
}

/// Reconstruct daily P&L while verifying every foreign-currency fee against
/// its separately persisted, immutable, account-scoped FX provenance record.
pub async fn reconstruct_scoped_daily_loss_with_fee_conversions(
    collection: &mongodb::Collection<mongodb::bson::Document>,
    conversion_collection: &mongodb::Collection<mongodb::bson::Document>,
    owner_uid: &str,
    broker_id: &str,
    account_id: &str,
    account_currency: &str,
    day_start_ms: i64,
    day_end_ms: i64,
) -> Result<DailyLossReconstruction, AccountingError> {
    reconstruct_scoped_daily_loss_internal(
        collection, Some(conversion_collection), owner_uid, broker_id, account_id,
        account_currency, day_start_ms, day_end_ms,
    ).await
}

async fn reconstruct_scoped_daily_loss_internal(
    collection: &mongodb::Collection<mongodb::bson::Document>,
    conversion_collection: Option<&mongodb::Collection<mongodb::bson::Document>>,
    owner_uid: &str,
    broker_id: &str,
    account_id: &str,
    account_currency: &str,
    day_start_ms: i64,
    day_end_ms: i64,
) -> Result<DailyLossReconstruction, AccountingError> {
    use futures_util::TryStreamExt;
    use mongodb::bson::doc;
    use std::collections::HashMap;
    if owner_uid.trim().is_empty() || broker_id.trim().is_empty()
        || account_id.trim().is_empty() || account_currency.trim().is_empty()
        || day_start_ms <= 0 || day_end_ms <= day_start_ms
    {
        return Err(AccountingError::InvalidIdentity);
    }
    let normalized_currency = account_currency.trim().to_ascii_uppercase();
    let mut conversions: HashMap<String, ExecutionFeeConversionEvidence> = HashMap::new();
    if let Some(conversion_collection) = conversion_collection {
        let mut conversion_cursor = conversion_collection.find(doc! {
            "owner_uid": owner_uid,
            "broker_id": broker_id.to_ascii_lowercase(),
            "account_id": account_id,
        }, None).await.map_err(|error| AccountingError::Persistence(error.to_string()))?;
        while let Some(document) = conversion_cursor.try_next().await
            .map_err(|error| AccountingError::Persistence(error.to_string()))?
        {
            let evidence: ExecutionFeeConversionEvidence = mongodb::bson::from_document(document)
                .map_err(|_| AccountingError::InvalidFee)?;
            if evidence.owner_uid != owner_uid
                || !evidence.broker_id.eq_ignore_ascii_case(broker_id)
                || evidence.account_id != account_id
                || evidence.source_id.trim().is_empty()
                || evidence.rate <= Decimal::ZERO
                || evidence.observed_at_ms <= 0
                || !evidence.account_currency.eq_ignore_ascii_case(&normalized_currency)
                || conversions.insert(evidence.execution_id.clone(), evidence).is_some()
            {
                return Err(AccountingError::InvalidFee);
            }
        }
    }

    let mut cursor = collection.find(doc! {
        "owner_uid": owner_uid,
        "broker_id": broker_id,
        "account_id": account_id,
        "journal_version": 1_i32,
    }, mongodb::options::FindOptions::builder()
        .sort(doc! { "observed_at_ms": 1, "execution_id": 1 })
        .build()).await.map_err(|error| AccountingError::Persistence(error.to_string()))?;
    let mut books: HashMap<String, PositionBook> = HashMap::new();
    let mut net = Decimal::ZERO;
    let mut complete = true;
    let mut unresolved = Vec::new();
    while let Some(document) = cursor.try_next().await
        .map_err(|error| AccountingError::Persistence(error.to_string()))?
    {
        let fill: VerifiedFill = mongodb::bson::from_document(document)
            .map_err(|_| AccountingError::InvalidFill)?;
        let event_time = fill.observed_at_ms;
        let in_day = event_time >= day_start_ms && event_time < day_end_ms;
        let book = books.entry(fill.instrument_id.clone()).or_default();
        let journal = book.apply_fill(&fill)?;
        if !in_day { continue; }
        let fee_is_proven = match fill.fee.as_ref() {
            Some(fee) if fee.currency.eq_ignore_ascii_case(&normalized_currency) => true,
            Some(fee) => conversions.get(&fill.execution_id).is_some_and(|evidence| {
                evidence.instrument_id == fill.instrument_id
                    && evidence.provider_position_id.trim().len() > 0
                    && evidence.fee_currency.eq_ignore_ascii_case(&fee.currency)
                    && evidence.account_currency.eq_ignore_ascii_case(&normalized_currency)
                    && fill.fee_conversion_rate == Some(evidence.rate)
                    && fill.fee_conversion_observed_at_ms == Some(evidence.observed_at_ms)
                    && evidence.source_id != "same_currency_identity"
            }),
            None => false,
        };
        if !fee_is_proven {
            complete = false;
            unresolved.push(fill.execution_id.clone());
        } else {
            net = net.checked_add(journal.net_realized_pnl_account)
                .ok_or(AccountingError::Arithmetic)?;
        }
    }
    Ok(DailyLossReconstruction {
        owner_uid: owner_uid.to_string(),
        broker_id: broker_id.to_string(),
        account_id: account_id.to_string(),
        day_start_ms,
        day_end_ms,
        net_realized_pnl_account: net,
        complete,
        unresolved_execution_ids: unresolved,
    })
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PositionCloseSettlement {
    pub broker_id: String,
    pub account_id: String,
    pub position_id: String,
    pub instrument_id: String,
    pub account_currency: String,
    pub quote_currency: String,
    pub filled_quantity: Decimal,
    pub remaining_quantity: Decimal,
    pub gross_realized_pnl: Decimal,
    pub fees_paid: Decimal,
    pub net_realized_pnl: Decimal,
    pub contract_multiplier: Decimal,
    pub fills: Vec<FillJournal>,
    /// True while one or more immutable executions still lack provider fee evidence.
    #[serde(default)]
    pub fee_reconciliation_pending: bool,
}

/// Calculate a close settlement from an authenticated pre-close position
/// snapshot and the broker's complete, ordered execution reports. Non-account
/// currency fees require an explicit conversion rate; the caller is responsible for freshness.
/// This helper is for linear quantity/price instruments (contract multiplier 1).
#[allow(clippy::too_many_arguments)]
pub fn settle_position_close(
    position: &crate::broker_contract::BrokerPositionSnapshot,
    account_currency: &str,
    reports: &[crate::broker_contract::BrokerExecutionReport],
    fee_conversion_rates: &std::collections::HashMap<String, (Decimal, String, i64)>,
    price_currency: &str,
    price_currency_to_account_rate: Decimal,
    contract_multiplier: Decimal,
    now_ms: i64,
) -> Result<PositionCloseSettlement, AccountingError> {
    use crate::broker_contract::OrderSide;
    if position.position_id.trim().is_empty() || position.broker_id.trim().is_empty()
        || position.account_id.trim().is_empty() || position.instrument_id.trim().is_empty()
        || account_currency.trim().is_empty() || position.quantity <= Decimal::ZERO
        || position.entry_price <= Decimal::ZERO || position.observed_at_ms <= 0
        || now_ms < position.observed_at_ms || contract_multiplier <= Decimal::ZERO
    { return Err(AccountingError::InvalidIdentity); }
    if price_currency.trim().is_empty() || price_currency_to_account_rate <= Decimal::ZERO
        || (price_currency.eq_ignore_ascii_case(account_currency.trim())
            && price_currency_to_account_rate != Decimal::ONE)
    {
        return Err(AccountingError::CurrencyMismatch);
    }
    let converted_entry_price = position.entry_price
        .checked_mul(price_currency_to_account_rate).ok_or(AccountingError::Arithmetic)?;

    let mut book = PositionBook {
        account_id: position.account_id.clone(),
        instrument_id: position.instrument_id.clone(),
        account_currency: account_currency.to_ascii_uppercase(),
        contract_multiplier: Some(contract_multiplier),
        lots: VecDeque::from([OpenLot {
            signed_quantity: if position.side == OrderSide::Buy { position.quantity } else { -position.quantity },
            unit_cost: converted_entry_price,
            opened_by_execution_id: format!("opening-position:{}", position.position_id),
        }]),
    };
    let closing_side = if position.side == OrderSide::Buy { FillSide::Sell } else { FillSide::Buy };
    position.validate(&position.broker_id, &position.account_id)
        .map_err(|_| AccountingError::InvalidIdentity)?;
    let mut cumulative = Decimal::ZERO;
    let mut previous_time = 0_i64;
    let mut expected_broker_order_id: Option<&str> = None;
    let mut execution_ids = std::collections::HashSet::new();
    let mut fills = Vec::with_capacity(reports.len());
    let mut fees_paid = Decimal::ZERO;

    for report in reports {
        if !report.broker_id.eq_ignore_ascii_case(&position.broker_id)
            || report.account_id != position.account_id
            || report.execution_id.trim().is_empty()
            || report.broker_order_id.trim().is_empty()
            || expected_broker_order_id.is_some_and(|expected| expected != report.broker_order_id)
            || report.event_time_ms < position.observed_at_ms
            || report.event_time_ms > now_ms
            || report.event_time_ms < previous_time
            || report.last_fill_quantity <= Decimal::ZERO
            || report.last_fill_price <= Decimal::ZERO
            || !execution_ids.insert(report.execution_id.clone())
        { return Err(AccountingError::InvalidFill); }
        expected_broker_order_id.get_or_insert(report.broker_order_id.as_str());
        cumulative = cumulative.checked_add(report.last_fill_quantity).ok_or(AccountingError::Arithmetic)?;
        if cumulative > position.quantity || report.cumulative_quantity != cumulative {
            return Err(AccountingError::InvalidFill);
        }
        let mut unresolved_fee_evidence: Option<(Decimal, String)> = None;
        let fee = match (report.fee_amount, report.fee_currency.as_deref()) {
            // Missing provider fee fields are unresolved evidence, not zero.
            (None, None) => None,
            (Some(amount), Some(currency)) if amount >= Decimal::ZERO && !currency.trim().is_empty() => {
                let normalized = currency.trim().to_ascii_uppercase();
                let conversion = if normalized == account_currency.trim().to_ascii_uppercase() {
                    Some((Decimal::ONE, report.event_time_ms))
                } else {
                    fee_conversion_rates.get(&normalized).map(|(rate, _, observed_at_ms)| (*rate, *observed_at_ms))
                };
                match conversion {
                    Some((rate, observed_at_ms)) if rate > Decimal::ZERO && observed_at_ms > 0
                        && observed_at_ms <= now_ms => Some(FillFee {
                            amount, currency: normalized.clone(), to_account_rate: rate,
                            conversion_observed_at_ms: observed_at_ms,
                        }),
                    // The provider fee itself is still authoritative. Retain it
                    // without conversion and keep the aggregate fee-pending.
                    _ => {
                        unresolved_fee_evidence = Some((amount, normalized));
                        None
                    }
                }
            }
            _ => return Err(AccountingError::InvalidFee),
        };
        let fill = VerifiedFill {
            execution_id: report.execution_id.clone(),
            account_id: position.account_id.clone(),
            instrument_id: position.instrument_id.clone(),
            side: closing_side,
            quantity: report.last_fill_quantity,
            price: report.last_fill_price.checked_mul(price_currency_to_account_rate)
                .ok_or(AccountingError::Arithmetic)?,
            contract_multiplier,
            account_currency: account_currency.to_ascii_uppercase(),
            fee,
            observed_at_ms: report.event_time_ms,
        };
        let mut journal = book.apply_fill(&fill)?;
        if let Some((amount, currency)) = unresolved_fee_evidence {
            journal.fee_amount = Some(amount);
            journal.fee_currency = Some(currency);
            journal.fee_evidence_observed_at_ms = Some(report.event_time_ms);
            journal.fee_conversion_rate = None;
            journal.fee_conversion_observed_at_ms = None;
        } else if let Some(currency) = report.fee_currency.as_deref() {
            let normalized = currency.trim().to_ascii_uppercase();
            if normalized != account_currency.trim().to_ascii_uppercase() {
                journal.fee_conversion_source_id = fee_conversion_rates.get(&normalized).map(|(_, source, _)| source.clone());
            } else {
                journal.fee_conversion_source_id = Some("same_currency_identity".into());
            }
        }
        fees_paid = fees_paid.checked_add(journal.fee_account).ok_or(AccountingError::Arithmetic)?;
        fills.push(journal);
        previous_time = report.event_time_ms;
    }
    let filled_quantity = cumulative;
    let remaining_quantity = position.quantity.checked_sub(filled_quantity).ok_or(AccountingError::Arithmetic)?;
    let gross_realized_pnl = fills.iter().try_fold(Decimal::ZERO, |total, fill| {
        total.checked_add(fill.gross_realized_pnl_account).ok_or(AccountingError::Arithmetic)
    })?;
    let net_realized_pnl = gross_realized_pnl.checked_sub(fees_paid).ok_or(AccountingError::Arithmetic)?;
    Ok(PositionCloseSettlement {
        broker_id: position.broker_id.clone(),
        account_id: position.account_id.clone(),
        position_id: position.position_id.clone(),
        instrument_id: position.instrument_id.clone(),
        account_currency: account_currency.to_ascii_uppercase(),
        quote_currency: price_currency.to_ascii_uppercase(),
        filled_quantity,
        remaining_quantity,
        gross_realized_pnl,
        fees_paid,
        net_realized_pnl,
        contract_multiplier,
        fee_reconciliation_pending: fills.iter().any(|fill| {
            fill.fee_amount.is_none()
                || fill.fee_currency.as_deref().is_some_and(|currency| {
                    !currency.eq_ignore_ascii_case(account_currency.trim())
                        && fill.fee_conversion_rate.is_none()
                })
        }),
        fills,
    })
}


/// Immutable provider-reported fee evidence tied to one exact close execution.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExecutionFeeEvidence {
    pub owner_uid: String,
    pub broker_id: String,
    pub account_id: String,
    pub instrument_id: String,
    pub provider_position_id: String,
    pub execution_id: String,
    pub amount: Decimal,
    pub currency: String,
    pub observed_at_ms: i64,
}

/// Immutable, explicit FX evidence for converting one execution fee.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExecutionFeeConversionEvidence {
    pub owner_uid: String,
    pub broker_id: String,
    pub account_id: String,
    pub instrument_id: String,
    pub provider_position_id: String,
    pub execution_id: String,
    pub fee_currency: String,
    pub account_currency: String,
    /// Stable identifier of the actual FX source, or "same_currency_identity"
    /// when no market conversion is required.
    pub source_id: String,
    /// Account-currency units per one fee-currency unit.
    pub rate: Decimal,
    pub observed_at_ms: i64,
}

/// A quote returned by an authenticated, account-scoped FX adapter. The
/// adapter must bind this value to the credentials/account used for the read;
/// this validator independently checks the requested identity and exact pair.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AuthenticatedAccountFxQuote {
    pub owner_uid: String,
    pub broker_id: String,
    pub account_id: String,
    pub base_currency: String,
    pub quote_currency: String,
    pub source_id: String,
    /// Quote-currency units per one base-currency unit.
    pub rate: Decimal,
    pub observed_at_ms: i64,
}

/// Adapt the broker contract's authenticated quote into the accounting
/// validator without dropping its owner, broker, account, exact pair or source.
pub fn resolve_broker_fee_fx_quote(
    owner_uid: &str,
    broker_id: &str,
    account_id: &str,
    fee_currency: &str,
    account_currency: &str,
    quote: Option<&crate::broker_contract::BrokerFxQuote>,
    now_ms: i64,
) -> Result<(Decimal, String, i64), AccountingError> {
    let scoped = quote.map(|quote| AuthenticatedAccountFxQuote {
        owner_uid: quote.owner_uid.clone(),
        broker_id: quote.broker_id.clone(),
        account_id: quote.account_id.clone(),
        base_currency: quote.base_currency.clone(),
        quote_currency: quote.quote_currency.clone(),
        source_id: quote.source_id.clone(),
        rate: quote.rate,
        observed_at_ms: quote.observed_at_ms,
    });
    resolve_account_scoped_fee_fx_rate(
        owner_uid, broker_id, account_id, fee_currency, account_currency,
        scoped.as_ref(), now_ms,
    )
}

pub const MAX_ACCOUNT_FEE_FX_AGE_MS: i64 = 30_000;

/// Validate a provider-authenticated quote for the exact fee/account currency
/// pair. Instrument quote conversion is deliberately not an input. Same
/// currency is an identity operation and does not require a market quote.
pub fn resolve_account_scoped_fee_fx_rate(
    owner_uid: &str,
    broker_id: &str,
    account_id: &str,
    fee_currency: &str,
    account_currency: &str,
    quote: Option<&AuthenticatedAccountFxQuote>,
    now_ms: i64,
) -> Result<(Decimal, String, i64), AccountingError> {
    let fee = fee_currency.trim().to_ascii_uppercase();
    let account = account_currency.trim().to_ascii_uppercase();
    if owner_uid.trim().is_empty() || broker_id.trim().is_empty()
        || account_id.trim().is_empty() || fee.is_empty() || account.is_empty()
        || now_ms <= 0
    {
        return Err(AccountingError::InvalidIdentity);
    }
    if fee == account {
        return Ok((Decimal::ONE, "same_currency_identity".into(), now_ms));
    }
    let quote = quote.ok_or(AccountingError::CurrencyMismatch)?;
    if quote.owner_uid != owner_uid || !quote.broker_id.eq_ignore_ascii_case(broker_id)
        || quote.account_id != account_id
        || !quote.base_currency.eq_ignore_ascii_case(&fee)
        || !quote.quote_currency.eq_ignore_ascii_case(&account)
        || quote.source_id.trim().is_empty() || quote.rate <= Decimal::ZERO
        || quote.observed_at_ms <= 0 || quote.observed_at_ms > now_ms
        || now_ms.saturating_sub(quote.observed_at_ms) > MAX_ACCOUNT_FEE_FX_AGE_MS
    {
        return Err(AccountingError::CurrencyMismatch);
    }
    Ok((quote.rate, quote.source_id.clone(), quote.observed_at_ms))
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PositionCloseIdentity {
    pub owner_uid: String,
    pub broker_id: String,
    pub account_id: String,
    pub instrument_id: String,
    pub position_id: String,
    pub opening_account_mechanics_decision_id: Option<String>,
    pub opening_account_risk_plan_id: Option<String>,
    pub opening_schema_fingerprint: Option<String>,
    pub opening_edge_id: Option<String>,
    pub opening_edge_generation: Option<i64>,
    pub opening_session_generation: Option<i64>,
    pub opening_worker_fencing_generation: Option<i64>,
    pub association_fencing_generation: Option<i64>,
}

fn validate_position_close_identity(
    identity: &PositionCloseIdentity,
    idempotency_key: &str,
    settlement: &PositionCloseSettlement,
) -> Result<(), AccountingError> {
    if identity.owner_uid.trim().is_empty() || idempotency_key.trim().is_empty()
        || identity.broker_id != settlement.broker_id
        || identity.account_id != settlement.account_id
        || identity.instrument_id != settlement.instrument_id
        || identity.position_id != settlement.position_id
        || settlement.account_id.trim().is_empty() || settlement.position_id.trim().is_empty()
        || settlement.instrument_id.trim().is_empty() || settlement.fills.is_empty()
        || identity.opening_account_mechanics_decision_id.as_deref().is_some_and(str::is_empty)
        || identity.opening_account_risk_plan_id.as_deref().is_some_and(str::is_empty)
        || identity.opening_schema_fingerprint.as_deref().is_some_and(str::is_empty)
        || identity.opening_edge_id.as_deref().is_some_and(str::is_empty)
    { return Err(AccountingError::InvalidIdentity); }
    if let Some(decision_id) = identity.opening_account_mechanics_decision_id.as_deref() {
        if identity.opening_account_risk_plan_id.as_deref() != Some(decision_id)
            || identity.opening_schema_fingerprint.as_deref().unwrap_or_default().is_empty()
            || identity.opening_edge_id.as_deref().unwrap_or_default().is_empty()
            || identity.opening_edge_generation.unwrap_or_default() <= 0
            || identity.opening_session_generation.unwrap_or_default() <= 0
            || identity.opening_worker_fencing_generation.unwrap_or_default() <= 0
            || identity.association_fencing_generation.unwrap_or_default() <= 0
        { return Err(AccountingError::InvalidIdentity); }
    }
    if identity.opening_account_mechanics_decision_id.is_none()
        && (identity.opening_account_risk_plan_id.is_some()
            || identity.opening_schema_fingerprint.is_some()
            || identity.opening_edge_generation.is_some()
            || identity.opening_session_generation.is_some()
            || identity.opening_worker_fencing_generation.is_some())
    { return Err(AccountingError::InvalidIdentity); }
    Ok(())
}

/// Append fee evidence without modifying the immutable fill row. Exact replays
/// are idempotent; a different amount/currency/timestamp for the same execution
/// is a conflict and must be investigated rather than overwritten.
pub async fn persist_execution_fee_evidence(
    collection: &mongodb::Collection<mongodb::bson::Document>,
    evidence: &ExecutionFeeEvidence,
) -> Result<(), AccountingError> {
    use mongodb::bson::doc;
    use mongodb::options::IndexOptions;
    use mongodb::IndexModel;
    if evidence.owner_uid.trim().is_empty() || evidence.broker_id.trim().is_empty()
        || evidence.account_id.trim().is_empty() || evidence.instrument_id.trim().is_empty()
        || evidence.provider_position_id.trim().is_empty() || evidence.execution_id.trim().is_empty()
        || evidence.amount < Decimal::ZERO || evidence.currency.trim().is_empty()
        || evidence.observed_at_ms <= 0
    { return Err(AccountingError::InvalidFee); }
    let index = IndexModel::builder()
        .keys(doc! { "owner_uid": 1, "broker_id": 1, "account_id": 1, "provider_position_id": 1, "execution_id": 1 })
        .options(IndexOptions::builder().unique(true).name(Some("uq_execution_fee_evidence_identity".to_string())).build())
        .build();
    collection.create_index(index, None).await
        .map_err(|error| AccountingError::Persistence(error.to_string()))?;
    let mut document = mongodb::bson::to_document(evidence)
        .map_err(|error| AccountingError::Persistence(error.to_string()))?;
    document.insert("_id", format!("{}|{}|{}|{}|{}", evidence.owner_uid, evidence.broker_id, evidence.account_id, evidence.provider_position_id, evidence.execution_id));
    document.insert("record_type", "execution_fee_evidence");
    match collection.insert_one(document.clone(), None).await {
        Ok(_) => Ok(()),
        Err(insert_error) => {
            let existing = collection.find_one(doc! {
                "owner_uid": &evidence.owner_uid, "broker_id": &evidence.broker_id,
                "account_id": &evidence.account_id, "provider_position_id": &evidence.provider_position_id,
                "execution_id": &evidence.execution_id,
            }, None).await.map_err(|error| AccountingError::Persistence(error.to_string()))?;
            match existing {
                Some(mut existing) => {
                    existing.remove("_id");
                    document.remove("_id");
                    if existing == document { Ok(()) } else { Err(AccountingError::InvalidFee) }
                }
                None => Err(AccountingError::Persistence(insert_error.to_string())),
            }
        }
    }
}

/// Append explicit timestamped FX evidence. Same-currency conversion is exactly
/// one; all other rates must be positive and provider/account scoped.
pub async fn persist_execution_fee_conversion_evidence(
    fee_collection: &mongodb::Collection<mongodb::bson::Document>,
    collection: &mongodb::Collection<mongodb::bson::Document>,
    evidence: &ExecutionFeeConversionEvidence,
) -> Result<(), AccountingError> {
    persist_execution_fee_conversion_evidence_at(
        fee_collection, collection, evidence, chrono::Utc::now().timestamp_millis(),
    ).await
}

/// Deterministic persistence boundary used by recovery workers and fixtures.
/// Foreign-currency evidence is rejected when stale or observed in the future.
pub async fn persist_execution_fee_conversion_evidence_at(
    fee_collection: &mongodb::Collection<mongodb::bson::Document>,
    collection: &mongodb::Collection<mongodb::bson::Document>,
    evidence: &ExecutionFeeConversionEvidence,
    now_ms: i64,
) -> Result<(), AccountingError> {
    use mongodb::bson::doc;
    use mongodb::options::IndexOptions;
    use mongodb::IndexModel;
    if evidence.owner_uid.trim().is_empty() || evidence.broker_id.trim().is_empty()
        || evidence.account_id.trim().is_empty() || evidence.instrument_id.trim().is_empty()
        || evidence.provider_position_id.trim().is_empty() || evidence.execution_id.trim().is_empty()
        || evidence.fee_currency.trim().is_empty() || evidence.account_currency.trim().is_empty()
        || evidence.source_id.trim().is_empty()
        || evidence.rate <= Decimal::ZERO || evidence.observed_at_ms <= 0 || now_ms <= 0
        || (!evidence.fee_currency.eq_ignore_ascii_case(&evidence.account_currency)
            && (evidence.observed_at_ms > now_ms
                || now_ms.saturating_sub(evidence.observed_at_ms) > MAX_ACCOUNT_FEE_FX_AGE_MS))
        || (evidence.fee_currency.eq_ignore_ascii_case(&evidence.account_currency)
            && (evidence.rate != Decimal::ONE || evidence.source_id != "same_currency_identity"))
        || (!evidence.fee_currency.eq_ignore_ascii_case(&evidence.account_currency)
            && evidence.source_id == "same_currency_identity")
    { return Err(AccountingError::InvalidFee); }

    // FX evidence is meaningful only for the exact immutable fee record it
    // converts. Do not permit an otherwise well-formed rate to be attached to
    // another execution, instrument, position, account or fee currency.
    let fee_record = fee_collection.find_one(doc! {
        "owner_uid": &evidence.owner_uid,
        "broker_id": &evidence.broker_id,
        "account_id": &evidence.account_id,
        "instrument_id": &evidence.instrument_id,
        "provider_position_id": &evidence.provider_position_id,
        "execution_id": &evidence.execution_id,
    }, None).await.map_err(|error| AccountingError::Persistence(error.to_string()))?
        .ok_or(AccountingError::InvalidFee)?;
    if fee_record.get_str("currency").ok()
        .is_none_or(|currency| !currency.eq_ignore_ascii_case(evidence.fee_currency.trim()))
        || fee_record.get_str("instrument_id").ok() != Some(evidence.instrument_id.as_str())
    {
        return Err(AccountingError::InvalidFee);
    }

    let mut normalized = evidence.clone();
    normalized.fee_currency = evidence.fee_currency.trim().to_ascii_uppercase();
    normalized.account_currency = evidence.account_currency.trim().to_ascii_uppercase();

    let index = IndexModel::builder()
        .keys(doc! { "owner_uid": 1, "broker_id": 1, "account_id": 1, "provider_position_id": 1, "execution_id": 1, "fee_currency": 1, "account_currency": 1 })
        .options(IndexOptions::builder().unique(true).name(Some("uq_execution_fee_conversion_identity".to_string())).build())
        .build();
    collection.create_index(index, None).await
        .map_err(|error| AccountingError::Persistence(error.to_string()))?;
    let mut document = mongodb::bson::to_document(&normalized)
        .map_err(|error| AccountingError::Persistence(error.to_string()))?;
    document.insert("_id", format!("{}|{}|{}|{}|{}|{}|{}", normalized.owner_uid, normalized.broker_id, normalized.account_id, normalized.provider_position_id, normalized.execution_id, normalized.fee_currency, normalized.account_currency));
    document.insert("record_type", "execution_fee_conversion_evidence");
    match collection.insert_one(document.clone(), None).await {
        Ok(_) => Ok(()),
        Err(insert_error) => {
            let existing = collection.find_one(doc! {
                "owner_uid": &normalized.owner_uid, "broker_id": &normalized.broker_id,
                "account_id": &normalized.account_id, "provider_position_id": &normalized.provider_position_id,
                "execution_id": &normalized.execution_id, "fee_currency": &normalized.fee_currency,
                "account_currency": &normalized.account_currency,
            }, None).await.map_err(|error| AccountingError::Persistence(error.to_string()))?;
            match existing {
                Some(mut existing) => {
                    existing.remove("_id");
                    document.remove("_id");
                    if existing == document { Ok(()) } else { Err(AccountingError::InvalidFee) }
                }
                None => Err(AccountingError::Persistence(insert_error.to_string())),
            }
        }
    }
}

/// A later provider reconciliation may reveal another execution after an
/// earlier terminal-state observation. Existing fill economics remain immutable;
/// only a strict superset of the exact prior fill journals may advance the summary.
fn position_close_settlement_is_monotonic_extension(
    existing: &PositionCloseSettlement,
    next: &PositionCloseSettlement,
) -> bool {
    existing.broker_id == next.broker_id
        && existing.account_id == next.account_id
        && existing.position_id == next.position_id
        && existing.instrument_id == next.instrument_id
        && existing.account_currency == next.account_currency
        && existing.quote_currency == next.quote_currency
        && existing.contract_multiplier == next.contract_multiplier
        && next.filled_quantity > existing.filled_quantity
        && next.remaining_quantity < existing.remaining_quantity
        && next.fills.len() > existing.fills.len()
        && existing.fills.iter().all(|prior| next.fills.iter().any(|candidate| candidate == prior))
}


/// Append delayed fee evidence only after the exact immutable fill row is present.
/// This binds late provider history to the original account/position execution.
pub async fn append_delayed_execution_fee_evidence(
    fill_collection: &mongodb::Collection<mongodb::bson::Document>,
    fee_collection: &mongodb::Collection<mongodb::bson::Document>,
    identity: &PositionCloseIdentity,
    settlement: &PositionCloseSettlement,
    execution_id: &str,
    amount: Decimal,
    currency: &str,
    observed_at_ms: i64,
) -> Result<(), AccountingError> {
    use mongodb::bson::doc;
    if identity.owner_uid.trim().is_empty()
        || identity.broker_id != settlement.broker_id
        || identity.account_id != settlement.account_id
        || identity.instrument_id != settlement.instrument_id
        || identity.position_id != settlement.position_id
        || execution_id.trim().is_empty()
        || amount < Decimal::ZERO || currency.trim().is_empty() || observed_at_ms <= 0
    {
        return Err(AccountingError::InvalidIdentity);
    }
    let row = fill_collection.find_one(doc! {
        "owner_uid": &identity.owner_uid,
        "broker_id": &identity.broker_id,
        "account_id": &identity.account_id,
        "position_id": &identity.position_id,
        "instrument_id": &identity.instrument_id,
        "execution_id": execution_id,
        "record_type": "position_close_execution",
    }, None).await.map_err(|error| AccountingError::Persistence(error.to_string()))?
        .ok_or(AccountingError::InvalidIdentity)?;
    if row.get_str("execution_id").ok() != Some(execution_id)
        || row.get_str("account_id").ok() != Some(identity.account_id.as_str())
        || row.get_str("instrument_id").ok() != Some(identity.instrument_id.as_str())
        || row.get_str("position_id").ok() != Some(identity.position_id.as_str())
    {
        return Err(AccountingError::InvalidIdentity);
    }
    persist_execution_fee_evidence(fee_collection, &ExecutionFeeEvidence {
        owner_uid: identity.owner_uid.clone(),
        broker_id: identity.broker_id.clone(),
        account_id: identity.account_id.clone(),
        instrument_id: identity.instrument_id.clone(),
        provider_position_id: identity.position_id.clone(),
        execution_id: execution_id.to_owned(),
        amount,
        currency: currency.trim().to_ascii_uppercase(),
        observed_at_ms,
    }).await
}

/// Persist every close execution and its aggregate settlement as immutable,
/// idempotent MongoDB records. The summary is written only after all fill rows
/// are durable, so retries can safely finish a partially completed append.
pub async fn persist_position_close_settlement(
    fill_collection: &mongodb::Collection<mongodb::bson::Document>,
    settlement_collection: &mongodb::Collection<mongodb::bson::Document>,
    fee_evidence_collection: &mongodb::Collection<mongodb::bson::Document>,
    fee_conversion_evidence_collection: &mongodb::Collection<mongodb::bson::Document>,
    identity: &PositionCloseIdentity,
    idempotency_key: &str,
    settlement: &PositionCloseSettlement,
) -> Result<(), AccountingError> {
    use mongodb::bson::{doc, to_document};
    use mongodb::options::IndexOptions;
    use mongodb::IndexModel;
    validate_position_close_identity(identity, idempotency_key, settlement)?;

    // Write a durable recovery envelope before any independent immutable append.
    // If the process stops after a fill, fee or FX append, a lease-owning worker
    // can replay this exact intent and finish the remaining stages after restart.
    let intent_id = format!("{}|{}", identity.owner_uid, idempotency_key);
    let mut intent = to_document(settlement)
        .map_err(|error| AccountingError::Persistence(error.to_string()))?;
    intent.insert("_id", &intent_id);
    intent.insert("owner_uid", &identity.owner_uid);
    intent.insert("idempotency_key", idempotency_key);
    intent.insert("opening_account_mechanics_decision_id", identity.opening_account_mechanics_decision_id.as_ref().map(|value| mongodb::bson::Bson::String(value.clone())).unwrap_or(mongodb::bson::Bson::Null));
    intent.insert("opening_account_risk_plan_id", identity.opening_account_risk_plan_id.as_ref().map(|value| mongodb::bson::Bson::String(value.clone())).unwrap_or(mongodb::bson::Bson::Null));
    intent.insert("opening_schema_fingerprint", identity.opening_schema_fingerprint.as_ref().map(|value| mongodb::bson::Bson::String(value.clone())).unwrap_or(mongodb::bson::Bson::Null));
    intent.insert("opening_edge_id", identity.opening_edge_id.as_ref().map(|value| mongodb::bson::Bson::String(value.clone())).unwrap_or(mongodb::bson::Bson::Null));
    intent.insert("opening_edge_generation", identity.opening_edge_generation.map(mongodb::bson::Bson::Int64).unwrap_or(mongodb::bson::Bson::Null));
    intent.insert("opening_session_generation", identity.opening_session_generation.map(mongodb::bson::Bson::Int64).unwrap_or(mongodb::bson::Bson::Null));
    intent.insert("opening_worker_fencing_generation", identity.opening_worker_fencing_generation.map(mongodb::bson::Bson::Int64).unwrap_or(mongodb::bson::Bson::Null));
    intent.insert("association_fencing_generation", identity.association_fencing_generation.map(mongodb::bson::Bson::Int64).unwrap_or(mongodb::bson::Bson::Null));
    intent.insert("record_type", "position_close_settlement_recovery");
    intent.insert("recovery_attempts", 0_i64);
    intent.insert("next_retry_at_ms", chrono::Utc::now().timestamp_millis());
    intent.insert("recovery_state", "pending");
    match settlement_collection.insert_one(intent.clone(), None).await {
        Ok(_) => {}
        Err(insert_error) => {
            let existing = settlement_collection.find_one(doc! {
                "_id": &intent_id, "owner_uid": &identity.owner_uid,
                "idempotency_key": idempotency_key,
            }, None).await.map_err(|error| AccountingError::Persistence(error.to_string()))?
                .ok_or_else(|| AccountingError::Persistence(insert_error.to_string()))?;
            for field in ["broker_id", "account_id", "position_id", "instrument_id",
                "opening_account_mechanics_decision_id", "opening_account_risk_plan_id",
                "opening_schema_fingerprint", "opening_edge_id", "opening_edge_generation",
                "opening_session_generation", "opening_worker_fencing_generation",
                "association_fencing_generation"] {
                if existing.get(field) != intent.get(field) {
                    return Err(AccountingError::DuplicateExecution);
                }
            }
            if existing.get_str("record_type").ok() != Some("position_close_settlement_recovery")
                && existing.get_str("record_type").ok() != Some("position_close_settlement") {
                return Err(AccountingError::DuplicateExecution);
            }
        }
    }

    let fill_index = IndexModel::builder()
        .keys(doc! { "owner_uid": 1, "broker_id": 1, "account_id": 1, "execution_id": 1 })
        .options(IndexOptions::builder().unique(true).name(Some("uq_owner_broker_account_execution".to_string())).build())
        .build();
    fill_collection.create_index(fill_index, None).await
        .map_err(|error| AccountingError::Persistence(error.to_string()))?;
    let summary_index = IndexModel::builder()
        .keys(doc! { "owner_uid": 1, "idempotency_key": 1 })
        .options(IndexOptions::builder().unique(true).name(Some("uq_owner_position_settlement".to_string())).build())
        .build();
    settlement_collection.create_index(summary_index, None).await
        .map_err(|error| AccountingError::Persistence(error.to_string()))?;

    for fill in &settlement.fills {
        let mut row = to_document(fill).map_err(|error| AccountingError::Persistence(error.to_string()))?;
        row.insert("_id", format!("{}|{}|{}|{}", identity.owner_uid, settlement.broker_id, settlement.account_id, fill.execution_id));
        row.insert("owner_uid", &identity.owner_uid);
        row.insert("broker_id", &settlement.broker_id);
        row.insert("position_id", &settlement.position_id);
        row.insert("idempotency_key", idempotency_key);
        row.insert("opening_account_mechanics_decision_id", identity.opening_account_mechanics_decision_id.as_ref().map(|value| mongodb::bson::Bson::String(value.clone())).unwrap_or(mongodb::bson::Bson::Null));
        row.insert("opening_account_risk_plan_id", identity.opening_account_risk_plan_id.as_ref().map(|value| mongodb::bson::Bson::String(value.clone())).unwrap_or(mongodb::bson::Bson::Null));
        row.insert("opening_schema_fingerprint", identity.opening_schema_fingerprint.as_ref().map(|value| mongodb::bson::Bson::String(value.clone())).unwrap_or(mongodb::bson::Bson::Null));
        row.insert("opening_edge_id", identity.opening_edge_id.as_ref().map(|value| mongodb::bson::Bson::String(value.clone())).unwrap_or(mongodb::bson::Bson::Null));
        row.insert("opening_edge_generation", identity.opening_edge_generation.map(mongodb::bson::Bson::Int64).unwrap_or(mongodb::bson::Bson::Null));
        row.insert("opening_session_generation", identity.opening_session_generation.map(mongodb::bson::Bson::Int64).unwrap_or(mongodb::bson::Bson::Null));
        row.insert("opening_worker_fencing_generation", identity.opening_worker_fencing_generation.map(mongodb::bson::Bson::Int64).unwrap_or(mongodb::bson::Bson::Null));
        row.insert("association_fencing_generation", identity.association_fencing_generation.map(mongodb::bson::Bson::Int64).unwrap_or(mongodb::bson::Bson::Null));
        row.insert("record_type", "position_close_execution");
        match fill_collection.insert_one(row.clone(), None).await {
            Ok(_) => {}
            Err(error) => {
                let existing = fill_collection.find_one(doc! {
                    "owner_uid": &identity.owner_uid,
                    "broker_id": &settlement.broker_id,
                    "account_id": &settlement.account_id,
                    "execution_id": &fill.execution_id,
                }, None).await.map_err(|lookup| AccountingError::Persistence(lookup.to_string()))?;
                match existing {
                    Some(mut existing) => {
                        existing.remove("_id");
                        row.remove("_id");
                        // The execution economics and identity are immutable. Fee
                        // fields are reconciled through the separate append-only
                        // evidence collections and may legitimately arrive later.
                        for field in [
                            "fee_account", "fee_amount", "fee_currency",
                            "fee_evidence_observed_at_ms", "fee_conversion_rate",
                            "fee_conversion_observed_at_ms", "fee_conversion_source_id",
                            "net_realized_pnl_account",
                        ] {
                            existing.remove(field);
                            row.remove(field);
                        }
                        if existing != row {
                            return Err(AccountingError::DuplicateExecution);
                        }
                    }
                    None => return Err(AccountingError::Persistence(error.to_string())),
                }
            }
        }
        if let (Some(amount), Some(currency), Some(observed_at_ms)) = (
            fill.fee_amount, fill.fee_currency.as_deref(), fill.fee_evidence_observed_at_ms,
        ) {
            append_delayed_execution_fee_evidence(
                &fill_collection, &fee_evidence_collection, identity,
                settlement, &fill.execution_id, amount, currency, observed_at_ms,
            ).await?;
            if let (Some(rate), Some(conversion_time), Some(source_id)) = (
                fill.fee_conversion_rate, fill.fee_conversion_observed_at_ms,
                fill.fee_conversion_source_id.as_deref(),
            ) {
                let same_currency = currency.eq_ignore_ascii_case(&settlement.account_currency);
                if same_currency {
                    if rate != Decimal::ONE || source_id != "same_currency_identity" {
                        return Err(AccountingError::InvalidFee);
                    }
                } else if source_id.trim().is_empty() || source_id == "same_currency_identity" {
                    return Err(AccountingError::InvalidFee);
                }
                persist_execution_fee_conversion_evidence_at(
                    &fee_evidence_collection, &fee_conversion_evidence_collection,
                    &ExecutionFeeConversionEvidence {
                        owner_uid: identity.owner_uid.clone(), broker_id: settlement.broker_id.clone(),
                        account_id: identity.account_id.clone(), instrument_id: settlement.instrument_id.clone(),
                        provider_position_id: settlement.position_id.clone(), execution_id: fill.execution_id.clone(),
                        fee_currency: currency.to_ascii_uppercase(),
                        account_currency: settlement.account_currency.to_ascii_uppercase(),
                        source_id: source_id.to_owned(),
                        rate, observed_at_ms: conversion_time,
                    },
                    chrono::Utc::now().timestamp_millis(),
                ).await?;
            }
        }
    }

    let mut summary = to_document(settlement).map_err(|error| AccountingError::Persistence(error.to_string()))?;
    summary.insert("_id", format!("{}|{}", identity.owner_uid, idempotency_key));
    summary.insert("owner_uid", &identity.owner_uid);
    summary.insert("idempotency_key", idempotency_key);
    summary.insert("opening_account_mechanics_decision_id", identity.opening_account_mechanics_decision_id.as_ref().map(|value| mongodb::bson::Bson::String(value.clone())).unwrap_or(mongodb::bson::Bson::Null));
    summary.insert("opening_account_risk_plan_id", identity.opening_account_risk_plan_id.as_ref().map(|value| mongodb::bson::Bson::String(value.clone())).unwrap_or(mongodb::bson::Bson::Null));
    summary.insert("opening_schema_fingerprint", identity.opening_schema_fingerprint.as_ref().map(|value| mongodb::bson::Bson::String(value.clone())).unwrap_or(mongodb::bson::Bson::Null));
    summary.insert("opening_edge_id", identity.opening_edge_id.as_ref().map(|value| mongodb::bson::Bson::String(value.clone())).unwrap_or(mongodb::bson::Bson::Null));
    summary.insert("opening_edge_generation", identity.opening_edge_generation.map(mongodb::bson::Bson::Int64).unwrap_or(mongodb::bson::Bson::Null));
    summary.insert("opening_session_generation", identity.opening_session_generation.map(mongodb::bson::Bson::Int64).unwrap_or(mongodb::bson::Bson::Null));
    summary.insert("opening_worker_fencing_generation", identity.opening_worker_fencing_generation.map(mongodb::bson::Bson::Int64).unwrap_or(mongodb::bson::Bson::Null));
    summary.insert("association_fencing_generation", identity.association_fencing_generation.map(mongodb::bson::Bson::Int64).unwrap_or(mongodb::bson::Bson::Null));
    summary.insert("record_type", "position_close_settlement");
    match settlement_collection.insert_one(summary.clone(), None).await {
        Ok(_) => Ok(()),
        Err(insert_error) => {
            let existing_document = settlement_collection.find_one(doc! {
                "owner_uid": &identity.owner_uid,
                "idempotency_key": idempotency_key,
            }, None).await.map_err(|lookup| AccountingError::Persistence(lookup.to_string()))?;
            let Some(existing_document) = existing_document else {
                return Err(AccountingError::Persistence(insert_error.to_string()));
            };

            // Identity metadata is immutable even when a provider reveals a
            // previously unseen late execution for this same close operation.
            for field in [
                "owner_uid", "idempotency_key", "broker_id", "account_id",
                "position_id", "instrument_id",
                "opening_account_mechanics_decision_id", "opening_account_risk_plan_id",
                "opening_schema_fingerprint", "opening_edge_id", "opening_edge_generation",
                "opening_session_generation", "opening_worker_fencing_generation",
                "association_fencing_generation",
            ] {
                if existing_document.get(field) != summary.get(field) {
                    return Err(AccountingError::DuplicateExecution);
                }
            }
            let existing_settlement: PositionCloseSettlement =
                mongodb::bson::from_document(existing_document.clone())
                    .map_err(|_| AccountingError::DuplicateExecution)?;
            let recovery_intent = existing_document.get_str("record_type").ok()
                == Some("position_close_settlement_recovery");
            if &existing_settlement == settlement && !recovery_intent {
                return Ok(());
            }
            if recovery_intent {
                if &existing_settlement != settlement {
                    return Err(AccountingError::DuplicateExecution);
                }
                let replacement = settlement_collection.replace_one(doc! {
                    "_id": existing_document.get("_id").cloned().unwrap_or(mongodb::bson::Bson::Null),
                    "record_type": "position_close_settlement_recovery",
                    "recovery_state": "pending",
                }, summary, None).await
                    .map_err(|error| AccountingError::Persistence(error.to_string()))?;
                return if replacement.matched_count == 1 {
                    Ok(())
                } else {
                    Err(AccountingError::Persistence("settlement recovery intent was concurrently advanced or fenced; retry".into()))
                };
            }
            let same_execution_set = existing_settlement.fills.len() == settlement.fills.len()
                && existing_settlement.fills.iter().all(|prior| settlement.fills.iter().any(|next| {
                    prior.execution_id == next.execution_id
                        && prior.signed_quantity == next.signed_quantity
                        && prior.fill_price == next.fill_price
                        && prior.gross_realized_pnl_account == next.gross_realized_pnl_account
                        && prior.observed_at_ms == next.observed_at_ms
                }));
            let fee_only_advancement = same_execution_set
                && existing_settlement.filled_quantity == settlement.filled_quantity
                && existing_settlement.remaining_quantity == settlement.remaining_quantity
                && existing_settlement.gross_realized_pnl == settlement.gross_realized_pnl
                && existing_settlement.fee_reconciliation_pending
                && !settlement.fee_reconciliation_pending
                && settlement.fees_paid >= existing_settlement.fees_paid;
            if !fee_only_advancement
                && !position_close_settlement_is_monotonic_extension(&existing_settlement, settlement) {
                return Err(AccountingError::DuplicateExecution);
            }

            // Compare-and-swap the aggregate only if the prior revision remains
            // current. This permits fee-only advancement without rewriting any
            // immutable per-execution economics rows.
            let previous_quantity = existing_document.get("filled_quantity")
                .cloned().unwrap_or(mongodb::bson::Bson::Null);
            let previous_fees = existing_document.get("fees_paid")
                .cloned().unwrap_or(mongodb::bson::Bson::Null);
            let replacement = settlement_collection.replace_one(doc! {
                "_id": existing_document.get("_id").cloned().unwrap_or(mongodb::bson::Bson::Null),
                "filled_quantity": previous_quantity,
                "fees_paid": previous_fees,
            }, summary, None).await
                .map_err(|error| AccountingError::Persistence(error.to_string()))?;
            if replacement.matched_count == 1 {
                Ok(())
            } else {
                Err(AccountingError::Persistence("settlement summary changed during monotonic close-fill advancement; retry reconciliation".into()))
            }
        }
    }
}

/// Immutable, position-level result assembled from every partial-close
/// settlement for one opening Mechanics decision. This is an outbox record,
/// not a learner mutation; consumers must validate the opening workflow and
/// checkpoint fence before acknowledging it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FinalizedPositionOutcome {
    pub owner_uid: String,
    pub broker_id: String,
    pub account_id: String,
    pub instrument_id: String,
    pub position_id: String,
    pub opening_account_mechanics_decision_id: String,
    pub opening_edge_id: String,
    pub opening_edge_generation: i64,
    pub opening_schema_fingerprint: String,
    pub opening_session_generation: i64,
    pub opening_worker_fencing_generation: i64,
    pub association_fencing_generation: i64,
    pub account_currency: String,
    pub gross_realized_pnl: Decimal,
    pub fees_paid: Decimal,
    pub net_realized_pnl: Decimal,
    pub execution_ids: Vec<String>,
    pub settlement_ids: Vec<String>,
    pub finalized_at_ms: i64,
}

/// Reconstruct one completed position from its immutable partial-close
/// summaries and append a uniquely identified learning outbox record.
/// Returns None until a terminal zero-quantity settlement exists and every
/// operation, execution fee and FX conversion is fully reconciled.
pub async fn persist_finalized_position_outcome_outbox(
    settlement_collection: &mongodb::Collection<mongodb::bson::Document>,
    outbox_collection: &mongodb::Collection<mongodb::bson::Document>,
    owner_uid: &str,
    broker_id: &str,
    account_id: &str,
    instrument_id: &str,
    position_id: &str,
    now_ms: i64,
) -> Result<Option<FinalizedPositionOutcome>, AccountingError> {
    use futures_util::TryStreamExt;
    use mongodb::bson::{doc, to_document};
    use mongodb::options::IndexOptions;
    use mongodb::IndexModel;
    if [owner_uid, broker_id, account_id, instrument_id, position_id]
        .iter().any(|value| value.trim().is_empty()) || now_ms <= 0 {
        return Err(AccountingError::InvalidIdentity);
    }
    let identity = doc! {
        "owner_uid": owner_uid, "broker_id": broker_id, "account_id": account_id,
        "instrument_id": instrument_id, "position_id": position_id,
        "record_type": "position_close_settlement",
    };
    let mut cursor = settlement_collection.find(identity.clone(), None).await
        .map_err(|error| AccountingError::Persistence(error.to_string()))?;
    let mut settlements: Vec<(String, PositionCloseSettlement, mongodb::bson::Document)> = Vec::new();
    while let Some(document) = cursor.try_next().await
        .map_err(|error| AccountingError::Persistence(error.to_string()))? {
        let idempotency_key = document.get_str("idempotency_key")
            .map_err(|_| AccountingError::DuplicateExecution)?.to_owned();
        let settlement: PositionCloseSettlement = mongodb::bson::from_document(document.clone())
            .map_err(|_| AccountingError::DuplicateExecution)?;
        if settlement.broker_id != broker_id || settlement.account_id != account_id
            || settlement.instrument_id != instrument_id || settlement.position_id != position_id {
            return Err(AccountingError::DuplicateExecution);
        }
        settlements.push((idempotency_key, settlement, document));
    }
    if settlements.is_empty() { return Ok(None); }

    // A still-pending recovery envelope means an append/advance was interrupted.
    let pending_recovery = settlement_collection.find_one(doc! {
        "owner_uid": owner_uid, "broker_id": broker_id, "account_id": account_id,
        "instrument_id": instrument_id, "position_id": position_id,
        "record_type": "position_close_settlement_recovery", "recovery_state": "pending",
    }, None).await.map_err(|error| AccountingError::Persistence(error.to_string()))?;
    if pending_recovery.is_some() { return Ok(None); }

    let terminal = settlements.iter().any(|(_, settlement, _)| settlement.remaining_quantity.is_zero());
    if !terminal || settlements.iter().any(|(_, settlement, _)| {
        settlement.fee_reconciliation_pending || settlement.remaining_quantity < Decimal::ZERO
            || settlement.fills.is_empty()
    }) { return Ok(None); }

    let first = &settlements[0].2;
    let required_string = |field: &str| first.get_str(field).ok().map(str::to_owned);
    let Some(opening_decision_id) = required_string("opening_account_mechanics_decision_id") else { return Ok(None); };
    let Some(opening_edge_id) = required_string("opening_edge_id") else { return Ok(None); };
    let Some(opening_schema_fingerprint) = required_string("opening_schema_fingerprint") else { return Ok(None); };
    let opening_edge_generation = first.get_i64("opening_edge_generation").ok().unwrap_or_default();
    let opening_session_generation = first.get_i64("opening_session_generation").ok().unwrap_or_default();
    let opening_worker_fencing_generation = first.get_i64("opening_worker_fencing_generation").ok().unwrap_or_default();
    let association_fencing_generation = first.get_i64("association_fencing_generation").ok().unwrap_or_default();
    if opening_edge_generation <= 0 || opening_session_generation <= 0
        || opening_worker_fencing_generation <= 0 || association_fencing_generation <= 0 {
        return Ok(None);
    }
    let account_currency = settlements[0].1.account_currency.clone();
    let mut gross = Decimal::ZERO;
    let mut fees = Decimal::ZERO;
    let mut execution_ids = std::collections::BTreeSet::new();
    let mut settlement_ids = Vec::new();
    for (key, settlement, document) in &settlements {
        for field in ["opening_account_mechanics_decision_id", "opening_edge_id",
            "opening_schema_fingerprint", "opening_edge_generation", "opening_session_generation",
            "opening_worker_fencing_generation", "association_fencing_generation"] {
            if document.get(field) != first.get(field) { return Err(AccountingError::DuplicateExecution); }
        }
        if settlement.account_currency != account_currency { return Err(AccountingError::CurrencyMismatch); }
        for fill in &settlement.fills {
            if !execution_ids.insert(fill.execution_id.clone()) { return Err(AccountingError::DuplicateExecution); }
            let Some(fee_amount) = fill.fee_amount else { return Ok(None); };
            let Some(fee_currency) = fill.fee_currency.as_deref() else { return Ok(None); };
            if fee_amount < Decimal::ZERO || fee_currency.trim().is_empty() { return Err(AccountingError::InvalidFee); }
            if !fee_currency.eq_ignore_ascii_case(&account_currency)
                && (fill.fee_conversion_rate.is_none_or(|rate| rate <= Decimal::ZERO)
                    || fill.fee_conversion_observed_at_ms.is_none()
                    || fill.fee_conversion_source_id.as_deref().is_none_or(str::is_empty)) {
                return Ok(None);
            }
        }
        gross = gross.checked_add(settlement.gross_realized_pnl).ok_or(AccountingError::Arithmetic)?;
        fees = fees.checked_add(settlement.fees_paid).ok_or(AccountingError::Arithmetic)?;
        settlement_ids.push(key.clone());
    }
    let net = gross.checked_sub(fees).ok_or(AccountingError::Arithmetic)?;
    settlement_ids.sort();
    let outcome = FinalizedPositionOutcome {
        owner_uid: owner_uid.to_owned(), broker_id: broker_id.to_owned(),
        account_id: account_id.to_owned(), instrument_id: instrument_id.to_owned(),
        position_id: position_id.to_owned(), opening_account_mechanics_decision_id: opening_decision_id,
        opening_edge_id, opening_edge_generation, opening_schema_fingerprint,
        opening_session_generation, opening_worker_fencing_generation,
        association_fencing_generation, account_currency, gross_realized_pnl: gross,
        fees_paid: fees, net_realized_pnl: net, execution_ids: execution_ids.into_iter().collect(),
        settlement_ids, finalized_at_ms: now_ms,
    };
    let outcome_id = format!("live-position-outcome|{}:{}|{}:{}|{}:{}|{}:{}|{}:{}",
        owner_uid.len(), owner_uid, broker_id.len(), broker_id,
        account_id.len(), account_id, instrument_id.len(), instrument_id,
        position_id.len(), position_id);
    let index = IndexModel::builder().keys(doc! {
        "owner_uid": 1, "broker_id": 1, "account_id": 1, "instrument_id": 1, "position_id": 1,
    }).options(IndexOptions::builder().unique(true).name(Some("uq_live_position_learning_outbox".into())).build()).build();
    outbox_collection.create_index(index, None).await
        .map_err(|error| AccountingError::Persistence(error.to_string()))?;
    let mut document = to_document(&outcome).map_err(|error| AccountingError::Persistence(error.to_string()))?;
    document.insert("_id", &outcome_id);
    document.insert("outcome_id", &outcome_id);
    document.insert("workflow_id", format!("live-account:{}:{}|{}:{}|{}:{}|{}:{}",
        owner_uid.len(), owner_uid, broker_id.len(), broker_id, account_id.len(), account_id,
        instrument_id.len(), instrument_id));
    document.insert("record_type", "live_position_learning_outbox");
    document.insert("consumption_state", "pending");
    match outbox_collection.insert_one(document.clone(), None).await {
        Ok(_) => Ok(Some(outcome)),
        Err(error) => {
            let existing = outbox_collection.find_one(doc! { "_id": &outcome_id }, None).await
                .map_err(|lookup| AccountingError::Persistence(lookup.to_string()))?
                .ok_or_else(|| AccountingError::Persistence(error.to_string()))?;
            if existing.get("outcome_id") == document.get("outcome_id")
                && existing.get("gross_realized_pnl") == document.get("gross_realized_pnl")
                && existing.get("fees_paid") == document.get("fees_paid")
                && existing.get("net_realized_pnl") == document.get("net_realized_pnl")
                && existing.get("execution_ids") == document.get("execution_ids")
                && existing.get("settlement_ids") == document.get("settlement_ids")
                && existing.get("opening_account_mechanics_decision_id") == document.get("opening_account_mechanics_decision_id")
                && existing.get("opening_edge_id") == document.get("opening_edge_id")
                && existing.get("opening_edge_generation") == document.get("opening_edge_generation")
                && existing.get("opening_schema_fingerprint") == document.get("opening_schema_fingerprint")
                && existing.get("opening_session_generation") == document.get("opening_session_generation")
                && existing.get("opening_worker_fencing_generation") == document.get("opening_worker_fencing_generation")
                && existing.get("association_fencing_generation") == document.get("association_fencing_generation") {
                Ok(Some(outcome))
            } else {
                Err(AccountingError::DuplicateExecution)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn d(v: &str) -> Decimal { v.parse().unwrap() }

    #[test]
    fn account_fee_fx_requires_exact_fresh_authenticated_identity_and_pair() {
        let now = 1_800_000_000_000_i64;
        let quote = AuthenticatedAccountFxQuote {
            owner_uid: "owner-a".into(), broker_id: "exness".into(),
            account_id: "account-a".into(), base_currency: "EUR".into(),
            quote_currency: "USD".into(), source_id: "provider-native:fx-quote-1".into(),
            rate: d("1.08"), observed_at_ms: now - 1_000,
        };
        assert_eq!(
            resolve_account_scoped_fee_fx_rate(
                "owner-a", "exness", "account-a", "EUR", "USD", Some(&quote), now,
            ).unwrap(),
            (d("1.08"), "provider-native:fx-quote-1".into(), now - 1_000),
        );
        assert_eq!(
            resolve_account_scoped_fee_fx_rate(
                "owner-a", "exness", "account-a", "USD", "USD", None, now,
            ).unwrap(),
            (Decimal::ONE, "same_currency_identity".into(), now),
        );
        let mut wrong_pair = quote.clone();
        wrong_pair.base_currency = "GBP".into();
        assert!(resolve_account_scoped_fee_fx_rate(
            "owner-a", "exness", "account-a", "EUR", "USD", Some(&wrong_pair), now,
        ).is_err());
        let mut wrong_account = quote.clone();
        wrong_account.account_id = "account-b".into();
        assert!(resolve_account_scoped_fee_fx_rate(
            "owner-a", "exness", "account-a", "EUR", "USD", Some(&wrong_account), now,
        ).is_err());
        let mut stale = quote.clone();
        stale.observed_at_ms = now - MAX_ACCOUNT_FEE_FX_AGE_MS - 1;
        assert!(resolve_account_scoped_fee_fx_rate(
            "owner-a", "exness", "account-a", "EUR", "USD", Some(&stale), now,
        ).is_err());
        let mut future = quote.clone();
        future.observed_at_ms = now + 1;
        assert!(resolve_account_scoped_fee_fx_rate(
            "owner-a", "exness", "account-a", "EUR", "USD", Some(&future), now,
        ).is_err());
        let mut invalid_rate = quote.clone();
        invalid_rate.rate = Decimal::ZERO;
        assert!(resolve_account_scoped_fee_fx_rate(
            "owner-a", "exness", "account-a", "EUR", "USD", Some(&invalid_rate), now,
        ).is_err());
        assert!(resolve_account_scoped_fee_fx_rate(
            "owner-b", "exness", "account-a", "EUR", "USD", Some(&quote), now,
        ).is_err());
    }
    fn fill(id: &str, side: FillSide, qty: &str, price: &str) -> VerifiedFill {
        VerifiedFill {
            execution_id:id.into(), account_id:"acct-1".into(), instrument_id:"EURUSD".into(),
            side, quantity:d(qty), price:d(price), contract_multiplier:Decimal::ONE, account_currency:"USD".into(),
            fee:None, observed_at_ms:1_700_000_000_000,
        }
    }

    fn close_identity() -> PositionCloseIdentity {
        PositionCloseIdentity {
            owner_uid:"owner-1".into(), broker_id:"exness".into(),
            account_id:"account-a".into(), instrument_id:"EURUSD".into(),
            position_id:"position-a".into(),
            opening_account_mechanics_decision_id:Some("decision-a".into()),
            opening_account_risk_plan_id:Some("decision-a".into()),
            opening_schema_fingerprint:Some("schema-a".into()),
            opening_edge_id:Some("edge-a".into()),
            opening_edge_generation:Some(4),
            opening_session_generation:Some(7),
            opening_worker_fencing_generation:Some(11),
            association_fencing_generation:Some(3),
        }
    }

    fn close_settlement() -> PositionCloseSettlement {
        PositionCloseSettlement {
            broker_id:"exness".into(), account_id:"account-a".into(),
            position_id:"position-a".into(), instrument_id:"EURUSD".into(),
            account_currency:"USD".into(), quote_currency:"USD".into(),
            filled_quantity:d("1"), remaining_quantity:Decimal::ZERO,
            gross_realized_pnl:d("2"), fees_paid:d("0.1"), net_realized_pnl:d("1.9"),
            contract_multiplier:Decimal::ONE,
            fee_reconciliation_pending:false,
            fills:vec![FillJournal {
                execution_id:"execution-a".into(), account_id:"account-a".into(),
                instrument_id:"EURUSD".into(), signed_quantity:d("-1"),
                fill_price:d("1.1"), fill_notional_account:d("1.1"),
                contract_multiplier:Decimal::ONE, cash_delta_account:d("1.0"),
                gross_realized_pnl_account:d("2"), fee_account:d("0.1"),
                fee_amount:Some(d("0.1")), fee_currency:Some("USD".into()),
                fee_evidence_observed_at_ms:Some(1_700_000_000_000),
                fee_conversion_rate:Some(Decimal::ONE), fee_conversion_observed_at_ms:Some(1_700_000_000_000), fee_conversion_source_id:Some("same_currency_identity".into()),
                net_realized_pnl_account:d("1.9"), resulting_position_quantity:Decimal::ZERO,
                account_currency:"USD".into(), observed_at_ms:1_700_000_000_000,
            }]
        }
    }

    #[tokio::test]
    #[ignore = "requires disposable QOIN_TEST_MONGODB_URI; validates account-scoped close settlement uniqueness"]
    async fn same_position_and_execution_ids_in_two_accounts_settle_independently() {
        use mongodb::bson::doc;
        let uri = std::env::var("QOIN_TEST_MONGODB_URI").expect("MongoDB integration URI");
        let client = mongodb::Client::with_uri_str(&uri).await.unwrap();
        let database_name = format!("qoin_close_settlement_test_{}", mongodb::bson::oid::ObjectId::new().to_hex());
        let database = client.database(&database_name);
        let fills = database.collection::<mongodb::bson::Document>("broker_execution_ledger");
        let settlements = database.collection::<mongodb::bson::Document>("broker_position_settlements");
        let fee_evidence = database.collection::<mongodb::bson::Document>("broker_execution_fee_evidence");
        let fee_conversions = database.collection::<mongodb::bson::Document>("broker_execution_fee_conversion_evidence");

        let identity_a = close_identity();
        let mut partial_a = close_settlement();
        partial_a.filled_quantity = d("0.5");
        partial_a.remaining_quantity = d("0.5");
        partial_a.gross_realized_pnl = d("1");
        partial_a.fees_paid = d("0.05");
        partial_a.net_realized_pnl = d("0.95");
        partial_a.fills[0].signed_quantity = d("-0.5");
        partial_a.fills[0].fill_notional_account = d("0.55");
        partial_a.fills[0].cash_delta_account = d("0.5");
        partial_a.fills[0].gross_realized_pnl_account = d("1");
        partial_a.fills[0].fee_account = d("0.05");
        partial_a.fills[0].net_realized_pnl_account = d("0.95");
        partial_a.fills[0].resulting_position_quantity = d("0.5");
        persist_position_close_settlement(&fills, &settlements, &fee_evidence, &fee_conversions, &identity_a, "close-key-account-a", &partial_a)
            .await.unwrap();

        let mut settlement_a = partial_a.clone();
        settlement_a.filled_quantity = d("1");
        settlement_a.remaining_quantity = Decimal::ZERO;
        settlement_a.gross_realized_pnl = d("2");
        settlement_a.fees_paid = d("0.1");
        settlement_a.net_realized_pnl = d("1.9");
        let mut late_fill = partial_a.fills[0].clone();
        late_fill.execution_id = "execution-b".into();
        late_fill.resulting_position_quantity = Decimal::ZERO;
        settlement_a.fills.push(late_fill);
        // Advance a previously settled partial close without rewriting its first fill.
        persist_position_close_settlement(&fills, &settlements, &fee_evidence, &fee_conversions, &identity_a, "close-key-account-a", &settlement_a)
            .await.unwrap();
        // Simulate a crash after immutable fill rows are durable but before the
        // summary write: replay must reconstruct the summary from the same rows.
        settlements.delete_one(doc! {"owner_uid":"owner-1","idempotency_key":"close-key-account-a"}, None)
            .await.unwrap();
        persist_position_close_settlement(&fills, &settlements, &fee_evidence, &fee_conversions, &identity_a, "close-key-account-a", &settlement_a)
            .await.unwrap();

        let mut identity_b = identity_a.clone();
        identity_b.account_id = "account-b".into();
        identity_b.opening_account_mechanics_decision_id = Some("decision-b".into());
        identity_b.opening_account_risk_plan_id = Some("decision-b".into());
        identity_b.opening_schema_fingerprint = Some("schema-b".into());
        identity_b.opening_edge_id = Some("edge-b".into());
        let mut settlement_b = settlement_a.clone();
        settlement_b.account_id = "account-b".into();
        for fill in &mut settlement_b.fills {
            fill.account_id = "account-b".into();
        }
        persist_position_close_settlement(&fills, &settlements, &fee_evidence, &fee_conversions, &identity_b, "close-key-account-b", &settlement_b)
            .await.unwrap();

        assert_eq!(fills.count_documents(doc! {"owner_uid":"owner-1","broker_id":"exness","account_id":"account-a"}, None).await.unwrap(), 2);
        assert_eq!(fills.count_documents(doc! {"owner_uid":"owner-1","broker_id":"exness","account_id":"account-b"}, None).await.unwrap(), 2);
        assert_eq!(settlements.count_documents(doc! {"owner_uid":"owner-1","account_id":"account-a"}, None).await.unwrap(), 1);
        assert_eq!(settlements.count_documents(doc! {"owner_uid":"owner-1","account_id":"account-b"}, None).await.unwrap(), 1);
        assert_eq!(fee_evidence.count_documents(doc! {"owner_uid":"owner-1","account_id":"account-a"}, None).await.unwrap(), 2);
        assert_eq!(fee_evidence.count_documents(doc! {"owner_uid":"owner-1","account_id":"account-b"}, None).await.unwrap(), 2);
        let fx_evidence = ExecutionFeeConversionEvidence {
            owner_uid:"owner-1".into(), broker_id:"exness".into(), account_id:"account-a".into(),
            instrument_id:"EURUSD".into(), provider_position_id:"position-a".into(),
            execution_id:"execution-a".into(), fee_currency:"EUR".into(),
            account_currency:"USD".into(), source_id:"fixture:explicit-eur-usd".into(),
            rate:d("1.1"), observed_at_ms:1_700_000_000_100,
        };
        persist_execution_fee_evidence(&fee_evidence, &ExecutionFeeEvidence {
            owner_uid:"owner-1".into(), broker_id:"exness".into(), account_id:"account-a".into(),
            instrument_id:"EURUSD".into(), provider_position_id:"position-a".into(),
            execution_id:"execution-c".into(), amount:d("0.2"), currency:"EUR".into(),
            observed_at_ms:1_700_000_000_000,
        }).await.unwrap();
        let fx_evidence = ExecutionFeeConversionEvidence {
            execution_id:"execution-c".into(), ..fx_evidence
        };
        persist_execution_fee_conversion_evidence_at(
            &fee_evidence, &fee_conversions, &fx_evidence, fx_evidence.observed_at_ms + 1_000,
        ).await.unwrap();
        persist_execution_fee_conversion_evidence_at(
            &fee_evidence, &fee_conversions, &fx_evidence, fx_evidence.observed_at_ms + 1_000,
        ).await.unwrap();
        let mut conflicting_fx = fx_evidence.clone();
        conflicting_fx.rate = d("1.2");
        assert!(persist_execution_fee_conversion_evidence_at(
            &fee_evidence, &fee_conversions, &conflicting_fx, fx_evidence.observed_at_ms + 1_000,
        ).await.is_err());
        assert!(persist_execution_fee_conversion_evidence_at(
            &fee_evidence, &fee_conversions, &fx_evidence,
            fx_evidence.observed_at_ms + MAX_ACCOUNT_FEE_FX_AGE_MS + 1,
        ).await.is_err());
        let mut future_fx = fx_evidence.clone();
        future_fx.observed_at_ms += 10_000;
        assert!(persist_execution_fee_conversion_evidence_at(
            &fee_evidence, &fee_conversions, &future_fx, fx_evidence.observed_at_ms + 1_000,
        ).await.is_err());
        assert_eq!(fee_conversions.count_documents(doc! {"owner_uid":"owner-1","account_id":"account-a"}, None).await.unwrap(), 1);
        let conflicting_fee = ExecutionFeeEvidence {
            owner_uid:"owner-1".into(), broker_id:"exness".into(), account_id:"account-a".into(),
            instrument_id:"EURUSD".into(), provider_position_id:"position-a".into(),
            execution_id:"execution-a".into(), amount:d("0.2"), currency:"USD".into(),
            observed_at_ms:1_700_000_000_000,
        };
        assert!(persist_execution_fee_evidence(&fee_evidence, &conflicting_fee).await.is_err());
        assert!(persist_position_close_settlement(&fills, &settlements, &fee_evidence, &fee_conversions, &identity_b, "close-key-account-a", &settlement_b)
            .await.is_err());
        let _ = client.database(&database_name).drop(None).await;
    }

    #[test]
    fn close_settlement_requires_exact_account_position_and_opening_plan_identity() {
        let identity = close_identity();
        let settlement = close_settlement();
        assert!(validate_position_close_identity(&identity, "close-key-1", &settlement).is_ok());
        let mut wrong_account = identity.clone();
        wrong_account.account_id = "account-b".into();
        assert_eq!(
            validate_position_close_identity(&wrong_account, "close-key-1", &settlement),
            Err(AccountingError::InvalidIdentity),
        );
        let mut wrong_position = identity.clone();
        wrong_position.position_id = "position-b".into();
        assert_eq!(
            validate_position_close_identity(&wrong_position, "close-key-1", &settlement),
            Err(AccountingError::InvalidIdentity),
        );
        let mut wrong_plan = identity.clone();
        wrong_plan.opening_account_risk_plan_id = Some("decision-b".into());
        assert_eq!(
            validate_position_close_identity(&wrong_plan, "close-key-1", &settlement),
            Err(AccountingError::InvalidIdentity),
        );
        let mut missing_fence = identity;
        missing_fence.opening_worker_fencing_generation = None;
        assert_eq!(
            validate_position_close_identity(&missing_fence, "close-key-1", &settlement),
            Err(AccountingError::InvalidIdentity),
        );
    }


    #[test]
    fn close_settlement_summary_advances_only_by_immutable_new_fills() {
        let mut partial = close_settlement();
        partial.filled_quantity = d("0.5");
        partial.remaining_quantity = d("0.5");
        partial.gross_realized_pnl = d("1");
        partial.fees_paid = d("0.05");
        partial.net_realized_pnl = d("0.95");
        partial.fills[0].signed_quantity = d("-0.5");
        partial.fills[0].gross_realized_pnl_account = d("1");
        partial.fills[0].fee_account = d("0.05");
        partial.fills[0].net_realized_pnl_account = d("0.95");
        partial.fills[0].resulting_position_quantity = d("0.5");

        let mut extended = partial.clone();
        extended.filled_quantity = d("1");
        extended.remaining_quantity = Decimal::ZERO;
        extended.gross_realized_pnl = d("2");
        extended.fees_paid = d("0.1");
        extended.net_realized_pnl = d("1.9");
        let mut second = partial.fills[0].clone();
        second.execution_id = "execution-b".into();
        second.signed_quantity = d("-0.5");
        second.gross_realized_pnl_account = d("1");
        second.fee_account = d("0.05");
        second.net_realized_pnl_account = d("0.95");
        second.resulting_position_quantity = Decimal::ZERO;
        extended.fills.push(second);

        assert!(position_close_settlement_is_monotonic_extension(&partial, &extended));
        let mut changed_prior = extended.clone();
        changed_prior.fills[0].fill_price = d("99");
        assert!(!position_close_settlement_is_monotonic_extension(&partial, &changed_prior));
        assert!(!position_close_settlement_is_monotonic_extension(&extended, &partial));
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
        closing.fee=Some(FillFee{amount:d("0.5"),currency:"EUR".into(),to_account_rate:d("1.1"),conversion_observed_at_ms:1_700_000_000_000});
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

    fn close_position(side: crate::broker_contract::OrderSide) -> crate::broker_contract::BrokerPositionSnapshot {
        crate::broker_contract::BrokerPositionSnapshot {
            broker_id: "exness".into(), account_id: "acct-1".into(),
            position_id: "position-1".into(), instrument_id: "EURUSD".into(),
            side, quantity: d("1"), entry_price: d("10"), mark_price: d("12"),
            unrealized_pnl: d("2"), stop_loss: None, take_profit: None,
            observed_at_ms: 1_000,
        }
    }

    fn close_report(id: &str, quantity: &str, price: &str, fee: Option<Decimal>, currency: Option<&str>, cumulative: &str) -> crate::broker_contract::BrokerExecutionReport {
        crate::broker_contract::BrokerExecutionReport {
            broker_id: "exness".into(), account_id: "acct-1".into(),
            broker_order_id: "close-order".into(), execution_id: id.into(),
            cumulative_quantity: d(cumulative), last_fill_quantity: d(quantity),
            last_fill_price: d(price), fee_amount: fee, fee_currency: currency.map(str::to_owned),
            realized_pnl: None,
            provider_position_id: None,
            event_time_ms: 1_100,
        }
    }

    #[test]
    fn close_settlement_calculates_partial_long_pnl_and_account_currency_fees() {
        let reports = vec![close_report("deal-1", "0.5", "12", Some(d("0.1")), Some("USD"), "0.5")];
        let settlement = settle_position_close(
            &close_position(crate::broker_contract::OrderSide::Buy), "USD", &reports,
            &std::collections::HashMap::new(), "USD", Decimal::ONE, Decimal::ONE, 1_200,
        ).unwrap();
        assert_eq!(settlement.gross_realized_pnl, d("1"));
        assert_eq!(settlement.fees_paid, d("0.1"));
        assert_eq!(settlement.net_realized_pnl, d("0.9"));
        assert_eq!(settlement.remaining_quantity, d("0.5"));
    }

    #[test]
    fn close_settlement_preserves_each_currency_rate_source_and_observation_time() {
        let reports = vec![
            close_report("deal-eur", "0.25", "12", Some(d("0.1")), Some("EUR"), "0.25"),
            close_report("deal-gbp", "0.25", "12", Some(d("0.2")), Some("GBP"), "0.5"),
        ];
        let rates = std::collections::HashMap::from([
            ("EUR".to_owned(), (d("1.1"), "alpaca:eur-usd".to_owned(), 1_150)),
            ("GBP".to_owned(), (d("1.25"), "alpaca:gbp-usd".to_owned(), 1_170)),
        ]);
        let settlement = settle_position_close(
            &close_position(crate::broker_contract::OrderSide::Buy), "USD", &reports,
            &rates, "USD", Decimal::ONE, Decimal::ONE, 1_200,
        ).unwrap();
        assert_eq!(settlement.fees_paid, d("0.36"));
        assert_eq!(settlement.fills[0].fee_conversion_rate, Some(d("1.1")));
        assert_eq!(settlement.fills[0].fee_conversion_source_id.as_deref(), Some("alpaca:eur-usd"));
        assert_eq!(settlement.fills[0].fee_conversion_observed_at_ms, Some(1_150));
        assert_eq!(settlement.fills[1].fee_conversion_rate, Some(d("1.25")));
        assert_eq!(settlement.fills[1].fee_conversion_source_id.as_deref(), Some("alpaca:gbp-usd"));
        assert_eq!(settlement.fills[1].fee_conversion_observed_at_ms, Some(1_170));
        assert!(!settlement.fee_reconciliation_pending);
    }

    #[test]
    fn close_settlement_preserves_fill_and_marks_missing_fee_pending() {
        let reports = vec![close_report("deal-missing-fee", "0.5", "12", None, None, "0.5")];
        let settlement = settle_position_close(
            &close_position(crate::broker_contract::OrderSide::Buy), "USD", &reports,
            &std::collections::HashMap::new(), "USD", Decimal::ONE, Decimal::ONE, 1_200,
        ).unwrap();
        assert_eq!(settlement.filled_quantity, d("0.5"));
        assert_eq!(settlement.remaining_quantity, d("0.5"));
        assert_eq!(settlement.fees_paid, Decimal::ZERO);
        assert!(settlement.fee_reconciliation_pending);
        assert_eq!(settlement.fills[0].fee_amount, None);
        assert_eq!(settlement.fills[0].fee_currency, None);
    }

    #[test]
    fn close_settlement_calculates_short_profit_and_requires_fee_fx() {
        let reports = vec![close_report("deal-1", "1", "8", Some(d("0.2")), Some("EUR"), "1")];
        let unresolved = settle_position_close(
            &close_position(crate::broker_contract::OrderSide::Sell), "USD", &reports,
            &std::collections::HashMap::new(), "USD", Decimal::ONE, Decimal::ONE, 1_200,
        ).unwrap();
        assert!(unresolved.fee_reconciliation_pending);
        assert_eq!(unresolved.fills[0].fee_amount, Some(d("0.2")));
        assert_eq!(unresolved.fills[0].fee_currency.as_deref(), Some("EUR"));
        assert_eq!(unresolved.fills[0].fee_conversion_rate, None);
        assert_eq!(unresolved.fees_paid, Decimal::ZERO);
        let rates = std::collections::HashMap::from([("EUR".to_owned(), (d("1.1"), "fixture:authenticated-fx".to_owned(), 1_150))]);
        let settlement = settle_position_close(
            &close_position(crate::broker_contract::OrderSide::Sell), "USD", &reports, &rates, "USD", Decimal::ONE, Decimal::ONE, 1_200,
        ).unwrap();
        assert_eq!(settlement.gross_realized_pnl, d("2"));
        assert_eq!(settlement.fees_paid, d("0.22"));
        assert_eq!(settlement.net_realized_pnl, d("1.78"));
        assert_eq!(settlement.remaining_quantity, Decimal::ZERO);
    }

    #[test]
    fn close_settlement_rejects_overfills_and_cumulative_mismatch() {
        let overfill = vec![close_report("deal-1", "1.1", "12", None, None, "1.1")];
        assert_eq!(
            settle_position_close(
                &close_position(crate::broker_contract::OrderSide::Buy), "USD", &overfill,
                &std::collections::HashMap::new(), "USD", Decimal::ONE, Decimal::ONE, 1_200,
            ),
            Err(AccountingError::InvalidFill),
        );
        let mismatch = vec![close_report("deal-1", "0.5", "12", None, None, "0.4")];
        assert_eq!(
            settle_position_close(
                &close_position(crate::broker_contract::OrderSide::Buy), "USD", &mismatch,
                &std::collections::HashMap::new(), "USD", Decimal::ONE, Decimal::ONE, 1_200,
            ),
            Err(AccountingError::InvalidFill),
        );
    }

    #[test]
    fn contract_multiplier_scales_realized_pnl_and_cashflows() {
        let mut book = PositionBook::default();
        let mut opening = fill("buy-multiplier", FillSide::Buy, "2", "10");
        opening.contract_multiplier = d("100");
        book.apply_fill(&opening).unwrap();
        let mut closing = fill("sell-multiplier", FillSide::Sell, "1", "12");
        closing.contract_multiplier = d("100");
        let journal = book.apply_fill(&closing).unwrap();
        assert_eq!(journal.gross_realized_pnl_account, d("200"));
        assert_eq!(journal.fill_notional_account, d("1200"));
        assert_eq!(journal.resulting_position_quantity, d("1"));
    }

    #[test]
    fn close_settlement_converts_quote_currency_to_account_currency() {
        let reports = vec![close_report("deal-fx", "1", "12", Some(d("0.1")), Some("USD"), "1")];
        let fee_rates = std::collections::HashMap::from([("USD".to_owned(), (d("0.9"), "fixture:authenticated-fx".to_owned(), 1_150))]);
        let settlement = settle_position_close(
            &close_position(crate::broker_contract::OrderSide::Buy), "EUR", &reports,
            &fee_rates, "USD", d("0.9"), Decimal::ONE, 1_200,
        ).unwrap();
        assert_eq!(settlement.gross_realized_pnl, d("1.8"));
        assert_eq!(settlement.fees_paid, d("0.09"));
        assert_eq!(settlement.net_realized_pnl, d("1.71"));
        assert_eq!(settlement.quote_currency, "USD");
        assert_eq!(settlement.account_currency, "EUR");
        assert_eq!(
            settle_position_close(
                &close_position(crate::broker_contract::OrderSide::Buy), "EUR", &reports,
                &fee_rates, "USD", Decimal::ZERO, Decimal::ONE, 1_200,
            ),
            Err(AccountingError::CurrencyMismatch),
        );
    }

    #[test]
    fn fee_evidence_requires_explicit_zero_and_timestamped_conversion() {
        let zero_fee = FillFee {
            amount: Decimal::ZERO, currency: "USD".into(), to_account_rate: Decimal::ONE,
            conversion_observed_at_ms: 1_100,
        };
        let mut explicit_zero = fill("explicit-zero-fee", FillSide::Sell, "1", "10");
        explicit_zero.fee = Some(zero_fee);
        let mut book = PositionBook::default();
        let journal = book.apply_fill(&explicit_zero).unwrap();
        assert_eq!(journal.fee_amount, Some(Decimal::ZERO));
        assert_eq!(journal.fee_currency.as_deref(), Some("USD"));
        assert_eq!(journal.fee_evidence_observed_at_ms, Some(1_700_000_000_000));
        assert_eq!(journal.fee_conversion_rate, Some(Decimal::ONE));

        let mut invalid = fill("invalid-conversion-time", FillSide::Sell, "1", "10");
        invalid.fee = Some(FillFee {
            amount: d("0.1"), currency: "EUR".into(), to_account_rate: d("1.1"),
            conversion_observed_at_ms: 0,
        });
        assert_eq!(PositionBook::default().apply_fill(&invalid), Err(AccountingError::InvalidFee));
    }

    #[test]
    fn invalid_fee_conversion_fails_closed() {
        let mut book=PositionBook::default();
        let mut bad=fill("buy-1",FillSide::Buy,"1","10");
        bad.fee=Some(FillFee{amount:d("1"),currency:"EUR".into(),to_account_rate:Decimal::ZERO,conversion_observed_at_ms:1_700_000_000_000});
        assert_eq!(book.apply_fill(&bad),Err(AccountingError::InvalidFee));
    }
}
