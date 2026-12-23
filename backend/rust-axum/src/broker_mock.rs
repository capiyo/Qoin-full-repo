//! Deterministic four-provider mock registry for broker-neutral adapter development.
//!
//! This module is deliberately separate from the production registry. It uses
//! synthetic account, quote, margin and order data and must never be registered
//! in a live execution deployment.

use crate::broker_contract::{
    AssetClass, BrokerAccountSnapshot, BrokerAdapter, BrokerCapabilities,
    BrokerOrderReceipt, BrokerQuote, BrokerRegistry, ContractError, InstrumentSpec,
    NormalizedOrder, QuantityUnit,
};
use async_trait::async_trait;
use rust_decimal::Decimal;
use std::{collections::HashMap, sync::{Arc, Mutex}, time::{SystemTime, UNIX_EPOCH}};

#[derive(Clone)]
struct MockProviderConfig {
    id: &'static str,
    venue: &'static str,
    symbol: &'static str,
    asset_class: AssetClass,
    base_currency: Option<&'static str>,
    quote_currency: &'static str,
    quantity_unit: QuantityUnit,
    contract_multiplier: &'static str,
    tick_size: &'static str,
    quantity_step: &'static str,
    minimum_quantity: &'static str,
    price: &'static str,
    quote_age_ms: i64,
    account_snapshot_fails: bool,
    account_healthy: bool,
}

struct MockOrder {
    owner_uid: String,
    receipt: BrokerOrderReceipt,
}

struct MockProvider {
    config: MockProviderConfig,
    orders: Mutex<HashMap<String, MockOrder>>,
}

impl MockProvider {
    fn new(config: MockProviderConfig) -> Self {
        Self { config, orders: Mutex::new(HashMap::new()) }
    }

    fn decimal(value: &str) -> Result<Decimal, ContractError> {
        value.parse::<Decimal>()
            .map_err(|_| ContractError::Broker("invalid static mock decimal fixture".into()))
    }

    fn timestamp_ms() -> Result<i64, ContractError> {
        let elapsed = SystemTime::now().duration_since(UNIX_EPOCH)
            .map_err(|_| ContractError::Broker("system clock is before Unix epoch".into()))?;
        i64::try_from(elapsed.as_millis())
            .map_err(|_| ContractError::Broker("mock timestamp overflow".into()))
    }

    fn validate_identity(&self, owner_uid: &str, account_id: &str) -> Result<(), ContractError> {
        if owner_uid.trim().is_empty() || account_id.trim().is_empty() {
            return Err(ContractError::InvalidAccount("mock owner and account IDs are required".into()));
        }
        Ok(())
    }

    fn receipt_for<'a>(orders: &'a HashMap<String, MockOrder>, broker_order_id: &str, owner_uid: &str, account_id: &str) -> Result<&'a MockOrder, ContractError> {
        orders.values().find(|entry| {
            entry.owner_uid == owner_uid
                && entry.receipt.account_id == account_id
                && entry.receipt.broker_order_id == broker_order_id
        }).ok_or_else(|| ContractError::Unsupported("mock order was not found for this owner and account".into()))
    }
}

#[async_trait]
impl BrokerAdapter for MockProvider {
    fn broker_id(&self) -> &'static str { self.config.id }

    async fn capabilities(&self, owner_uid: &str, account_id: &str, _instrument_id: &str) -> Result<BrokerCapabilities, ContractError> {
        self.validate_identity(owner_uid, account_id)?;
        Ok(BrokerCapabilities {
            market_orders: true,
            limit_orders: true,
            stop_orders: true,
            stop_limit_orders: true,
            native_protective_orders: true,
            amend_orders: false,
            cancel_orders: true,
            fractional_quantity: self.config.quantity_step != "1",
            streaming_execution_reports: false,
            position_inventory: false, close_positions: false, partial_close_positions: false,
            position_protection: false, execution_history: false, commission_schedule: false,
            order_reconciliation: false, position_reconciliation: false, financing_costs: false, account_discovery: false, account_snapshots: false, instrument_discovery: false, instrument_specifications: false, internal_account_transfers: false, wallet_to_broker_funding: false, broker_to_wallet_withdrawals: false,
        })
    }

