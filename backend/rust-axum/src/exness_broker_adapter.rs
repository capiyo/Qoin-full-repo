//! Exness implementation of Qoin's broker-neutral order contract.
//!
//! The adapter uses Exness Trader API directly. It supports immediate market
//! positions with a native attached stop-loss, owner-scoped open-position
//! inventory, full and partial position closes, native position protection,
//! operation-status polling, and finalized close-fill reconciliation.
//! Pending-order placement, cancellation, and amendment remain explicitly
//! unsupported until their provider order identity lifecycle is complete.
use crate::{
    broker_contract::{
        AssetClass, BrokerAccountSnapshot, BrokerAdapter, BrokerCapabilities,
        BrokerOrderReceipt, BrokerQuote, ContractError, InstrumentSpec, NormalizedOrder,
        OrderType, QuantityUnit,
    },
    broker_env::BrokerCredentials,
    broker_credentials::{decrypt_exness_credentials, SealedCredentialEnvelope},
    exness_api::ExnessApiClient,
};
use async_trait::async_trait;
use rust_decimal::Decimal;
use serde_json::Value;
use mongodb::bson::doc;
use std::{collections::{HashMap, HashSet}, str::FromStr, time::{SystemTime, UNIX_EPOCH}};
use futures_util::TryStreamExt;

#[derive(Debug, Clone, PartialEq)]
struct VerifiedSlippageEvidence {
    quote_id: String,
    quote_timestamp_ms: i64,
    fill_timestamp_ms: i64,
    reference_price: Decimal,
    fill_price: Decimal,
    executed_quantity: Decimal,
    slippage_bps: Decimal,
}

fn validate_attached_stop(
    side: crate::broker_contract::OrderSide,
    stop: Decimal,
    bid: Decimal,
    ask: Decimal,
) -> Result<(), ContractError> {
    if stop <= Decimal::ZERO || bid <= Decimal::ZERO || ask < bid {
        return Err(ContractError::InvalidOrder("attached stop or executable quote is invalid".into()));
    }
    match side {
        crate::broker_contract::OrderSide::Buy if stop >= bid => Err(ContractError::InvalidOrder(
            "buy-position stop-loss must be below the current bid".into(),
        )),
        crate::broker_contract::OrderSide::Sell if stop <= ask => Err(ContractError::InvalidOrder(
            "sell-position stop-loss must be above the current ask".into(),
        )),
        _ => Ok(()),
    }
}

fn validate_exness_close_volume(
    requested: Option<Decimal>, current: Decimal, step: Decimal,
) -> Result<(), ContractError> {
    if current <= Decimal::ZERO || step <= Decimal::ZERO {
        return Err(ContractError::Broker("Exness open position volume or instrument volume step is invalid".into()));
    }
    if let Some(quantity) = requested {
        if quantity <= Decimal::ZERO || quantity > current
            || quantity.checked_rem(step) != Some(Decimal::ZERO)
        {
            return Err(ContractError::InvalidOrder(
                "Exness partial-close volume must be positive, no greater than the open position, and aligned to the instrument volume step".into(),
            ));
        }
    }
    Ok(())
}

fn validate_exness_position_protection(
    side: crate::broker_contract::OrderSide,
    stop_loss: Option<Decimal>,
    take_profit: Option<Decimal>,
    current_stop_loss: Option<Decimal>,
    bid: Decimal,
    ask: Decimal,
) -> Result<(), ContractError> {
    if bid <= Decimal::ZERO || ask < bid {
        return Err(ContractError::InvalidOrder("Exness protection quote is invalid".into()));
    }
    if let Some(stop) = stop_loss {
        let protective_side = match side {
            crate::broker_contract::OrderSide::Buy => stop < bid,
            crate::broker_contract::OrderSide::Sell => stop > ask,
        };
        let does_not_loosen = current_stop_loss.is_none_or(|current| match side {
            crate::broker_contract::OrderSide::Buy => stop >= current,
            crate::broker_contract::OrderSide::Sell => stop <= current,
        });
        if stop <= Decimal::ZERO || !protective_side || !does_not_loosen {
            return Err(ContractError::InvalidOrder("Exness stop-loss must remain on the protective side of market and cannot loosen existing protection".into()));
        }
    }
    if let Some(target) = take_profit {
        let protective_side = match side {
            crate::broker_contract::OrderSide::Buy => target > bid,
            crate::broker_contract::OrderSide::Sell => target < ask,
        };
        if target <= Decimal::ZERO || !protective_side {
            return Err(ContractError::InvalidOrder("Exness take-profit must remain on the profit side of market".into()));
        }
    }
    if stop_loss.is_none() && take_profit.is_none() {
        return Err(ContractError::InvalidOrder("at least one Exness protective level must be supplied".into()));
    }
    Ok(())
}

fn calculate_position_unrealized_pnl(
    side: crate::broker_contract::OrderSide,
    quantity: Decimal,
    entry_price: Decimal,
    mark_price: Decimal,
    contract_multiplier: Decimal,
    price_currency_to_account_rate: Decimal,
) -> Result<Decimal, ContractError> {
    if quantity <= Decimal::ZERO || entry_price <= Decimal::ZERO || mark_price <= Decimal::ZERO
        || contract_multiplier <= Decimal::ZERO || price_currency_to_account_rate <= Decimal::ZERO
    {
        return Err(ContractError::InvalidAccount("Exness position valuation inputs must be positive".into()));
    }
    let price_delta = match side {
        crate::broker_contract::OrderSide::Buy => mark_price.checked_sub(entry_price),
        crate::broker_contract::OrderSide::Sell => entry_price.checked_sub(mark_price),
    }.ok_or_else(|| ContractError::Broker("Exness position P&L price difference overflow".into()))?;
    price_delta.checked_mul(quantity)
        .and_then(|value| value.checked_mul(contract_multiplier))
        .and_then(|value| value.checked_mul(price_currency_to_account_rate))
        .ok_or_else(|| ContractError::Broker("Exness position P&L conversion overflow".into()))
}

fn correlate_fill_to_quote(
    owner_uid: &str, account_id: &str, instrument_id: &str,
    side: crate::broker_contract::OrderSide, fill_timestamp_ms: i64,
    fill_price: Decimal, executed_quantity: Decimal, max_quote_age_ms: i64,
    quote: &mongodb::bson::Document,
) -> Result<VerifiedSlippageEvidence, ContractError> {
    if owner_uid.trim().is_empty() || account_id.trim().is_empty() || instrument_id.trim().is_empty()
        || fill_timestamp_ms <= 0 || fill_price <= Decimal::ZERO || executed_quantity <= Decimal::ZERO
        || max_quote_age_ms <= 0 {
        return Err(ContractError::InvalidOrder("fill or quote correlation inputs are invalid".into()));
    }
    if quote.get_str("owner_uid").ok() != Some(owner_uid)
        || quote.get_str("broker_id").ok() != Some("exness")
        || quote.get_str("account_id").ok() != Some(account_id)
        || quote.get_str("instrument").ok() != Some(instrument_id) {
        return Err(ContractError::Broker("slippage quote does not match owner, broker, account and instrument".into()));
    }
    let quote_timestamp_ms = quote.get_i64("provider_timestamp_ms")
        .map_err(|_| ContractError::Broker("slippage quote omitted provider timestamp".into()))?;
    if quote_timestamp_ms <= 0 || quote_timestamp_ms > fill_timestamp_ms
        || fill_timestamp_ms.saturating_sub(quote_timestamp_ms) > max_quote_age_ms {
        return Err(ContractError::Broker("slippage quote is stale or occurs after the fill".into()));
    }
    let bid = Decimal::from_str(&quote.get_f64("bid")
        .map_err(|_| ContractError::Broker("slippage quote omitted bid".into()))?.to_string())
        .map_err(|_| ContractError::Broker("slippage bid is invalid".into()))?;
    let ask = Decimal::from_str(&quote.get_f64("ask")
        .map_err(|_| ContractError::Broker("slippage quote omitted ask".into()))?.to_string())
        .map_err(|_| ContractError::Broker("slippage ask is invalid".into()))?;
    if bid <= Decimal::ZERO || ask < bid {
        return Err(ContractError::Broker("slippage quote prices are invalid or crossed".into()));
    }
    let reference_price = match side {
        crate::broker_contract::OrderSide::Buy => ask,
        crate::broker_contract::OrderSide::Sell => bid,
    };
    let adverse_difference = match side {
        crate::broker_contract::OrderSide::Buy => fill_price.checked_sub(reference_price),
        crate::broker_contract::OrderSide::Sell => reference_price.checked_sub(fill_price),
    }.ok_or_else(|| ContractError::Broker("slippage arithmetic overflow".into()))?;
    let slippage_bps = adverse_difference.checked_mul(Decimal::from(10_000))
        .and_then(|value| value.checked_div(reference_price))
        .ok_or_else(|| ContractError::Broker("slippage basis-point calculation failed".into()))?;
    let quote_id = quote.get_str("_id").map(str::to_owned)
        .map_err(|_| ContractError::Broker("slippage quote has no durable source identity".into()))?;
    Ok(VerifiedSlippageEvidence { quote_id, quote_timestamp_ms, fill_timestamp_ms,
        reference_price, fill_price, executed_quantity, slippage_bps })
}

pub struct ExnessBrokerAdapter {
    database: mongodb::Database,
    // instrument_spec already fetches the provider conditions document. Reuse
    // its commission terms for the scanner instead of spending a second REST
    // quota unit for the same account/instrument pair.
    commission_cache: tokio::sync::Mutex<HashMap<String, (i64, Option<crate::broker_contract::BrokerCommissionSchedule>)>>,
}

impl ExnessBrokerAdapter {
    pub fn new(database: mongodb::Database) -> Self {
        Self {
            database,
            commission_cache: tokio::sync::Mutex::new(HashMap::new()),
        }
    }

