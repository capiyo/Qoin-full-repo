//! Owner-scoped Exness execution adapter. Credentials are loaded from the encrypted
//! MongoDB envelope for each call and never retained in the adapter instance.
use async_trait::async_trait;
use mongodb::{bson::{doc, Document}, Database};
use rust_decimal::Decimal;
use serde_json::Value;
use std::str::FromStr;
use zeroize::Zeroize;

use crate::{
    broker_contract::{
        AssetClass, BrokerAccountSnapshot, BrokerAdapter, BrokerCapabilities, DiscoveredBrokerAccount,
        BrokerExecutionReport, BrokerOrderReceipt, BrokerPendingOrderSnapshot,
        BrokerPositionSnapshot, BrokerQuote, ContractError, InstrumentSpec,
        NormalizedOrder, OrderSide, OrderType, QuantityUnit,
    },
    broker_credentials::load_user_credentials,
    broker_env::BrokerCredentials,
    exness_api::ExnessApiClient,
};

pub struct ExnessBrokerAdapter {
    database: Database,
}

impl ExnessBrokerAdapter {
    pub fn new(database: Database) -> Self { Self { database } }

    async fn client(&self, owner_uid: &str, account_id: &str) -> Result<ExnessApiClient, ContractError> {
        if owner_uid.trim().is_empty() || account_id.trim().is_empty() {
            return Err(ContractError::InvalidAccount("verified Exness owner and account are required".into()));
        }
        let mut payload = load_user_credentials(&self.database, owner_uid, "exness", account_id)
            .await.map_err(ContractError::InvalidAccount)?;
        if payload.account_id != account_id {
            return Err(ContractError::InvalidAccount("Exness encrypted credentials do not authorize this account".into()));
        }
        let credentials = BrokerCredentials::from_user_exness_credentials(
            payload.api_key.clone(),
            payload.private_signing_key.clone(),
            payload.account_id.clone(),
            payload.trader_gateway.clone(),
            payload.payments_api_host.clone(),
        ).map_err(ContractError::InvalidAccount)?;
        payload.api_key.zeroize();
        payload.private_signing_key.zeroize();
        payload.account_id.zeroize();
        let client = ExnessApiClient::from_credentials(&credentials, account_id)
            .map_err(ContractError::InvalidAccount)?
            .with_tick_persistence(self.database.clone(), owner_uid)
            .map_err(ContractError::InvalidAccount)?;
        Ok(client)
    }

    fn data(value: &Value) -> &Value {
        value.get("payload").or_else(|| value.get("data")).unwrap_or(value)
    }

    fn decimal(value: &Value, keys: &[&str]) -> Option<Decimal> {
        fn visit(value: &Value, keys: &[&str], depth: u8) -> Option<Decimal> {
            if depth == 0 { return None; }
            if let Some(object) = value.as_object() {
                for key in keys {
                    let Some(raw) = object.get(*key) else { continue; };
                    let text = raw.as_str().map(str::to_owned)
                        .or_else(|| raw.as_number().map(ToString::to_string));
                    if let Some(number) = text.and_then(|text| Decimal::from_str(&text).ok()) {
                        return Some(number);
                    }
                }
                for child in object.values() {
                    if let Some(number) = visit(child, keys, depth - 1) { return Some(number); }
                }
            } else if let Some(array) = value.as_array() {
                for child in array {
                    if let Some(number) = visit(child, keys, depth - 1) { return Some(number); }
                }
            }
            None
        }
        visit(value, keys, 5)
    }

    fn text(value: &Value, keys: &[&str]) -> Option<String> {
        crate::providers::exness::config::extract_text_value(value, keys)
    }

    fn direct_text(value:&Value,keys:&[&str])->Option<String>{
        keys.iter().find_map(|key|value.get(*key).and_then(Value::as_str).map(str::to_owned))
    }

    fn timestamp(value: &Value, keys: &[&str]) -> Option<i64> {
        let raw = keys.iter().find_map(|key| value.get(*key))?;
        if let Some(text) = raw.as_str() {
            if let Ok(date) = chrono::DateTime::parse_from_rfc3339(text) {
                return Some(date.timestamp_millis());
            }
            if let Ok(number) = text.parse::<i64>() {
                return Some(if number > 10_000_000_000 { number } else { number.saturating_mul(1000) });
            }
        }
        raw.as_i64().map(|number| if number > 10_000_000_000 { number } else { number.saturating_mul(1000) })
    }

    fn open_position_payload(order:&NormalizedOrder, stop_loss:Decimal)->Value{
        serde_json::json!({
            "instrument":order.instrument_id,
            "direction":match order.side{OrderSide::Buy=>"buy",OrderSide::Sell=>"sell"},
            "volume":order.quantity.normalize().to_string(),
            "order_type":"market",
            "client_request_id":order.client_order_id,
            "stop_loss_price":stop_loss.normalize().to_string()
        })
    }

    fn receipt(account_id: &str, client_order_id: &str, acknowledgement: &Value, status: &str)
        -> Result<BrokerOrderReceipt, ContractError>
    {
        let payload = Self::data(acknowledgement);
        let operation_id = Self::text(payload, &["operation_id"])
            .filter(|id| id.len() <= 20 && id.bytes().all(|byte| byte.is_ascii_digit()))
            .ok_or_else(|| ContractError::ExistingOrder(
                "Exness acknowledgement did not contain a durable numeric operation ID; reconcile before retry".into()
            ))?;
        Ok(BrokerOrderReceipt {
            broker_id: "exness".into(),
            account_id: account_id.into(),
            client_order_id: client_order_id.into(),
            broker_order_id: operation_id,
            status: status.into(),
            accepted_at_ms: chrono::Utc::now().timestamp_millis(),
            raw_status: Self::text(payload, &["status"]),
        })
    }