    async fn account_snapshot(&self, owner_uid: &str, account_id: &str) -> Result<BrokerAccountSnapshot, ContractError> {
        self.validate_identity(owner_uid, account_id)?;
        if self.config.account_snapshot_fails {
            return Err(ContractError::Broker("mock account API unavailable".into()));
        }
        Ok(BrokerAccountSnapshot {
            broker_id: self.config.id.into(),
            account_id: account_id.into(),
            account_currency: self.config.quote_currency.into(),
            balance: Some(Self::decimal("100000")?),
            account_healthy: self.config.account_healthy,
            trading_enabled: true,
            equity: Self::decimal("100000")?,
            available_margin: Self::decimal("80000")?,
            gross_exposure: Decimal::ZERO,
            daily_realized_pnl: Decimal::ZERO,
            daily_unrealized_pnl: Decimal::ZERO,
            open_positions: 0,
            pending_orders: 0,
            observed_at_ms: Self::timestamp_ms()?,
        })
    }

    async fn instrument_spec(&self, owner_uid: &str, account_id: &str, instrument_id: &str) -> Result<InstrumentSpec, ContractError> {
        self.validate_identity(owner_uid, account_id)?;
        let spec = InstrumentSpec {
            instrument_id: instrument_id.into(),
            broker_id: self.config.id.into(),
            venue_id: self.config.venue.into(),
            broker_symbol: self.config.symbol.into(),
            asset_class: self.config.asset_class,
            base_currency: self.config.base_currency.map(str::to_owned),
            quote_currency: self.config.quote_currency.into(),
            settlement_currency: self.config.quote_currency.into(),
            quantity_unit: self.config.quantity_unit,
            contract_multiplier: Self::decimal(self.config.contract_multiplier)?,
            tick_size: Self::decimal(self.config.tick_size)?,
            quantity_step: Self::decimal(self.config.quantity_step)?,
            minimum_quantity: Self::decimal(self.config.minimum_quantity)?,
            minimum_notional: None,
            price_currency_to_account_rate: Decimal::ONE,
            conversion_rate_observed_at_ms: Self::timestamp_ms()?,
            derivative_definition: None,
        };
        spec.validate()?;
        Ok(spec)
    }

    async fn latest_quote(&self, owner_uid: &str, account_id: &str, instrument_id: &str) -> Result<BrokerQuote, ContractError> {
        self.validate_identity(owner_uid, account_id)?;
        let mid = Self::decimal(self.config.price)?;
        let spread = if self.config.asset_class == AssetClass::Forex {
            Self::decimal("0.00002")?
        } else {
            Self::decimal("0.02")?
        };
        Ok(BrokerQuote {
            broker_id: self.config.id.into(),
            account_id: account_id.into(),
            instrument_id: instrument_id.into(),
            bid: mid.checked_sub(spread).ok_or_else(|| ContractError::Broker("mock bid arithmetic failed".into()))?,
            ask: mid.checked_add(spread).ok_or_else(|| ContractError::Broker("mock ask arithmetic failed".into()))?,
            observed_at_ms: Self::timestamp_ms()?.saturating_sub(self.config.quote_age_ms),
        })
    }

    async fn required_margin_account_currency(&self, owner_uid: &str, order: &NormalizedOrder, reference_price: Decimal) -> Result<Decimal, ContractError> {
        self.validate_identity(owner_uid, &order.account_id)?;
        if reference_price <= Decimal::ZERO || order.quantity <= Decimal::ZERO {
            return Err(ContractError::InvalidOrder("mock margin inputs must be positive".into()));
        }
        let multiplier = Self::decimal(self.config.contract_multiplier)?;
        order.quantity.checked_mul(reference_price)
            .and_then(|value| value.checked_mul(multiplier))
            .and_then(|value| value.checked_mul(Decimal::new(1, 1)))
            .ok_or_else(|| ContractError::InvalidOrder("mock margin arithmetic overflow".into()))
    }