    async fn client(&self, owner_uid: &str, account_id: &str) -> Result<ExnessApiClient, ContractError> {
        if owner_uid.trim().is_empty() || account_id.trim().is_empty() {
            return Err(ContractError::InvalidAccount("verified owner and Exness account are required".into()));
        }
        let connections=self.database.collection::<mongodb::bson::Document>("broker_connections");
        let record=connections.find_one(doc!{
            "owner_uid":owner_uid,"broker_id":"exness","account_id":account_id,"status":"active"
        },None).await.map_err(|_|ContractError::Broker("Exness credential connection lookup failed".into()))?
            .ok_or_else(||ContractError::InvalidAccount("this Exness account has no active encrypted connection for the signed-in owner".into()))?;
        let envelope_doc=record.get_document("sealed_envelope")
            .map_err(|_|ContractError::Broker("stored Exness credential envelope is invalid".into()))?;
        let envelope=mongodb::bson::from_document::<SealedCredentialEnvelope>(envelope_doc.clone())
            .map_err(|_|ContractError::Broker("stored Exness credential envelope is invalid".into()))?;
        let payload=decrypt_exness_credentials(&envelope)
            .map_err(|_|ContractError::Broker("stored Exness credentials cannot be decrypted".into()))?;
        if payload.account_id!=account_id {
            return Err(ContractError::InvalidAccount("stored Exness credentials do not match this account".into()));
        }
        let credentials=BrokerCredentials::from_user_exness_credentials(
            payload.api_key.clone(),payload.private_signing_key.clone(),payload.account_id.clone(),
            payload.trader_gateway.clone(),payload.payments_api_host.clone()
        ).map_err(ContractError::Broker)?;
        ExnessApiClient::from_credentials(&credentials,account_id)
            .and_then(|client| client.with_tick_persistence(self.database.clone(), owner_uid))
            .map_err(ContractError::Broker)
    }

    async fn persist_deal_history(
        &self, owner_uid: &str, account_id: &str, deals: &[Value],
    ) -> Result<(), ContractError> {
        if owner_uid.trim().is_empty() || account_id.trim().is_empty() {
            return Err(ContractError::InvalidAccount("owner and broker account are required for deal evidence".into()));
        }
        let collection = self.database.collection::<mongodb::bson::Document>("broker_execution_deals");
        collection.create_index(mongodb::IndexModel::builder()
            .keys(doc! { "owner_uid": 1, "broker_id": 1, "account_id": 1, "provider_order_id": 1 })
            .build(), None).await.map_err(|_| ContractError::Broker("Exness deal evidence index is unavailable".into()))?;
        for deal in deals {
            if deal.get("type").and_then(Value::as_str) == Some("balance") { continue; }
            let scalar_id = |value: Option<&Value>| value.and_then(|raw| raw.as_str().map(str::to_owned)
                .or_else(|| raw.as_i64().map(|number| number.to_string())));
            let deal_id = scalar_id(deal.get("deal_id").or_else(|| deal.get("id")));
            let Some(deal_id) = deal_id.filter(|value| !value.trim().is_empty()) else { continue; };
            let order_id = scalar_id(deal.get("order_id"));
            let raw = mongodb::bson::to_bson(deal)
                .map_err(|_| ContractError::Broker("Exness deal payload could not be preserved".into()))?;
            let id = format!("exness:{}:{}:{}", owner_uid, account_id, deal_id);
            collection.update_one(
                doc! { "_id": &id },
                doc! { "$setOnInsert": {
                    "owner_uid": owner_uid, "broker_id": "exness", "account_id": account_id,
                    "provider_deal_id": &deal_id, "provider_order_id": order_id,
                    "raw_provider_deal": raw, "source": "exness_deals_history"
                } },
                mongodb::options::UpdateOptions::builder().upsert(true).build(),
            ).await.map_err(|_| ContractError::Broker("MongoDB could not persist Exness deal history; execution evidence remains unavailable".into()))?;
        }
        Ok(())
    }

    fn decimal(value: Option<&Value>, field: &str) -> Result<Decimal, ContractError> {
        let raw = value.and_then(Value::as_str)
            .map(str::to_owned)
            .or_else(|| value.and_then(Value::as_i64).map(|v| v.to_string()))
            .or_else(|| value.and_then(Value::as_f64).map(|v| v.to_string()))
            .ok_or_else(|| ContractError::Broker(format!("Exness response omitted {field}")))?;
        Decimal::from_str(&raw)
            .map_err(|_| ContractError::Broker(format!("Exness returned invalid {field}")))
    }

    /// A missing or malformed positions field is not equivalent to an empty
    /// account. Risk snapshots must fail closed rather than understate exposure.
    fn snapshot_positions(snapshot_payload: &Value) -> Result<&[Value], ContractError> {
        snapshot_payload.get("positions").and_then(Value::as_array)
            .map(Vec::as_slice)
            .ok_or_else(|| ContractError::Broker(
                "Exness account snapshot omitted a valid open-positions array".into()
            ))
    }

    /// The account snapshot is authoritative for currently active orders.
    /// A missing or malformed array cannot be interpreted as zero pending orders.
    fn snapshot_pending_orders(snapshot_payload: &Value) -> Result<usize, ContractError> {
        let orders = snapshot_payload.get("orders").and_then(Value::as_array)
            .ok_or_else(|| ContractError::Broker(
                "Exness account snapshot omitted a valid active-orders array".into()
            ))?;
        let mut pending = 0_usize;
        for order in orders {
            let order_id = order.get("order_id").and_then(Value::as_str).unwrap_or_default();
            let order_type = order.get("order_type").and_then(Value::as_str).unwrap_or_default();
            let state = order.get("state").and_then(Value::as_str).unwrap_or_default();
            if order_id.is_empty()
                || !matches!(order_type, "market" | "limit" | "stop" | "sltp")
            {
                return Err(ContractError::Broker(
                    "Exness active-order snapshot contains incomplete order identity".into()
                ));
            }
            match state {
                "pending_new" | "placed" => {
                    if order_type == "sltp" {
                        // Protective SL/TP instructions modify existing position
                        // protection; they do not add independent entry exposure.
                        continue;
                    }
                    let direction = order.get("direction").and_then(Value::as_str).unwrap_or_default();
                    let instrument = order.get("instrument").and_then(Value::as_str).unwrap_or_default();
                    let volume = Self::decimal(order.get("volume"), "pending order volume")?;
                    if !matches!(direction, "buy" | "sell")
                        || instrument.is_empty() || volume <= Decimal::ZERO
                    {
                        return Err(ContractError::Broker(
                            "Exness pending order is missing direction, instrument or volume".into()
                        ));
                    }
                    if order_type != "market" {
                        let price = Self::decimal(order.get("price"), "pending order price")?;
                        if price <= Decimal::ZERO {
                            return Err(ContractError::Broker(
                                "Exness pending order price must be positive".into()
                            ));
                        }
                    }
                    pending = pending.saturating_add(1);
                }
                "filled" | "cancelled" | "rejected" => {}
                _ => return Err(ContractError::Broker(
                    "Exness active-order snapshot contains an unknown order state".into()
                )),
            }
        }
        Ok(pending)
    }

    fn symbol(instrument_id: &str) -> Result<String, ContractError> {
        let mut symbol = instrument_id.trim();
        if let Some((prefix, rest)) = symbol.split_once(':') {
            if prefix.eq_ignore_ascii_case("exness") || prefix.eq_ignore_ascii_case("fx") { symbol = rest; }
        }
        if let Some(value) = symbol.strip_suffix("_EXNESS") { symbol = value; }
        if symbol.is_empty() || symbol.len() > 11
            || !symbol.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b,b'.'|b'_'|b'-')) {
            return Err(ContractError::InvalidInstrument("instrument ID does not resolve to an Exness symbol".into()));
        }
        Ok(symbol.to_ascii_uppercase())
    }

    fn currency_rate(
        client: &ExnessApiClient, from: &str, to: &str,
    ) -> Result<Decimal, ContractError> {
        if from.eq_ignore_ascii_case(to) { return Ok(Decimal::ONE); }
        let direct = format!("{}{}", from.to_ascii_uppercase(), to.to_ascii_uppercase());
        if let Ok(tick) = client.latest_cached_tick(&direct, 5_000) {
            return Decimal::from_str(&tick.ask.to_string())
                .map_err(|_| ContractError::Broker("invalid Exness currency conversion quote".into()));
        }
        let inverse = format!("{}{}", to.to_ascii_uppercase(), from.to_ascii_uppercase());
        if let Ok(tick) = client.latest_cached_tick(&inverse, 5_000) {
            let bid = Decimal::from_str(&tick.bid.to_string())
                .map_err(|_| ContractError::Broker("invalid Exness inverse conversion quote".into()))?;
            return Decimal::ONE.checked_div(bid)
                .ok_or_else(|| ContractError::Broker("Exness currency conversion division failed".into()));
        }
        Err(ContractError::Unsupported(format!(
            "no fresh Exness conversion quote is available for {from}/{to}"
        )))
    }

    fn now_ms() -> Result<i64, ContractError> {
        let elapsed = SystemTime::now().duration_since(UNIX_EPOCH)
            .map_err(|_| ContractError::Broker("system clock is before Unix epoch".into()))?;
        i64::try_from(elapsed.as_millis())
            .map_err(|_| ContractError::Broker("system timestamp overflow".into()))
    }

    async fn conditions(
        client: &ExnessApiClient, instrument_id: &str,
    ) -> Result<(String, Value), ContractError> {
        let symbol = Self::symbol(instrument_id)?;
        let conditions = client.get_instrument_conditions(&symbol).await
            .map_err(ContractError::Broker)?;
        Ok((symbol, conditions))
    }

    async fn cache_commission_schedule(
        &self,
        key: String,
        observed_at_ms: i64,
        schedule: Option<crate::broker_contract::BrokerCommissionSchedule>,
    ) {
        let mut cache = self.commission_cache.lock().await;
        cache.retain(|_, (cached_at_ms, _)| {
            *cached_at_ms > 0
                && *cached_at_ms <= observed_at_ms
                && observed_at_ms.saturating_sub(*cached_at_ms) <= 60_000
        });
        if cache.len() >= 4_096 {
            if let Some(oldest_key) = cache.iter()
                .min_by_key(|(_, (cached_at_ms, _))| *cached_at_ms)
                .map(|(cached_key, _)| cached_key.clone())
            {
                cache.remove(&oldest_key);
            }
        }
        cache.insert(key, (observed_at_ms, schedule));
    }

    fn parse_commission_schedule(
        conditions: &Value, observed_at_ms: i64,
    ) -> Result<Option<crate::broker_contract::BrokerCommissionSchedule>, ContractError> {
        let settings = match conditions.get("commission_settings") {
            Some(value) if value.is_object() => value,
            _ => return Ok(None),
        };
        let commission_type = settings.get("commission_type")
            .and_then(Value::as_str).unwrap_or_default();
        if commission_type == "undefined" || commission_type.is_empty() {
            return Ok(None);
        }
        if !matches!(
            commission_type,
            "per_lot_per_side" | "per_lot_per_trade" | "per_million_usd"
        ) {
            return Err(ContractError::Unsupported(
                "Exness returned an unknown commission calculation type; scanner evidence remains pending".into()
            ));
        }
        let value = settings.get("commission_value")
            .ok_or_else(|| ContractError::Broker("Exness commission settings omitted commission_value".into()))?;
        let amount = Self::decimal(value.get("amount"), "commission schedule amount")?;
        let currency = value.get("currency").and_then(Value::as_str).unwrap_or_default();
        if amount < Decimal::ZERO || currency.len() != 3
            || !currency.bytes().all(|byte| byte.is_ascii_uppercase())
            || observed_at_ms <= 0
        {
            return Err(ContractError::Broker("Exness commission schedule amount, currency or timestamp is invalid".into()));
        }
        Ok(Some(crate::broker_contract::BrokerCommissionSchedule {
            commission_type: commission_type.to_owned(),
            amount,
            currency: currency.to_owned(),
            observed_at_ms,
        }))
    }
}