    async fn operation_receipt(
        &self, client: &ExnessApiClient, account_id: &str, client_order_id: &str,
        acknowledgement: Value,
    ) -> Result<BrokerOrderReceipt, ContractError> {
        let mut receipt = Self::receipt(account_id, client_order_id, &acknowledgement, "accepted")?;
        match client.wait_for_operation(&receipt.broker_order_id, std::time::Duration::from_secs(15)).await {
            Ok(status) => {
                receipt.raw_status = Self::text(Self::data(&status), &["status"]);
                receipt.status = "accepted".into();
                Ok(receipt)
            }
            Err(error) if error.contains("remains pending") || error.contains("ambiguous") || error.contains("reconcile") => {
                Err(ContractError::ExistingOrder(format!(
                    "Exness operation {} is unresolved; do not resubmit client order {}: {error}",
                    receipt.broker_order_id, client_order_id
                )))
            }
            Err(error) => Err(ContractError::Rejected(error)),
        }
    }

    async fn snapshot_positions(
        &self, client: &ExnessApiClient, owner_uid: &str, account_id: &str,
    ) -> Result<(Value, Vec<BrokerPositionSnapshot>), ContractError> {
        let snapshot = client.get_snapshot().await.map_err(ContractError::Broker)?;
        let payload = Self::data(&snapshot);
        let rows = payload.get("positions").and_then(Value::as_array)
            .ok_or_else(|| ContractError::Broker("Exness account snapshot omitted its complete positions array".into()))?;
        let now = chrono::Utc::now().timestamp_millis();
        let mut positions = Vec::with_capacity(rows.len());
        for row in rows {
            let position_id = Self::text(row, &["position_id", "id"])
                .ok_or_else(|| ContractError::Broker("Exness position omitted its stable ID".into()))?;
            let instrument_id = Self::text(row, &["instrument", "symbol", "instrument_id"])
                .ok_or_else(|| ContractError::Broker("Exness position omitted its instrument".into()))?;
            let side = match Self::text(row, &["direction", "side"]).unwrap_or_default().to_ascii_lowercase().as_str() {
                "buy" | "long" => OrderSide::Buy,
                "sell" | "short" => OrderSide::Sell,
                _ => return Err(ContractError::Broker("Exness position side is unknown".into())),
            };
            let quantity = Self::decimal(row, &["volume", "quantity"])
                .filter(|value| *value > Decimal::ZERO)
                .ok_or_else(|| ContractError::Broker("Exness position volume is missing or invalid".into()))?;
            let entry_price = Self::decimal(row, &["open_price", "entry_price", "price"])
                .filter(|value| *value > Decimal::ZERO)
                .ok_or_else(|| ContractError::Broker("Exness position entry price is missing".into()))?;
            let mark_price = Self::decimal(row, &["current_price", "mark_price", "market_price"])
                .filter(|value| *value > Decimal::ZERO)
                .ok_or_else(|| ContractError::Broker("Exness position mark price is missing".into()))?;
            let unrealized_pnl = Self::decimal(row, &["unrealized_pnl", "profit", "floating_profit"])
                .ok_or_else(|| ContractError::Broker("Exness position omitted floating PnL".into()))?;
            let position = BrokerPositionSnapshot {
                broker_id: "exness".into(), account_id: account_id.into(),
                position_id, instrument_id, side, quantity, entry_price, mark_price,
                unrealized_pnl,
                stop_loss: Self::decimal(row, &["stop_loss_price", "stop_loss"]),
                take_profit: Self::decimal(row, &["take_profit_price", "take_profit"]),
                observed_at_ms: now,
            };
            position.validate("exness", account_id)
                .map_err(|error| ContractError::Broker(error.to_string()))?;
            positions.push(position);
        }
        let _ = owner_uid;
        Ok((snapshot, positions))
    }

    async fn account_details(&self, client: &ExnessApiClient) -> Result<Value, ContractError> {
        client.get_account_details().await.map_err(ContractError::Broker)
    }

