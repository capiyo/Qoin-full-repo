//! Broker-neutral execution and instrument contract.
//!
//! Shared engines and risk policy operate on normalized instruments and
//! account-currency values. Provider-specific symbols, credentials, endpoints,
//! order flags and precision rules belong inside an adapter implementation.
//! No asset class, quote currency, venue or broker is privileged here.

use async_trait::async_trait;
use futures_util::future::join_all;
use rust_decimal::Decimal;

/// Versioned canonical provider contract used to scope persisted capability evidence.
pub const BROKER_CONTRACT_VERSION: &str = "qoin-broker-contract-v1";
use crate::market_instrument::{InstrumentDefinition, MarketClass};
use crate::broker_env::BrokerEnvironment;
use serde::{Deserialize, Serialize};
use std::{collections::{HashMap, HashSet}, fmt, sync::{Arc, RwLock}};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AssetClass {
    Forex,
    Crypto,
    Equity,
    Etf,
    Commodity,
    Index,
    FixedIncome,
    Derivative,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QuantityUnit {
    BaseUnits,
    Lots,
    Shares,
    Contracts,
    Units,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OrderSide { Buy, Sell }

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OrderType { Market, Limit, Stop, StopLimit }

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstrumentSpec {
    /// Stable Qoin instrument key, independent of broker ticker syntax.
    pub instrument_id: String,
    pub broker_id: String,
    pub venue_id: String,
    pub broker_symbol: String,
    pub asset_class: AssetClass,
    pub base_currency: Option<String>,
    pub quote_currency: String,
    pub settlement_currency: String,
    pub quantity_unit: QuantityUnit,
    /// Converts one native quantity unit into base exposure (or contract value).
    pub contract_multiplier: Decimal,
    pub tick_size: Decimal,
    pub quantity_step: Decimal,
    pub minimum_quantity: Decimal,
    pub minimum_notional: Option<Decimal>,
    pub price_currency_to_account_rate: Decimal,
    pub conversion_rate_observed_at_ms: i64,
    /// Canonical derivative terms. Required for all derivative execution specs.
    #[serde(default)]
    pub derivative_definition: Option<InstrumentDefinition>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrokerQuote {
    pub broker_id: String,
    pub account_id: String,
    pub instrument_id: String,
    pub bid: Decimal,
    pub ask: Decimal,
    pub observed_at_ms: i64,
}

/// Authenticated provider FX quote for one exact currency pair. The adapter
/// must bind this result to the requested owner's linked account credentials.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BrokerFxQuote {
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

impl BrokerQuote {
    pub fn spread_bps(&self) -> Result<Decimal, ContractError> {
        if self.bid <= Decimal::ZERO || self.ask < self.bid {
            return Err(ContractError::InvalidInstrument("broker quote bid/ask is invalid".into()));
        }
        let spread = self.ask.checked_sub(self.bid)
            .ok_or_else(|| ContractError::InvalidInstrument("quote spread arithmetic overflow".into()))?;
        let midpoint = self.ask.checked_add(self.bid)
            .and_then(|value| value.checked_div(Decimal::from(2)))
            .ok_or_else(|| ContractError::InvalidInstrument("quote midpoint arithmetic overflow".into()))?;
        spread.checked_mul(Decimal::from(10_000))
            .and_then(|value| value.checked_div(midpoint))
            .ok_or_else(|| ContractError::InvalidInstrument("quote spread basis-point arithmetic overflow".into()))
    }

    pub fn execution_price(&self, side: OrderSide) -> Result<Decimal, ContractError> {
        if self.broker_id.trim().is_empty() || self.account_id.trim().is_empty()
            || self.instrument_id.trim().is_empty() || self.bid <= Decimal::ZERO
            || self.ask < self.bid || self.observed_at_ms <= 0
        {
            return Err(ContractError::InvalidInstrument("broker quote identity, bid/ask or timestamp is invalid".into()));
        }
        Ok(match side { OrderSide::Buy => self.ask, OrderSide::Sell => self.bid })
    }
}

impl InstrumentSpec {
    pub fn validate(&self) -> Result<(), ContractError> {
        for (name, value) in [
            ("contract_multiplier", self.contract_multiplier),
            ("tick_size", self.tick_size),
            ("quantity_step", self.quantity_step),
            ("minimum_quantity", self.minimum_quantity),
            ("price_currency_to_account_rate", self.price_currency_to_account_rate),
        ] {
            if value <= Decimal::ZERO {
                return Err(ContractError::InvalidInstrument(format!("{name} must be positive")));
            }
        }
        if self.conversion_rate_observed_at_ms <= 0 {
            return Err(ContractError::InvalidInstrument("currency conversion observation time is required".into()));
        }
        if self.instrument_id.trim().is_empty()
            || self.broker_id.trim().is_empty()
            || self.venue_id.trim().is_empty()
            || self.broker_symbol.trim().is_empty()
            || self.quote_currency.trim().is_empty()
            || self.settlement_currency.trim().is_empty()
            || self.base_currency.as_ref().is_some_and(|currency| currency.trim().is_empty())
        {
            return Err(ContractError::InvalidInstrument("instrument identity and currencies are required".into()));
        }
        if self.minimum_notional.is_some_and(|value| value < Decimal::ZERO) {
            return Err(ContractError::InvalidInstrument("minimum_notional must be non-negative".into()));
        }

        // Every derivative must carry the complete canonical contract definition.
        // Provider tickers alone are never sufficient to route or size derivatives.
        let market_class = match self.asset_class {
            AssetClass::Forex => Some(MarketClass::Forex),
            AssetClass::Equity => Some(MarketClass::Equity),
            AssetClass::Etf => Some(MarketClass::Etf),
            AssetClass::Commodity => Some(MarketClass::Commodity),
            AssetClass::Index => Some(MarketClass::Index),
            AssetClass::FixedIncome => Some(MarketClass::FixedIncome),
            AssetClass::Crypto | AssetClass::Other => None,
            AssetClass::Derivative => {
                let definition = self.derivative_definition.as_ref().ok_or_else(|| {
                    ContractError::InvalidInstrument("derivative execution requires canonical contract terms".into())
                })?;
                definition.validate_execution_mapping(self)
                    .map_err(|error| ContractError::InvalidInstrument(error.to_string()))?;
                None
            }
        };
        if let Some(market_class) = market_class {
            if self.derivative_definition.is_some() {
                return Err(ContractError::InvalidInstrument("spot instruments cannot carry derivative contract terms".into()));
            }
            let definition = InstrumentDefinition {
                instrument_id: self.instrument_id.clone(),
                market_class,
                venue_id: self.venue_id.clone(),
                native_symbol: self.broker_symbol.clone(),
                underlying_instrument_id: None,
                base_currency: self.base_currency.clone(),
                quote_currency: self.quote_currency.clone(),
                settlement_currency: self.settlement_currency.clone(),
                contract_multiplier: self.contract_multiplier,
                tick_size: self.tick_size,
                quantity_step: self.quantity_step,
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
            };
            definition.validate_execution_mapping(self)
                .map_err(|error| ContractError::InvalidInstrument(error.to_string()))?;
        } else if self.asset_class != AssetClass::Derivative && self.derivative_definition.is_some() {
            return Err(ContractError::InvalidInstrument("non-derivative instrument cannot carry derivative contract terms".into()));
        }
        Ok(())
    }

    pub fn notional_in_account_currency(&self, quantity: Decimal, price: Decimal) -> Result<Decimal, ContractError> {
        self.validate()?;
        if quantity <= Decimal::ZERO || price <= Decimal::ZERO {
            return Err(ContractError::InvalidOrder("quantity and price must be positive".into()));
        }
        let notional = if let Some(definition) = self.derivative_definition.as_ref().filter(|terms| terms.inverse) {
            let face_value = definition.contract_value.ok_or_else(|| ContractError::InvalidInstrument("inverse derivative is missing contract face value".into()))?;
            quantity.checked_mul(face_value)
                .and_then(|value| value.checked_div(price))
                .and_then(|value| value.checked_mul(self.price_currency_to_account_rate))
                .ok_or_else(|| ContractError::InvalidOrder("inverse contract notional arithmetic overflow".into()))?
        } else {
            quantity.checked_mul(self.contract_multiplier)
                .and_then(|value| value.checked_mul(price))
                .and_then(|value| value.checked_mul(self.price_currency_to_account_rate))
                .ok_or_else(|| ContractError::InvalidOrder("converted notional arithmetic overflow".into()))?
        };
        if notional <= Decimal::ZERO {
            return Err(ContractError::InvalidOrder("converted notional is invalid".into()));
        }
        Ok(notional)
    }

    /// Maximum loss at a protective stop, denominated in the account currency.
    /// Inverse contracts settle PnL in the margin coin and therefore use the
    /// reciprocal-price payoff rather than linear price-distance notional.
    pub fn loss_at_stop_in_account_currency(
        &self,
        quantity: Decimal,
        entry_price: Decimal,
        stop_price: Decimal,
    ) -> Result<Decimal, ContractError> {
        self.validate()?;
        if quantity <= Decimal::ZERO || entry_price <= Decimal::ZERO || stop_price <= Decimal::ZERO {
            return Err(ContractError::InvalidOrder("quantity, entry and stop prices must be positive".into()));
        }
        let native_loss = if let Some(terms) = self.derivative_definition.as_ref().filter(|terms| terms.inverse) {
            let face_value = terms.contract_value.ok_or_else(|| ContractError::InvalidInstrument(
                "inverse derivative is missing contract face value".into()
            ))?;
            let inverse_entry = Decimal::ONE.checked_div(entry_price)
                .ok_or_else(|| ContractError::InvalidOrder("inverse entry-price division failed".into()))?;
            let inverse_stop = Decimal::ONE.checked_div(stop_price)
                .ok_or_else(|| ContractError::InvalidOrder("inverse stop-price division failed".into()))?;
            let reciprocal_distance = if inverse_entry >= inverse_stop {
                inverse_entry.checked_sub(inverse_stop)
            } else {
                inverse_stop.checked_sub(inverse_entry)
            }.ok_or_else(|| ContractError::InvalidOrder("inverse stop-distance arithmetic overflow".into()))?;
            quantity.checked_mul(face_value).and_then(|value| value.checked_mul(reciprocal_distance))
                .ok_or_else(|| ContractError::InvalidOrder("inverse stop-loss arithmetic overflow".into()))?
        } else {
            let distance = if entry_price >= stop_price {
                entry_price.checked_sub(stop_price)
            } else {
                stop_price.checked_sub(entry_price)
            }.ok_or_else(|| ContractError::InvalidOrder("stop-distance arithmetic overflow".into()))?;
            quantity.checked_mul(self.contract_multiplier).and_then(|value| value.checked_mul(distance))
                .ok_or_else(|| ContractError::InvalidOrder("stop-loss arithmetic overflow".into()))?
        };
        native_loss.checked_mul(self.price_currency_to_account_rate)
            .ok_or_else(|| ContractError::InvalidOrder("stop-loss account conversion overflow".into()))
    }

    pub fn validate_price(&self, price: Decimal) -> Result<(), ContractError> {
        self.validate()?;
        if price <= Decimal::ZERO {
            return Err(ContractError::InvalidOrder("price must be positive".into()));
        }
        let remainder = price.checked_rem(self.tick_size)
            .ok_or_else(|| ContractError::InvalidOrder("price tick calculation overflow".into()))?;
        if remainder != Decimal::ZERO {
            return Err(ContractError::InvalidOrder("price does not conform to instrument tick size".into()));
        }
        Ok(())
    }

    pub fn validate_quantity(&self, quantity: Decimal) -> Result<(), ContractError> {
        self.validate()?;
        if quantity < self.minimum_quantity {
            return Err(ContractError::InvalidOrder("quantity is below the instrument minimum or invalid".into()));
        }
        let remainder = quantity.checked_rem(self.quantity_step)
            .ok_or_else(|| ContractError::InvalidOrder("quantity step calculation overflow".into()))?;
        if remainder != Decimal::ZERO {
            return Err(ContractError::InvalidOrder("quantity does not conform to instrument step size".into()));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrokerAccountSnapshot {
    pub broker_id: String,
    pub account_id: String,
    pub account_currency: String,
    #[serde(default)]
    pub balance: Option<Decimal>,
    pub account_healthy: bool,
    pub trading_enabled: bool,
    pub equity: Decimal,
    pub available_margin: Decimal,
    pub gross_exposure: Decimal,
    pub daily_realized_pnl: Decimal,
    pub daily_unrealized_pnl: Decimal,
    pub open_positions: usize,
    /// Count of broker-reported active non-protective pending orders in the same
    /// account snapshot. A missing inventory is not represented as zero.
    pub pending_orders: usize,
    pub observed_at_ms: i64,
}

impl BrokerAccountSnapshot {
    pub fn validate(&self) -> Result<(), ContractError> {
        if self.broker_id.trim().is_empty() || self.account_id.trim().is_empty()
            || self.account_currency.trim().is_empty() || self.observed_at_ms <= 0
            || !self.account_healthy
        {
            return Err(ContractError::InvalidAccount("account identity, currency and observation time are required".into()));
        }
        if self.balance.is_some_and(|balance| balance < Decimal::ZERO)
            || self.equity <= Decimal::ZERO
            || self.available_margin < Decimal::ZERO
            || self.gross_exposure < Decimal::ZERO
        {
            return Err(ContractError::InvalidAccount("account snapshot contains invalid financial values".into()));
        }
        Ok(())
    }

    pub fn current_daily_loss(&self) -> Result<Decimal, ContractError> {
        self.validate()?;
        let pnl = self.daily_realized_pnl.checked_add(self.daily_unrealized_pnl)
            .ok_or_else(|| ContractError::InvalidAccount("daily P&L arithmetic overflow".into()))?;
        if pnl < Decimal::ZERO {
            Decimal::ZERO.checked_sub(pnl)
                .ok_or_else(|| ContractError::InvalidAccount("daily loss arithmetic overflow".into()))
        } else {
            Ok(Decimal::ZERO)
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NormalizedOrder {
    pub client_order_id: String,
    pub account_id: String,
    pub instrument_id: String,
    pub side: OrderSide,
    pub order_type: OrderType,
    pub quantity: Decimal,
    pub limit_price: Option<Decimal>,
    pub stop_price: Option<Decimal>,
    pub time_in_force: Option<String>,
    pub reduce_only: bool,
}

impl NormalizedOrder {
    /// Price used for margin estimation, aligned with the risk gate's order-type semantics.
    pub fn margin_reference_price(&self, quote: &BrokerQuote) -> Result<Decimal, ContractError> {
        let market_price = quote.execution_price(self.side)?;
        let price = match self.order_type {
            OrderType::Market => market_price,
            OrderType::Limit | OrderType::StopLimit => self.limit_price
                .ok_or_else(|| ContractError::InvalidOrder("limit execution price is required".into()))?,
            OrderType::Stop => self.stop_price
                .ok_or_else(|| ContractError::InvalidOrder("stop trigger price is required".into()))?,
        };
        if price <= Decimal::ZERO {
            return Err(ContractError::InvalidOrder("margin reference price must be positive".into()));
        }
        Ok(price)
    }

    pub fn validate(&self, instrument: &InstrumentSpec) -> Result<(), ContractError> {
        if self.client_order_id.trim().is_empty() || self.client_order_id.len() > 128
            || self.account_id.trim().is_empty() || self.instrument_id != instrument.instrument_id
        {
            return Err(ContractError::InvalidOrder("order identity does not match selected account and instrument".into()));
        }
        instrument.validate_quantity(self.quantity)?;
        match self.order_type {
            OrderType::Limit => {
                let price = self.limit_price.ok_or_else(|| ContractError::InvalidOrder("limit orders require a limit price".into()))?;
                instrument.validate_price(price)?;
            }
            OrderType::Stop => {
                let price = self.stop_price.ok_or_else(|| ContractError::InvalidOrder("stop orders require a stop price".into()))?;
                instrument.validate_price(price)?;
            }
            OrderType::StopLimit => {
                let stop = self.stop_price.ok_or_else(|| ContractError::InvalidOrder("stop-limit orders require a stop price".into()))?;
                let limit = self.limit_price.ok_or_else(|| ContractError::InvalidOrder("stop-limit orders require a limit price".into()))?;
                instrument.validate_price(stop)?;
                instrument.validate_price(limit)?;
            }
            OrderType::Market => {}
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct BrokerCapabilities {
    pub market_orders: bool,
    pub limit_orders: bool,
    pub stop_orders: bool,
    pub stop_limit_orders: bool,
    pub native_protective_orders: bool,
    pub amend_orders: bool,
    pub cancel_orders: bool,
    pub fractional_quantity: bool,
    pub streaming_execution_reports: bool,
    /// Provider can return owner/account-scoped open-position inventory.
    pub position_inventory: bool,
    /// Provider can execute full position closes.
    pub close_positions: bool,
    /// Provider can execute volume-limited partial position closes.
    pub partial_close_positions: bool,
    /// Provider can modify protection on an existing open position.
    pub position_protection: bool,
    /// Provider exposes order-linked fill/execution history.
    pub execution_history: bool,
    /// Provider exposes account/instrument commission schedule lookup.
    pub commission_schedule: bool,
    /// Provider exposes order state/history sufficient for reconciliation.
    pub order_reconciliation: bool,
    /// Provider exposes position inventory sufficient for reconciliation.
    pub position_reconciliation: bool,
    /// Provider exposes verified swap/financing terms for the instrument.
    pub financing_costs: bool,
    /// Provider can discover accounts independently of linked account IDs.
    pub account_discovery: bool,
    /// Provider can return a verified account balance/equity/margin snapshot.
    pub account_snapshots: bool,
    /// Provider can enumerate instruments for the selected account.
    pub instrument_discovery: bool,
    /// Provider can return validated specifications for a known instrument.
    pub instrument_specifications: bool,
    /// Provider supports transfers between its own accounts, not Qoin wallet funding.
    pub internal_account_transfers: bool,
    /// Provider can fund a broker account directly from the Qoin wallet.
    pub wallet_to_broker_funding: bool,
    /// Provider can withdraw broker funds directly into the Qoin wallet.
    pub broker_to_wallet_withdrawals: bool,
}

impl BrokerCapabilities {
    /// Return every missing provider capability required by the live scanner.
    /// These are runtime contract assertions, not independent certification.
    pub fn live_entry_conformance_gaps(&self, idempotency_guaranteed: bool) -> Vec<&'static str> {
        let mut gaps = Vec::new();
        for (available, name) in [
            (self.market_orders, "market_orders"),
            (self.native_protective_orders, "native_protective_orders"),
            (self.cancel_orders, "cancel_orders"),
            (self.position_inventory, "position_inventory"),
            (self.close_positions, "close_positions"),
            (self.execution_history, "execution_history"),
            (self.order_reconciliation, "order_reconciliation"),
            (self.position_reconciliation, "position_reconciliation"),
            (self.account_snapshots, "account_snapshots"),
            (self.instrument_specifications, "instrument_specifications"),
            // A verified adaptive net-edge gate cannot treat a spread-only
            // estimate as complete transaction cost. Require account/instrument
            // commission terms as part of Live provider conformance.
            (self.commission_schedule, "commission_schedule"),
        ] {
            if !available { gaps.push(name); }
        }
        if !idempotency_guaranteed { gaps.push("idempotency_guarantee"); }
        gaps
    }

    /// Exit conformance is intentionally independent from entry-only protections.
    /// A kill switch or missing entry cost/protection capability must not strand
    /// an existing position, but exits still require authoritative inventory,
    /// reconciliation and idempotent broker dispatch.
    pub fn live_exit_conformance_gaps(&self, idempotency_guaranteed: bool) -> Vec<&'static str> {
        let mut gaps = Vec::new();
        for (available, name) in [
            (self.market_orders, "market_orders"),
            (self.position_inventory, "position_inventory"),
            (self.close_positions, "close_positions"),
            (self.execution_history, "execution_history"),
            (self.order_reconciliation, "order_reconciliation"),
            (self.position_reconciliation, "position_reconciliation"),
            (self.account_snapshots, "account_snapshots"),
            (self.instrument_specifications, "instrument_specifications"),
        ] {
            if !available { gaps.push(name); }
        }
        if !idempotency_guaranteed { gaps.push("idempotency_guarantee"); }
        gaps
    }
}

/// Provider-published commission schedule for one account/instrument pair.
/// `commission_type` defines the unit and leg semantics. For example,
/// `round_trip_taker_bps` with currency `bps` is already normalized for two
/// market-order legs. It is still only the commission component: spread,
/// slippage, financing and any currency conversion must be included separately
/// before the total can be marked as verified transaction cost.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrokerCommissionSchedule {
    pub commission_type: String,
    pub amount: Decimal,
    pub currency: String,
    pub observed_at_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrokerPositionSnapshot {
    pub broker_id: String,
    pub account_id: String,
    pub position_id: String,
    pub instrument_id: String,
    pub side: OrderSide,
    pub quantity: Decimal,
    pub entry_price: Decimal,
    pub mark_price: Decimal,
    pub unrealized_pnl: Decimal,
    #[serde(default)]
    pub stop_loss: Option<Decimal>,
    #[serde(default)]
    pub take_profit: Option<Decimal>,
    pub observed_at_ms: i64,
}

impl BrokerPositionSnapshot {
    pub fn validate(&self, broker_id: &str, account_id: &str) -> Result<(), ContractError> {
        if !self.broker_id.eq_ignore_ascii_case(broker_id) || self.account_id != account_id
            || self.position_id.trim().is_empty() || self.instrument_id.trim().is_empty()
            || self.quantity <= Decimal::ZERO || self.entry_price <= Decimal::ZERO
            || self.mark_price <= Decimal::ZERO
            || self.stop_loss.is_some_and(|price| price <= Decimal::ZERO)
            || self.take_profit.is_some_and(|price| price <= Decimal::ZERO)
            || self.observed_at_ms <= 0
        {
            return Err(ContractError::InvalidAccount("broker position identity, quantity, prices or observation time is invalid".into()));
        }
        Ok(())
    }
}

/// Provider-neutral account discovery result. Secrets and native provider payloads
/// must never be included in this structure.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiscoveredBrokerAccount {
    pub broker_id: String,
    pub account_id: String,
    pub display_name: Option<String>,
    pub account_currency: Option<String>,
    pub environment: String,
}

impl DiscoveredBrokerAccount {
    pub fn validate(&self, expected_broker_id: &str) -> Result<(), ContractError> {
        if self.broker_id.trim().is_empty()
            || !self.broker_id.eq_ignore_ascii_case(expected_broker_id)
            || self.account_id.trim().is_empty()
            || self.account_id.len() > 256
            || self.environment.trim().is_empty() || self.environment.len() > 32
            || self.display_name.as_ref().is_some_and(|v| v.len() > 256)
            || self.account_currency.as_ref().is_some_and(|v| v.trim().is_empty() || v.len() > 16)
        {
            return Err(ContractError::InvalidAccount("discovered account identity is invalid or belongs to another provider".into()));
        }
        Ok(())
    }
}

/// A normalized request to move funds into a broker account. Creating this
/// request does not debit a Funspot wallet; settlement must be independently
/// verified before any ledger posting.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrokerFundingRequest {
    pub account_id: String,
    pub method_id: String,
    pub amount: Decimal,
    pub currency: String,
    pub idempotency_key: String,
}

impl BrokerFundingRequest {
    pub fn validate(&self) -> Result<(), ContractError> {
        if self.account_id.trim().is_empty() || self.method_id.trim().is_empty()
            || self.amount <= Decimal::ZERO || self.currency.trim().is_empty()
            || self.idempotency_key.trim().is_empty() || self.idempotency_key.len() > 128
        {
            return Err(ContractError::InvalidOrder("funding request requires account, method, positive amount, currency and bounded idempotency key".into()));
        }
        Ok(())
    }
}

/// A normalized request to withdraw funds from a broker account. A receipt is
/// not proof of settlement; callers must reconcile the provider transaction.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrokerWithdrawalRequest {
    pub account_id: String,
    pub method_id: String,
    pub amount: Decimal,
    pub currency: String,
    pub idempotency_key: String,
}

impl BrokerWithdrawalRequest {
    pub fn validate(&self) -> Result<(), ContractError> {
        if self.account_id.trim().is_empty() || self.method_id.trim().is_empty()
            || self.amount <= Decimal::ZERO || self.currency.trim().is_empty()
            || self.idempotency_key.trim().is_empty() || self.idempotency_key.len() > 128
        {
            return Err(ContractError::InvalidOrder("withdrawal request requires account, method, positive amount, currency and bounded idempotency key".into()));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrokerFinancialMethod {
    pub method_id: String,
    pub display_name: String,
    pub currency: String,
    pub minimum_amount: Option<Decimal>,
    pub maximum_amount: Option<Decimal>,
    pub requires_manual_completion: bool,
}

impl BrokerFinancialMethod {
    pub fn validate(&self) -> Result<(), ContractError> {
        if self.method_id.trim().is_empty() || self.method_id.len() > 128
            || !self.method_id.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.'))
            || self.display_name.trim().is_empty() || self.display_name.len() > 160
            || self.currency.len() != 3 || !self.currency.bytes().all(|byte| byte.is_ascii_uppercase())
            || self.minimum_amount.is_some_and(|amount| amount <= Decimal::ZERO)
            || self.maximum_amount.is_some_and(|amount| amount <= Decimal::ZERO)
            || matches!((self.minimum_amount, self.maximum_amount), (Some(minimum), Some(maximum)) if minimum > maximum)
        {
            return Err(ContractError::InvalidAccount("provider financial method metadata is invalid".into()));
        }
        Ok(())
    }
}

pub fn validate_financial_methods(methods: &[BrokerFinancialMethod]) -> Result<(), ContractError> {
    let mut seen = HashSet::with_capacity(methods.len());
    for method in methods {
        method.validate()?;
        if !seen.insert(method.method_id.to_ascii_lowercase()) {
            return Err(ContractError::InvalidAccount("provider returned duplicate financial method identifiers".into()));
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrokerFinancialReceipt {
    pub broker_id: String,
    pub account_id: String,
    pub provider_transaction_id: String,
    pub status: String,
    pub amount: Decimal,
    pub currency: String,
    pub observed_at_ms: i64,
}

impl BrokerFinancialReceipt {
    pub fn validate(&self, broker_id: &str, account_id: &str) -> Result<(), ContractError> {
        if !self.broker_id.eq_ignore_ascii_case(broker_id) || self.account_id != account_id
            || self.provider_transaction_id.trim().is_empty()
            || self.status.trim().is_empty() || self.amount <= Decimal::ZERO
            || self.currency.trim().is_empty() || self.observed_at_ms <= 0
        {
            return Err(ContractError::InvalidAccount("provider financial receipt is incomplete or mismatched".into()));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrokerOrderState {
    Accepted,
    Pending,
    PartiallyFilled,
    Cancelled,
    Expired,
    Rejected,
    Filled,
    Unknown,
}

fn normalized_order_state(value: &str) -> BrokerOrderState {
    match value.trim().to_ascii_lowercase().replace(' ', "_").replace('-', "_").as_str() {
        "accepted" | "new" | "open" => BrokerOrderState::Accepted,
        "pending" | "working" | "submitted" | "processing" | "cancel_requested" | "cancellation_pending" => BrokerOrderState::Pending,
        "partially_filled" | "partial_fill" | "partiallyfilled" | "partial" => BrokerOrderState::PartiallyFilled,
        "cancelled" | "canceled" => BrokerOrderState::Cancelled,
        "expired" | "order_expired" => BrokerOrderState::Expired,
        "rejected" | "failed" | "declined" => BrokerOrderState::Rejected,
        "filled" | "fully_filled" | "complete" | "completed" | "confirmed" => BrokerOrderState::Filled,
        _ => BrokerOrderState::Unknown,
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BrokerOrderReceipt {
    pub broker_id: String,
    pub account_id: String,
    pub client_order_id: String,
    pub broker_order_id: String,
    pub status: String,
    pub accepted_at_ms: i64,
    pub raw_status: Option<String>,
}

impl BrokerOrderReceipt {
    /// Normalize only the adapter's canonical status field. raw_status is
    /// diagnostic evidence only and can never promote an unknown status to a
    /// terminal state. Missing or unfamiliar canonical states remain Unknown.
    pub fn normalized_state(&self) -> BrokerOrderState {
        normalized_order_state(&self.status)
    }

    /// True only when the provider's normalized receipt explicitly says that
    /// no more executions can be attached to this order.
    pub fn is_terminal(&self) -> bool {
        matches!(self.normalized_state(),
            BrokerOrderState::Cancelled | BrokerOrderState::Expired |
            BrokerOrderState::Rejected | BrokerOrderState::Filled)
    }
}

/// One item from a provider's complete current pending-order inventory.
/// Protective orders are explicitly distinguished from ordinary working orders.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrokerPendingOrderSnapshot {
    pub broker_id: String,
    pub account_id: String,
    pub broker_order_id: String,
    pub client_order_id: String,
    pub instrument_id: String,
    pub status: String,
    pub requested_quantity: Decimal,
    pub filled_quantity: Decimal,
    pub is_protective: bool,
    pub observed_at_ms: i64,
}

impl BrokerPendingOrderSnapshot {
    pub fn validate(&self, broker_id: &str, account_id: &str) -> Result<(), ContractError> {
        if !self.broker_id.eq_ignore_ascii_case(broker_id)
            || self.account_id != account_id
            || self.broker_order_id.trim().is_empty()
            || self.client_order_id.trim().is_empty()
            || self.instrument_id.trim().is_empty()
            || self.requested_quantity <= Decimal::ZERO
            || self.filled_quantity < Decimal::ZERO
            || self.filled_quantity > self.requested_quantity
            || self.observed_at_ms <= 0
            || !matches!(normalized_order_state(&self.status),
                BrokerOrderState::Accepted | BrokerOrderState::Pending |
                BrokerOrderState::PartiallyFilled)
        {
            return Err(ContractError::InvalidAccount(
                "pending-order inventory contains an invalid, terminal or mismatched order".into()
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrokerExecutionReport {
    pub broker_id: String,
    pub account_id: String,
    pub broker_order_id: String,
    pub execution_id: String,
    pub cumulative_quantity: Decimal,
    pub last_fill_quantity: Decimal,
    pub last_fill_price: Decimal,
    pub fee_amount: Option<Decimal>,
    pub fee_currency: Option<String>,
    #[serde(default)]
    pub realized_pnl: Option<Decimal>,
    /// Exact provider-native position identity attached to this execution, when
    /// the broker's execution record explicitly supplies it. Never inferred.
    #[serde(default)]
    pub provider_position_id: Option<String>,
    pub event_time_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContractError {
    InvalidInstrument(String),
    InvalidAccount(String),
    InvalidOrder(String),
    Broker(String),
    Rejected(String),
    ExistingOrder(String),
    Unsupported(String),
}

impl fmt::Display for ContractError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidInstrument(message) => write!(formatter, "invalid instrument: {message}"),
            Self::InvalidAccount(message) => write!(formatter, "invalid broker account: {message}"),
            Self::InvalidOrder(message) => write!(formatter, "invalid normalized order: {message}"),
            Self::Broker(message) => write!(formatter, "broker adapter error: {message}"),
            Self::Rejected(message) => write!(formatter, "broker definitively rejected the order: {message}"),
            Self::ExistingOrder(message) => write!(formatter, "existing broker order requires reconciliation: {message}"),
            Self::Unsupported(message) => write!(formatter, "unsupported broker capability: {message}"),
        }
    }
}

impl std::error::Error for ContractError {}

fn parse_local_margin_preflight_enabled(value: Option<&str>) -> bool {
    matches!(
        value.map(str::trim).map(str::to_ascii_lowercase).as_deref(),
        Some("1") | Some("true") | Some("yes") | Some("on")
    )
}

fn local_margin_preflight_enabled() -> bool {
    parse_local_margin_preflight_enabled(
        std::env::var("QOIN_RISK_ENFORCE_LOCAL_MARGIN_PREFLIGHT").ok().as_deref()
    )
}

#[derive(Debug, Clone)]
pub struct PortfolioRiskPolicy {
    pub max_risk_fraction: Decimal,
    pub max_order_notional_fraction: Decimal,
    pub max_gross_leverage: Decimal,
    pub max_daily_loss_fraction: Decimal,
    pub max_open_positions: usize,
    pub max_market_data_age_ms: i64,
    /// Maximum quoted bid/ask width accepted by the shared execution preflight.
    pub max_spread_bps: Decimal,
}
impl Default for PortfolioRiskPolicy {
    fn default() -> Self {
        Self {
            max_risk_fraction: Decimal::new(25, 4),
            max_order_notional_fraction: Decimal::new(25, 2),
            max_gross_leverage: Decimal::from(2),
            max_daily_loss_fraction: Decimal::new(2, 2),
            max_open_positions: 5,
            max_market_data_age_ms: 5_000,
            max_spread_bps: Decimal::from(25),
        }
    }
}
impl PortfolioRiskPolicy {
    /// Permissive owner-account defaults. Freshness, broker-reported margin,
    /// owner mapping, idempotency and the operator kill switch remain enforced.
    /// Operators can tighten every numeric appetite through the QOIN_RISK_* settings.
    fn live_defaults() -> Self {
        Self {
            max_risk_fraction: Decimal::ONE,
            max_order_notional_fraction: Decimal::ONE,
            max_gross_leverage: Decimal::from(1_000),
            max_daily_loss_fraction: Decimal::ONE,
            max_open_positions: 1_000,
            max_market_data_age_ms: 5_000,
            max_spread_bps: Decimal::from(1_000),
        }
    }

    /// Load the live pre-trade limits from environment configuration. Missing
    /// values use permissive owner-account defaults; malformed values fail closed.
    pub fn from_env() -> Result<Self, ContractError> {
        fn decimal_value(name: &str, fallback: Decimal) -> Result<Decimal, ContractError> {
            match std::env::var(name) {
                Ok(value) => value.trim().parse::<Decimal>()
                    .map_err(|_| ContractError::InvalidOrder(format!("{name} is not a valid decimal"))),
                Err(std::env::VarError::NotPresent) => Ok(fallback),
                Err(_) => Err(ContractError::InvalidOrder(format!("{name} is not valid UTF-8"))),
            }
        }
        fn integer_value(name: &str, fallback: i64) -> Result<i64, ContractError> {
            match std::env::var(name) {
                Ok(value) => value.trim().parse::<i64>()
                    .map_err(|_| ContractError::InvalidOrder(format!("{name} is not a valid integer"))),
                Err(std::env::VarError::NotPresent) => Ok(fallback),
                Err(_) => Err(ContractError::InvalidOrder(format!("{name} is not valid UTF-8"))),
            }
        }
        let defaults = Self::live_defaults();
        let max_open_positions = integer_value(
            "QOIN_RISK_MAX_OPEN_POSITIONS",
            i64::try_from(defaults.max_open_positions).unwrap_or(5),
        )?;
        let max_market_data_age_ms = integer_value(
            "QOIN_RISK_MAX_MARKET_DATA_AGE_MS",
            defaults.max_market_data_age_ms,
        )?;
        if max_open_positions <= 0 || max_market_data_age_ms < 0 {
            return Err(ContractError::InvalidOrder("configured position count or market-data age is invalid".into()));
        }
        let policy = Self {
            max_risk_fraction: decimal_value("QOIN_RISK_MAX_RISK_FRACTION", defaults.max_risk_fraction)?,
            max_order_notional_fraction: decimal_value("QOIN_RISK_MAX_ORDER_NOTIONAL_FRACTION", defaults.max_order_notional_fraction)?,
            max_gross_leverage: decimal_value("QOIN_RISK_MAX_GROSS_LEVERAGE", defaults.max_gross_leverage)?,
            max_daily_loss_fraction: decimal_value("QOIN_RISK_MAX_DAILY_LOSS_FRACTION", defaults.max_daily_loss_fraction)?,
            max_open_positions: usize::try_from(max_open_positions)
                .map_err(|_| ContractError::InvalidOrder("configured position count is out of range".into()))?,
            max_market_data_age_ms,
            max_spread_bps: decimal_value("QOIN_RISK_MAX_SPREAD_BPS", defaults.max_spread_bps)?,
        };
        let fractions = [
            policy.max_risk_fraction,
            policy.max_order_notional_fraction,
            policy.max_daily_loss_fraction,
        ];
        if fractions.iter().any(|value| *value <= Decimal::ZERO || *value > Decimal::ONE)
            || policy.max_gross_leverage <= Decimal::ZERO
            || policy.max_spread_bps <= Decimal::ZERO
            || policy.max_spread_bps > Decimal::from(1_000)
        {
            return Err(ContractError::InvalidOrder("configured portfolio risk limits are outside their permitted ranges".into()));
        }
        Ok(policy)
    }
}
#[derive(Debug, Clone)]
pub struct RiskCheckInput {
    pub reference_price: Decimal,
    pub protective_stop_price: Option<Decimal>,
    pub now_ms: i64,
    pub reference_price_observed_at_ms: i64,
    pub protective_order_supported: bool,
    /// Broker-calculated margin requirement, normalized to account currency.
    pub required_margin_account_currency: Decimal,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RiskApproval {
    pub notional_account_currency: Decimal,
    pub maximum_loss_account_currency: Decimal,
    pub remaining_daily_loss_budget: Decimal,
    pub projected_gross_exposure: Decimal,
}
fn current_time_ms() -> Result<i64, ContractError> {
    let duration = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
        .map_err(|_| ContractError::InvalidOrder("system clock is before Unix epoch".into()))?;
    i64::try_from(duration.as_millis())
        .map_err(|_| ContractError::InvalidOrder("system clock timestamp overflow".into()))
}

/// Shared pre-trade gate. All amounts are normalized to account currency;
/// no USD/USDT assumption is made.
pub fn validate_portfolio_order(
    policy: &PortfolioRiskPolicy,
    account: &BrokerAccountSnapshot,
    instrument: &InstrumentSpec,
    order: &NormalizedOrder,
    input: &RiskCheckInput,
) -> Result<RiskApproval, ContractError> {
    account.validate()?;
    if !account.trading_enabled {
        return Err(ContractError::InvalidAccount("broker account is healthy and readable but trading is disabled".into()));
    }
    order.validate(instrument)?;
    if let Some(definition) = instrument.derivative_definition.as_ref() {
        definition.validate_tradable_at(input.now_ms).map_err(|error| {
            ContractError::InvalidOrder(format!("derivative contract is not tradable at the engine timestamp: {error}"))
        })?;
    }
    if account.broker_id != instrument.broker_id || order.account_id != account.account_id {
        return Err(ContractError::InvalidOrder("broker/account does not match selected instrument".into()));
    }
    let fractions = [
        policy.max_risk_fraction,
        policy.max_order_notional_fraction,
        policy.max_daily_loss_fraction,
    ];
    if fractions.iter().any(|value| *value <= Decimal::ZERO || *value > Decimal::ONE)
        || policy.max_gross_leverage <= Decimal::ZERO
        || policy.max_open_positions == 0
        || policy.max_market_data_age_ms < 0
        || policy.max_spread_bps <= Decimal::ZERO
        || policy.max_spread_bps > Decimal::from(1_000)
    {
        return Err(ContractError::InvalidOrder("portfolio risk policy is invalid".into()));
    }

    let account_age_ms = input.now_ms.saturating_sub(account.observed_at_ms);
    let quote_age_ms = input.now_ms.saturating_sub(input.reference_price_observed_at_ms);
    let conversion_age_ms = input.now_ms.saturating_sub(instrument.conversion_rate_observed_at_ms);
    if input.now_ms <= 0
        || input.reference_price_observed_at_ms <= 0
        || account.observed_at_ms > input.now_ms
        || input.reference_price_observed_at_ms > input.now_ms
        || instrument.conversion_rate_observed_at_ms > input.now_ms
        || account_age_ms < 0
        || account_age_ms > policy.max_market_data_age_ms
        || input.reference_price <= Decimal::ZERO
        || quote_age_ms < 0
        || quote_age_ms > policy.max_market_data_age_ms
        || conversion_age_ms < 0
        || conversion_age_ms > policy.max_market_data_age_ms
        || input.required_margin_account_currency < Decimal::ZERO
    {
        return Err(ContractError::InvalidOrder("market price, conversion, margin or observation time is invalid or stale".into()));
    }
    if input.protective_stop_price.is_some() && !input.protective_order_supported && !order.reduce_only {
        return Err(ContractError::Unsupported("selected broker/instrument cannot guarantee the requested native protective order".into()));
    }
    if instrument.quote_currency.eq_ignore_ascii_case(&account.account_currency)
        && instrument.price_currency_to_account_rate != Decimal::ONE
    {
        return Err(ContractError::InvalidInstrument("same-currency conversion rate must equal one".into()));
    }

    let execution_price = match order.order_type {
        OrderType::Market => input.reference_price,
        OrderType::Limit | OrderType::StopLimit => order.limit_price
            .ok_or_else(|| ContractError::InvalidOrder("limit execution price is required".into()))?,
        OrderType::Stop => order.stop_price
            .ok_or_else(|| ContractError::InvalidOrder("stop trigger price is required".into()))?,
    };
    if execution_price <= Decimal::ZERO {
        return Err(ContractError::InvalidOrder("execution price must be positive".into()));
    }
    let notional = instrument.notional_in_account_currency(order.quantity, execution_price)?;
    // A broker-enforced reduce-only instruction cannot add exposure. The
    // adapter must preserve that flag; position-level close sizing remains
    // the broker's authoritative responsibility.
    let projected_gross_exposure = if order.reduce_only {
        account.gross_exposure
    } else {
        account.gross_exposure.checked_add(notional)
            .ok_or_else(|| ContractError::InvalidOrder("projected exposure arithmetic overflow".into()))?
    };
    let notional_cap = account.equity.checked_mul(policy.max_order_notional_fraction)
        .ok_or_else(|| ContractError::InvalidOrder("notional budget arithmetic overflow".into()))?;
    let leverage_cap = account.equity.checked_mul(policy.max_gross_leverage)
        .ok_or_else(|| ContractError::InvalidOrder("leverage budget arithmetic overflow".into()))?;
    if !order.reduce_only && notional > notional_cap {
        return Err(ContractError::InvalidOrder("order exceeds account-currency notional budget".into()));
    }
    if local_margin_preflight_enabled()
        && input.required_margin_account_currency > account.available_margin
    {
        return Err(ContractError::InvalidOrder("insufficient available margin in broker account".into()));
    }
    if !order.reduce_only && projected_gross_exposure > leverage_cap {
        return Err(ContractError::InvalidOrder("projected gross exposure exceeds leverage limit".into()));
    }
    if account.open_positions >= policy.max_open_positions && !order.reduce_only {
        return Err(ContractError::InvalidOrder("open-position limit reached".into()));
    }
    if account.pending_orders > 0 && !order.reduce_only {
        return Err(ContractError::InvalidOrder(
            "broker reports active pending orders; portfolio exposure must be reconciled before another entry".into()
        ));
    }

    if let Some(minimum) = instrument.minimum_notional {
        let quote_notional = if let Some(terms) = instrument.derivative_definition.as_ref().filter(|terms| terms.inverse) {
            let face_value = terms.contract_value.ok_or_else(|| ContractError::InvalidInstrument(
                "inverse derivative is missing contract face value".into()
            ))?;
            order.quantity.checked_mul(face_value)
        } else {
            order.quantity.checked_mul(instrument.contract_multiplier)
                .and_then(|value| value.checked_mul(execution_price))
        }.ok_or_else(|| ContractError::InvalidOrder("minimum-notional calculation overflow".into()))?;
        if quote_notional < minimum {
            return Err(ContractError::InvalidOrder("order is below instrument minimum notional".into()));
        }
    }

    let daily_loss = account.current_daily_loss()?;
    let daily_cap = account.equity.checked_mul(policy.max_daily_loss_fraction)
        .ok_or_else(|| ContractError::InvalidOrder("daily-loss budget arithmetic overflow".into()))?;
    if !order.reduce_only && daily_loss >= daily_cap {
        return Err(ContractError::InvalidOrder("daily loss limit reached".into()));
    }
    let remaining_daily_loss_budget = if daily_loss >= daily_cap {
        Decimal::ZERO
    } else {
        daily_cap.checked_sub(daily_loss)
            .ok_or_else(|| ContractError::InvalidOrder("remaining daily-loss budget arithmetic overflow".into()))?
    };

    let maximum_loss = if order.reduce_only {
        Decimal::ZERO
    } else if let Some(stop) = input.protective_stop_price {
        let valid = match order.side {
            OrderSide::Buy => stop > Decimal::ZERO && stop < execution_price,
            OrderSide::Sell => stop > execution_price,
        };
        if !valid {
            return Err(ContractError::InvalidOrder("protective stop is invalid for order direction".into()));
        }
        let loss = instrument.loss_at_stop_in_account_currency(order.quantity, execution_price, stop)?;
        let risk_cap = account.equity.checked_mul(policy.max_risk_fraction)
            .ok_or_else(|| ContractError::InvalidOrder("maximum-risk budget arithmetic overflow".into()))?;
        if loss > risk_cap {
            return Err(ContractError::InvalidOrder("maximum loss at stop exceeds risk budget".into()));
        }
        if loss > remaining_daily_loss_budget {
            return Err(ContractError::InvalidOrder("maximum loss at stop exceeds remaining daily-loss budget".into()));
        }
        loss
    } else {
        Decimal::ZERO
    };

    Ok(RiskApproval {
        notional_account_currency: notional,
        maximum_loss_account_currency: maximum_loss,
        remaining_daily_loss_budget,
        projected_gross_exposure,
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExecutionPreflight {
    /// Requested native protective stop. The adapter must submit it atomically
    /// with the entry order or reject the request; it is never a post-fill best effort.
    pub protective_stop_price: Option<Decimal>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RiskCheckedReceipt {
    pub risk: RiskApproval,
    pub broker_receipt: BrokerOrderReceipt,
}

fn validate_capabilities(order: &NormalizedOrder, capabilities: &BrokerCapabilities, protective_stop_supplied: bool) -> Result<(), ContractError> {
    let supported = match order.order_type {
        OrderType::Market => capabilities.market_orders,
        OrderType::Limit => capabilities.limit_orders,
        OrderType::Stop => capabilities.stop_orders,
        OrderType::StopLimit => capabilities.stop_limit_orders,
    };
    if !supported {
        return Err(ContractError::Unsupported("selected broker does not support this order type".into()));
    }
    if protective_stop_supplied && !order.reduce_only && !capabilities.native_protective_orders {
        return Err(ContractError::Unsupported("selected broker cannot guarantee native protective orders".into()));
    }
    if order.order_type != OrderType::Market && !capabilities.cancel_orders {
        return Err(ContractError::Unsupported("selected broker does not support cancellation for pending orders".into()));
    }
    Ok(())
}

#[allow(dead_code)] // Retained for the ordered broker-fanout integration step.
#[derive(Debug, Clone)]
pub struct SelectedBrokerOrder {
    pub broker_id: String,
    pub order: NormalizedOrder,
    pub preflight: ExecutionPreflight,
}

#[derive(Debug, Clone)]
pub struct PreparedBrokerOrder {
    pub broker_id: String,
    pub order: NormalizedOrder,
    pub protective_stop_price: Option<Decimal>,
    pub risk: RiskApproval,
}

/// Fetch and validate every selected account concurrently without submitting
/// any order. A fan-out coordinator must complete this entire preflight for
/// all selected accounts, then persist parent and child intents, before it
/// begins any child submission.
#[allow(dead_code)] // Retained for the ordered broker-fanout integration step.
pub async fn preflight_selected_orders(
    registry: &BrokerRegistry,
    owner_uid: &str,
    policy: &PortfolioRiskPolicy,
    selected: Vec<SelectedBrokerOrder>,
) -> Result<Vec<PreparedBrokerOrder>, ContractError> {
    if owner_uid.trim().is_empty() {
        return Err(ContractError::InvalidAccount("verified owner identity is required".into()));
    }
    if selected.is_empty() || selected.len() > 20 {
        return Err(ContractError::InvalidOrder("select between 1 and 20 broker accounts".into()));
    }

    let mut account_keys = HashSet::with_capacity(selected.len());
    let mut client_order_ids = HashSet::with_capacity(selected.len());
    let mut resolved = Vec::with_capacity(selected.len());
    for item in selected {
        let broker_id = item.broker_id.trim().to_ascii_lowercase();
        let account_id = item.order.account_id.trim().to_string();
        if broker_id.is_empty() || account_id.is_empty()
            || item.order.client_order_id.trim().is_empty()
            || !account_keys.insert((broker_id.clone(), account_id.clone()))
            || !client_order_ids.insert(item.order.client_order_id.clone())
        {
            return Err(ContractError::InvalidOrder("selected broker/account and client-order identities must be non-empty and unique".into()));
        }
        let adapter = registry.resolve(&broker_id)?;
        if !adapter.broker_id().eq_ignore_ascii_case(&broker_id) {
            return Err(ContractError::Broker("registry returned an adapter for a different broker".into()));
        }
        resolved.push((broker_id, adapter, item.order, item.preflight));
    }

    let checks = resolved.into_iter().map(|(broker_id, adapter, order, input)| {
        async move {
            if !adapter.broker_id().eq_ignore_ascii_case(&broker_id) {
                return Err(ContractError::Broker(
                    "registry returned an adapter for a different broker".into()
                ));
            }
            preflight_risk_checked(adapter.as_ref(), owner_uid, policy, order, input).await
        }
    });
    // join_all waits for every account check. No submit method is called here;
    // a single failed preflight invalidates the complete selected-account set.
    join_all(checks).await.into_iter().collect()
}

/// Complete account, instrument, quote, capability, margin and portfolio checks
/// without sending an order. Persist this approval before the broker boundary.
pub async fn preflight_risk_checked(
    adapter: &dyn BrokerAdapter,
    owner_uid: &str,
    policy: &PortfolioRiskPolicy,
    order: NormalizedOrder,
    preflight: ExecutionPreflight,
) -> Result<PreparedBrokerOrder, ContractError> {
    if owner_uid.trim().is_empty() {
        return Err(ContractError::InvalidAccount("verified owner identity is required".into()));
    }
    if adapter.broker_id().trim().is_empty() {
        return Err(ContractError::Broker("adapter has no broker identity".into()));
    }
    if !adapter.supports_idempotency_key()
        && lookup_order_by_client_order_id(adapter, owner_uid, &order.account_id, &order.client_order_id).await?.is_some()
    {
        return Err(ContractError::ExistingOrder(
            "client_order_id already exists at the broker; reconcile the existing order instead of submitting again".into()
        ));
    }
    let account = adapter.account_snapshot(owner_uid, &order.account_id).await?;
    let instrument = adapter.instrument_spec(owner_uid, &order.account_id, &order.instrument_id).await?;
    let quote = adapter.latest_quote(owner_uid, &order.account_id, &order.instrument_id).await?;
    let now_ms = current_time_ms()?;
    if account.broker_id != adapter.broker_id() || account.account_id != order.account_id
        || instrument.broker_id != adapter.broker_id() || instrument.instrument_id != order.instrument_id
        || quote.broker_id != adapter.broker_id() || quote.account_id != order.account_id
        || quote.instrument_id != order.instrument_id {
        return Err(ContractError::InvalidAccount("adapter returned account, instrument or quote for another broker/account".into()));
    }
    let spread_bps = quote.spread_bps()?;
    if spread_bps > policy.max_spread_bps {
        return Err(ContractError::InvalidOrder(format!(
            "quoted spread {spread_bps} bps exceeds the configured {} bps limit",
            policy.max_spread_bps
        )));
    }
    let capabilities = adapter.capabilities(owner_uid, &order.account_id, &order.instrument_id).await?;
    validate_capabilities(&order, &capabilities, preflight.protective_stop_price.is_some())?;
    let reference_price = order.margin_reference_price(&quote)?;
    let required_margin = adapter.required_margin_account_currency(owner_uid, &order, reference_price).await?;
    let risk = validate_portfolio_order(policy, &account, &instrument, &order, &RiskCheckInput {
        reference_price,
        protective_stop_price: preflight.protective_stop_price,
        now_ms,
        reference_price_observed_at_ms: quote.observed_at_ms,
        protective_order_supported: capabilities.native_protective_orders,
        required_margin_account_currency: required_margin,
    })?;
    Ok(PreparedBrokerOrder {
        broker_id: adapter.broker_id().to_owned(),
        order,
        protective_stop_price: preflight.protective_stop_price,
        risk,
    })
}

/// Dispatch only after the caller has durably recorded the risk approval.
/// Errors from this boundary are conservatively reconciled, never blindly retried.
pub async fn submit_prepared_order(
    adapter: &dyn BrokerAdapter,
    owner_uid: &str,
    prepared: PreparedBrokerOrder,
) -> Result<RiskCheckedReceipt, ContractError> {
    if owner_uid.trim().is_empty() {
        return Err(ContractError::InvalidAccount("verified owner identity is required".into()));
    }
    if !adapter.broker_id().eq_ignore_ascii_case(&prepared.broker_id) {
        return Err(ContractError::Broker("prepared order broker does not match the selected adapter".into()));
    }
    let broker_receipt = adapter.submit_order(
        owner_uid,
        prepared.order.clone(),
        prepared.protective_stop_price,
    ).await?;
    let rejection_without_ticket = matches!(
        broker_receipt.status.trim().to_ascii_lowercase().as_str(),
        "rejected" | "failed"
    );
    if broker_receipt.broker_id != adapter.broker_id()
        || broker_receipt.account_id != prepared.order.account_id
        || broker_receipt.client_order_id != prepared.order.client_order_id
        || (!rejection_without_ticket && broker_receipt.broker_order_id.trim().is_empty())
        || broker_receipt.accepted_at_ms <= 0
        || broker_receipt.status.trim().is_empty()
    {
        return Err(ContractError::Broker("broker returned an invalid or mismatched acknowledgement; reconciliation is required".into()));
    }
    Ok(RiskCheckedReceipt { risk: prepared.risk, broker_receipt })
}

/// Convenience wrapper for callers that do not persist an intermediate approval.
#[allow(dead_code)] // Retained for the ordered broker-fanout integration step.
pub async fn submit_risk_checked(
    adapter: &dyn BrokerAdapter,
    owner_uid: &str,
    policy: &PortfolioRiskPolicy,
    order: NormalizedOrder,
    preflight: ExecutionPreflight,
) -> Result<RiskCheckedReceipt, ContractError> {
    let prepared = preflight_risk_checked(adapter, owner_uid, policy, order, preflight).await?;
    submit_prepared_order(adapter, owner_uid, prepared).await
}

/// Runtime broker registry. Frontend broker selection resolves by stable
/// broker_id; the selected adapter owns all provider-specific behavior.
#[derive(Clone, Default)]
pub struct BrokerRegistry {
    adapters: Arc<RwLock<HashMap<String, Arc<dyn BrokerAdapter>>>>,
}

impl BrokerRegistry {
    pub fn register(&self, adapter: Arc<dyn BrokerAdapter>) -> Result<(), ContractError> {
        let broker_id = adapter.broker_id().trim().to_ascii_lowercase();
        if broker_id.is_empty() {
            return Err(ContractError::Broker("cannot register adapter without broker identity".into()));
        }
        let mut adapters = self.adapters.write()
            .map_err(|_| ContractError::Broker("broker registry lock is poisoned".into()))?;
        if adapters.contains_key(&broker_id) {
            return Err(ContractError::Broker(format!("broker adapter {broker_id} is already registered")));
        }
        adapters.insert(broker_id, adapter);
        Ok(())
    }

    pub fn resolve(&self, broker_id: &str) -> Result<Arc<dyn BrokerAdapter>, ContractError> {
        let key = broker_id.trim().to_ascii_lowercase();
        if key.is_empty() {
            return Err(ContractError::InvalidOrder("selected broker_id is required".into()));
        }
        self.adapters.read()
            .map_err(|_| ContractError::Broker("broker registry lock is poisoned".into()))?
            .get(&key).cloned()
            .ok_or_else(|| ContractError::Unsupported(format!("selected broker {key} is not configured on this deployment")))
    }

    pub fn configured_brokers(&self) -> Result<Vec<String>, ContractError> {
        let mut ids = self.adapters.read()
            .map_err(|_| ContractError::Broker("broker registry lock is poisoned".into()))?
            .keys().cloned().collect::<Vec<_>>();
        ids.sort();
        Ok(ids)
    }
}

/// Every broker implements the same account/order surface. Credentials and
/// broker-specific payload translation remain inside the concrete adapter.
#[allow(clippy::too_many_arguments)]
#[async_trait]
pub trait BrokerAdapter: Send + Sync {
    fn broker_id(&self) -> &'static str;
    /// Shared encrypted OAuth vault access for providers whose official adapter
    /// uses OAuth. Non-OAuth providers keep their documented API-key authentication.
    /// Implementations call this at request time; the token is never persisted
    /// in adapter state or returned to the frontend.
    async fn oauth_access_token(
        &self,
        owner_uid: &str,
        database: &mongodb::Database,
        http_client: &reqwest::Client,
    ) -> Result<String, ContractError> {
        crate::broker_oauth::access_token_for(database, http_client, owner_uid, self.broker_id())
            .await
            .map_err(|status| {
                if status == axum::http::StatusCode::UNAUTHORIZED {
                    ContractError::InvalidAccount("broker OAuth grant is missing or requires reauthorization".into())
                } else {
                    ContractError::Broker("broker OAuth token vault or provider refresh is unavailable".into())
                }
            })
    }
    /// Verify that this owner is authorized to operate this account. Provider
    /// adapters override this when credentials are user-scoped; the default
    /// implementation uses the deployment's provider/account allowlist.
    async fn authorize_account(
        &self,
        owner_uid: &str,
        account_id: &str,
        environment: &BrokerEnvironment,
        _database: &mongodb::Database,
    ) -> Result<(), ContractError> {
        if owner_uid.trim().is_empty() || account_id.trim().is_empty() {
            return Err(ContractError::InvalidAccount("verified owner and broker account are required".into()));
        }
        if environment.account_authorized(self.broker_id(), account_id) {
            Ok(())
        } else {
            Err(ContractError::InvalidAccount("broker account is not authorized for this deployment".into()))
        }
    }

    /// Verify permission to read market data for this exact owner/account.
    /// Providers with separate view/trade scopes override this independently;
    /// the default preserves existing adapter authorization behavior.
    async fn authorize_market_data_account(
        &self,
        owner_uid: &str,
        account_id: &str,
        environment: &BrokerEnvironment,
        database: &mongodb::Database,
    ) -> Result<(), ContractError> {
        self.authorize_account(owner_uid, account_id, environment, database).await
    }

    /// Return a short-lived adapter bound to the exact owner's encrypted account
    /// credentials. Providers without per-user credentials keep their registered
    /// adapter and return None.
    async fn account_scoped_adapter(
        &self,
        _owner_uid: &str,
        _account_id: &str,
        _database: &mongodb::Database,
    ) -> Result<Option<Arc<dyn BrokerAdapter>>, ContractError> {
        Ok(None)
    }
    /// True only when the provider guarantees deduplication for a repeated identical
    /// request carrying the same idempotency key.
    fn supports_idempotency_key(&self) -> bool { false }
    async fn capabilities(&self, owner_uid: &str, account_id: &str, instrument_id: &str) -> Result<BrokerCapabilities, ContractError>;
    async fn account_snapshot(&self, owner_uid: &str, account_id: &str) -> Result<BrokerAccountSnapshot, ContractError>;
    /// Enumerate the instruments actually available to this authenticated owner/account.
    /// Providers without a verified account catalogue remain explicitly unsupported.
    async fn discover_instruments(
        &self, _owner_uid: &str, _account_id: &str,
    ) -> Result<Vec<String>, ContractError> {
        Err(ContractError::Unsupported("account-scoped instrument discovery is not implemented by this adapter".into()))
    }
    async fn instrument_spec(&self, owner_uid: &str, account_id: &str, instrument_id: &str) -> Result<InstrumentSpec, ContractError>;
    /// Fresh provider quote for the authenticated user's connected account.
    async fn latest_quote(&self, owner_uid: &str, account_id: &str, instrument_id: &str) -> Result<BrokerQuote, ContractError>;
    /// Authenticated FX quote for the exact requested currency pair. The
    /// default is fail-closed: adapters must explicitly implement a documented
    /// provider endpoint before their data can be used for fee conversion.
    async fn authenticated_fx_quote(
        &self, _owner_uid: &str, _account_id: &str,
        _base_currency: &str, _quote_currency: &str,
    ) -> Result<BrokerFxQuote, ContractError> {
        Err(ContractError::Unsupported(
            "authenticated exact-pair FX quotes are not implemented by this adapter".into()
        ))
    }
    /// Refresh provider-native batched quote snapshots when a venue exposes a
    /// REST batch market-data endpoint instead of a streaming subscription.
    async fn refresh_quote_batch(
        &self, _owner_uid:&str, _account_id:&str, _instrument_ids:&[String],
    )->Result<(),ContractError>{ Ok(()) }
    /// Ensure a provider-native live quote stream covers the requested account instruments.
    /// Adapters without a verified streaming API remain explicitly unsupported.
    async fn ensure_quote_streams(
        &self, _owner_uid: &str, _account_id: &str, _instrument_ids: &[String],
    ) -> Result<(), ContractError> {
        Err(ContractError::Unsupported("account-scoped live quote subscriptions are not implemented by this adapter".into()))
    }

    /// Stop local provider subscriptions when an owner removes this account from
    /// the market-data selection or the linked account becomes ineligible.
    async fn stop_quote_streams(
        &self, _owner_uid: &str, _account_id: &str,
    ) -> Result<(), ContractError> {
        Ok(())
    }
    /// Current provider-published commission terms for this exact account and
    /// instrument. Adapters without a trustworthy schedule return None.
    async fn commission_schedule(
        &self, _owner_uid: &str, _account_id: &str, _instrument_id: &str,
    ) -> Result<Option<BrokerCommissionSchedule>, ContractError> {
        Ok(None)
    }
    /// Broker-native initial margin for this exact order, normalized to account currency.
    async fn required_margin_account_currency(&self, owner_uid: &str, order: &NormalizedOrder, reference_price: Decimal) -> Result<Decimal, ContractError>;
    /// Discover accounts visible to this authenticated owner. Implementations
    /// must never return accounts belonging to another credential owner.
    async fn discover_accounts(
        &self, _owner_uid: &str, _database: &mongodb::Database,
    ) -> Result<Vec<DiscoveredBrokerAccount>, ContractError> {
        Err(ContractError::Unsupported("owner-scoped account discovery is not implemented by this adapter".into()))
    }
    /// List provider-supported funding methods for this exact account.
    async fn funding_methods(
        &self, _owner_uid: &str, _account_id: &str,
    ) -> Result<Vec<BrokerFinancialMethod>, ContractError> {
        Err(ContractError::Unsupported("broker-account funding methods are not implemented by this adapter".into()))
    }
    /// Initiate a provider-native funding operation. This must not imply Funspot
    /// wallet settlement; the caller separately verifies the resulting transaction.
    async fn initiate_funding(
        &self, _owner_uid: &str, _request: BrokerFundingRequest,
    ) -> Result<BrokerFinancialReceipt, ContractError> {
        Err(ContractError::Unsupported("provider-native funding is not implemented by this adapter".into()))
    }
    /// Retrieve authoritative status for a provider funding transaction.
    async fn funding_status(
        &self, _owner_uid: &str, _account_id: &str, _provider_transaction_id: &str,
    ) -> Result<BrokerFinancialReceipt, ContractError> {
        Err(ContractError::Unsupported("authoritative funding status is not implemented by this adapter".into()))
    }
    /// List provider-supported withdrawal methods for this exact account.
    async fn withdrawal_methods(
        &self, _owner_uid: &str, _account_id: &str,
    ) -> Result<Vec<BrokerFinancialMethod>, ContractError> {
        Err(ContractError::Unsupported("broker-account withdrawal methods are not implemented by this adapter".into()))
    }
    /// Initiate a provider-native withdrawal. Wallet credit must wait for
    /// independently verified provider settlement and reconciliation.
    async fn initiate_withdrawal(
        &self, _owner_uid: &str, _request: BrokerWithdrawalRequest,
    ) -> Result<BrokerFinancialReceipt, ContractError> {
        Err(ContractError::Unsupported("provider-native withdrawals are not implemented by this adapter".into()))
    }
    /// Retrieve authoritative status for a provider withdrawal transaction.
    async fn withdrawal_status(
        &self, _owner_uid: &str, _account_id: &str, _provider_transaction_id: &str,
    ) -> Result<BrokerFinancialReceipt, ContractError> {
        Err(ContractError::Unsupported("authoritative withdrawal status is not implemented by this adapter".into()))
    }
    /// Submit entry and protective stop as one native/bracket transaction.
    /// Opening orders without native attached protection are rejected upstream.
    async fn submit_order(&self, owner_uid: &str, order: NormalizedOrder, protective_stop_price: Option<Decimal>) -> Result<BrokerOrderReceipt, ContractError>;
    /// Find an order by the stable client ID supplied before submission.
    /// A missing result is authoritative only if the adapter searched the
    /// venue's complete relevant order history, including closed/rejected orders.
    /// Adapters without that guarantee must return Unsupported, never None.
    async fn find_order_by_client_order_id(
        &self,
        _owner_uid: &str,
        _account_id: &str,
        _client_order_id: &str,
    ) -> Result<Option<BrokerOrderReceipt>, ContractError> {
        Err(ContractError::Unsupported(
            "adapter does not support authoritative client-order-id lookup".into()
        ))
    }
    /// Return provider execution fills for this broker order in event-time order.
    /// Adapters without a complete, authoritative fill history must return Unsupported.
    async fn execution_reports(
        &self,
        _owner_uid: &str,
        _account_id: &str,
        _broker_order_id: &str,
        _from_ms: i64,
        _to_ms: i64,
    ) -> Result<Vec<BrokerExecutionReport>, ContractError> {
        Err(ContractError::Unsupported("adapter does not expose authoritative execution reports".into()))
    }
    async fn order_status(&self, owner_uid: &str, account_id: &str, broker_order_id: &str) -> Result<BrokerOrderReceipt, ContractError>;
    async fn cancel_order(&self, owner_uid: &str, account_id: &str, broker_order_id: &str) -> Result<BrokerOrderReceipt, ContractError>;
    /// Amend a provider-owned pending order's entry price and/or protective
    /// levels. Adapters preserve unspecified fields and verify account ownership.
    async fn modify_order(
        &self,
        _owner_uid: &str,
        _account_id: &str,
        _broker_order_id: &str,
        _price: Option<Decimal>,
        _stop_loss: Option<Decimal>,
        _take_profit: Option<Decimal>,
        _idempotency_key: &str,
    ) -> Result<BrokerOrderReceipt, ContractError> {
        Err(ContractError::Unsupported("adapter does not support pending-order price or protective-level modification".into()))
    }
    /// Fetch the provider's complete current working-order inventory, including
    /// protective orders. Unsupported means the adapter cannot prove completeness.
    async fn pending_order_inventory(
        &self,
        _owner_uid: &str,
        _account_id: &str,
    ) -> Result<Vec<BrokerPendingOrderSnapshot>, ContractError> {
        Err(ContractError::Unsupported(
            "adapter does not expose complete authoritative pending-order inventory".into()
        ))
    }
    /// Fetch the authenticated account's complete open-position inventory.
    /// Adapters unable to provide a complete snapshot must return Unsupported.
    async fn open_positions(
        &self,
        _owner_uid: &str,
        _account_id: &str,
    ) -> Result<Vec<BrokerPositionSnapshot>, ContractError> {
        Err(ContractError::Unsupported("adapter does not expose authoritative open-position inventory".into()))
    }
    /// Amend native stop-loss/take-profit protection on an existing position.
    /// Adapters must verify owner/account/position identity and reserve the key
    /// durably before dispatching a provider-side SL/TP modification.
    async fn modify_position_protection(
        &self,
        _owner_uid: &str,
        _account_id: &str,
        _position_id: &str,
        _stop_loss: Option<Decimal>,
        _take_profit: Option<Decimal>,
        _idempotency_key: &str,
    ) -> Result<BrokerOrderReceipt, ContractError> {
        Err(ContractError::Unsupported("adapter does not support native position-protection amendments".into()))
    }
    /// Close all or part of an existing provider position. The adapter must
    /// verify that the position belongs to this owner/account before dispatch.
    /// The idempotency key is persisted by the caller before crossing the broker boundary.
    async fn close_position(
        &self,
        _owner_uid: &str,
        _account_id: &str,
        _position_id: &str,
        _volume: Option<Decimal>,
        _idempotency_key: &str,
    ) -> Result<BrokerOrderReceipt, ContractError> {
        Err(ContractError::Unsupported("adapter does not support position close operations".into()))
    }
}

/// Look up an ambiguous submission and reject receipts that do not match the
/// exact persisted child identity. A missing result is authoritative only
/// under the BrokerAdapter contract.
pub async fn lookup_order_by_client_order_id(
    adapter: &dyn BrokerAdapter,
    owner_uid: &str,
    account_id: &str,
    client_order_id: &str,
) -> Result<Option<BrokerOrderReceipt>, ContractError> {
    if owner_uid.trim().is_empty() || account_id.trim().is_empty() || client_order_id.trim().is_empty() {
        return Err(ContractError::InvalidOrder("account and client-order IDs are required for reconciliation".into()));
    }
    let result = adapter.find_order_by_client_order_id(owner_uid, account_id, client_order_id).await?;
    if let Some(receipt) = &result {
        let rejection_without_ticket = matches!(
            receipt.status.trim().to_ascii_lowercase().as_str(),
            "rejected" | "failed"
        );
        if !receipt.broker_id.eq_ignore_ascii_case(adapter.broker_id())
            || receipt.account_id != account_id
            || receipt.client_order_id != client_order_id
            || (!rejection_without_ticket && receipt.broker_order_id.trim().is_empty())
            || receipt.accepted_at_ms <= 0
            || receipt.status.trim().is_empty()
        {
            return Err(ContractError::Broker(
                "client-order lookup returned a mismatched or incomplete receipt".into()
            ));
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(value: &str) -> Decimal { value.parse().expect("valid test decimal") }

    #[test]
    fn live_entry_conformance_fails_closed_on_missing_requirements() {
        let complete = BrokerCapabilities {
            market_orders: true, native_protective_orders: true, cancel_orders: true,
            position_inventory: true, close_positions: true, execution_history: true,
            order_reconciliation: true, position_reconciliation: true,
            account_snapshots: true, instrument_specifications: true,
            commission_schedule: true,
            ..Default::default()
        };
        assert!(complete.live_entry_conformance_gaps(true).is_empty());
        assert_eq!(complete.live_entry_conformance_gaps(false), vec!["idempotency_guarantee"]);
        let mut missing_costs = complete.clone();
        missing_costs.commission_schedule = false;
        assert!(missing_costs.live_entry_conformance_gaps(true).contains(&"commission_schedule"));
        let mut missing = complete.clone();
        missing.execution_history = false;
        missing.position_reconciliation = false;
        let gaps = missing.live_entry_conformance_gaps(true);
        assert!(gaps.contains(&"execution_history"));
        assert!(gaps.contains(&"position_reconciliation"));
    }

    #[test]
    fn live_exit_conformance_does_not_require_entry_only_protection_or_cost_schedule() {
        let complete = BrokerCapabilities {
            market_orders: true, position_inventory: true, close_positions: true,
            execution_history: true, order_reconciliation: true,
            position_reconciliation: true, account_snapshots: true,
            instrument_specifications: true,
            ..Default::default()
        };
        assert!(complete.live_exit_conformance_gaps(true).is_empty());
        assert_eq!(complete.live_exit_conformance_gaps(false), vec!["idempotency_guarantee"]);
        let mut missing_inventory = complete.clone();
        missing_inventory.position_inventory = false;
        assert!(missing_inventory.live_exit_conformance_gaps(true).contains(&"position_inventory"));
    }

    #[test]
    fn financial_requests_reject_invalid_amounts_and_unbounded_keys() {
        let funding = BrokerFundingRequest { account_id: "a".into(), method_id: "m".into(), amount: Decimal::ZERO, currency: "USD".into(), idempotency_key: "key".into() };
        assert!(funding.validate().is_err());
        let withdrawal = BrokerWithdrawalRequest { account_id: "a".into(), method_id: "m".into(), amount: Decimal::ONE, currency: "USD".into(), idempotency_key: "x".repeat(129) };
        assert!(withdrawal.validate().is_err());
    }

    #[test]
    fn legacy_capability_payload_defaults_new_operations_to_unsupported() {
        let capabilities: BrokerCapabilities = serde_json::from_value(serde_json::json!({
            "market_orders": true, "limit_orders": false, "stop_orders": false,
            "stop_limit_orders": false, "native_protective_orders": false,
            "amend_orders": false, "cancel_orders": false, "fractional_quantity": false,
            "streaming_execution_reports": false
        })).expect("legacy capability payload remains readable");
        assert!(capabilities.market_orders);
        assert!(!capabilities.position_inventory);
        assert!(!capabilities.close_positions);
        assert!(!capabilities.partial_close_positions);
        assert!(!capabilities.position_protection);
        assert!(!capabilities.execution_history);
        assert!(!capabilities.commission_schedule);
        assert!(!capabilities.order_reconciliation);
        assert!(!capabilities.position_reconciliation);
        assert!(!capabilities.financing_costs);
        assert!(!capabilities.account_discovery);
        assert!(!capabilities.account_snapshots);
        assert!(!capabilities.instrument_discovery);
        assert!(!capabilities.instrument_specifications);
        assert!(!capabilities.internal_account_transfers);
        assert!(!capabilities.wallet_to_broker_funding);
        assert!(!capabilities.broker_to_wallet_withdrawals);
    }

    fn instrument(asset_class: AssetClass, symbol: &str, multiplier: &str, rate: &str) -> InstrumentSpec {
        InstrumentSpec {
            instrument_id: format!("{:?}:{}", asset_class, symbol),
            broker_id: "selected-broker".into(),
            venue_id: "selected-venue".into(),
            broker_symbol: symbol.into(),
            asset_class,
            base_currency: match asset_class {
                AssetClass::Forex => Some(symbol.get(0..3).unwrap_or("EUR").to_owned()),
                _ => None,
            },
            quote_currency: "EUR".into(),
            settlement_currency: "EUR".into(),
            quantity_unit: QuantityUnit::Units,
            contract_multiplier: d(multiplier),
            tick_size: d("0.0001"),
            quantity_step: d("0.01"),
            minimum_quantity: d("0.01"),
            minimum_notional: None,
            price_currency_to_account_rate: d(rate),
            conversion_rate_observed_at_ms: current_time_ms().expect("test clock"),
            derivative_definition: None,
        }
    }

    fn instrument_at(asset_class: AssetClass, symbol: &str, multiplier: &str, rate: &str, observed_at_ms: i64) -> InstrumentSpec {
        let mut spec = instrument(asset_class, symbol, multiplier, rate);
        spec.conversion_rate_observed_at_ms = observed_at_ms;
        spec
    }

    #[test]
    fn normalized_position_snapshot_validates_optional_protective_levels() {
        let mut position = BrokerPositionSnapshot {
            broker_id: "hfm".into(),
            account_id: "77".into(),
            position_id: "12345".into(),
            instrument_id: "forex:EURUSD".into(),
            side: OrderSide::Buy,
            quantity: d("0.1"),
            entry_price: d("1.08"),
            mark_price: d("1.09"),
            unrealized_pnl: d("1.0"),
            stop_loss: Some(d("1.07")),
            take_profit: Some(d("1.11")),
            observed_at_ms: 1,
        };
        assert!(position.validate("hfm", "77").is_ok());
        position.stop_loss = Some(Decimal::ZERO);
        assert!(position.validate("hfm", "77").is_err());
    }

    #[test]
    fn broker_quote_uses_ask_for_buys_and_bid_for_sells() {
        let quote = BrokerQuote {
            broker_id: "adapter".into(), account_id: "account".into(),
            instrument_id: "EURUSD".into(), bid: d("1.0841"), ask: d("1.0843"),
            observed_at_ms: 1,
        };
        assert_eq!(quote.execution_price(OrderSide::Buy).unwrap(), d("1.0843"));
        assert_eq!(quote.execution_price(OrderSide::Sell).unwrap(), d("1.0841"));
    }

    #[test]
    fn margin_reference_price_matches_market_limit_and_stop_order_semantics() {
        let quote = BrokerQuote {
            broker_id: "adapter".into(), account_id: "account".into(),
            instrument_id: "EURUSD".into(), bid: d("1.0841"), ask: d("1.0843"),
            observed_at_ms: 1,
        };
        let base = NormalizedOrder {
            client_order_id: "price-semantics".into(), account_id: "account".into(),
            instrument_id: "EURUSD".into(), side: OrderSide::Buy, order_type: OrderType::Market,
            quantity: d("1"), limit_price: None, stop_price: None, time_in_force: None, reduce_only: true,
        };
        assert_eq!(base.margin_reference_price(&quote).unwrap(), d("1.0843"));
        let mut limit = base.clone();
        limit.order_type = OrderType::Limit;
        limit.limit_price = Some(d("1.0800"));
        assert_eq!(limit.margin_reference_price(&quote).unwrap(), d("1.0800"));
        let mut stop = base;
        stop.order_type = OrderType::Stop;
        stop.stop_price = Some(d("1.0900"));
        assert_eq!(stop.margin_reference_price(&quote).unwrap(), d("1.0900"));
    }

    #[test]
    fn broker_quote_rejects_crossed_or_incomplete_market_data() {
        let mut quote = BrokerQuote {
            broker_id: "adapter".into(), account_id: "account".into(),
            instrument_id: "BTC-EUR".into(), bid: d("60000"), ask: d("59999"),
            observed_at_ms: 1,
        };
        assert!(quote.execution_price(OrderSide::Buy).is_err());
        quote.ask = d("60001");
        quote.observed_at_ms = 0;
        assert!(quote.execution_price(OrderSide::Sell).is_err());
    }

    #[test]
    fn forex_execution_specs_require_a_real_base_currency() {
        let mut spec = instrument(AssetClass::Forex, "EURUSD", "100000", "0.92");
        assert!(spec.validate().is_ok());
        spec.base_currency = None;
        assert!(spec.validate().is_err());
    }

    #[test]
    fn generic_derivative_execution_specs_fail_closed_without_contract_terms() {
        let mut spec = instrument(AssetClass::Derivative, "ESZ6", "50", "1");
        spec.quote_currency = "USD".into();
        spec.settlement_currency = "USD".into();
        assert!(spec.validate().is_err());
        let mut definition = InstrumentDefinition {
            instrument_id: spec.instrument_id.clone(),
            market_class: MarketClass::Future,
            venue_id: spec.venue_id.clone(),
            native_symbol: spec.broker_symbol.clone(),
            underlying_instrument_id: Some("index:SPX".into()),
            base_currency: None,
            quote_currency: "USD".into(),
            settlement_currency: "USD".into(),
            contract_multiplier: spec.contract_multiplier,
            tick_size: spec.tick_size,
            quantity_step: spec.quantity_step,
            activity_threshold: None,
            expiry_ts_ms: Some(1_900_000_000_000),
            strike_price: None,
            option_right: None,
            settlement_type: Some(crate::market_instrument::SettlementType::Cash),
            exercise_style: None,
            margin_currency: Some("USD".into()),
            inverse: false,
            contract_value: None,
            funding_interval_ms: None,
            last_trade_ts_ms: None,
            delivery_ts_ms: None,
        };
        spec.derivative_definition = Some(definition.clone());
        assert!(spec.validate().is_ok());
        definition.expiry_ts_ms = None;
        spec.derivative_definition = Some(definition);
        assert!(spec.validate().is_err());
    }

    #[test]
    fn inverse_derivative_notional_uses_face_value_over_price_in_settlement_currency() {
        let mut spec = instrument(AssetClass::Derivative, "BTCUSD_PERP", "100", "1");
        spec.base_currency = Some("BTC".into());
        spec.quote_currency = "USD".into();
        spec.settlement_currency = "BTC".into();
        spec.quantity_unit = QuantityUnit::Contracts;
        spec.derivative_definition = Some(InstrumentDefinition {
            instrument_id: spec.instrument_id.clone(),
            market_class: MarketClass::PerpetualSwap,
            venue_id: spec.venue_id.clone(),
            native_symbol: spec.broker_symbol.clone(),
            underlying_instrument_id: Some("crypto:BTC".into()),
            base_currency: Some("BTC".into()),
            quote_currency: "USD".into(),
            settlement_currency: "BTC".into(),
            contract_multiplier: d("100"),
            tick_size: spec.tick_size,
            quantity_step: spec.quantity_step,
            activity_threshold: None,
            expiry_ts_ms: None,
            strike_price: None,
            option_right: None,
            settlement_type: Some(crate::market_instrument::SettlementType::Cash),
            exercise_style: None,
            margin_currency: Some("BTC".into()),
            inverse: true,
            contract_value: Some(d("100")),
            funding_interval_ms: Some(28_800_000),
            last_trade_ts_ms: None,
            delivery_ts_ms: None,
        });
        assert_eq!(
            spec.notional_in_account_currency(Decimal::ONE, d("10000")).unwrap(),
            d("0.01")
        );
        let expected_long_loss = d("100") * (Decimal::ONE / d("9000") - Decimal::ONE / d("10000"));
        let actual_long_loss = spec.loss_at_stop_in_account_currency(Decimal::ONE, d("10000"), d("9000")).unwrap();
        assert_eq!(actual_long_loss, expected_long_loss);
        let expected_short_loss = d("100") * (Decimal::ONE / d("10000") - Decimal::ONE / d("11000"));
        let actual_short_loss = spec.loss_at_stop_in_account_currency(Decimal::ONE, d("10000"), d("11000")).unwrap();
        assert_eq!(actual_short_loss, expected_short_loss);
    }

    #[test]
    fn supports_non_usdt_forex_equity_and_crypto_instruments() {
        let cases = [
            (instrument(AssetClass::Forex, "EURUSD", "100000", "0.92"), d("0.01"), d("1.1")),
            (instrument(AssetClass::Equity, "AAPL", "1", "0.92"), d("2"), d("190")),
            (instrument(AssetClass::Crypto, "BTC-EUR", "1", "1"), d("0.01"), d("60000")),
        ];
        for (spec, quantity, price) in cases {
            let notional = spec.notional_in_account_currency(quantity, price).unwrap();
            assert!(notional > Decimal::ZERO);
        }
    }

    #[test]
    fn quantity_step_and_minimum_are_enforced_per_instrument() {
        let mut spec = instrument(AssetClass::Equity, "ABC", "1", "1");
        spec.quantity_step = d("0.05");
        assert!(spec.validate_quantity(d("1.25")).is_ok());
        assert!(spec.validate_quantity(d("1.23")).is_err());
        assert!(spec.validate_quantity(d("0.001")).is_err());
    }

    #[test]
    fn healthy_read_only_account_snapshot_is_valid_but_not_trade_authorized() {
        let account = BrokerAccountSnapshot {
            broker_id: "binance_spot".into(), account_id: "spot-account".into(),
            account_currency: "USDT".into(), balance: Some(d("125")),
            account_healthy: true, trading_enabled: false, equity: d("125"),
            available_margin: d("100"), gross_exposure: d("25"),
            daily_realized_pnl: Decimal::ZERO, daily_unrealized_pnl: Decimal::ZERO,
            open_positions: 0, pending_orders: 0, observed_at_ms: 1,
        };
        assert!(account.validate().is_ok());
    }

    #[test]
    fn account_loss_uses_realized_and_unrealized_pnl() {
        let account = BrokerAccountSnapshot {
            broker_id: "broker".into(), account_id: "account".into(),
            account_currency: "KES".into(), account_healthy: true, trading_enabled: true, equity: d("100000"),
            balance: None,
            available_margin: d("50000"), gross_exposure: d("20000"),
            daily_realized_pnl: d("-1000"), daily_unrealized_pnl: d("-500"),
            open_positions: 2, pending_orders: 0, observed_at_ms: 1,
        };
        assert_eq!(account.current_daily_loss().unwrap(), d("1500"));
    }

    #[test]
    fn live_risk_defaults_are_permissive_but_keep_market_data_freshness() {
        let policy = PortfolioRiskPolicy::live_defaults();
        assert_eq!(policy.max_risk_fraction, Decimal::ONE);
        assert_eq!(policy.max_order_notional_fraction, Decimal::ONE);
        assert_eq!(policy.max_gross_leverage, Decimal::from(1_000));
        assert_eq!(policy.max_daily_loss_fraction, Decimal::ONE);
        assert_eq!(policy.max_open_positions, 1_000);
        assert_eq!(policy.max_market_data_age_ms, 5_000);
        assert_eq!(policy.max_spread_bps, Decimal::from(1_000));
    }

    #[test]
    fn portfolio_risk_is_account_currency_and_asset_class_agnostic() {
        let mut spec = instrument_at(AssetClass::Forex, "EURUSD", "100000", "0.92", 10_000);
        spec.quote_currency = "USD".into();
        let account = BrokerAccountSnapshot {
            broker_id:"selected-broker".into(), account_id:"acct".into(),
            account_currency:"EUR".into(), account_healthy:true, trading_enabled:true, equity:d("10000"), available_margin:d("5000"),
            balance: None,
            gross_exposure:Decimal::ZERO, daily_realized_pnl:Decimal::ZERO,
            daily_unrealized_pnl:Decimal::ZERO, open_positions:0, pending_orders:0, observed_at_ms:10_000
        };
        let order = NormalizedOrder {
            client_order_id:"fx-order-1".into(), account_id:"acct".into(),
            instrument_id:spec.instrument_id.clone(), side:OrderSide::Buy, order_type:OrderType::Market,
            quantity:d("0.01"), limit_price:None, stop_price:Some(d("1.09")),
            time_in_force:None, reduce_only:false
        };
        let approved = validate_portfolio_order(&PortfolioRiskPolicy::default(), &account, &spec, &order,
            &RiskCheckInput {
                reference_price:d("1.1"), protective_stop_price:Some(d("1.09")),
                now_ms:10_100, reference_price_observed_at_ms:10_000,
                protective_order_supported:true, required_margin_account_currency:d("100")
            }).unwrap();
        assert_eq!(approved.notional_account_currency, d("1012"));
        assert!(approved.maximum_loss_account_currency > Decimal::ZERO);
    }

    #[test]
    fn opening_orders_do_not_require_a_protective_stop_by_default() {
        let spec = instrument_at(AssetClass::Equity, "ABC", "1", "1", 10_000);
        let account = BrokerAccountSnapshot {
            broker_id: "selected-broker".into(), account_id: "acct".into(),
            account_currency: "USD".into(), account_healthy: true, trading_enabled: true,
            balance: None, equity: d("10000"), available_margin: d("5000"),
            gross_exposure: Decimal::ZERO, daily_realized_pnl: Decimal::ZERO,
            daily_unrealized_pnl: Decimal::ZERO, open_positions: 0, pending_orders: 0,
            observed_at_ms: 10_000,
        };
        let order = NormalizedOrder {
            client_order_id: "no-stop-order".into(), account_id: "acct".into(),
            instrument_id: spec.instrument_id.clone(), side: OrderSide::Buy,
            order_type: OrderType::Market, quantity: d("1"), limit_price: None,
            stop_price: None, time_in_force: None, reduce_only: false,
        };
        let approval = validate_portfolio_order(&PortfolioRiskPolicy::default(), &account, &spec, &order,
            &RiskCheckInput {
                reference_price: d("100"), protective_stop_price: None, now_ms: 10_100,
                reference_price_observed_at_ms: 10_000, protective_order_supported: false,
                required_margin_account_currency: d("100"),
            }).unwrap();
        assert_eq!(approval.maximum_loss_account_currency, Decimal::ZERO);
    }

    #[test]
    fn portfolio_risk_rejects_expired_derivative_before_margin_or_approval() {
        let now = 10_100;
        let mut spec = instrument_at(AssetClass::Derivative, "ESM27", "50", "1", 10_000);
        spec.quantity_unit = QuantityUnit::Contracts;
        spec.quote_currency = "USD".into();
        spec.settlement_currency = "USD".into();
        spec.base_currency = None;
        let mut definition = InstrumentDefinition {
            instrument_id: spec.instrument_id.clone(),
            market_class: MarketClass::Future,
            venue_id: spec.venue_id.clone(),
            native_symbol: spec.broker_symbol.clone(),
            underlying_instrument_id: Some("qoin:SPX".into()),
            base_currency: None,
            quote_currency: "USD".into(),
            settlement_currency: "USD".into(),
            contract_multiplier: spec.contract_multiplier,
            tick_size: spec.tick_size,
            quantity_step: spec.quantity_step,
            activity_threshold: None,
            expiry_ts_ms: Some(20_000),
            strike_price: None,
            option_right: None,
            settlement_type: Some(crate::market_instrument::SettlementType::Cash),
            exercise_style: None,
            margin_currency: Some("USD".into()),
            inverse: false,
            contract_value: None,
            funding_interval_ms: None,
            last_trade_ts_ms: Some(10_100),
            delivery_ts_ms: Some(19_000),
        };
        spec.derivative_definition = Some(definition.clone());
        let account = BrokerAccountSnapshot {
            broker_id: spec.broker_id.clone(), account_id: "acct".into(),
            account_currency: "USD".into(), balance: None, account_healthy: true,
            trading_enabled: true, equity: d("100000"), available_margin: d("50000"),
            gross_exposure: Decimal::ZERO, daily_realized_pnl: Decimal::ZERO,
            daily_unrealized_pnl: Decimal::ZERO, open_positions: 0, pending_orders: 0,
            observed_at_ms: 10_000,
        };
        let order = NormalizedOrder {
            client_order_id: "expired-future-order".into(), account_id: "acct".into(),
            instrument_id: spec.instrument_id.clone(), side: OrderSide::Buy,
            order_type: OrderType::Market, quantity: d("0.01"), limit_price: None,
            stop_price: None, time_in_force: None, reduce_only: false,
        };
        let result = validate_portfolio_order(&PortfolioRiskPolicy::default(), &account, &spec, &order,
            &RiskCheckInput {
                reference_price: d("5000"), protective_stop_price: None, now_ms: now,
                reference_price_observed_at_ms: 10_000, protective_order_supported: true,
                required_margin_account_currency: d("1000"),
            });
        assert!(matches!(&result, Err(ContractError::InvalidOrder(message)) if message.contains("not tradable")));
        definition.last_trade_ts_ms = Some(10_101);
        spec.derivative_definition = Some(definition);
        let tradable_result = validate_portfolio_order(&PortfolioRiskPolicy::default(), &account, &spec, &order,
            &RiskCheckInput {
                reference_price: d("5000"), protective_stop_price: None, now_ms: now,
                reference_price_observed_at_ms: 10_000, protective_order_supported: true,
                required_margin_account_currency: d("1000"),
            });
        assert!(tradable_result.is_ok(), "expected a derivative tradable one millisecond before last trade: {tradable_result:?}");
    }

    #[test]
    fn portfolio_risk_rejects_entries_while_broker_pending_orders_exist() {
        let spec = instrument_at(AssetClass::Equity, "ABC", "1", "1", 10_000);
        let mut account = BrokerAccountSnapshot {
            broker_id: "selected-broker".into(), account_id: "acct".into(),
            account_currency: "USD".into(), account_healthy: true, trading_enabled: true,
            balance: None,
            equity: d("10000"), available_margin: d("5000"), gross_exposure: Decimal::ZERO,
            daily_realized_pnl: Decimal::ZERO, daily_unrealized_pnl: Decimal::ZERO,
            open_positions: 0, pending_orders: 1, observed_at_ms: 10_000,
        };
        let order = NormalizedOrder {
            client_order_id: "pending-order-risk".into(), account_id: "acct".into(),
            instrument_id: spec.instrument_id.clone(), side: OrderSide::Buy,
            order_type: OrderType::Market, quantity: d("1"), limit_price: None,
            stop_price: Some(d("95")), time_in_force: None, reduce_only: false,
        };
        let input = RiskCheckInput {
            reference_price: d("100"), protective_stop_price: Some(d("95")),
            now_ms: 10_100, reference_price_observed_at_ms: 10_000,
            protective_order_supported: true, required_margin_account_currency: d("100"),
        };
        assert!(matches!(
            validate_portfolio_order(&PortfolioRiskPolicy::default(), &account, &spec, &order, &input),
            Err(ContractError::InvalidOrder(_))
        ));
        account.pending_orders = 0;
        assert!(validate_portfolio_order(&PortfolioRiskPolicy::default(), &account, &spec, &order, &input).is_ok());
    }

    #[test]
    fn portfolio_risk_rejects_stale_quotes_and_unsupported_requested_protection() {
        let spec = instrument_at(AssetClass::Equity, "ABC", "1", "1", 10_000);
        let account = BrokerAccountSnapshot {
            broker_id:"selected-broker".into(), account_id:"acct".into(),
            account_currency:"USD".into(), account_healthy:true, trading_enabled:true, equity:d("10000"), available_margin:d("5000"),
            balance: None,
            gross_exposure:Decimal::ZERO, daily_realized_pnl:Decimal::ZERO,
            daily_unrealized_pnl:Decimal::ZERO, open_positions:0, pending_orders:0, observed_at_ms:10_000
        };
        let order = NormalizedOrder {
            client_order_id:"equity-order-1".into(), account_id:"acct".into(),
            instrument_id:spec.instrument_id.clone(), side:OrderSide::Buy, order_type:OrderType::Market,
            quantity:d("1"), limit_price:None, stop_price:Some(d("95")),
            time_in_force:None, reduce_only:false
        };
        let policy = PortfolioRiskPolicy::default();
        assert!(validate_portfolio_order(&policy,&account,&spec,&order,&RiskCheckInput {
            reference_price:d("100"), protective_stop_price:Some(d("95")), now_ms:16_100,
            reference_price_observed_at_ms:10_000, protective_order_supported:true,
            required_margin_account_currency:d("100") }).is_err());
        assert!(validate_portfolio_order(&policy,&account,&spec,&order,&RiskCheckInput {
            reference_price:d("100"), protective_stop_price:Some(d("95")), now_ms:10_100,
            reference_price_observed_at_ms:10_000, protective_order_supported:false,
            required_margin_account_currency:d("100") }).is_err());
        assert!(validate_portfolio_order(&policy,&account,&spec,&order,&RiskCheckInput {
            reference_price:d("100"), protective_stop_price:Some(d("95")), now_ms:10_100,
            reference_price_observed_at_ms:10_000, protective_order_supported:true,
            required_margin_account_currency:d("6000") }).is_ok());
    }

    #[test]
    fn same_currency_conversion_must_be_exactly_one() {
        let mut spec = instrument_at(AssetClass::Equity, "ABC", "1", "1.00000001", 10_000);
        spec.quote_currency = "USD".into();
        let account = BrokerAccountSnapshot {
            broker_id:"selected-broker".into(), account_id:"acct".into(), account_currency:"USD".into(),
            balance: None,
            account_healthy:true, trading_enabled:true, equity:d("10000"), available_margin:d("5000"), gross_exposure:Decimal::ZERO,
            daily_realized_pnl:Decimal::ZERO, daily_unrealized_pnl:Decimal::ZERO,
            open_positions:0, pending_orders:0, observed_at_ms:10_000
        };
        let order = NormalizedOrder {
            client_order_id:"same-currency-1".into(), account_id:"acct".into(),
            instrument_id:spec.instrument_id.clone(), side:OrderSide::Buy, order_type:OrderType::Market,
            quantity:d("1"), limit_price:None, stop_price:Some(d("95")), time_in_force:None, reduce_only:false
        };
        assert!(validate_portfolio_order(&PortfolioRiskPolicy::default(),&account,&spec,&order,&RiskCheckInput {
            reference_price:d("100"), protective_stop_price:Some(d("95")), now_ms:10_100,
            reference_price_observed_at_ms:10_000, protective_order_supported:true,
            required_margin_account_currency:d("100") }).is_err());
    }

    #[test]
    fn reduce_only_does_not_add_gross_exposure_or_consume_opening_notional_budget() {
        let spec = instrument_at(AssetClass::Equity, "ABC", "1", "1", 10_000);
        let account = BrokerAccountSnapshot {
            broker_id:"selected-broker".into(), account_id:"acct".into(), account_currency:"USD".into(),
            balance: None,
            account_healthy:true, trading_enabled:true, equity:d("1000"), available_margin:d("1000"), gross_exposure:d("2000"),
            daily_realized_pnl:Decimal::ZERO, daily_unrealized_pnl:Decimal::ZERO,
            open_positions:5, pending_orders:0, observed_at_ms:10_000
        };
        let order = NormalizedOrder {
            client_order_id:"close-only-1".into(), account_id:"acct".into(),
            instrument_id:spec.instrument_id.clone(), side:OrderSide::Sell, order_type:OrderType::Market,
            quantity:d("10"), limit_price:None, stop_price:None, time_in_force:None, reduce_only:true
        };
        let approval = validate_portfolio_order(&PortfolioRiskPolicy::default(),&account,&spec,&order,&RiskCheckInput {
            reference_price:d("100"), protective_stop_price:None, now_ms:10_100,
            reference_price_observed_at_ms:10_000, protective_order_supported:false,
            required_margin_account_currency:d("0") }).unwrap();
        assert_eq!(approval.projected_gross_exposure, d("2000"));
        assert_eq!(approval.maximum_loss_account_currency, Decimal::ZERO);
    }

    #[test]
    fn stop_order_notional_uses_trigger_price_for_pretrade_budget() {
        let spec = instrument_at(AssetClass::Equity, "ABC", "1", "1", 10_000);
        let account = BrokerAccountSnapshot {
            broker_id: "selected-broker".into(), account_id: "acct".into(),
            account_currency: "USD".into(), account_healthy: true, trading_enabled: true,
            balance: None,
            equity: d("10000"), available_margin: d("5000"), gross_exposure: Decimal::ZERO,
            daily_realized_pnl: Decimal::ZERO, daily_unrealized_pnl: Decimal::ZERO,
            open_positions: 0, pending_orders: 0, observed_at_ms: 10_000,
        };
        let order = NormalizedOrder {
            client_order_id: "stop-budget-order".into(), account_id: "acct".into(),
            instrument_id: spec.instrument_id.clone(), side: OrderSide::Buy,
            order_type: OrderType::Stop, quantity: d("10"), limit_price: None,
            stop_price: Some(d("300")), time_in_force: None, reduce_only: false,
        };
        let result = validate_portfolio_order(&PortfolioRiskPolicy::default(), &account, &spec, &order,
            &RiskCheckInput {
                reference_price: d("100"), protective_stop_price: Some(d("95")),
                now_ms: 10_100, reference_price_observed_at_ms: 10_000,
                protective_order_supported: true, required_margin_account_currency: d("100"),
            });
        assert!(matches!(result, Err(ContractError::InvalidOrder(_))));
    }

    struct MockAdapter {
        submit_calls: std::sync::Arc<std::sync::atomic::AtomicUsize>,
        idempotency_supported: bool,
        wide_spread: bool,
    }

    #[async_trait]
    impl BrokerAdapter for MockAdapter {
        fn broker_id(&self) -> &'static str { "mock" }
        fn supports_idempotency_key(&self) -> bool { self.idempotency_supported }

        async fn latest_quote(&self, _owner_uid: &str, account_id: &str, instrument_id: &str) -> Result<BrokerQuote, ContractError> {
            Ok(BrokerQuote {
                broker_id: "mock".into(), account_id: account_id.into(), instrument_id: instrument_id.into(),
                bid: if self.wide_spread { d("99") } else { d("99.99") },
                ask: if self.wide_spread { d("101") } else { d("100.01") },
                observed_at_ms: current_time_ms()?,
            })
        }

        async fn capabilities(&self, _owner_uid: &str, _account_id: &str, _instrument_id: &str) -> Result<BrokerCapabilities, ContractError> {
            Ok(BrokerCapabilities {
                market_orders: true, limit_orders: true, stop_orders: true, stop_limit_orders: true,
                native_protective_orders: true, amend_orders: true, cancel_orders: true,
                fractional_quantity: true, streaming_execution_reports: true,
                position_inventory: false, close_positions: false, partial_close_positions: false,
                position_protection: false, execution_history: false, commission_schedule: false,
                order_reconciliation: false, position_reconciliation: false, financing_costs: false, account_discovery: false, account_snapshots: false, instrument_discovery: false, instrument_specifications: false, internal_account_transfers: false, wallet_to_broker_funding: false, broker_to_wallet_withdrawals: false,
            })
        }

        async fn account_snapshot(&self, _owner_uid: &str, account_id: &str) -> Result<BrokerAccountSnapshot, ContractError> {
            Ok(BrokerAccountSnapshot {
                broker_id: "mock".into(), account_id: account_id.into(), account_currency: "USD".into(),
            balance: None,
                account_healthy: account_id != "unhealthy", trading_enabled: account_id != "disabled", equity: d("10000"),
                available_margin: d("5000"), gross_exposure: Decimal::ZERO,
                daily_realized_pnl: Decimal::ZERO, daily_unrealized_pnl: Decimal::ZERO,
                open_positions: 0, pending_orders: 0, observed_at_ms: current_time_ms().expect("test clock"),
            })
        }

        async fn instrument_spec(&self, _owner_uid: &str, _account_id: &str, instrument_id: &str) -> Result<InstrumentSpec, ContractError> {
            let mut spec = instrument(AssetClass::Equity, "MOCK", "1", "1");
            spec.instrument_id = instrument_id.into();
            spec.broker_id = "mock".into();
            spec.quote_currency = "USD".into();
            spec.settlement_currency = "USD".into();
            Ok(spec)
        }

        async fn required_margin_account_currency(&self, _owner_uid: &str, order: &NormalizedOrder, _reference_price: Decimal) -> Result<Decimal, ContractError> {
            Ok(if order.account_id == "margin-short" { d("6000") } else { d("100") })
        }

        async fn submit_order(&self, _owner_uid: &str, order: NormalizedOrder, protective_stop_price: Option<Decimal>) -> Result<BrokerOrderReceipt, ContractError> {
            if !order.reduce_only && protective_stop_price.is_none() {
                return Err(ContractError::Unsupported("mock requires attached native protection".into()));
            }
            self.submit_calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(BrokerOrderReceipt {
                broker_id: "mock".into(), account_id: order.account_id,
                client_order_id: order.client_order_id, broker_order_id: "mock-order".into(),
                status: "accepted".into(), accepted_at_ms: current_time_ms().expect("test clock"), raw_status: None,
            })
        }

        async fn order_status(&self, _owner_uid: &str, _account_id: &str, _broker_order_id: &str) -> Result<BrokerOrderReceipt, ContractError> {
            Err(ContractError::Unsupported("mock status is not used in preflight tests".into()))
        }

        async fn cancel_order(&self, _owner_uid: &str, _account_id: &str, _broker_order_id: &str) -> Result<BrokerOrderReceipt, ContractError> {
            Err(ContractError::Unsupported("mock cancellation is not used in preflight tests".into()))
        }
    }

    #[tokio::test]
    async fn provider_conformance_defaults_fail_closed_for_unimplemented_financial_and_inventory_rails() {
        let adapter = MockAdapter {
            submit_calls: std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            idempotency_supported: false,
            wide_spread: false,
        };
        let database = mongodb::Client::with_uri_str("mongodb://127.0.0.1:27017")
            .await.expect("local Mongo client construction").database("adapter-contract-tests");
        let owner = "conformance-owner";
        let account = "conformance-account";

        assert!(matches!(adapter.discover_accounts(owner, &database).await, Err(ContractError::Unsupported(_))));
        assert!(matches!(adapter.discover_instruments(owner, account).await, Err(ContractError::Unsupported(_))));
        assert!(matches!(adapter.funding_methods(owner, account).await, Err(ContractError::Unsupported(_))));
        assert!(matches!(adapter.initiate_funding(owner, BrokerFundingRequest {
            account_id: account.into(), amount: d("10"), currency: "USD".into(),
            method_id: "unimplemented".into(), idempotency_key: "funding-conformance-1".into(),
        }).await, Err(ContractError::Unsupported(_))));
        assert!(matches!(adapter.funding_status(owner, account, "provider-tx-1").await, Err(ContractError::Unsupported(_))));
        assert!(matches!(adapter.withdrawal_methods(owner, account).await, Err(ContractError::Unsupported(_))));
        assert!(matches!(adapter.initiate_withdrawal(owner, BrokerWithdrawalRequest {
            account_id: account.into(), amount: d("10"), currency: "USD".into(),
            method_id: "unimplemented".into(), idempotency_key: "withdrawal-conformance-1".into(),
        }).await, Err(ContractError::Unsupported(_))));
        assert!(matches!(adapter.withdrawal_status(owner, account, "provider-tx-2").await, Err(ContractError::Unsupported(_))));
        assert!(matches!(adapter.open_positions(owner, account).await, Err(ContractError::Unsupported(_))));
        assert!(matches!(adapter.execution_reports(owner, account, "broker-order-1", 1, 2).await, Err(ContractError::Unsupported(_))));
        assert!(matches!(adapter.find_order_by_client_order_id(owner, account, "client-order-1").await, Err(ContractError::Unsupported(_))));
        assert!(matches!(adapter.modify_position_protection(owner, account, "position-1", None, None, "protection-1").await, Err(ContractError::Unsupported(_))));
        assert!(matches!(adapter.close_position(owner, account, "position-1", None, "close-1").await, Err(ContractError::Unsupported(_))));
    }

    #[tokio::test]
    async fn adapter_without_authoritative_client_id_lookup_fails_closed() {
        let adapter = MockAdapter {
            submit_calls: std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            idempotency_supported: false,
        wide_spread: false,
        };
        let result = lookup_order_by_client_order_id(&adapter, "verified-user", "account-a", "client-order-0001").await;
        assert!(matches!(result, Err(ContractError::Unsupported(_))));
    }

    fn selected_order(account_id: &str) -> SelectedBrokerOrder {
        SelectedBrokerOrder {
            broker_id: "mock".into(),
            order: NormalizedOrder {
                client_order_id: format!("mock-order-{account_id}"),
                account_id: account_id.into(),
                instrument_id: "instrument-1".into(),
                side: OrderSide::Buy,
                order_type: OrderType::Market,
                quantity: d("1"),
                limit_price: None,
                stop_price: Some(d("95")),
                time_in_force: None,
                reduce_only: false,
            },
            preflight: ExecutionPreflight {
                protective_stop_price: Some(d("95")),
            },
        }
    }

    #[tokio::test]
    async fn submit_path_never_dispatches_without_authoritative_client_id_lookup() {
        let submit_calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let adapter = MockAdapter { submit_calls: submit_calls.clone(), idempotency_supported: false, wide_spread: false };
        let selected = selected_order("account-a");
        let result = submit_risk_checked(
            &adapter,
            "verified-user",
            &PortfolioRiskPolicy::default(),
            selected.order,
            selected.preflight,
        ).await;
        assert!(matches!(result, Err(ContractError::Unsupported(_))));
        assert_eq!(submit_calls.load(std::sync::atomic::Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn wide_quote_spread_blocks_preflight_before_broker_dispatch() {
        let submit_calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let adapter = MockAdapter {
            submit_calls: submit_calls.clone(),
            idempotency_supported: true,
            wide_spread: true,
        };
        let selected = selected_order("account-a");
        let result = preflight_risk_checked(
            &adapter,
            "verified-user",
            &PortfolioRiskPolicy::default(),
            selected.order,
            selected.preflight,
        ).await;
        assert!(matches!(result, Err(ContractError::InvalidOrder(_))));
        assert_eq!(submit_calls.load(std::sync::atomic::Ordering::SeqCst), 0);
    }

    #[test]
    fn quote_spread_is_measured_in_basis_points() {
        let tight = BrokerQuote {
            broker_id: "mock".into(), account_id: "account-a".into(),
            instrument_id: "instrument-1".into(), bid: d("99.99"), ask: d("100.01"),
            observed_at_ms: 10_000,
        };
        assert!(tight.spread_bps().unwrap() < PortfolioRiskPolicy::default().max_spread_bps);
        let wide = BrokerQuote { bid: d("99"), ask: d("101"), ..tight };
        assert!(wide.spread_bps().unwrap() > PortfolioRiskPolicy::default().max_spread_bps);
    }

    #[tokio::test]
    async fn stateful_preflight_does_not_submit_until_approved_intent_is_dispatched() {
        let submit_calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let adapter = MockAdapter {
            submit_calls: submit_calls.clone(),
            idempotency_supported: true,
        wide_spread: false,
        };
        let selected = selected_order("account-a");
        let prepared = preflight_risk_checked(
            &adapter,
            "verified-user",
            &PortfolioRiskPolicy::default(),
            selected.order,
            selected.preflight,
        ).await.expect("risk preflight should prepare the order");
        assert_eq!(submit_calls.load(std::sync::atomic::Ordering::SeqCst), 0);
        assert_eq!(prepared.order.client_order_id, "mock-order-account-a");

        let receipt = submit_prepared_order(&adapter, "verified-user", prepared)
            .await.expect("approved order should submit");
        assert_eq!(receipt.broker_receipt.status, "accepted");
        assert_eq!(submit_calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn selected_account_preflight_fails_closed_without_idempotency_or_authoritative_lookup() {
        let submit_calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let registry = BrokerRegistry::default();
        registry.register(std::sync::Arc::new(MockAdapter {
            submit_calls: submit_calls.clone(),
            idempotency_supported: false,
        wide_spread: false,
        })).unwrap();
        let result = preflight_selected_orders(
            &registry,
            "verified-user",
            &PortfolioRiskPolicy::default(),
            vec![selected_order("account-a")],
        ).await;
        assert!(matches!(result, Err(ContractError::Unsupported(_))));
        assert_eq!(submit_calls.load(std::sync::atomic::Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn selected_account_preflight_checks_every_account_without_submitting() {
        let submit_calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let registry = BrokerRegistry::default();
        registry.register(std::sync::Arc::new(MockAdapter { submit_calls: submit_calls.clone(), idempotency_supported: true, wide_spread: false })).unwrap();
        let prepared = preflight_selected_orders(
            &registry,
            "verified-user",
            &PortfolioRiskPolicy::default(),
            vec![selected_order("account-a"), selected_order("account-b")],
        ).await.unwrap();
        assert_eq!(prepared.len(), 2);
        assert_eq!(submit_calls.load(std::sync::atomic::Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn broker_margin_shortfall_does_not_change_the_default_optional_preflight() {
        assert!(!local_margin_preflight_enabled());
        let submit_calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let registry = BrokerRegistry::default();
        registry.register(std::sync::Arc::new(MockAdapter { submit_calls: submit_calls.clone(), idempotency_supported: true, wide_spread: false })).unwrap();
        let result = preflight_selected_orders(
            &registry,
            "verified-user",
            &PortfolioRiskPolicy::default(),
            vec![selected_order("account-a"), selected_order("margin-short")],
        ).await;
        assert!(result.is_ok());
        assert_eq!(submit_calls.load(std::sync::atomic::Ordering::SeqCst), 0);
    }

    #[test]
    fn local_margin_preflight_flag_accepts_only_explicit_true_values() {
        assert!(!parse_local_margin_preflight_enabled(None));
        assert!(parse_local_margin_preflight_enabled(Some("true")));
        assert!(parse_local_margin_preflight_enabled(Some("1")));
        assert!(parse_local_margin_preflight_enabled(Some(" YES ")));
        assert!(!parse_local_margin_preflight_enabled(Some("false")));
    }

    #[tokio::test]
    async fn one_failed_selected_account_invalidates_the_complete_preflight_set() {
        let submit_calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let registry = BrokerRegistry::default();
        registry.register(std::sync::Arc::new(MockAdapter { submit_calls: submit_calls.clone(), idempotency_supported: true, wide_spread: false })).unwrap();
        let result = preflight_selected_orders(
            &registry,
            "verified-user",
            &PortfolioRiskPolicy::default(),
            vec![selected_order("account-a"), selected_order("unhealthy"), selected_order("disabled")],
        ).await;
        assert!(result.is_err());
        assert_eq!(submit_calls.load(std::sync::atomic::Ordering::SeqCst), 0);
    }

    #[test]
    fn broker_registry_fails_closed_for_unconfigured_selection() {
        let registry = BrokerRegistry::default();
        assert!(registry.resolve("   ").is_err());
        assert!(registry.resolve("selected-broker").is_err());
        assert!(registry.configured_brokers().unwrap().is_empty());
    }

    #[test]
    fn broker_capabilities_gate_order_types_and_protective_orders() {
        let order = NormalizedOrder {
            client_order_id: "capability-order".into(), account_id: "acct".into(),
            instrument_id: "instrument".into(), side: OrderSide::Buy, order_type: OrderType::Market,
            quantity: d("1"), limit_price: None, stop_price: Some(d("90")), time_in_force: None,
            reduce_only: false,
        };
        let capabilities = BrokerCapabilities {
            market_orders: true, limit_orders: false, stop_orders: false, stop_limit_orders: false,
            native_protective_orders: true, amend_orders: false, cancel_orders: true,
            fractional_quantity: false, streaming_execution_reports: false,
            position_inventory: false, close_positions: false, partial_close_positions: false,
            position_protection: false, execution_history: false, commission_schedule: false,
            order_reconciliation: false, position_reconciliation: false, financing_costs: false, account_discovery: false, account_snapshots: false, instrument_discovery: false, instrument_specifications: false, internal_account_transfers: false, wallet_to_broker_funding: false, broker_to_wallet_withdrawals: false,
        };
        assert!(validate_capabilities(&order, &capabilities, true).is_ok());
        let mut unsupported = order.clone();
        unsupported.order_type = OrderType::Limit;
        assert!(validate_capabilities(&unsupported, &capabilities, true).is_err());
        let mut no_protection = capabilities;
        no_protection.native_protective_orders = false;
        assert!(validate_capabilities(&order, &no_protection, true).is_err());
    }

    #[test]
    fn limit_and_stop_prices_must_follow_the_instrument_tick() {
        let mut spec = instrument(AssetClass::Equity, "ABC", "1", "1");
        spec.tick_size = d("0.05");
        let mut order = NormalizedOrder {
            client_order_id: "tick-order-1".into(), account_id: "acct".into(),
            instrument_id: spec.instrument_id.clone(), side: OrderSide::Buy,
            order_type: OrderType::Limit, quantity: d("1"), limit_price: Some(d("100.05")),
            stop_price: None, time_in_force: None, reduce_only: false,
        };
        assert!(order.validate(&spec).is_ok());
        order.limit_price = Some(d("100.03"));
        assert!(order.validate(&spec).is_err());
    }

    #[test]
    fn normalized_order_checks_instrument_identity_and_type_requirements() {
        let spec = instrument(AssetClass::Equity, "AAPL", "1", "1");
        let order = NormalizedOrder {
            client_order_id: "qoin-unique-1".into(), account_id: "acct".into(),
            instrument_id: spec.instrument_id.clone(), side: OrderSide::Buy,
            order_type: OrderType::Limit, quantity: d("1"), limit_price: Some(d("190")),
            stop_price: None, time_in_force: Some("day".into()), reduce_only: false,
        };
        assert!(order.validate(&spec).is_ok());
    }

    #[test]
    fn provider_financial_method_metadata_is_validated_and_unique() {
        let method = BrokerFinancialMethod {
            method_id: "bank_transfer".into(),
            display_name: "Bank transfer".into(),
            currency: "USD".into(),
            minimum_amount: Some(d("10")),
            maximum_amount: Some(d("1000")),
            requires_manual_completion: true,
        };
        assert!(validate_financial_methods(std::slice::from_ref(&method)).is_ok());
        assert!(validate_financial_methods(&[method.clone(), method.clone()]).is_err());

        let mut invalid_currency = method.clone();
        invalid_currency.currency = "usd".into();
        assert!(invalid_currency.validate().is_err());

        let mut invalid_range = method;
        invalid_range.minimum_amount = Some(d("1001"));
        assert!(invalid_range.validate().is_err());
    }

}

#[cfg(test)]
mod normalized_order_state_tests {
    use super::*;

    fn receipt(status: &str, raw_status: Option<&str>) -> BrokerOrderReceipt {
        BrokerOrderReceipt {
            broker_id: "mock".into(),
            account_id: "account-a".into(),
            client_order_id: "client-order".into(),
            broker_order_id: "provider-order".into(),
            status: status.into(),
            accepted_at_ms: 1_700_000_000_000,
            raw_status: raw_status.map(str::to_owned),
        }
    }

    #[test]
    fn explicit_provider_order_states_are_distinguished() {
        assert_eq!(receipt("accepted", None).normalized_state(), BrokerOrderState::Accepted);
        assert_eq!(receipt("pending", None).normalized_state(), BrokerOrderState::Pending);
        assert_eq!(receipt("partially_filled", None).normalized_state(), BrokerOrderState::PartiallyFilled);
        assert_eq!(receipt("cancelled", None).normalized_state(), BrokerOrderState::Cancelled);
        assert_eq!(receipt("canceled", None).normalized_state(), BrokerOrderState::Cancelled);
        assert_eq!(receipt("expired", None).normalized_state(), BrokerOrderState::Expired);
        assert_eq!(receipt("rejected", None).normalized_state(), BrokerOrderState::Rejected);
        assert_eq!(receipt("confirmed", None).normalized_state(), BrokerOrderState::Filled);
        assert_eq!(receipt("filled", None).normalized_state(), BrokerOrderState::Filled);
    }

    #[test]
    fn unknown_or_cancel_requested_receipts_never_become_terminal() {
        let unknown = receipt("", None);
        assert_eq!(unknown.normalized_state(), BrokerOrderState::Unknown);
        assert!(!unknown.is_terminal());
        let unfamiliar = receipt("provider_done_maybe", None);
        assert_eq!(unfamiliar.normalized_state(), BrokerOrderState::Unknown);
        assert!(!unfamiliar.is_terminal());
        let cancelling = receipt("cancel_requested", None);
        assert_eq!(cancelling.normalized_state(), BrokerOrderState::Pending);
        assert!(!cancelling.is_terminal());
    }

    #[test]
    fn raw_status_never_promotes_an_unknown_canonical_status_to_terminal() {
        assert_eq!(receipt("pending", Some("filled")).normalized_state(), BrokerOrderState::Pending);
        assert_eq!(receipt("provider_unknown", Some("cancelled")).normalized_state(), BrokerOrderState::Unknown);
        assert!(!receipt("provider_unknown", Some("cancelled")).is_terminal());
    }
}