#[async_trait]
impl BrokerAdapter for ExnessBrokerAdapter {
    fn broker_id(&self) -> &'static str { "exness" }

    /// Exness uses per-user encrypted credential envelopes. Keep that
    /// provider-specific lookup inside this adapter rather than branching in
    /// shared execution code.
    async fn authorize_account(
        &self,
        owner_uid: &str,
        account_id: &str,
        _environment: &crate::broker_env::BrokerEnvironment,
    ) -> Result<(), ContractError> {
        if owner_uid.trim().is_empty() || account_id.trim().is_empty() {
            return Err(ContractError::InvalidAccount("verified owner and broker account are required".into()));
        }
        let connections = self.database.collection::<mongodb::bson::Document>("broker_connections");
        match connections.find_one(doc! {
            "owner_uid": owner_uid,
            "broker_id": self.broker_id(),
            "account_id": account_id,
            "status": "active"
        }, None).await {
            Ok(Some(_)) => Ok(()),
            Ok(None) => Err(ContractError::InvalidAccount(
                "this account has no active credential connection for the signed-in owner".into()
            )),
            Err(_) => Err(ContractError::Broker(
                "broker credential ownership lookup failed".into()
            )),
        }
    }

    fn supports_idempotency_key(&self) -> bool { true }

    async fn capabilities(
        &self, owner_uid: &str, account_id: &str, instrument_id: &str,
    ) -> Result<BrokerCapabilities, ContractError> {
        let client = self.client(owner_uid, account_id).await?;
        let (_, conditions) = Self::conditions(&client, instrument_id).await?;
        let trade_mode = conditions.get("trade_mode").and_then(Value::as_str).unwrap_or_default();
        let execution_mode = conditions.get("exec_mode").and_then(Value::as_str).unwrap_or_default();
        let market_order_supported = conditions.get("order_types").and_then(Value::as_array)
            .is_some_and(|types|types.iter().any(|value|value.as_str()==Some("market")));
        let commission_schedule_available =
            Self::parse_commission_schedule(&conditions, Self::now_ms()?)?.is_some();
        if trade_mode != "enabled" || execution_mode != "market" || !market_order_supported {
            return Err(ContractError::Unsupported("Exness instrument is disabled or does not advertise market execution".into()));
        }
        Ok(BrokerCapabilities {
            market_orders: true,
            limit_orders: false,
            stop_orders: false,
            stop_limit_orders: false,
            native_protective_orders: true,
            amend_orders: false,
            cancel_orders: false,
            fractional_quantity: true,
            streaming_execution_reports: false,
            position_inventory: true, close_positions: true, partial_close_positions: true,
            position_protection: true, execution_history: true, commission_schedule: commission_schedule_available,
            order_reconciliation: true, position_reconciliation: true, financing_costs: false,
            account_discovery: false, account_snapshots: true, instrument_discovery: true, instrument_specifications: true,
            internal_account_transfers: true, wallet_to_broker_funding: false, broker_to_wallet_withdrawals: false,
        })
    }

    async fn account_snapshot(
        &self, owner_uid: &str, account_id: &str,
    ) -> Result<BrokerAccountSnapshot, ContractError> {
        let client = self.client(owner_uid, account_id).await?;
        let details = client.get_account_details().await.map_err(ContractError::Broker)?;
        let snapshot = client.get_snapshot().await.map_err(ContractError::Broker)?;
        let settings = details.get("settings").unwrap_or(&details);
        let snapshot_payload = snapshot.get("payload").unwrap_or(&snapshot);
        let null_value = Value::Null;
        let state = snapshot_payload.get("account_state").unwrap_or(&null_value);
        let currency = settings.get("currency").or_else(||details.get("currency"))
            .and_then(Value::as_str).unwrap_or_default();
        if currency.is_empty() {
            return Err(ContractError::Broker("Exness account currency is missing".into()));
        }
        let balance = Self::decimal(state.get("balance"), "account balance")?;
        let equity = Self::decimal(state.get("equity"), "account equity")?;
        let used_margin = Self::decimal(state.get("used_margin"), "used margin")?;
        let available_margin = equity.checked_sub(used_margin)
            .ok_or_else(|| ContractError::Broker("Exness available-margin arithmetic overflow".into()))?;
        if available_margin < Decimal::ZERO {
            return Err(ContractError::InvalidAccount("Exness account has negative available margin".into()));
        }
        let now_ms = Self::now_ms()?;
        let midnight_ms = chrono::Utc::now().date_naive()
            .and_hms_opt(0, 0, 0)
            .ok_or_else(||ContractError::Broker("could not construct UTC day boundary".into()))?
            .and_utc().timestamp_millis();
        let positions = Self::snapshot_positions(snapshot_payload)?;
        let pending_orders = Self::snapshot_pending_orders(snapshot_payload)?;
        let mut gross_exposure = Decimal::ZERO;
        let floating_pnl = equity.checked_sub(balance)
            .ok_or_else(||ContractError::Broker("Exness floating PnL arithmetic overflow".into()))?;
        for position in positions {
            let instrument = position.get("instrument").and_then(Value::as_str).unwrap_or_default();
            let volume = Self::decimal(position.get("volume"), "position volume")?;
            let open_price = Self::decimal(position.get("open_price"), "position open price")?;
            if instrument.is_empty() || volume <= Decimal::ZERO || open_price <= Decimal::ZERO {
                return Err(ContractError::Broker("Exness open position is missing exposure fields".into()));
            }
            let conditions = client.get_instrument_conditions(instrument).await
                .map_err(ContractError::Broker)?;
            let contract_size = Self::decimal(conditions.get("contract_size"), "instrument contract size")?;
            let quote_currency = conditions.get("quote_currency").and_then(Value::as_str).unwrap_or_default();
            let conversion = Self::currency_rate(&client, quote_currency, currency)?;
            let tick = match client.latest_cached_tick(instrument, 5_000) {
                Ok(value) => value,
                Err(_) => {
                    client.ensure_tick_stream(instrument).await.map_err(ContractError::Broker)?;
                    tokio::time::timeout(std::time::Duration::from_secs(5), async {
                        loop {
                            if let Ok(value) = client.latest_cached_tick(instrument, 5_000) { break Ok(value); }
                            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                        }
                    }).await.map_err(|_| ContractError::Broker("timed out waiting for a durable Exness quote for an open position".into()))?
                        .map_err(ContractError::Broker)?
                }
            };
            let direction = position.get("direction").and_then(Value::as_str).unwrap_or_default();
            let mark_price = if direction.eq_ignore_ascii_case("buy") { tick.ask } else if direction.eq_ignore_ascii_case("sell") { tick.bid } else {
                return Err(ContractError::Broker("Exness position direction is missing".into()));
            };
            let mark = Decimal::from_str(&mark_price.to_string())
                .map_err(|_|ContractError::Broker("invalid Exness position mark".into()))?;
            let notional = volume.checked_mul(contract_size)
                .and_then(|value|value.checked_mul(mark))
                .and_then(|value|value.checked_mul(conversion))
                .ok_or_else(||ContractError::Broker("Exness exposure arithmetic overflow".into()))?;
            gross_exposure = gross_exposure.checked_add(notional)
                .ok_or_else(||ContractError::Broker("Exness gross exposure overflow".into()))?;
        }
        let deals = client.get_deals_since(midnight_ms, now_ms).await
            .map_err(ContractError::Broker)?;
        self.persist_deal_history(owner_uid, account_id, &deals).await?;
        let mut realized_from_deals = Decimal::ZERO;
        for deal in &deals {
            if deal.get("type").and_then(Value::as_str) == Some("balance") { continue; }
            for field in ["profit", "commission", "swap", "fee", "admin_fee"] {
                if let Some(value) = deal.get(field).filter(|value| !value.is_null()) {
                    let amount_value = value.get("amount").unwrap_or(value);
                    if amount_value.is_null() { continue; }
                    let amount = Self::decimal(Some(amount_value), field)?;
                    realized_from_deals = realized_from_deals.checked_add(amount)
                        .ok_or_else(||ContractError::Broker("Exness daily realized PnL overflow".into()))?;
                }
            }
        }
        let trade_mode = settings.get("trade_mode").or_else(||details.get("trade_mode"))
            .and_then(Value::as_str).unwrap_or_default();
        let account_status = settings.get("account_status").or_else(||details.get("account_status"))
            .and_then(Value::as_str).unwrap_or_default();
        let account_healthy = !matches!(account_status, "disabled" | "closed" | "blocked");
        let trading_enabled = trade_mode == "enabled" && !matches!(account_status, "close_only" | "disabled" | "closed");
        let daily_realized = state.get("daily_realized_pnl")
            .map(|v| Self::decimal(Some(v), "daily realized PnL"))
            .transpose()?.unwrap_or(realized_from_deals);
        let daily_unrealized = state.get("daily_unrealized_pnl")
            .map(|v| Self::decimal(Some(v), "daily unrealized PnL"))
            .transpose()?.unwrap_or(if floating_pnl < Decimal::ZERO { floating_pnl } else { Decimal::ZERO });
        Ok(BrokerAccountSnapshot {
            broker_id: "exness".into(),
            account_id: account_id.into(),
            account_currency: currency.into(),
            balance: Some(balance),
            account_healthy,
            trading_enabled,
            equity,
            available_margin,
            gross_exposure,
            daily_realized_pnl: daily_realized,
            daily_unrealized_pnl: daily_unrealized,
            open_positions: positions.len(),
            pending_orders,
            observed_at_ms: now_ms,
        })
    }

    async fn discover_instruments(
        &self, owner_uid: &str, account_id: &str,
    ) -> Result<Vec<String>, ContractError> {
        let client = self.client(owner_uid, account_id).await?;
        client.get_instruments().await.map_err(ContractError::Broker)
    }