    // Native states documented by the existing Exness operation polling contract.
    // Unknown provider values deliberately remain unknown; do not use shared aliases.
    fn canonical_operation_state(value: Option<&str>) -> &'static str {
        match value.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
            Some("accepted") => "accepted",
            Some("pending" | "processing" | "in_progress") => "pending",
            Some("confirmed" | "completed" | "executed" | "filled") => "filled",
            Some("rejected" | "failed") => "rejected",
            Some("cancelled" | "canceled") => "cancelled",
            _ => "unknown",
        }
    }

    fn reports_from_deals(
        account_id:&str, broker_order_id:&str, deals:Vec<Value>,
    )->Result<Vec<BrokerExecutionReport>,ContractError>{
        let mut matching=Vec::new();
        for deal in deals{
            let provider_order_id=Self::text(&deal,&["operation_id","order_id","position_operation_id"])
                .ok_or_else(||ContractError::Unsupported("Exness deal history omitted operation/order identity needed to reconcile fills".into()))?;
            if provider_order_id==broker_order_id{matching.push(deal);}
        }
        matching.sort_by_key(|deal|Self::timestamp(deal,&["event_time","timestamp","time","created_at"]).unwrap_or(0));
        let mut cumulative=Decimal::ZERO;
        let mut reports=Vec::with_capacity(matching.len());
        for(index,deal)in matching.iter().enumerate(){
            let quantity=Self::decimal(deal,&["volume","quantity","executed_volume"])
                .filter(|value|*value>Decimal::ZERO)
                .ok_or_else(||ContractError::Broker("Exness deal omitted fill quantity".into()))?;
            let price=Self::decimal(deal,&["price","execution_price","open_price"])
                .filter(|value|*value>Decimal::ZERO)
                .ok_or_else(||ContractError::Broker("Exness deal omitted fill price".into()))?;
            cumulative=cumulative.checked_add(quantity)
                .ok_or_else(||ContractError::Broker("Exness fill quantity overflow".into()))?;
            let execution_id=Self::text(deal,&["deal_id","id","transaction_id"])
                .ok_or_else(||ContractError::Broker("Exness deal omitted stable execution ID".into()))?;
            let fee_amount=Self::decimal(deal,&["commission","commission_amount","fee"]);
            let fee_currency=Self::text(deal,&["commission_currency","fee_currency","currency"]);
            if fee_amount.is_some()!=fee_currency.is_some(){
                return Err(ContractError::Broker("Exness deal fee amount/currency pair is incomplete".into()));
            }
            reports.push(BrokerExecutionReport{
                broker_id:"exness".into(),account_id:account_id.into(),broker_order_id:broker_order_id.into(),
                execution_id,cumulative_quantity:cumulative,last_fill_quantity:quantity,last_fill_price:price,
                fee_amount,fee_currency,
                realized_pnl:Self::decimal(deal,&["realized_pnl","realized_profit","profit","pnl"]),
                // Only the explicit position_id field is a native position identity.
                // Deal IDs and operation IDs identify executions/orders, not positions.
                provider_position_id: Self::text(deal, &["position_id"]),
                event_time_ms:Self::timestamp(deal,&["event_time","timestamp","time","created_at"])
                    .ok_or_else(||ContractError::Broker(format!("Exness deal {index} omitted event time")))?,
            });
        }
        Ok(reports)
    }

    fn pending_orders_from_snapshot(
        account_id: &str,
        snapshot: &Value,
    ) -> Result<Vec<BrokerPendingOrderSnapshot>, ContractError> {
        let data = Self::data(snapshot);
        let rows = data.get("pending_orders").and_then(Value::as_array)
            .or_else(|| data.get("orders").and_then(Value::as_array))
            .ok_or_else(|| ContractError::Unsupported(
                "Exness snapshot does not expose a complete native pending-order array".into()
            ))?;
        let observed_at_ms = chrono::Utc::now().timestamp_millis();
        let mut seen = std::collections::HashSet::with_capacity(rows.len());
        let mut result = Vec::with_capacity(rows.len());
        for row in rows {
            let broker_order_id = Self::text(row, &["order_id", "orderId", "id"])
                .filter(|value| !value.trim().is_empty())
                .ok_or_else(|| ContractError::Broker("Exness pending order omitted its stable native order ID".into()))?;
            if !seen.insert(broker_order_id.clone()) {
                return Err(ContractError::Broker("Exness pending-order snapshot duplicated a native order ID".into()));
            }
            let client_order_id = Self::text(row, &["client_request_id", "client_order_id", "clientOrderId"])
                .filter(|value| !value.trim().is_empty())
                .ok_or_else(|| ContractError::Unsupported(
                    "Exness pending order omitted its client request identity; complete reconciliation cannot be proven".into()
                ))?;
            let instrument_id = Self::text(row, &["instrument", "symbol", "instrument_id"])
                .filter(|value| !value.trim().is_empty())
                .ok_or_else(|| ContractError::Broker("Exness pending order omitted its instrument".into()))?;
            let raw_status = Self::text(row, &["status", "order_status"])
                .ok_or_else(|| ContractError::Broker("Exness pending order omitted native status".into()))?;
            let status = match raw_status.trim().to_ascii_lowercase().as_str() {
                "accepted" => "accepted",
                "pending" | "processing" | "in_progress" => "pending",
                "partially_filled" | "partial" | "partiallyfilled" => "partially_filled",
                _ => return Err(ContractError::Unsupported(format!(
                    "Exness pending-order inventory contains unrecognized or terminal state {raw_status}"
                ))),
            };
            let requested_quantity = Self::decimal(row, &["volume", "quantity", "requested_volume", "original_volume"])
                .filter(|value| *value > Decimal::ZERO)
                .ok_or_else(|| ContractError::Broker("Exness pending order omitted positive requested volume".into()))?;
            let filled_quantity = Self::decimal(row, &["executed_volume", "filled_volume", "filled_quantity"])
                .unwrap_or(Decimal::ZERO);
            let order_type = Self::text(row, &["order_type", "type", "orderType"])
                .unwrap_or_default().to_ascii_lowercase();
            let is_protective = matches!(order_type.as_str(),
                "stop_loss" | "take_profit" | "sltp" | "stoploss" | "takeprofit"
            ) || row.get("is_protective").and_then(Value::as_bool) == Some(true);
            let item = BrokerPendingOrderSnapshot {
                broker_id: "exness".into(),
                account_id: account_id.into(),
                broker_order_id,
                client_order_id,
                instrument_id,
                status: status.into(),
                requested_quantity,
                filled_quantity,
                is_protective,
                observed_at_ms,
            };
            item.validate("exness", account_id)?;
            result.push(item);
        }
        Ok(result)
    }

    async fn operation_by_client_id(
        &self, owner_uid: &str, account_id: &str, client_order_id: &str,
    ) -> Result<Option<Document>, ContractError> {
        let operations = self.database.collection::<Document>("broker_operations");
        operations.find_one(doc! {
            "owner_uid": owner_uid, "broker_id": "exness", "account_id": account_id,
            "idempotency_key": client_order_id
        }, None).await.map_err(|_| ContractError::Broker("Exness operation journal lookup failed".into()))
    }
}

#[async_trait]
impl BrokerAdapter for ExnessBrokerAdapter {
    fn broker_id(&self) -> &'static str { "exness" }
    fn supports_idempotency_key(&self) -> bool { true }

    async fn authorize_account(
        &self, owner_uid: &str, account_id: &str, _environment: &crate::broker_env::BrokerEnvironment,
        database: &Database,
    ) -> Result<(), ContractError> {
        let mapping = database.collection::<Document>("broker_accounts").find_one(doc! {
            "owner_uid": owner_uid, "broker_id": "exness", "account_id": account_id,
            "status": "active", "trading_enabled": true
        }, None).await.map_err(|_| ContractError::Broker("Exness account mapping lookup failed".into()))?;
        if mapping.is_none() {
            return Err(ContractError::InvalidAccount("Exness account is not active and enabled for this Qoin owner".into()));
        }
        let client = self.client(owner_uid, account_id).await?;
        let account = client.get_account_details().await.map_err(ContractError::Broker)?;
        let account_data=Self::data(&account);
        let settings=account_data.get("settings").unwrap_or(account_data);
        let remote_account_id=Self::direct_text(account_data,&["account_id","accountId","id"])
            .or_else(||Self::direct_text(settings,&["account_id","accountId","id"]));
        if remote_account_id.as_deref()!=Some(account_id) {
            return Err(ContractError::InvalidAccount("Exness account snapshot identity does not match the owner-linked account".into()));
        }
        let account_data=Self::data(&account);
        let settings=account_data.get("settings").unwrap_or(account_data);
        let account_status = Self::direct_text(settings, &["account_status", "status"]).unwrap_or_default();
        if !matches!(account_status.to_ascii_lowercase().as_str(), "active" | "enabled" | "open") {
            return Err(ContractError::InvalidAccount("Exness account is not in an active trading state".into()));
        }
        let trade_mode = Self::direct_text(settings, &["trade_mode", "trading_status"])
            .unwrap_or_default().to_ascii_lowercase();
        if !matches!(trade_mode.as_str(), "full" | "enabled" | "active" | "trade" | "real" | "demo") {
            return Err(ContractError::InvalidAccount("Exness provider account does not currently permit trading".into()));
        }
        Ok(())
    }