    async fn submit_order(&self, owner_uid: &str, order: NormalizedOrder, protective_stop_price: Option<Decimal>) -> Result<BrokerOrderReceipt, ContractError> {
        self.validate_identity(owner_uid, &order.account_id)?;
        if !order.reduce_only && protective_stop_price.is_none() {
            return Err(ContractError::Unsupported("mock opening orders require an attached protective stop".into()));
        }
        let mut orders = self.orders.lock()
            .map_err(|_| ContractError::Broker("mock order store lock is poisoned".into()))?;
        if let Some(existing) = orders.get(&order.client_order_id) {
            if existing.owner_uid == owner_uid && existing.receipt.account_id == order.account_id {
                return Ok(existing.receipt.clone());
            }
            return Err(ContractError::Broker("mock client order ID is already owned by another account".into()));
        }
        let receipt = BrokerOrderReceipt {
            broker_id: self.config.id.into(),
            account_id: order.account_id,
            client_order_id: order.client_order_id.clone(),
            broker_order_id: format!("{}-mock-{}", self.config.id, order.client_order_id),
            status: "accepted".into(),
            accepted_at_ms: Self::timestamp_ms()?,
            raw_status: Some("SIMULATED_ACCEPTED".into()),
        };
        orders.insert(order.client_order_id, MockOrder { owner_uid: owner_uid.into(), receipt: receipt.clone() });
        Ok(receipt)
    }

    async fn find_order_by_client_order_id(&self, owner_uid: &str, account_id: &str, client_order_id: &str) -> Result<Option<BrokerOrderReceipt>, ContractError> {
        self.validate_identity(owner_uid, account_id)?;
        let orders = self.orders.lock()
            .map_err(|_| ContractError::Broker("mock order store lock is poisoned".into()))?;
        Ok(orders.get(client_order_id)
            .filter(|entry| entry.owner_uid == owner_uid && entry.receipt.account_id == account_id)
            .map(|entry| entry.receipt.clone()))
    }

    async fn order_status(&self, owner_uid: &str, account_id: &str, broker_order_id: &str) -> Result<BrokerOrderReceipt, ContractError> {
        self.validate_identity(owner_uid, account_id)?;
        let orders = self.orders.lock()
            .map_err(|_| ContractError::Broker("mock order store lock is poisoned".into()))?;
        Ok(Self::receipt_for(&orders, broker_order_id, owner_uid, account_id)?.receipt.clone())
    }

    async fn cancel_order(&self, owner_uid: &str, account_id: &str, broker_order_id: &str) -> Result<BrokerOrderReceipt, ContractError> {
        self.validate_identity(owner_uid, account_id)?;
        let mut orders = self.orders.lock()
            .map_err(|_| ContractError::Broker("mock order store lock is poisoned".into()))?;
        let entry = orders.values_mut().find(|entry| {
            entry.owner_uid == owner_uid
                && entry.receipt.account_id == account_id
                && entry.receipt.broker_order_id == broker_order_id
        }).ok_or_else(|| ContractError::Unsupported("mock order was not found for this owner and account".into()))?;
        entry.receipt.status = "cancelled".into();
        entry.receipt.raw_status = Some("SIMULATED_CANCELLED".into());
        Ok(entry.receipt.clone())
    }
}