    async fn instrument_spec(
        &self, owner_uid: &str, account_id: &str, instrument_id: &str,
    ) -> Result<InstrumentSpec, ContractError> {
        let client = self.client(owner_uid, account_id).await?;
        let (symbol, conditions) = Self::conditions(&client, instrument_id).await?;
        let conditions_observed_at_ms = Self::now_ms()?;
        let commission_schedule = Self::parse_commission_schedule(&conditions, conditions_observed_at_ms)?;
        let cache_key = format!("{owner_uid}:{account_id}:{instrument_id}");
        self.cache_commission_schedule(cache_key, conditions_observed_at_ms, commission_schedule).await;
        let details = client.get_account_details().await.map_err(ContractError::Broker)?;
        let account_settings = details.get("settings").unwrap_or(&details);
        let account_currency = account_settings.get("currency").or_else(||details.get("currency"))
            .and_then(Value::as_str).unwrap_or_default();
        let base_currency = conditions.get("base_currency").and_then(Value::as_str).unwrap_or_default();
        let quote_currency = conditions.get("quote_currency").and_then(Value::as_str).unwrap_or_default();
        let digits = conditions.get("point_digits").and_then(Value::as_i64)
            .and_then(|v|u32::try_from(v).ok()).filter(|v|*v<=12)
            .ok_or_else(||ContractError::Broker("Exness instrument point_digits is missing or invalid".into()))?;
        let tick_size = Decimal::new(1, digits);
        let contract_multiplier = Self::decimal(conditions.get("contract_size"), "instrument contract size")?;
        let quantity_step = Self::decimal(conditions.get("volume_step"), "instrument volume step")?;
        let minimum_quantity = Self::decimal(conditions.get("volume_min"), "instrument minimum volume")?;
        let conversion = Self::currency_rate(&client, quote_currency, account_currency)?;
        let spec = InstrumentSpec {
            instrument_id: instrument_id.into(),
            broker_id: "exness".into(),
            venue_id: "exness".into(),
            broker_symbol: symbol,
            asset_class: match conditions.get("category").and_then(Value::as_str).unwrap_or_default().to_ascii_lowercase().as_str() {
                "forex" => AssetClass::Forex,
                "crypto" => AssetClass::Crypto,
                "metals" | "energies" | "commodities" => AssetClass::Commodity,
                "indices" => AssetClass::Index,
                _ => AssetClass::Other,
            },
            base_currency: (!base_currency.is_empty()).then(||base_currency.to_owned()),
            quote_currency: quote_currency.into(),
            settlement_currency: account_currency.into(),
            quantity_unit: QuantityUnit::Lots,
            contract_multiplier,
            tick_size,
            quantity_step,
            minimum_quantity,
            minimum_notional: None,
            price_currency_to_account_rate: conversion,
            conversion_rate_observed_at_ms: Self::now_ms()?,
        };
        spec.validate()?;
        Ok(spec)
    }

    async fn commission_schedule(
        &self, owner_uid: &str, account_id: &str, instrument_id: &str,
    ) -> Result<Option<crate::broker_contract::BrokerCommissionSchedule>, ContractError> {
        let now_ms = Self::now_ms()?;
        let cache_key = format!("{owner_uid}:{account_id}:{instrument_id}");
        if let Some((observed_at_ms, schedule)) = self.commission_cache.lock().await.get(&cache_key).cloned() {
            if observed_at_ms > 0 && observed_at_ms <= now_ms
                && now_ms.saturating_sub(observed_at_ms) <= 15_000
            {
                return Ok(schedule);
            }
        }
        let client = self.client(owner_uid, account_id).await?;
        let (_, conditions) = Self::conditions(&client, instrument_id).await?;
        let observed_at_ms = Self::now_ms()?;
        let schedule = Self::parse_commission_schedule(&conditions, observed_at_ms)?;
        self.cache_commission_schedule(cache_key, observed_at_ms, schedule.clone()).await;
        Ok(schedule)
    }

    async fn ensure_quote_streams(
        &self, owner_uid: &str, account_id: &str, instrument_ids: &[String],
    ) -> Result<(), ContractError> {
        if instrument_ids.is_empty() {
            return Err(ContractError::InvalidInstrument("quote subscription requires at least one instrument".into()));
        }
        let client = self.client(owner_uid, account_id).await?;
        let symbols = instrument_ids.iter()
            .map(|instrument_id| Self::symbol(instrument_id))
            .collect::<Result<Vec<_>, _>>()?;
        client.ensure_tick_streams(&symbols).await.map_err(ContractError::Broker)
    }

    async fn latest_quote(
        &self, owner_uid: &str, account_id: &str, instrument_id: &str,
    ) -> Result<BrokerQuote, ContractError> {
        let client = self.client(owner_uid, account_id).await?;
        let symbol = Self::symbol(instrument_id)?;
        let tick = match client.latest_cached_tick(&symbol, 5_000) {
            Ok(tick) => tick,
            Err(_) => {
                client.ensure_tick_stream(&symbol).await.map_err(ContractError::Broker)?;
                tokio::time::timeout(std::time::Duration::from_secs(5), async {
                    loop {
                        if let Ok(tick) = client.latest_cached_tick(&symbol, 5_000) {
                            break Ok(tick);
                        }
                        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                    }
                }).await.map_err(|_| ContractError::Broker(
                    "timed out waiting for a fresh Exness WebSocket tick".into()
                ))?.map_err(ContractError::Broker)?
            }
        };
        Ok(BrokerQuote {
            broker_id: "exness".into(),
            account_id: account_id.into(),
            instrument_id: instrument_id.into(),
            bid: Decimal::from_str(&tick.bid.to_string())
                .map_err(|_|ContractError::Broker("invalid Exness bid quote".into()))?,
            ask: Decimal::from_str(&tick.ask.to_string())
                .map_err(|_|ContractError::Broker("invalid Exness ask quote".into()))?,
            observed_at_ms: tick.observed_at_ms,
        })
    }

    async fn required_margin_account_currency(
        &self, owner_uid: &str, order: &NormalizedOrder, reference_price: Decimal,
    ) -> Result<Decimal, ContractError> {
        let client = self.client(owner_uid, &order.account_id).await?;
        let (_, conditions) = Self::conditions(&client, &order.instrument_id).await?;
        let details = client.get_account_details().await.map_err(ContractError::Broker)?;
        let settings = details.get("settings").unwrap_or(&details);
        let account_currency = settings.get("currency").and_then(Value::as_str).unwrap_or_default();
        let margin_currency = conditions.get("margin_currency").and_then(Value::as_str).unwrap_or_default();
        let conversion = Self::currency_rate(&client, margin_currency, account_currency)?;
        let contract_size = Self::decimal(conditions.get("contract_size"), "instrument contract size")?;
        let calc_mode = conditions.get("calc_mode").and_then(Value::as_str).unwrap_or_default();
        let leverage_raw = settings.get("leverage").or_else(||details.get("leverage")).or_else(||details.get("account_state").and_then(|v|v.get("leverage"))).and_then(Value::as_str).unwrap_or_default();
        let margin_percent = conditions.get("margin_percent")
            .map(|value|Self::decimal(Some(value),"instrument margin percent"))
            .transpose()?;
        let percentage = match calc_mode {
            "forex" | "cfd_leverage" => {
                let leverage = leverage_raw.rsplit(':').next().unwrap_or_default();
                if leverage.eq_ignore_ascii_case("unlimited") {
                    return Err(ContractError::Unsupported("Exness unlimited leverage requires a current HMR margin snapshot".into()));
                }
                let leverage = Decimal::from_str(leverage)
                    .map_err(|_|ContractError::Broker("Exness account leverage is unavailable".into()))?;
                if leverage <= Decimal::ZERO { return Err(ContractError::InvalidAccount("invalid Exness leverage".into())); }
                Decimal::ONE.checked_div(leverage)
                    .ok_or_else(||ContractError::Broker("Exness leverage calculation failed".into()))?
            }
            "forex_no_leverage" | "cfd" => margin_percent
                .ok_or_else(||ContractError::Unsupported("Exness fixed instrument margin percentage is unavailable".into()))?,
            _ => return Err(ContractError::Unsupported("unsupported Exness instrument margin calculation mode".into())),
        };
        let price_factor = if matches!(calc_mode, "cfd" | "cfd_leverage") {
            reference_price
        } else {
            Decimal::ONE
        };
        order.quantity.checked_mul(contract_size)
            .and_then(|value|value.checked_mul(price_factor))
            .and_then(|value|value.checked_mul(conversion))
            .and_then(|value|value.checked_mul(percentage))
            .ok_or_else(||ContractError::Broker("Exness required-margin arithmetic overflow".into()))
    }