    async fn authorize_market_data_account(
        &self, owner_uid: &str, account_id: &str,
        _environment: &crate::broker_env::BrokerEnvironment,
        database: &Database,
    ) -> Result<(), ContractError> {
        let mapping = database.collection::<Document>("broker_accounts").find_one(doc! {
            "owner_uid": owner_uid, "broker_id": "exness", "account_id": account_id,
            "status": { "$in": ["active", "pending_verification"] }
        }, None).await.map_err(|_| ContractError::Broker("Exness market-data account mapping lookup failed".into()))?;
        if mapping.is_none() {
            return Err(ContractError::InvalidAccount("Exness account is not linked to this Qoin owner".into()));
        }
        let client = self.client(owner_uid, account_id).await?;
        let account = client.get_account_details().await.map_err(ContractError::Broker)?;
        let account_data = Self::data(&account);
        let settings = account_data.get("settings").unwrap_or(account_data);
        let remote_account_id = Self::direct_text(account_data, &["account_id", "accountId", "id"])
            .or_else(|| Self::direct_text(settings, &["account_id", "accountId", "id"]));
        if remote_account_id.as_deref() != Some(account_id) {
            return Err(ContractError::InvalidAccount("Exness market-data account identity does not match the owner-linked account".into()));
        }
        let account_status = Self::direct_text(settings, &["account_status", "status"]).unwrap_or_default();
        if !matches!(account_status.to_ascii_lowercase().as_str(), "active" | "enabled" | "open") {
            return Err(ContractError::InvalidAccount("Exness account is not active for market data".into()));
        }
        Ok(())
    }

    /// Enumerate this owner's already-linked Exness accounts and re-verify each
    /// against the provider. This is linked-account inventory, not native discovery
    /// of arbitrary accounts outside the credential vault.
    async fn discover_accounts(
        &self, owner_uid: &str, database: &Database,
    ) -> Result<Vec<DiscoveredBrokerAccount>, ContractError> {
        use futures_util::TryStreamExt;
        if owner_uid.trim().is_empty() {
            return Err(ContractError::InvalidAccount("verified owner identity is required for Exness account discovery".into()));
        }
        let connections = database.collection::<Document>("broker_connections");
        let mut cursor = connections.find(doc! {
            "owner_uid": owner_uid, "broker_id": "exness", "status": "active"
        }, None).await.map_err(|_| ContractError::Broker(
            "Exness linked-account discovery query failed".into()
        ))?;
        let mut accounts = Vec::new();
        while let Some(connection) = cursor.try_next().await.map_err(|_| ContractError::Broker(
            "Exness linked-account discovery cursor failed".into()
        ))? {
            let account_id = connection.get_str("account_id").map_err(|_| ContractError::InvalidAccount(
                "Exness active connection omitted its account identity".into()
            ))?.to_owned();
            let environment = connection.get_str("environment").unwrap_or("live").to_owned();
            let snapshot = self.account_snapshot(owner_uid, &account_id).await?;
            snapshot.validate()?;
            if !snapshot.broker_id.eq_ignore_ascii_case("exness") || snapshot.account_id != account_id {
                return Err(ContractError::InvalidAccount(
                    "Exness provider snapshot does not match the owner-linked account".into()
                ));
            }
            let account = DiscoveredBrokerAccount {
                broker_id: "exness".into(),
                account_id,
                display_name: connection.get_str("account_name").ok().map(str::to_owned),
                account_currency: Some(snapshot.account_currency),
                environment,
            };
            account.validate("exness")?;
            accounts.push(account);
        }
        accounts.sort_by(|left, right| left.account_id.cmp(&right.account_id));
        accounts.dedup_by(|left, right| left.account_id == right.account_id);
        Ok(accounts)
    }

    async fn capabilities(&self, owner_uid: &str, account_id: &str, _instrument_id: &str)
        -> Result<BrokerCapabilities, ContractError>
    {
        let _client = self.client(owner_uid, account_id).await?;
        Ok(BrokerCapabilities {
            market_orders: true, limit_orders: false, stop_orders: false, stop_limit_orders: false,
            native_protective_orders: true, amend_orders: true, cancel_orders: false,
            fractional_quantity: true, streaming_execution_reports: false,
            position_inventory: true, close_positions: true, partial_close_positions: true,
            position_protection: true, execution_history: true, commission_schedule: false,
            order_reconciliation: true, position_reconciliation: true, financing_costs: false,
            account_discovery: false, account_snapshots: true, instrument_discovery: true,
            instrument_specifications: true, internal_account_transfers: false,
            wallet_to_broker_funding: false, broker_to_wallet_withdrawals: false,
        })
    }