/// Six synthetic providers exercise different adapter conventions while
/// sharing exactly the same normalized Qoin contract. Never use for live orders.
pub fn mock_registry() -> Result<BrokerRegistry, ContractError> {
    let registry = BrokerRegistry::default();
    let providers = [
        MockProviderConfig {
            id: "interactive_brokers_mock", venue: "NASDAQ", symbol: "AAPL",
            asset_class: AssetClass::Equity, base_currency: Some("USD"), quote_currency: "USD",
            quantity_unit: QuantityUnit::Shares, contract_multiplier: "1",
            tick_size: "0.01", quantity_step: "1", minimum_quantity: "1", price: "190", quote_age_ms: 0, account_snapshot_fails: false, account_healthy: true,
        },
        MockProviderConfig {
            id: "alpaca_mock", venue: "NASDAQ", symbol: "AAPL",
            asset_class: AssetClass::Equity, base_currency: Some("USD"), quote_currency: "USD",
            quantity_unit: QuantityUnit::Shares, contract_multiplier: "1",
            tick_size: "0.01", quantity_step: "0.001", minimum_quantity: "0.001", price: "190", quote_age_ms: 0, account_snapshot_fails: false, account_healthy: true,
        },
        MockProviderConfig {
            id: "pepperstone_mock", venue: "OTC_FX", symbol: "EURUSD",
            asset_class: AssetClass::Forex, base_currency: Some("EUR"), quote_currency: "USD",
            quantity_unit: QuantityUnit::Lots, contract_multiplier: "100000",
            tick_size: "0.00001", quantity_step: "0.01", minimum_quantity: "0.01", price: "1.08", quote_age_ms: 0, account_snapshot_fails: false, account_healthy: true,
        },
        MockProviderConfig {
            id: "pepperstone_stale_mock", venue: "OTC_FX", symbol: "EURUSD",
            asset_class: AssetClass::Forex, base_currency: Some("EUR"), quote_currency: "USD",
            quantity_unit: QuantityUnit::Lots, contract_multiplier: "100000",
            tick_size: "0.00001", quantity_step: "0.01", minimum_quantity: "0.01", price: "1.08",
            quote_age_ms: 6_001, account_snapshot_fails: false, account_healthy: true,
        },
        MockProviderConfig {
            id: "account_failure_mock", venue: "OTC_FX", symbol: "EURUSD",
            asset_class: AssetClass::Forex, base_currency: Some("EUR"), quote_currency: "USD",
            quantity_unit: QuantityUnit::Lots, contract_multiplier: "100000",
            tick_size: "0.00001", quantity_step: "0.01", minimum_quantity: "0.01", price: "1.08",
            quote_age_ms: 0, account_snapshot_fails: true, account_healthy: true,
        },
        MockProviderConfig {
            id: "oanda_mock", venue: "OANDA_FX", symbol: "EUR_USD",
            asset_class: AssetClass::Forex, base_currency: Some("EUR"), quote_currency: "USD",
            quantity_unit: QuantityUnit::BaseUnits, contract_multiplier: "1",
            tick_size: "0.00001", quantity_step: "1", minimum_quantity: "1", price: "1.08", quote_age_ms: 0, account_snapshot_fails: false, account_healthy: true,
        },
    ];
    for config in providers {
        registry.register(Arc::new(MockProvider::new(config)))?;
    }
    Ok(registry)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mock_registry_exposes_six_distinct_providers_and_never_changes_live_registry() {
        let registry = mock_registry().expect("mock registry");
        assert_eq!(registry.configured_brokers().expect("mock provider IDs"), vec![
            "account_failure_mock", "alpaca_mock", "interactive_brokers_mock",
            "oanda_mock", "pepperstone_mock", "pepperstone_stale_mock",
        ]);
        let unconfigured = BrokerRegistry::default();
        let configured = unconfigured.configured_brokers().expect("unconfigured registry");
        assert!(configured.is_empty());
        assert!(!configured.iter().any(|broker| matches!(broker.as_str(), "binance_usdm" | "exness" | "alpaca")));
        // Static descriptors and concrete adapters never certify live execution
        // conformance. An unconfigured registry remains empty and every provider
        // remains blocked until owner-scoped conformance evidence is persisted.
        assert!(crate::providers::descriptor("binance_usdm").is_some_and(|provider| !provider.live_ready));
        assert!(crate::providers::descriptor("exness").is_some_and(|provider| !provider.live_ready));
        assert!(crate::providers::descriptor("alpaca").is_some_and(|provider| !provider.live_ready));
    }

    #[tokio::test]
    async fn mock_providers_return_normalized_instruments_and_fresh_quotes() {
        let registry = mock_registry().expect("mock registry");
        for id in ["interactive_brokers_mock", "alpaca_mock", "pepperstone_mock", "oanda_mock"] {
            let adapter = registry.resolve(id).expect("mock adapter");
            let spec = adapter.instrument_spec("test-owner", "demo-account", "QOIN:DEMO").await.expect("mock spec");
            let quote = adapter.latest_quote("test-owner", "demo-account", "QOIN:DEMO").await.expect("mock quote");
            assert_eq!(spec.broker_id, id);
            assert_eq!(quote.broker_id, id);
            assert!(quote.ask >= quote.bid);
            spec.validate().expect("valid normalized spec");
        }
    }

    #[tokio::test]
    async fn stale_fx_fixture_is_stale_and_account_failure_fixture_fails_closed() {
        let registry = mock_registry().expect("mock registry");
        let stale = registry.resolve("pepperstone_stale_mock").expect("stale FX fixture");
        let quote = stale.latest_quote("test-owner", "demo-account", "FX:EURUSD").await.expect("stale quote fixture");
        let age = chrono::Utc::now().timestamp_millis().saturating_sub(quote.observed_at_ms);
        assert!(age > 5_000);

        let failing = registry.resolve("account_failure_mock").expect("account failure fixture");
        assert!(failing.account_snapshot("test-owner", "demo-account").await.is_err());
    }

    #[tokio::test]
    async fn mock_orders_support_idempotent_submit_lookup_status_and_cancel() {
        let registry = mock_registry().expect("mock registry");
        let adapter = registry.resolve("pepperstone_mock").expect("Pepperstone mock");
        let order = NormalizedOrder {
            client_order_id: "mock-client-order-001".into(),
            account_id: "demo-account".into(),
            instrument_id: "QOIN:EURUSD".into(),
            side: crate::broker_contract::OrderSide::Buy,
            order_type: crate::broker_contract::OrderType::Market,
            quantity: MockProvider::decimal("0.01").expect("quantity"),
            limit_price: None,
            stop_price: None,
            time_in_force: Some("GTC".into()),
            reduce_only: false,
        };
        let first = adapter.submit_order("test-owner", order.clone(), Some(MockProvider::decimal("1.07").expect("stop")))
            .await.expect("simulated submit");
        let repeated = adapter.submit_order("test-owner", order, Some(MockProvider::decimal("1.07").expect("stop")))
            .await.expect("idempotent simulated submit");
        assert_eq!(first, repeated);
        let found = crate::broker_contract::lookup_order_by_client_order_id(
            adapter.as_ref(), "test-owner", "demo-account", "mock-client-order-001",
        ).await.expect("client order lookup").expect("order exists");
        assert_eq!(found, first);
        let cancelled = adapter.cancel_order("test-owner", "demo-account", &first.broker_order_id)
            .await.expect("simulated cancel");
        assert_eq!(cancelled.status, "cancelled");
        let status = adapter.order_status("test-owner", "demo-account", &first.broker_order_id)
            .await.expect("simulated status");
        assert_eq!(status.status, "cancelled");
        assert!(crate::broker_contract::lookup_order_by_client_order_id(
            adapter.as_ref(), "another-owner", "demo-account", "mock-client-order-001",
        ).await.is_ok_and(|result| result.is_none()));
    }
    #[tokio::test]
    async fn two_neutral_accounts_on_different_mock_providers_receive_their_own_orders() {
        let registry = mock_registry().expect("mock registry");
        let equity = registry.resolve("interactive_brokers_mock").expect("equity mock");
        let forex = registry.resolve("oanda_mock").expect("forex mock");
        let equity_order = NormalizedOrder {
            client_order_id: "multi-provider-equity-001".into(),
            account_id: "equity-account".into(),
            instrument_id: "NASDAQ:AAPL".into(),
            side: crate::broker_contract::OrderSide::Buy,
            order_type: crate::broker_contract::OrderType::Market,
            quantity: Decimal::ONE,
            limit_price: None,
            stop_price: Some(Decimal::from(180)),
            time_in_force: None,
            reduce_only: false,
        };
        let forex_order = NormalizedOrder {
            client_order_id: "multi-provider-forex-001".into(),
            account_id: "forex-account".into(),
            instrument_id: "FX:EURUSD".into(),
            side: crate::broker_contract::OrderSide::Sell,
            order_type: crate::broker_contract::OrderType::Market,
            quantity: Decimal::from(1_000),
            limit_price: None,
            stop_price: Some(Decimal::new(110, 2)),
            time_in_force: None,
            reduce_only: false,
        };
        let equity_receipt = equity.submit_order("owner-a", equity_order.clone(), Some(Decimal::from(180))).await.expect("equity mock submit");
        let forex_receipt = forex.submit_order("owner-a", forex_order.clone(), Some(Decimal::new(110, 2))).await.expect("forex mock submit");
        assert_eq!(equity_receipt.broker_id, "interactive_brokers_mock");
        assert_eq!(equity_receipt.account_id, "equity-account");
        assert_eq!(equity_receipt.client_order_id, equity_order.client_order_id);
        assert_eq!(forex_receipt.broker_id, "oanda_mock");
        assert_eq!(forex_receipt.account_id, "forex-account");
        assert_eq!(forex_receipt.client_order_id, forex_order.client_order_id);
        assert_ne!(equity_receipt.broker_order_id, forex_receipt.broker_order_id);
    }

}