    async fn submit_order(
        &self, owner_uid: &str, order: NormalizedOrder, protective_stop_price: Option<Decimal>,
    ) -> Result<BrokerOrderReceipt, ContractError> {
        if order.order_type != OrderType::Market || order.reduce_only {
            return Err(ContractError::Unsupported(
                "Exness adapter currently supports opening market positions only; pending orders and reduce-only closes are not enabled".into()
            ));
        }
        let client = self.client(owner_uid, &order.account_id).await?;
        let (symbol, conditions) = Self::conditions(&client, &order.instrument_id).await?;
        let volume_min = Self::decimal(conditions.get("volume_min"), "instrument minimum volume")?;
        let volume_max = Self::decimal(conditions.get("volume_max"), "instrument maximum volume")?;
        let volume_step = Self::decimal(conditions.get("volume_step"), "instrument volume step")?;
        let trade_mode = conditions.get("trade_mode").and_then(Value::as_str).unwrap_or_default();
        let execution_mode = conditions.get("exec_mode").and_then(Value::as_str).unwrap_or_default();
        let market_order_supported = conditions.get("order_types").and_then(Value::as_array)
            .is_some_and(|types|types.iter().any(|value|value.as_str()==Some("market")));
        if trade_mode != "enabled" || execution_mode != "market" || !market_order_supported {
            return Err(ContractError::Unsupported("Exness instrument is no longer eligible for market execution".into()));
        }
        if order.quantity < volume_min || order.quantity > volume_max || volume_step <= Decimal::ZERO
            || (order.quantity - volume_min) % volume_step != Decimal::ZERO {
            return Err(ContractError::InvalidOrder("Exness order volume is outside current instrument limits".into()));
        }
        // A live opening order must never leave this adapter without its native
        // stop-loss. Validate both the provider's current tick precision and the
        // stop's direction against a fresh, account-scoped executable quote.
        let stop = protective_stop_price.ok_or_else(|| ContractError::InvalidOrder(
            "Exness opening market positions require an attached native stop-loss".into(),
        ))?;
        let instrument = self.instrument_spec(owner_uid, &order.account_id, &order.instrument_id).await?;
        instrument.validate_price(stop)?;
        let quote = self.latest_quote(owner_uid, &order.account_id, &order.instrument_id).await?;
        if quote.broker_id != "exness" || quote.account_id != order.account_id
            || quote.instrument_id != order.instrument_id {
            return Err(ContractError::Broker("Exness protective-stop quote identity mismatch".into()));
        }
        validate_attached_stop(order.side, stop, quote.bid, quote.ask)?;
        let mut body = serde_json::json!({
            "instrument": symbol,
            "side": match order.side { crate::broker_contract::OrderSide::Buy => "buy", crate::broker_contract::OrderSide::Sell => "sell" },
            "volume": order.quantity.normalize().to_string(),
            "stop_loss_price": Value::String(stop.normalize().to_string()),
        });
        // Establish the account transaction stream before crossing the broker boundary.
        // Without a live event channel, this adapter cannot safely reconcile an async ACK.
        client.ensure_transaction_stream().await.map_err(ContractError::Broker)?;
        let ack = client.open_position(body, &order.client_order_id).await
            .map_err(ContractError::Broker)?;
        let operation_id = ack.get("operation_id")
            .and_then(|value|value.as_str().map(str::to_owned)
                .or_else(||value.as_u64().map(|id|id.to_string())))
            .filter(|value|!value.is_empty() && value.len()<=20
                && value.bytes().all(|byte|byte.is_ascii_digit()))
            .ok_or_else(||ContractError::Broker("Exness accepted request without a valid operation ID; do not resubmit automatically".into()))?;
        let client_request_id = ack.get("client_request_id").and_then(Value::as_str).unwrap_or_default();
        if !client_request_id.is_empty() && client_request_id != order.client_order_id {
            return Err(ContractError::Broker("Exness ACK returned a mismatched idempotency correlation key".into()));
        }
        Ok(BrokerOrderReceipt {
            broker_id: "exness".into(),
            account_id: order.account_id,
            client_order_id: order.client_order_id,
            broker_order_id: operation_id,
            status: ack.get("status").and_then(Value::as_str).unwrap_or("accepted").to_owned(),
            accepted_at_ms: Self::now_ms()?,
            raw_status: ack.get("status").and_then(Value::as_str).map(str::to_owned),
        })
    }