    async fn account_snapshot(&self, owner_uid: &str, account_id: &str) -> Result<BrokerAccountSnapshot, ContractError> {
        let client = self.client(owner_uid, account_id).await?;
        let details = self.account_details(&client).await?;
        let (snapshot, positions) = self.snapshot_positions(&client, owner_uid, account_id).await?;
        let data = Self::data(&snapshot);
        let settings = details.get("settings").unwrap_or(&details);
        let currency = crate::providers::exness::config::extract_currency_code(
            settings, &["currency", "account_currency"]
        ).ok_or_else(|| ContractError::Broker("Exness account currency is unavailable".into()))?;
        let balance = Self::decimal(data, &["balance", "account_balance"])
            .or_else(|| Self::decimal(settings, &["balance", "account_balance"]))
            .ok_or_else(|| ContractError::Broker("Exness account balance is unavailable".into()))?;
        let equity = Self::decimal(data, &["equity", "account_equity"])
            .or_else(|| Self::decimal(settings, &["equity", "account_equity"]))
            .ok_or_else(|| ContractError::Broker("Exness account equity is unavailable".into()))?;
        let available_margin = Self::decimal(data, &["free_margin", "available_margin", "margin_free"])
            .ok_or_else(|| ContractError::Broker("Exness available margin is unavailable".into()))?;
        let gross_exposure = Self::decimal(data, &["gross_exposure", "gross_exposure_amount"])
            .ok_or_else(|| ContractError::Broker("Exness gross exposure is unavailable; account risk snapshot is incomplete".into()))?;
        // The account risk snapshot and recovery inventory must be based on
        // the same complete provider array. A count-only field is not proof
        // that all active or protective orders have been enumerated.
        let pending_orders = Self::pending_orders_from_snapshot(account_id, &snapshot)?.len();
        let now = chrono::Utc::now().timestamp_millis();
        let midnight = chrono::Utc::now().date_naive().and_hms_opt(0, 0, 0)
            .ok_or_else(|| ContractError::Broker("UTC day boundary could not be calculated".into()))?
            .and_utc().timestamp_millis();
        let deals = client.get_deals_since(midnight, now).await.map_err(ContractError::Broker)?;
        let daily_realized_pnl = deals.iter().try_fold(Decimal::ZERO, |sum, deal| {
            let value = Self::decimal(deal, &["realized_pnl", "realized_profit", "profit", "pnl"])
                .ok_or_else(|| ContractError::Broker("Exness deal history omitted realized PnL".into()))?;
            sum.checked_add(value).ok_or_else(|| ContractError::Broker("Exness daily realized PnL overflow".into()))
        })?;
        let daily_unrealized_pnl = positions.iter().map(|position| position.unrealized_pnl)
            .fold(Decimal::ZERO, |sum, value| sum + value);
        let account_status = Self::text(settings, &["account_status", "status"]).unwrap_or_default();
        let trade_mode = Self::text(settings, &["trade_mode", "trading_status"]).unwrap_or_default();
        let result = BrokerAccountSnapshot {
            broker_id: "exness".into(), account_id: account_id.into(),
            account_currency: currency, balance: Some(balance),
            account_healthy: matches!(account_status.to_ascii_lowercase().as_str(), "active" | "enabled" | "open"),
            trading_enabled: matches!(trade_mode.to_ascii_lowercase().as_str(), "full" | "enabled" | "active" | "trade" | "real" | "demo"),
            equity, available_margin, gross_exposure, daily_realized_pnl, daily_unrealized_pnl,
            open_positions: positions.len(), pending_orders, observed_at_ms: now,
        };
        result.validate().map_err(|error| ContractError::Broker(error.to_string()))?;
        Ok(result)
    }

    async fn discover_instruments(&self, owner_uid: &str, account_id: &str) -> Result<Vec<String>, ContractError> {
        self.client(owner_uid, account_id).await?.get_instruments().await.map_err(ContractError::Broker)
    }

    async fn instrument_spec(&self, owner_uid: &str, account_id: &str, instrument_id: &str)
        -> Result<InstrumentSpec, ContractError>
    {
        let client = self.client(owner_uid, account_id).await?;
        let conditions = client.get_instrument_conditions(instrument_id).await.map_err(ContractError::Broker)?;
        let contract_multiplier = crate::providers::exness::config::extract_decimal_value(
            &conditions, &["contract_size", "contract_multiplier", "contract_value"]
        ).ok_or_else(|| ContractError::Broker("Exness instrument contract size is unavailable".into()))?;
        let tick_size = crate::providers::exness::config::extract_decimal_value(
            &conditions, &["tick_size", "price_step", "minimum_price_increment", "point_size"]
        ).or_else(|| crate::providers::exness::config::extract_u32_value(
            &conditions, &["point_digits", "pointDigits"]
        ).filter(|digits| *digits <= 12).map(|digits| Decimal::new(1, digits)))
            .ok_or_else(|| ContractError::Broker("Exness instrument tick size is unavailable".into()))?;
        let quantity_step = crate::providers::exness::config::extract_decimal_value(
            &conditions, &["volume_step", "quantity_step", "volume_increment"]
        ).ok_or_else(|| ContractError::Broker("Exness instrument volume step is unavailable".into()))?;
        let minimum_quantity = crate::providers::exness::config::extract_decimal_value(
            &conditions, &["minimum_volume", "min_volume", "minimum_quantity", "volume_min", "volumeMin"]
        ).ok_or_else(|| ContractError::Broker("Exness instrument minimum volume is unavailable".into()))?;
        let base_currency = crate::providers::exness::config::extract_currency_code(
            &conditions, &["base_currency", "baseCurrency", "base_asset"]
        );
        let quote_currency = crate::providers::exness::config::extract_currency_code(
            &conditions, &["quote_currency", "profit_currency", "profitCurrency", "currency_profit", "quote_asset"]
        ).ok_or_else(|| ContractError::Broker("Exness instrument quote currency is unavailable".into()))?;
        let account = self.account_details(&client).await?;
        let account_currency = crate::providers::exness::config::extract_currency_code(
            account.get("settings").unwrap_or(&account), &["currency", "account_currency"]
        ).ok_or_else(|| ContractError::Broker("Exness account currency is unavailable".into()))?;
        let conversion_rate = if quote_currency == account_currency { Decimal::ONE } else {
            crate::providers::exness::config::extract_decimal_value(
                &conditions, &["price_currency_to_account_rate", "conversion_rate", "quote_to_account_rate"]
            ).ok_or_else(|| ContractError::Broker("Exness quote-to-account conversion rate is unavailable".into()))?
        };
        let spec = InstrumentSpec {
            instrument_id: instrument_id.into(), broker_id: "exness".into(), venue_id: "exness".into(),
            broker_symbol: instrument_id.into(), asset_class: AssetClass::Forex,
            base_currency, quote_currency: quote_currency.clone(), settlement_currency: account_currency,
            quantity_unit: QuantityUnit::Lots, contract_multiplier, tick_size, quantity_step,
            minimum_quantity, minimum_notional: None, price_currency_to_account_rate: conversion_rate,
            conversion_rate_observed_at_ms: chrono::Utc::now().timestamp_millis(),
            derivative_definition: None,
        };
        spec.validate().map_err(|error| ContractError::InvalidInstrument(error.to_string()))?;
        Ok(spec)
    }