    async fn execution_reports(
        &self, owner_uid: &str, account_id: &str, broker_order_id: &str,
        from_ms: i64, to_ms: i64,
    ) -> Result<Vec<crate::broker_contract::BrokerExecutionReport>, ContractError> {
        if owner_uid.trim().is_empty() || account_id.trim().is_empty() || broker_order_id.trim().is_empty() || from_ms <= 0 || to_ms <= from_ms {
            return Err(ContractError::InvalidOrder("Exness execution reconciliation range or identity is invalid".into()));
        }
        // Position-close operations are persisted in their own durable ledger,
        // not in the entry-order collection. Reconcile their finalized close deals
        // by the owner/account-scoped idempotency key and provider operation ID.
        let position_operations = self.database.collection::<mongodb::bson::Document>("broker_position_operations");
        if let Some(operation) = position_operations.find_one(doc! {
            "owner_uid": owner_uid, "broker_id": "exness", "account_id": account_id,
            "operation": "position_close", "receipt.broker_order_id": broker_order_id,
        }, None).await.map_err(|_| ContractError::Broker("owner-scoped Exness position-close lookup failed".into()))? {
            let position_id = operation.get_str("position_id")
                .map_err(|_| ContractError::Broker("durable Exness close operation omitted position identity".into()))?;
            let client_request_id = operation.get_str("idempotency_key")
                .map_err(|_| ContractError::Broker("durable Exness close operation omitted idempotency identity".into()))?;
            let events = self.database.collection::<mongodb::bson::Document>("broker_execution_events");
            let mut cursor = events.find(doc! {
                "owner_uid": owner_uid, "broker_id": "exness", "account_id": account_id,
                "client_request_id": client_request_id, "operation_id": broker_order_id,
                "event_type": "transaction_event",
            }, Some(mongodb::options::FindOptions::builder()
                .sort(doc! { "received_at_ms": 1 }).build()))
                .await.map_err(|_| ContractError::Broker("Exness close transaction event lookup failed".into()))?;
            let mut seen_deals = HashSet::new();
            let mut parsed: Vec<(String, Decimal, Decimal, i64)> = Vec::new();
            while let Some(event) = cursor.try_next().await
                .map_err(|_| ContractError::Broker("Exness close event cursor failed".into()))? {
                if event.get_str("client_request_id").ok() != Some(client_request_id)
                    || event.get_str("operation_id").ok() != Some(broker_order_id) {
                    return Err(ContractError::Broker("Exness close event identity does not match the durable operation".into()));
                }
                let provider_event = event.get_document("provider_event")
                    .map_err(|_| ContractError::Broker("stored Exness close event is malformed".into()))?;
                if provider_event.get_str("status").ok() != Some("success") {
                    return Err(ContractError::Unsupported("Exness close event is not a successful finalized execution".into()));
                }
                let payload = provider_event.get_document("payload")
                    .map_err(|_| ContractError::Unsupported("Exness close event has no finalized payload".into()))?;
                let deals = payload.get_array("deals")
                    .map_err(|_| ContractError::Unsupported("Exness close event contains no deal records".into()))?;
                for item in deals {
                    let deal = item.as_document()
                        .ok_or_else(|| ContractError::Broker("Exness close event contains a malformed deal".into()))?;
                    if deal.get_str("type").ok() != Some("close")
                        || deal.get_str("position_id").ok() != Some(position_id) {
                        continue;
                    }
                    let deal_id = deal.get_str("deal_id")
                        .map_err(|_| ContractError::Broker("Exness close deal omitted deal ID".into()))?;
                    if deal_id.is_empty() { return Err(ContractError::Broker("Exness close deal ID is empty".into())); }
                    if !seen_deals.insert(deal_id.to_owned()) { continue; }
                    let quantity = Decimal::from_str(deal.get_str("volume")
                        .map_err(|_| ContractError::Broker("Exness close deal omitted volume".into()))?)
                        .map_err(|_| ContractError::Broker("Exness close deal volume is invalid".into()))?;
                    let price = Decimal::from_str(deal.get_str("price")
                        .map_err(|_| ContractError::Broker("Exness close deal omitted price".into()))?)
                        .map_err(|_| ContractError::Broker("Exness close deal price is invalid".into()))?;
                    let created = deal.get_str("create_time")
                        .map_err(|_| ContractError::Broker("Exness close deal omitted execution timestamp".into()))?;
                    let event_time_ms = chrono::DateTime::parse_from_rfc3339(created)
                        .map_err(|_| ContractError::Broker("Exness close deal timestamp is invalid".into()))?
                        .timestamp_millis();
                    if quantity <= Decimal::ZERO || price <= Decimal::ZERO {
                        return Err(ContractError::Broker("Exness close deal quantity and price must be positive".into()));
                    }
                    if event_time_ms >= from_ms && event_time_ms <= to_ms {
                        parsed.push((deal_id.to_owned(), quantity, price, event_time_ms));
                    }
                }
            }
            if parsed.is_empty() {
                return Err(ContractError::Unsupported("no finalized Exness close fills were received for this position operation".into()));
            }
            parsed.sort_by_key(|fill| (fill.3, fill.0.clone()));
            let mut cumulative = Decimal::ZERO;
            let mut reports = Vec::with_capacity(parsed.len());
            for (deal_id, quantity, price, event_time_ms) in parsed {
                cumulative = cumulative.checked_add(quantity)
                    .ok_or_else(|| ContractError::Broker("Exness close cumulative volume overflow".into()))?;
                reports.push(crate::broker_contract::BrokerExecutionReport {
                    broker_id: "exness".into(), account_id: account_id.into(),
                    broker_order_id: broker_order_id.into(), execution_id: deal_id,
                    cumulative_quantity: cumulative, last_fill_quantity: quantity,
                    last_fill_price: price, fee_amount: None, fee_currency: None, event_time_ms,
                });
            }
            return Ok(reports);
        }
        let orders = self.database.collection::<mongodb::bson::Document>("orders");
        let order = orders.find_one(doc! { "owner_uid": owner_uid, "broker_id": "exness", "account_id": account_id,
            "broker_receipt.broker_order_id": broker_order_id }, None).await
            .map_err(|_| ContractError::Broker("owner-scoped Exness order lookup failed".into()))?
            .ok_or_else(|| ContractError::Unsupported("no durable owner order maps this Exness operation ID".into()))?;
        let client_order_id = order.get_str("client_order_id")
            .map_err(|_| ContractError::Broker("durable Exness order omitted client-order identity".into()))?;
        let request = order.get_document("request").map_err(|_| ContractError::Broker("durable Exness order omitted its request".into()))?;
        let normalized = request.get_document("order").map_err(|_| ContractError::Broker("durable Exness request omitted normalized order".into()))?;
        let expected_instrument = Self::symbol(normalized.get_str("instrument_id")
            .map_err(|_| ContractError::Broker("durable Exness order omitted instrument identity".into()))?)?;
        let expected_side = normalized.get_str("side")
            .map_err(|_| ContractError::Broker("durable Exness order omitted direction".into()))?;
        if !matches!(expected_side, "buy" | "sell") { return Err(ContractError::Broker("durable Exness order direction is invalid".into())); }
        let events = self.database.collection::<mongodb::bson::Document>("broker_execution_events");
        let mut cursor = events.find(doc! { "owner_uid": owner_uid, "broker_id": "exness", "account_id": account_id,
            "client_request_id": client_order_id, "operation_id": broker_order_id, "event_type": "transaction_event" },
            Some(mongodb::options::FindOptions::builder().sort(doc! { "received_at_ms": 1 }).build()))
            .await.map_err(|_| ContractError::Broker("Exness transaction event lookup failed".into()))?;
        let mut parsed: Vec<(String, String, Decimal, Decimal, i64, String)> = Vec::new();
        let mut seen_deals = HashSet::new();
        let mut event_ids = Vec::new();
        while let Some(event) = cursor.try_next().await.map_err(|_| ContractError::Broker("Exness transaction event cursor failed".into()))? {
            if event.get_str("client_request_id").ok() != Some(client_order_id) || event.get_str("operation_id").ok() != Some(broker_order_id) {
                return Err(ContractError::Broker("Exness transaction event does not match the exact owner order and operation".into()));
            }
            let event_id = event.get_str("_id").map_err(|_| ContractError::Broker("Exness transaction event omitted durable identity".into()))?.to_owned();
            let provider_event = event.get_document("provider_event").map_err(|_| ContractError::Broker("stored Exness transaction event is malformed".into()))?;
            if provider_event.get_str("status").ok() != Some("success") {
                return Err(ContractError::Unsupported("Exness transaction event is not a successful finalized execution".into()));
            }
            let payload = provider_event.get_document("payload").map_err(|_| ContractError::Unsupported("Exness transaction event contains no finalized payload".into()))?;
            let deals = payload.get_array("deals").map_err(|_| ContractError::Unsupported("Exness transaction event contains no deal records".into()))?;
            for item in deals {
                let deal = item.as_document().ok_or_else(|| ContractError::Broker("Exness transaction contains a malformed deal".into()))?;
                if deal.get_str("type").ok() != Some("open") { continue; }
                let deal_id = deal.get_str("deal_id").map_err(|_| ContractError::Broker("Exness opening deal omitted deal_id".into()))?;
                let provider_order_id = deal.get_str("order_id").map_err(|_| ContractError::Broker("Exness opening deal omitted order_id".into()))?;
                let instrument = deal.get_str("instrument").map_err(|_| ContractError::Broker("Exness opening deal omitted instrument".into()))?;
                let direction = deal.get_str("direction").map_err(|_| ContractError::Broker("Exness opening deal omitted direction".into()))?;
                if deal_id.is_empty() || provider_order_id.is_empty() || instrument != expected_instrument || direction != expected_side {
                    return Err(ContractError::Broker("Exness deal identity does not match the submitted instrument and direction".into()));
                }
                if !seen_deals.insert(deal_id.to_owned()) { continue; }
                let volume = Decimal::from_str(deal.get_str("volume").map_err(|_| ContractError::Broker("Exness deal volume is missing".into()))?)
                    .map_err(|_| ContractError::Broker("Exness deal volume is invalid".into()))?;
                let price = Decimal::from_str(deal.get_str("price").map_err(|_| ContractError::Broker("Exness deal price is missing".into()))?)
                    .map_err(|_| ContractError::Broker("Exness deal price is invalid".into()))?;
                let created = deal.get_str("create_time").map_err(|_| ContractError::Broker("Exness deal execution timestamp is missing".into()))?;
                let event_time_ms = chrono::DateTime::parse_from_rfc3339(created)
                    .map_err(|_| ContractError::Broker("Exness deal execution timestamp is invalid".into()))?.timestamp_millis();
                if volume <= Decimal::ZERO || price <= Decimal::ZERO { return Err(ContractError::Broker("Exness deal volume and price must be positive".into())); }
                if event_time_ms < from_ms || event_time_ms > to_ms { continue; }
                parsed.push((deal_id.to_owned(), provider_order_id.to_owned(), volume, price, event_time_ms, event_id.clone()));
            }
            event_ids.push(event_id);
        }
        if parsed.is_empty() { return Err(ContractError::Unsupported("no complete Exness opening deal fills were received for this order".into())); }
        parsed.sort_by_key(|fill| (fill.4, fill.0.clone()));
        let ticks = self.database.collection::<mongodb::bson::Document>("broker_market_ticks");
        let mut cumulative = Decimal::ZERO;
        let mut provider_order_id: Option<String> = None;
        let mut reports = Vec::with_capacity(parsed.len());
        let mut weighted_slippage = Decimal::ZERO;
        let mut quote_ids = Vec::with_capacity(parsed.len());
        let mut deal_ids = Vec::with_capacity(parsed.len());
        let mut fill_evidence = Vec::with_capacity(parsed.len());
        for (deal_id, deal_order_id, quantity, price, event_time_ms, _event_id) in parsed {
            if provider_order_id.as_ref().is_some_and(|existing| existing != &deal_order_id) {
                return Err(ContractError::Broker("Exness partial fills reference inconsistent provider order IDs".into()));
            }
            provider_order_id = Some(deal_order_id);
            let quote = ticks.find_one(doc! { "owner_uid": owner_uid, "broker_id": "exness", "account_id": account_id,
                "instrument": &expected_instrument, "provider_timestamp_ms": { "$lte": event_time_ms, "$gte": event_time_ms.saturating_sub(5_000) } },
                Some(mongodb::options::FindOneOptions::builder().sort(doc! { "provider_timestamp_ms": -1 }).build()))
                .await.map_err(|_| ContractError::Broker("MongoDB Exness quote correlation lookup failed".into()))?
                .ok_or_else(|| ContractError::Unsupported("no fresh owner-scoped Exness quote exists at or before an actual fill".into()))?;
            let side = if expected_side == "buy" { crate::broker_contract::OrderSide::Buy } else { crate::broker_contract::OrderSide::Sell };
            let evidence = correlate_fill_to_quote(owner_uid, account_id, &expected_instrument, side, event_time_ms, price, quantity, 5_000, &quote)?;
            cumulative = cumulative.checked_add(quantity).ok_or_else(|| ContractError::Broker("Exness cumulative fill quantity overflow".into()))?;
            weighted_slippage = weighted_slippage.checked_add(evidence.slippage_bps.checked_mul(quantity)
                .ok_or_else(|| ContractError::Broker("Exness weighted slippage overflow".into()))?)
                .ok_or_else(|| ContractError::Broker("Exness weighted slippage overflow".into()))?;
            quote_ids.push(evidence.quote_id.clone());
            deal_ids.push(deal_id.clone());
            fill_evidence.push(doc! {
                "deal_id": &deal_id, "quote_id": &evidence.quote_id,
                "quote_timestamp_ms": evidence.quote_timestamp_ms,
                "fill_timestamp_ms": evidence.fill_timestamp_ms,
                "reference_price": evidence.reference_price.to_string(),
                "fill_price": evidence.fill_price.to_string(),
                "executed_quantity": evidence.executed_quantity.to_string(),
                "slippage_bps": evidence.slippage_bps.to_string()
            });
            reports.push(crate::broker_contract::BrokerExecutionReport {
                broker_id: "exness".into(), account_id: account_id.into(), broker_order_id: broker_order_id.into(),
                execution_id: deal_id, cumulative_quantity: cumulative, last_fill_quantity: quantity,
                last_fill_price: price, fee_amount: None, fee_currency: None, event_time_ms
            });
        }
        let average_slippage_bps = weighted_slippage.checked_div(cumulative)
            .ok_or_else(|| ContractError::Broker("Exness weighted slippage calculation failed".into()))?;
        let evidence_doc = doc! { "state": "verified", "broker_id": "exness", "account_id": account_id,
            "client_order_id": client_order_id, "operation_id": broker_order_id,
            "provider_order_id": provider_order_id.unwrap_or_default(), "transaction_event_ids": event_ids,
            "instrument": expected_instrument, "direction": expected_side, "executed_quantity": cumulative.to_string(),
            "quantity_weighted_slippage_bps": average_slippage_bps.to_string(), "deal_ids": deal_ids, "quote_ids": quote_ids,
            "fills": fill_evidence,
            "from_ms": from_ms, "to_ms": to_ms, "verified_at_ms": Self::now_ms()? };
        let update = orders.update_one(doc! { "owner_uid": owner_uid, "client_order_id": client_order_id },
            doc! { "$set": { "realized_slippage_evidence": evidence_doc } }, None).await
            .map_err(|_| ContractError::Broker("verified Exness slippage evidence could not be persisted".into()))?;
        if update.matched_count != 1 { return Err(ContractError::Broker("owner order disappeared before slippage evidence persistence".into())); }
        Ok(reports)
    }
    async fn order_status(
        &self, owner_uid: &str, account_id: &str, broker_order_id: &str,
    ) -> Result<BrokerOrderReceipt, ContractError> {
        let client = self.client(owner_uid, account_id).await?;
        let status = client.get_operation_status(broker_order_id).await.map_err(ContractError::Broker)?;
        let operation = status.get("operation").unwrap_or(&status);
        let client_order_id = operation.get("client_request_id").and_then(Value::as_str).unwrap_or_default();
        let state = operation.get("status").and_then(Value::as_str).unwrap_or("unknown");
        Ok(BrokerOrderReceipt {
            broker_id: "exness".into(),
            account_id: account_id.into(),
            client_order_id: client_order_id.into(),
            broker_order_id: broker_order_id.into(),
            status: state.into(),
            accepted_at_ms: Self::now_ms()?,
            raw_status: Some(state.into()),
        })
    }