    async fn latest_quote(&self, owner_uid: &str, account_id: &str, instrument_id: &str)
        -> Result<BrokerQuote, ContractError>
    {
        let client = self.client(owner_uid, account_id).await?;
        client.ensure_tick_stream(instrument_id).await.map_err(ContractError::Broker)?;
        let tick = client.latest_cached_tick(instrument_id, 5_000).map_err(ContractError::Broker)?;
        let bid = Decimal::from_str(&tick.bid.to_string()).map_err(|_| ContractError::InvalidInstrument("Exness bid is invalid".into()))?;
        let ask = Decimal::from_str(&tick.ask.to_string()).map_err(|_| ContractError::InvalidInstrument("Exness ask is invalid".into()))?;
        Ok(BrokerQuote { broker_id:"exness".into(), account_id:account_id.into(),
            instrument_id:instrument_id.into(), bid, ask, observed_at_ms:tick.observed_at_ms })
    }

    async fn ensure_quote_streams(&self, owner_uid: &str, account_id: &str, instruments: &[String])
        -> Result<(), ContractError>
    {
        self.client(owner_uid, account_id).await?.ensure_tick_streams(instruments)
            .await.map_err(ContractError::Broker)
    }

    async fn stop_quote_streams(&self, owner_uid: &str, account_id: &str)
        -> Result<(), ContractError>
    {
        crate::exness_api::ExnessApiClient::stop_tick_stream_for_owner_account(
            owner_uid, account_id,
        ).await.map_err(ContractError::Broker)
    }

    async fn required_margin_account_currency(
        &self, owner_uid: &str, order: &NormalizedOrder, reference_price: Decimal,
    ) -> Result<Decimal, ContractError> {
        if order.reduce_only { return Ok(Decimal::ZERO); }
        let spec = self.instrument_spec(owner_uid, &order.account_id, &order.instrument_id).await?;
        let conditions = self.client(owner_uid, &order.account_id).await?
            .get_instrument_conditions(&order.instrument_id).await.map_err(ContractError::Broker)?;
        let margin_rate = crate::providers::exness::config::extract_decimal_value(
            &conditions, &["initial_margin_rate", "margin_rate", "margin_requirement_rate"]
        ).filter(|value| *value > Decimal::ZERO && *value <= Decimal::ONE)
            .ok_or_else(|| ContractError::Broker("Exness instrument initial margin rate is unavailable".into()))?;
        order.quantity.checked_mul(spec.contract_multiplier)
            .and_then(|value| value.checked_mul(reference_price))
            .and_then(|value| value.checked_mul(spec.price_currency_to_account_rate))
            .and_then(|value| value.checked_mul(margin_rate))
            .ok_or_else(|| ContractError::InvalidOrder("Exness margin arithmetic overflow".into()))
    }

    async fn submit_order(&self, owner_uid: &str, order: NormalizedOrder, protective_stop_price: Option<Decimal>)
        -> Result<BrokerOrderReceipt, ContractError>
    {
        let client = self.client(owner_uid, &order.account_id).await?;
        if order.order_type != OrderType::Market {
            return Err(ContractError::Unsupported("Exness adapter currently supports market orders only".into()));
        }
        if order.reduce_only {
            let positions = self.open_positions(owner_uid, &order.account_id).await?;
            let candidates: Vec<_> = positions.into_iter().filter(|position|
                position.instrument_id.eq_ignore_ascii_case(&order.instrument_id)
                    && position.side != order.side && position.quantity >= order.quantity
            ).collect();
            if candidates.len() != 1 {
                return Err(ContractError::InvalidOrder("Exness reduce-only order must match exactly one owner/account position with sufficient volume".into()));
            }
            return self.close_position(owner_uid, &order.account_id, &candidates[0].position_id,
                Some(order.quantity), &order.client_order_id).await;
        }
        let stop = protective_stop_price.ok_or_else(|| ContractError::InvalidOrder(
            "Exness opening market orders require an attached native stop-loss".into()
        ))?;
        let body=Self::open_position_payload(&order,stop);
        let acknowledgement = client.open_position(body, &order.client_order_id).await
            .map_err(|error| ContractError::ExistingOrder(format!(
                "Exness order outcome requires reconciliation; do not resubmit {}: {error}", order.client_order_id
            )))?;
        self.operation_receipt(&client, &order.account_id, &order.client_order_id, acknowledgement).await
    }

    async fn find_order_by_client_order_id(&self, owner_uid: &str, account_id: &str, client_order_id: &str)
        -> Result<Option<BrokerOrderReceipt>, ContractError>
    {
        let Some(record) = self.operation_by_client_id(owner_uid, account_id, client_order_id).await? else {
            return Ok(None);
        };
        let operation_id = record.get_str("provider_operation_id").unwrap_or_default();
        if operation_id.is_empty() {
            return Err(ContractError::ExistingOrder("Exness idempotency reservation exists without a confirmed operation ID; reconcile manually and do not resubmit".into()));
        }
        let client = self.client(owner_uid, account_id).await?;
        let status = client.get_operation_status(operation_id).await.map_err(ContractError::Broker)?;
        Ok(Some(BrokerOrderReceipt {
            broker_id:"exness".into(), account_id:account_id.into(), client_order_id:client_order_id.into(),
            broker_order_id:operation_id.into(),
            status:Self::canonical_operation_state(Self::text(Self::data(&status), &["status"]).as_deref()).into(),
            accepted_at_ms: record.get_i64("created_at_ms").ok().filter(|value| *value > 0)
                .ok_or_else(|| ContractError::Broker("Exness operation journal omitted its durable creation timestamp".into()))?,
            raw_status:Self::text(Self::data(&status), &["status"]),
        }))
    }

    async fn execution_reports(&self, owner_uid: &str, account_id: &str, broker_order_id: &str, from_ms: i64, to_ms: i64)
        -> Result<Vec<BrokerExecutionReport>, ContractError>
    {
        let client = self.client(owner_uid, account_id).await?;
        let deals = client.get_deals_since(from_ms, to_ms).await.map_err(ContractError::Broker)?;
        Self::reports_from_deals(account_id, broker_order_id, deals)
    }

    async fn order_status(&self, owner_uid: &str, account_id: &str, broker_order_id: &str)
        -> Result<BrokerOrderReceipt, ContractError>
    {
        let operation = self.database.collection::<Document>("broker_operations").find_one(doc! {
            "owner_uid":owner_uid, "broker_id":"exness", "account_id":account_id,
            "provider_operation_id":broker_order_id
        }, None).await.map_err(|_| ContractError::Broker("Exness operation journal lookup failed".into()))?
            .ok_or_else(|| ContractError::InvalidAccount("Exness operation is not owned by this Qoin account".into()))?;
        let client = self.client(owner_uid, account_id).await?;
        let status = client.get_operation_status(broker_order_id).await.map_err(ContractError::Broker)?;
        Ok(BrokerOrderReceipt {
            broker_id:"exness".into(), account_id:account_id.into(),
            client_order_id:operation.get_str("idempotency_key").unwrap_or_default().into(),
            broker_order_id:broker_order_id.into(),
            status:Self::canonical_operation_state(Self::text(Self::data(&status), &["status"]).as_deref()).into(),
            accepted_at_ms:operation.get_i64("created_at_ms").ok().filter(|value| *value > 0)
                .ok_or_else(||ContractError::Broker("Exness operation journal omitted its durable creation timestamp".into()))?,
            raw_status:Self::text(Self::data(&status), &["status"]),
        })
    }

    async fn cancel_order(&self, _owner_uid: &str, _account_id: &str, _broker_order_id: &str)
        -> Result<BrokerOrderReceipt, ContractError>
    {
        Err(ContractError::Unsupported("Exness adapter does not expose a verified pending-order cancellation endpoint".into()))
    }

    async fn modify_order(
        &self, owner_uid: &str, account_id: &str, broker_order_id: &str,
        price: Option<Decimal>, stop_loss: Option<Decimal>, take_profit: Option<Decimal>,
        idempotency_key: &str,
    ) -> Result<BrokerOrderReceipt, ContractError> {
        if price.is_none() && stop_loss.is_none() && take_profit.is_none() {
            return Err(ContractError::InvalidOrder("Exness order amendment has no changes".into()));
        }
        let client = self.client(owner_uid, account_id).await?;
        let mut body = serde_json::Map::new();
        if let Some(value) = price { body.insert("price".into(), serde_json::json!(value.normalize().to_string())); }
        if let Some(value) = stop_loss { body.insert("stop_loss_price".into(), serde_json::json!(value.normalize().to_string())); }
        if let Some(value) = take_profit { body.insert("take_profit_price".into(), serde_json::json!(value.normalize().to_string())); }
        let ack = client.modify_active_order(broker_order_id, Value::Object(body), idempotency_key)
            .await.map_err(ContractError::ExistingOrder)?;
        self.operation_receipt(&client, account_id, idempotency_key, ack).await
    }

    async fn pending_order_inventory(
        &self, owner_uid: &str, account_id: &str,
    ) -> Result<Vec<BrokerPendingOrderSnapshot>, ContractError> {
        let client = self.client(owner_uid, account_id).await?;
        let snapshot = client.get_snapshot().await.map_err(ContractError::Broker)?;
        Self::pending_orders_from_snapshot(account_id, &snapshot)
    }

    async fn open_positions(&self, owner_uid: &str, account_id: &str)
        -> Result<Vec<BrokerPositionSnapshot>, ContractError>
    {
        let client = self.client(owner_uid, account_id).await?;
        let (_, positions) = self.snapshot_positions(&client, owner_uid, account_id).await?;
        Ok(positions)
    }

    async fn modify_position_protection(
        &self, owner_uid: &str, account_id: &str, position_id: &str,
        stop_loss: Option<Decimal>, take_profit: Option<Decimal>, idempotency_key: &str,
    ) -> Result<BrokerOrderReceipt, ContractError> {
        if stop_loss.is_none() && take_profit.is_none() {
            return Err(ContractError::InvalidOrder("Exness position protection amendment has no changes".into()));
        }
        let client = self.client(owner_uid, account_id).await?;
        let mut body = serde_json::Map::new();
        if let Some(value) = stop_loss { body.insert("stop_loss_price".into(), serde_json::json!(value.normalize().to_string())); }
        if let Some(value) = take_profit { body.insert("take_profit_price".into(), serde_json::json!(value.normalize().to_string())); }
        let ack = client.modify_active_order(position_id, Value::Object(body), idempotency_key)
            .await.map_err(ContractError::ExistingOrder)?;
        self.operation_receipt(&client, account_id, idempotency_key, ack).await
    }