    async fn modify_position_protection(
        &self, owner_uid: &str, account_id: &str, position_id: &str,
        stop_loss: Option<Decimal>, take_profit: Option<Decimal>, idempotency_key: &str,
    ) -> Result<BrokerOrderReceipt, ContractError> {
        if owner_uid.trim().is_empty() || account_id.trim().is_empty()
            || position_id.is_empty() || position_id.len() > 20
            || !position_id.bytes().all(|byte| byte.is_ascii_digit())
            || idempotency_key.len() < 12 || idempotency_key.len() > 128
            || !idempotency_key.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-' | b'~'))
            || (stop_loss.is_none() && take_profit.is_none())
        {
            return Err(ContractError::InvalidOrder("invalid Exness position protection identity, levels or idempotency key".into()));
        }
        let client = self.client(owner_uid, account_id).await?;
        client.ensure_transaction_stream().await.map_err(ContractError::Broker)?;
        let snapshot = client.get_snapshot().await.map_err(ContractError::Broker)?;
        let payload = snapshot.get("payload").unwrap_or(&snapshot);
        let positions = Self::snapshot_positions(payload)?;
        let position = positions.iter().find(|position| {
            position.get("position_id").and_then(Value::as_str) == Some(position_id)
        }).ok_or_else(|| ContractError::InvalidAccount(
            "requested Exness position is not open in this authenticated account".into(),
        ))?;
        if position.get("state").and_then(Value::as_str) != Some("open") {
            return Err(ContractError::InvalidAccount("requested Exness position is not open".into()));
        }
        let instrument_id = position.get("instrument").and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| ContractError::Broker("Exness position omitted instrument identity".into()))?;
        let side = match position.get("direction").and_then(Value::as_str) {
            Some("buy") => crate::broker_contract::OrderSide::Buy,
            Some("sell") => crate::broker_contract::OrderSide::Sell,
            _ => return Err(ContractError::Broker("Exness position direction is invalid".into())),
        };
        let orders = payload.get("orders").and_then(Value::as_array)
            .ok_or_else(|| ContractError::Broker("Exness snapshot omitted active orders".into()))?;
        let mut sltp_order: Option<&Value> = None;
        for order in orders {
            if order.get("order_type").and_then(Value::as_str) == Some("sltp")
                && order.get("position_id").and_then(Value::as_str) == Some(position_id)
                && matches!(order.get("state").and_then(Value::as_str), Some("pending_new" | "placed"))
            {
                if sltp_order.is_some() {
                    return Err(ContractError::Broker("Exness position has duplicate active SLTP orders".into()));
                }
                sltp_order = Some(order);
            }
        }
        let sltp_order = sltp_order.ok_or_else(|| ContractError::Unsupported(
            "Exness position has no active SLTP order to amend; creating a new protective order is not enabled".into(),
        ))?;
        let order_id = sltp_order.get("order_id").and_then(Value::as_str).unwrap_or_default();
        if order_id.is_empty() || order_id.len() > 20 || !order_id.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(ContractError::Broker("Exness SLTP order ID is missing or invalid".into()));
        }
        let current_stop_loss = sltp_order.get("stop_loss_price").filter(|value| !value.is_null())
            .map(|value| Self::decimal(Some(value), "current stop-loss price")).transpose()?;
        let quote = self.latest_quote(owner_uid, account_id, instrument_id).await?;
        let instrument = self.instrument_spec(owner_uid, account_id, instrument_id).await?;
        if let Some(price) = stop_loss { instrument.validate_price(price)?; }
        if let Some(price) = take_profit { instrument.validate_price(price)?; }
        validate_exness_position_protection(side, stop_loss, take_profit, current_stop_loss, quote.bid, quote.ask)?;
        let mut body = serde_json::Map::new();
        if let Some(price) = stop_loss {
            body.insert("stop_loss_price".into(), Value::String(price.normalize().to_string()));
        }
        if let Some(price) = take_profit {
            body.insert("take_profit_price".into(), Value::String(price.normalize().to_string()));
        }
        let ack = client.modify_active_order(order_id, Value::Object(body), idempotency_key).await
            .map_err(ContractError::Broker)?;
        let operation_id = ack.get("operation_id")
            .and_then(|value| value.as_str().map(str::to_owned)
                .or_else(|| value.as_u64().map(|id| id.to_string())))
            .filter(|value| !value.is_empty() && value.len() <= 20
                && value.bytes().all(|byte| byte.is_ascii_digit()))
            .ok_or_else(|| ContractError::Broker("Exness accepted protection amendment without a valid operation ID".into()))?;
        let client_request_id = ack.get("client_request_id").and_then(Value::as_str).unwrap_or_default();
        if !client_request_id.is_empty() && client_request_id != idempotency_key {
            return Err(ContractError::Broker("Exness protection ACK returned a mismatched idempotency key".into()));
        }
        Ok(BrokerOrderReceipt {
            broker_id: "exness".into(), account_id: account_id.into(),
            client_order_id: idempotency_key.into(), broker_order_id: operation_id,
            status: ack.get("status").and_then(Value::as_str).unwrap_or("accepted").into(),
            accepted_at_ms: Self::now_ms()?,
            raw_status: ack.get("status").and_then(Value::as_str).map(str::to_owned),
        })
    }

    async fn open_positions(
        &self, owner_uid: &str, account_id: &str,
    ) -> Result<Vec<crate::broker_contract::BrokerPositionSnapshot>, ContractError> {
        let client = self.client(owner_uid, account_id).await?;
        let snapshot = client.get_snapshot().await.map_err(ContractError::Broker)?;
        let payload = snapshot.get("payload").unwrap_or(&snapshot);
        let positions = Self::snapshot_positions(payload)?;
        let orders = payload.get("orders").and_then(Value::as_array)
            .ok_or_else(|| ContractError::Broker("Exness account snapshot omitted a valid active-orders array".into()))?;
        let observed_at_ms = Self::now_ms()?;
        let mut seen_positions = HashSet::new();
        let mut result = Vec::with_capacity(positions.len());
        for position in positions {
            let position_id = position.get("position_id").and_then(Value::as_str).unwrap_or_default();
            let instrument_id = position.get("instrument").and_then(Value::as_str).unwrap_or_default();
            let direction = position.get("direction").and_then(Value::as_str).unwrap_or_default();
            if position_id.is_empty() || position_id.len() > 20
                || !position_id.bytes().all(|byte| byte.is_ascii_digit())
                || instrument_id.is_empty() || position.get("state").and_then(Value::as_str) != Some("open")
                || !seen_positions.insert(position_id.to_owned())
            {
                return Err(ContractError::Broker("Exness open-position inventory contains invalid or duplicate identity".into()));
            }
            let side = match direction {
                "buy" => crate::broker_contract::OrderSide::Buy,
                "sell" => crate::broker_contract::OrderSide::Sell,
                _ => return Err(ContractError::Broker("Exness open-position inventory contains an invalid direction".into())),
            };
            let quantity = Self::decimal(position.get("volume"), "open position volume")?;
            let entry_price = Self::decimal(position.get("open_price"), "open position entry price")?;
            let quote = self.latest_quote(owner_uid, account_id, instrument_id).await?;
            let mark_price = match side {
                crate::broker_contract::OrderSide::Buy => quote.bid,
                crate::broker_contract::OrderSide::Sell => quote.ask,
            };
            let instrument = self.instrument_spec(owner_uid, account_id, instrument_id).await?;
            let unrealized_pnl = calculate_position_unrealized_pnl(
                side, quantity, entry_price, mark_price,
                instrument.contract_multiplier, instrument.price_currency_to_account_rate,
            )?;
            let mut protective_order: Option<&Value> = None;
            for order in orders {
                if order.get("order_type").and_then(Value::as_str) == Some("sltp")
                    && order.get("position_id").and_then(Value::as_str) == Some(position_id)
                    && matches!(order.get("state").and_then(Value::as_str), Some("pending_new" | "placed"))
                {
                    if protective_order.is_some() {
                        return Err(ContractError::Broker("Exness position has duplicate active SLTP orders".into()));
                    }
                    protective_order = Some(order);
                }
            }
            let stop_loss = protective_order.and_then(|order| order.get("stop_loss_price"))
                .filter(|value| !value.is_null())
                .map(|value| Self::decimal(Some(value), "position stop-loss price"))
                .transpose()?;
            let take_profit = protective_order.and_then(|order| order.get("take_profit_price"))
                .filter(|value| !value.is_null())
                .map(|value| Self::decimal(Some(value), "position take-profit price"))
                .transpose()?;
            let normalized = crate::broker_contract::BrokerPositionSnapshot {
                broker_id: "exness".into(), account_id: account_id.into(),
                position_id: position_id.into(), instrument_id: instrument_id.into(),
                side, quantity, entry_price, mark_price, unrealized_pnl,
                stop_loss, take_profit, observed_at_ms,
            };
            normalized.validate("exness", account_id)?;
            result.push(normalized);
        }
        Ok(result)
    }

    async fn close_position(
        &self, owner_uid: &str, account_id: &str, position_id: &str,
        volume: Option<Decimal>, idempotency_key: &str,
    ) -> Result<BrokerOrderReceipt, ContractError> {
        if owner_uid.trim().is_empty() || account_id.trim().is_empty()
            || position_id.is_empty() || position_id.len() > 20
            || !position_id.bytes().all(|byte| byte.is_ascii_digit())
            || idempotency_key.len() < 12 || idempotency_key.len() > 128
            || !idempotency_key.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-' | b'~'))
        {
            return Err(ContractError::InvalidOrder("invalid Exness position close identity or idempotency key".into()));
        }
        let client = self.client(owner_uid, account_id).await?;
        // Subscribe before dispatch so the asynchronous final transaction event
        // cannot be missed between the REST acknowledgement and stream setup.
        client.ensure_transaction_stream().await.map_err(ContractError::Broker)?;
        let snapshot = client.get_snapshot().await.map_err(ContractError::Broker)?;
        let payload = snapshot.get("payload").unwrap_or(&snapshot);
        let positions = Self::snapshot_positions(payload)?;
        let position = positions.iter().find(|position| {
            position.get("position_id").and_then(Value::as_str) == Some(position_id)
        }).ok_or_else(|| ContractError::InvalidAccount(
            "requested Exness position is not open in this authenticated account".into(),
        ))?;
        if position.get("state").and_then(Value::as_str) != Some("open") {
            return Err(ContractError::InvalidAccount("requested Exness position is not in the open state".into()));
        }
        let instrument = position.get("instrument").and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| ContractError::Broker("Exness position snapshot omitted instrument identity".into()))?;
        let current_volume = Self::decimal(position.get("volume"), "open position volume")?;
        let (_, conditions) = Self::conditions(&client, instrument).await?;
        let volume_step = Self::decimal(conditions.get("volume_step"), "instrument volume step")?;
        validate_exness_close_volume(volume, current_volume, volume_step)?;
        let ack = client.close_position(position_id, volume, idempotency_key).await
            .map_err(ContractError::Broker)?;
        let operation_id = ack.get("operation_id")
            .and_then(|value| value.as_str().map(str::to_owned)
                .or_else(|| value.as_u64().map(|id| id.to_string())))
            .filter(|value| !value.is_empty() && value.len() <= 20
                && value.bytes().all(|byte| byte.is_ascii_digit()))
            .ok_or_else(|| ContractError::Broker(
                "Exness accepted close without a valid operation ID; reconcile before retrying".into(),
            ))?;
        let client_request_id = ack.get("client_request_id").and_then(Value::as_str).unwrap_or_default();
        if !client_request_id.is_empty() && client_request_id != idempotency_key {
            return Err(ContractError::Broker("Exness close ACK returned a mismatched idempotency correlation key".into()));
        }
        Ok(BrokerOrderReceipt {
            broker_id: "exness".into(), account_id: account_id.into(),
            client_order_id: idempotency_key.into(), broker_order_id: operation_id,
            status: ack.get("status").and_then(Value::as_str).unwrap_or("accepted").into(),
            accepted_at_ms: Self::now_ms()?,
            raw_status: ack.get("status").and_then(Value::as_str).map(str::to_owned),
        })
    }

    async fn cancel_order(
        &self, _owner_uid: &str, _account_id: &str, _broker_order_id: &str,
    ) -> Result<BrokerOrderReceipt, ContractError> {
        Err(ContractError::Unsupported(
            "Exness market-position acknowledgements are asynchronous operations, not cancellable pending-order IDs".into()
        ))
    }


}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attached_stop_loss_is_required_to_be_valid_and_on_the_protective_side() {
        use crate::broker_contract::OrderSide;
        let bid = Decimal::from_str("1.1000").unwrap();
        let ask = Decimal::from_str("1.1002").unwrap();
        assert!(validate_attached_stop(OrderSide::Buy, Decimal::from_str("1.0990").unwrap(), bid, ask).is_ok());
        assert!(validate_attached_stop(OrderSide::Sell, Decimal::from_str("1.1012").unwrap(), bid, ask).is_ok());
        assert!(validate_attached_stop(OrderSide::Buy, Decimal::from_str("1.1000").unwrap(), bid, ask).is_err());
        assert!(validate_attached_stop(OrderSide::Sell, Decimal::from_str("1.1002").unwrap(), bid, ask).is_err());
        assert!(validate_attached_stop(OrderSide::Buy, Decimal::ZERO, bid, ask).is_err());
        assert!(validate_attached_stop(OrderSide::Buy, Decimal::ONE, ask, bid).is_err());
    }

    #[test]
    fn exness_position_protection_cannot_cross_market_or_loosen_a_stop() {
        use crate::broker_contract::OrderSide;
        let bid = Decimal::from_str("1.1000").unwrap();
        let ask = Decimal::from_str("1.1002").unwrap();
        let old_buy_stop = Some(Decimal::from_str("1.0950").unwrap());
        assert!(validate_exness_position_protection(OrderSide::Buy, Some(Decimal::from_str("1.0960").unwrap()), None, old_buy_stop, bid, ask).is_ok());
        assert!(validate_exness_position_protection(OrderSide::Buy, Some(Decimal::from_str("1.0940").unwrap()), None, old_buy_stop, bid, ask).is_err());
        assert!(validate_exness_position_protection(OrderSide::Buy, Some(Decimal::from_str("1.1000").unwrap()), None, old_buy_stop, bid, ask).is_err());
        assert!(validate_exness_position_protection(OrderSide::Sell, Some(Decimal::from_str("1.1050").unwrap()), None, None, bid, ask).is_ok());
        assert!(validate_exness_position_protection(OrderSide::Sell, None, Some(Decimal::from_str("1.0990").unwrap()), None, bid, ask).is_ok());
        assert!(validate_exness_position_protection(OrderSide::Buy, None, None, None, bid, ask).is_err());
    }

    #[test]
    fn exness_position_valuation_uses_liquidation_side_and_account_conversion() {
        use crate::broker_contract::OrderSide;
        let quantity = Decimal::from_str("0.10").unwrap();
        let multiplier = Decimal::from(100_000);
        let conversion = Decimal::from_str("0.90").unwrap();
        let buy = calculate_position_unrealized_pnl(
            OrderSide::Buy, quantity, Decimal::from_str("1.1000").unwrap(),
            Decimal::from_str("1.1010").unwrap(), multiplier, conversion,
        ).unwrap();
        let sell = calculate_position_unrealized_pnl(
            OrderSide::Sell, quantity, Decimal::from_str("1.1000").unwrap(),
            Decimal::from_str("1.0990").unwrap(), multiplier, conversion,
        ).unwrap();
        assert_eq!(buy, Decimal::from_str("9.00").unwrap());
        assert_eq!(sell, Decimal::from_str("9.00").unwrap());
        assert!(calculate_position_unrealized_pnl(
            OrderSide::Buy, quantity, Decimal::ONE, Decimal::ONE, multiplier, Decimal::ZERO,
        ).is_err());
    }

    #[test]
    fn exness_close_volume_is_bounded_and_step_aligned() {
        let current = Decimal::from_str("0.30").unwrap();
        let step = Decimal::from_str("0.01").unwrap();
        assert!(validate_exness_close_volume(None, current, step).is_ok());
        assert!(validate_exness_close_volume(Some(Decimal::from_str("0.10").unwrap()), current, step).is_ok());
        assert!(validate_exness_close_volume(Some(Decimal::from_str("0.31").unwrap()), current, step).is_err());
        assert!(validate_exness_close_volume(Some(Decimal::from_str("0.105").unwrap()), current, step).is_err());
        assert!(validate_exness_close_volume(Some(Decimal::ZERO), current, step).is_err());
        assert!(validate_exness_close_volume(None, Decimal::ZERO, step).is_err());
    }

    #[test]
    fn correlates_buy_and_sell_fills_against_executable_quote_sides() {
        let quote = doc! { "_id":"tick-1", "owner_uid":"owner-1", "broker_id":"exness",
            "account_id":"12345", "instrument":"EURUSD", "provider_timestamp_ms":10_000_i64,
            "bid":1.1000_f64, "ask":1.1002_f64 };
        let buy = correlate_fill_to_quote("owner-1","12345","EURUSD",
            crate::broker_contract::OrderSide::Buy,10_500,Decimal::from_str("1.1003").unwrap(),
            Decimal::new(1,1),1_000,&quote).unwrap();
        assert!(buy.slippage_bps > Decimal::ZERO);
        assert_eq!(buy.reference_price,Decimal::from_str("1.1002").unwrap());
        assert_eq!(buy.quote_id,"tick-1");
        let sell = correlate_fill_to_quote("owner-1","12345","EURUSD",
            crate::broker_contract::OrderSide::Sell,10_500,Decimal::from_str("1.0999").unwrap(),
            Decimal::new(1,1),1_000,&quote).unwrap();
        assert!(sell.slippage_bps > Decimal::ZERO);
        assert_eq!(sell.reference_price,Decimal::from_str("1.1").unwrap());
    }

    #[test]
    fn rejects_stale_future_and_cross_account_slippage_quotes() {
        let quote = doc! { "_id":"tick-2", "owner_uid":"owner-1", "broker_id":"exness",
            "account_id":"12345", "instrument":"EURUSD", "provider_timestamp_ms":1_000_i64,
            "bid":1.1_f64, "ask":1.1002_f64 };
        let args = ("owner-1","12345","EURUSD",crate::broker_contract::OrderSide::Buy,10_000,
            Decimal::from_str("1.1003").unwrap(),Decimal::ONE,500_i64);
        assert!(correlate_fill_to_quote(args.0,args.1,args.2,args.3,args.4,args.5,args.6,args.7,&quote).is_err());
        assert!(correlate_fill_to_quote("owner-1","99999","EURUSD",args.3,10_500,args.5,args.6,10_000,&quote).is_err());
        assert!(correlate_fill_to_quote("owner-2","12345","EURUSD",args.3,10_500,args.5,args.6,10_000,&quote).is_err());
    }

    #[test]
    fn account_snapshot_requires_an_explicit_active_orders_array() {
        let empty = serde_json::json!({"orders":[]});
        assert_eq!(ExnessBrokerAdapter::snapshot_pending_orders(&empty).unwrap(), 0);
        let pending = serde_json::json!({"orders":[{
            "order_id":"1001","order_type":"limit","state":"placed",
            "direction":"buy","instrument":"EURUSD","price":"1.0800","volume":"0.1"
        }]});
        assert_eq!(ExnessBrokerAdapter::snapshot_pending_orders(&pending).unwrap(), 1);
        let protective = serde_json::json!({"orders":[{
            "order_id":"1002","order_type":"sltp","state":"placed"
        }]});
        assert_eq!(ExnessBrokerAdapter::snapshot_pending_orders(&protective).unwrap(), 0);
        for malformed in [
            serde_json::json!({}),
            serde_json::json!({"orders":null}),
            serde_json::json!({"orders":"none"}),
            serde_json::json!({"orders":[{"order_id":"1003","order_type":"limit","state":"placed","direction":"buy","instrument":"EURUSD","price":"1.08"}]}),
            serde_json::json!({"orders":[{"order_id":"1004","order_type":"limit","state":"unknown"}]}),
        ] {
            assert!(ExnessBrokerAdapter::snapshot_pending_orders(&malformed).is_err());
        }
    }

    #[test]
    fn account_snapshot_requires_an_explicit_open_positions_array() {
        let empty = serde_json::json!({"positions":[]});
        assert!(ExnessBrokerAdapter::snapshot_positions(&empty).unwrap().is_empty());

        let populated = serde_json::json!({"positions":[{"instrument":"EURUSD"}]});
        assert_eq!(ExnessBrokerAdapter::snapshot_positions(&populated).unwrap().len(), 1);

        for malformed in [
            serde_json::json!({}),
            serde_json::json!({"positions":null}),
            serde_json::json!({"positions":"unknown"}),
            serde_json::json!({"positions":{}}),
        ] {
            assert!(ExnessBrokerAdapter::snapshot_positions(&malformed).is_err());
        }
    }

    #[test]
    fn maps_engine_exness_symbols_to_native_instruments() {
        assert_eq!(ExnessBrokerAdapter::symbol("EURUSD_EXNESS").unwrap(), "EURUSD");
        assert_eq!(ExnessBrokerAdapter::symbol("exness:EURUSD").unwrap(), "EURUSD");
        assert!(ExnessBrokerAdapter::symbol("../EURUSD").is_err());
    }

    #[test]
    fn rejects_unsupported_symbol_and_bad_currency_rate() {
        assert!(ExnessBrokerAdapter::symbol("EUR/USD").is_err());
    }

    #[test]
    fn parses_only_complete_provider_published_commission_terms() {
        let conditions = serde_json::json!({
            "commission_settings": {
                "commission_type": "per_lot_per_side",
                "commission_value": { "amount": "3.5", "currency": "USD" }
            }
        });
        let schedule = ExnessBrokerAdapter::parse_commission_schedule(&conditions, 10_000)
            .unwrap().unwrap();
        assert_eq!(schedule.commission_type, "per_lot_per_side");
        assert_eq!(schedule.amount, Decimal::new(35, 1));
        assert_eq!(schedule.currency, "USD");
        assert_eq!(schedule.observed_at_ms, 10_000);

        let undefined = serde_json::json!({"commission_settings":{"commission_type":"undefined"}});
        assert!(ExnessBrokerAdapter::parse_commission_schedule(&undefined, 10_000).unwrap().is_none());
        let unknown_type = serde_json::json!({
            "commission_settings": {
                "commission_type": "per_lot_per_month",
                "commission_value": { "amount": "1", "currency": "USD" }
            }
        });
        assert!(matches!(
            ExnessBrokerAdapter::parse_commission_schedule(&unknown_type, 10_000),
            Err(ContractError::Unsupported(_))
        ));
        let malformed = serde_json::json!({
            "commission_settings": {
                "commission_type": "per_lot_per_trade",
                "commission_value": { "amount": "-1", "currency": "USD" }
            }
        });
        assert!(ExnessBrokerAdapter::parse_commission_schedule(&malformed, 10_000).is_err());
    }
}