    async fn close_position(
        &self, owner_uid: &str, account_id: &str, position_id: &str,
        volume: Option<Decimal>, idempotency_key: &str,
    ) -> Result<BrokerOrderReceipt, ContractError> {
        let client = self.client(owner_uid, account_id).await?;
        let ack = client.close_position(position_id, volume, idempotency_key)
            .await.map_err(ContractError::ExistingOrder)?;
        self.operation_receipt(&client, account_id, idempotency_key, ack).await
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    #[ignore = "requires QOIN_TEST_MONGODB_URI; uses only the local MongoDB operation journal and never contacts Exness"]
    async fn unresolved_exness_operation_survives_adapter_restart_without_resubmit() {
        let uri=std::env::var("QOIN_TEST_MONGODB_URI").expect("test MongoDB URI");
        let client=mongodb::Client::with_uri_str(&uri).await.unwrap();
        let database=client.database("qoin_exness_idempotency_test");
        let operations=database.collection::<Document>("broker_operations");
        operations.insert_one(doc!{
            "owner_uid":"owner-1","broker_id":"exness","account_id":"10001",
            "idempotency_key":"qoin-exness-unknown","action":"open_position",
            "status":"dispatch_reserved","created_at_ms":chrono::Utc::now().timestamp_millis()
        },None).await.unwrap();
        let adapter=ExnessBrokerAdapter::new(database.clone());
        drop(adapter);
        let restarted=ExnessBrokerAdapter::new(database.clone());
        let result=restarted.find_order_by_client_order_id(
            "owner-1","10001","qoin-exness-unknown"
        ).await;
        assert!(matches!(result,Err(ContractError::ExistingOrder(_))));
        operations.delete_many(doc!{
            "owner_uid":"owner-1","broker_id":"exness","account_id":"10001",
            "idempotency_key":"qoin-exness-unknown"
        },None).await.unwrap();
    }

    #[test]
    fn exness_execution_reports_copy_only_explicit_native_position_ids() {
        let linked = ExnessBrokerAdapter::reports_from_deals(
            "10001", "operation-1", vec![serde_json::json!({
                "operation_id":"operation-1", "deal_id":"deal-1",
                "position_id":"position-77", "volume":"0.2", "price":"1.08",
                "event_time":1_700_000_000_000_i64
            })],
        ).unwrap();
        assert_eq!(linked.len(), 1);
        assert_eq!(linked[0].provider_position_id.as_deref(), Some("position-77"));

        let unlinked = ExnessBrokerAdapter::reports_from_deals(
            "10001", "operation-1", vec![serde_json::json!({
                "operation_id":"operation-1", "deal_id":"deal-2",
                "volume":"0.2", "price":"1.08", "event_time":1_700_000_000_001_i64
            })],
        ).unwrap();
        assert_eq!(unlinked.len(), 1);
        assert_eq!(unlinked[0].provider_position_id, None);
    }

    #[test]
    fn opening_exness_market_payload_requires_native_stop_and_idempotency_key() {
        let order=NormalizedOrder{
            client_order_id:"qoin-exness-1".into(),account_id:"10001".into(),instrument_id:"EURUSD".into(),
            side:OrderSide::Buy,order_type:OrderType::Market,quantity:Decimal::new(2,1),
            limit_price:None,stop_price:None,time_in_force:Some("day".into()),reduce_only:false,
        };
        let payload=ExnessBrokerAdapter::open_position_payload(&order,Decimal::new(105,3));
        assert_eq!(payload["instrument"],"EURUSD");
        assert_eq!(payload["direction"],"buy");
        assert_eq!(payload["volume"],"0.2");
        assert_eq!(payload["client_request_id"],"qoin-exness-1");
        assert_eq!(payload["stop_loss_price"],"0.105");
    }

    #[test]
    fn decimal_mapping_preserves_negative_realized_pnl_and_tries_aliases() {
        let payload = serde_json::json!({"data":{"deal":{"profit":"-12.75","commission":"0.25"}}});
        assert_eq!(ExnessBrokerAdapter::decimal(&payload, &["realized_pnl", "profit"]), Some(Decimal::new(-1275, 2)));
        assert_eq!(ExnessBrokerAdapter::decimal(&payload, &["commission_amount", "commission"]), Some(Decimal::new(25, 2)));
    }

    #[test]
    fn exness_receipts_require_a_provider_operation_id() {
        let valid = serde_json::json!({"data":{"operation_id":"123456","status":"accepted"}});
        let receipt = ExnessBrokerAdapter::receipt("10001", "qoin-order-1", &valid, "accepted")
            .expect("numeric operation ID");
        assert_eq!(receipt.broker_id, "exness");
        assert_eq!(receipt.account_id, "10001");
        assert_eq!(receipt.client_order_id, "qoin-order-1");
        assert_eq!(receipt.broker_order_id, "123456");

        let unresolved = serde_json::json!({"operation_id":"pending-id"});
        assert!(matches!(
            ExnessBrokerAdapter::receipt("10001", "qoin-order-2", &unresolved, "accepted"),
            Err(ContractError::ExistingOrder(_))
        ));
    }

    #[test]
    fn deal_history_maps_partial_fills_fees_realized_pnl_and_event_times() {
        let deals=vec![
            serde_json::json!({"operation_id":"123456","deal_id":"fill-1","volume":"0.2","price":"1.1000","commission":"0.01","commission_currency":"USD","profit":"-0.5","event_time":"2026-12-19T00:00:01Z"}),
            serde_json::json!({"operation_id":"123456","deal_id":"fill-2","volume":"0.3","price":"1.1010","commission":"0.02","commission_currency":"USD","profit":"0.2","event_time":"2026-12-19T00:00:02Z"}),
            serde_json::json!({"operation_id":"999999","deal_id":"other","volume":"1","price":"1.2","commission":"0","commission_currency":"USD","profit":"0","event_time":"2026-12-19T00:00:03Z"})
        ];
        let reports=ExnessBrokerAdapter::reports_from_deals("10001","123456",deals).unwrap();
        assert_eq!(reports.len(),2);
        assert_eq!(reports[0].cumulative_quantity,Decimal::new(2,1));
        assert_eq!(reports[1].cumulative_quantity,Decimal::new(5,1));
        assert_eq!(reports[0].fee_amount,Some(Decimal::new(1,2)));
        assert_eq!(reports[1].realized_pnl,Some(Decimal::new(2,1)));
        assert!(reports[1].event_time_ms>reports[0].event_time_ms);
    }

    #[test]
    fn operation_timestamps_accept_rfc3339_and_millisecond_epochs() {
        let iso = serde_json::json!({"event_time":"2026-12-19T00:00:00Z"});
        let epoch = serde_json::json!({"timestamp":1_800_000_000_000_i64});
        assert!(ExnessBrokerAdapter::timestamp(&iso, &["event_time"]).is_some());
        assert_eq!(
            ExnessBrokerAdapter::timestamp(&epoch, &["timestamp"]),
            Some(1_800_000_000_000_i64)
        );
    }
}


#[cfg(test)]
mod exness_native_operation_state_tests {
    use super::ExnessBrokerAdapter;

    #[test]
    fn only_documented_native_operation_states_are_normalized() {
        for (native, expected) in [
            ("accepted", "accepted"),
            ("pending", "pending"),
            ("processing", "pending"),
            ("in_progress", "pending"),
            ("confirmed", "filled"),
            ("completed", "filled"),
            ("executed", "filled"),
            ("filled", "filled"),
            ("rejected", "rejected"),
            ("failed", "rejected"),
            ("cancelled", "cancelled"),
            ("canceled", "cancelled"),
        ] {
            assert_eq!(ExnessBrokerAdapter::canonical_operation_state(Some(native)), expected);
        }
        assert_eq!(ExnessBrokerAdapter::canonical_operation_state(None), "unknown");
        assert_eq!(ExnessBrokerAdapter::canonical_operation_state(Some("")), "unknown");
        assert_eq!(ExnessBrokerAdapter::canonical_operation_state(Some("expired")), "unknown");
        assert_eq!(ExnessBrokerAdapter::canonical_operation_state(Some("complete-ish")), "unknown");
    }
}
