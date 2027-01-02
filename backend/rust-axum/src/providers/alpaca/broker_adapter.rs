//! Owner-scoped Alpaca equities adapter. Paper/live selection is stored with the
//! encrypted owner credential envelope; no deployment-wide key is used for linked accounts.
use async_trait::async_trait;
use mongodb::{bson::{doc, Document}, Database};
use reqwest::{Method, StatusCode};
use rust_decimal::Decimal;
use serde_json::Value;
use std::{str::FromStr, time::Duration};
use zeroize::Zeroize;

use crate::{
    broker_contract::{
        AssetClass, BrokerAccountSnapshot, BrokerAdapter, BrokerCapabilities,
        BrokerExecutionReport, BrokerOrderReceipt, BrokerPendingOrderSnapshot, BrokerPositionSnapshot,
        BrokerQuote, ContractError, DiscoveredBrokerAccount, InstrumentSpec, NormalizedOrder, OrderSide,
        OrderType, QuantityUnit,
    },
    broker_credentials::load_user_credentials,
    broker_env::BrokerEnvironment,
};

struct AlpacaSession {
    http: reqwest::Client,
    credentials: BrokerEnvironment,
    base_url: &'static str,
    data_url: String,
    environment: String,
}

pub struct AlpacaBrokerAdapter {
    database: Database,
}

impl AlpacaBrokerAdapter {
    pub fn new(database: Database) -> Self { Self { database } }

    async fn session(&self, owner_uid: &str, account_id: &str) -> Result<AlpacaSession, ContractError> {
        let mut payload = load_user_credentials(&self.database, owner_uid, "alpaca", account_id)
            .await.map_err(ContractError::InvalidAccount)?;
        let environment = payload.environment.trim().to_ascii_lowercase();
        let connection = self.database.collection::<Document>("broker_connections").find_one(doc!{
            "owner_uid":owner_uid,"broker_id":"alpaca","account_id":account_id,"status":"active"
        },None).await.map_err(|_|ContractError::Broker("Alpaca credential connection lookup failed".into()))?
            .ok_or_else(||ContractError::InvalidAccount("Alpaca encrypted credential connection is not active".into()))?;
        if connection.get_str("environment").ok()!=Some(environment.as_str()) {
            return Err(ContractError::InvalidAccount("Alpaca credential environment does not match the owner-linked connection".into()));
        }
        let base_url = match environment.as_str() {
            "paper" => {
                let configured = std::env::var("ALPACA_BASE_URL")
                    .unwrap_or_else(|_| "https://paper-api.alpaca.markets".to_owned());
                if configured.trim_end_matches('/') != "https://paper-api.alpaca.markets" {
                    return Err(ContractError::InvalidAccount(
                        "ALPACA_BASE_URL must be the official Alpaca paper endpoint for paper accounts".into()
                    ));
                }
                "https://paper-api.alpaca.markets"
            }
            "live" => "https://api.alpaca.markets",
            _ => return Err(ContractError::InvalidAccount("Alpaca account environment must be paper or live".into())),
        };
        if !payload.account_id.trim().is_empty() && payload.account_id != account_id {
            return Err(ContractError::InvalidAccount("Alpaca encrypted credentials do not authorize this account".into()));
        }
        let credentials = BrokerEnvironment::from_user_api_credentials(
            "alpaca", payload.api_key.clone(), payload.api_secret.clone(), account_id.to_owned(),
        ).map_err(ContractError::InvalidAccount)?;
        payload.api_key.zeroize();
        payload.api_secret.zeroize();
        payload.account_id.zeroize();
        let http = reqwest::Client::builder().https_only(true)
            .connect_timeout(Duration::from_secs(5)).timeout(Duration::from_secs(12))
            .redirect(reqwest::redirect::Policy::none()).build()
            .map_err(|_| ContractError::Broker("Alpaca HTTP client initialization failed".into()))?;
        let data_url = std::env::var("ALPACA_DATA_URL")
            .unwrap_or_else(|_| "https://data.alpaca.markets".to_owned());
        if data_url.trim_end_matches('/') != "https://data.alpaca.markets" {
            return Err(ContractError::InvalidAccount(
                "ALPACA_DATA_URL must be https://data.alpaca.markets".into()
            ));
        }
        Ok(AlpacaSession { http, credentials, base_url, data_url, environment })
    }

    fn decimal(value: &Value, keys: &[&str]) -> Option<Decimal> {
        fn walk(value: &Value, keys: &[&str], depth: u8) -> Option<Decimal> {
            if depth == 0 { return None; }
            if let Some(object) = value.as_object() {
                for key in keys {
                    if let Some(raw) = object.get(*key) {
                        let text = raw.as_str().map(str::to_owned)
                            .or_else(|| raw.as_number().map(ToString::to_string));
                        if let Some(number) = text.and_then(|value| Decimal::from_str(&value).ok()) {
                            return Some(number);
                        }
                    }
                }
                for child in object.values() {
                    if let Some(number) = walk(child, keys, depth - 1) { return Some(number); }
                }
            } else if let Some(array) = value.as_array() {
                for child in array {
                    if let Some(number) = walk(child, keys, depth - 1) { return Some(number); }
                }
            }
            None
        }
        walk(value, keys, 5)
    }

    fn text(value: &Value, keys: &[&str]) -> Option<String> {
        keys.iter().find_map(|key| value.get(*key).and_then(Value::as_str).map(str::to_owned))
    }

    fn time_ms(value: &Value, keys: &[&str]) -> Option<i64> {
        let raw = keys.iter().find_map(|key| value.get(*key))?;
        if let Some(text) = raw.as_str() {
            if let Ok(time) = chrono::DateTime::parse_from_rfc3339(text) { return Some(time.timestamp_millis()); }
            if let Ok(number) = text.parse::<i64>() { return Some(if number > 10_000_000_000 { number } else { number * 1000 }); }
        }
        raw.as_i64().map(|number| if number > 10_000_000_000 { number } else { number * 1000 })
    }

    async fn request(
        &self, session: &AlpacaSession, method: Method, path: &str,
        query: &[(&str, String)], body: Option<Value>, data_api: bool,
    ) -> Result<Value, ContractError> {
        let credentials = session.credentials.credentials("alpaca")
            .ok_or_else(|| ContractError::InvalidAccount("Alpaca owner credentials are unavailable".into()))?;
        let api_key = credentials.api_key().ok_or_else(|| ContractError::InvalidAccount("Alpaca API key is missing".into()))?;
        let api_secret = credentials.api_secret().ok_or_else(|| ContractError::InvalidAccount("Alpaca API secret is missing".into()))?;
        let origin = if data_api { session.data_url.as_str() } else { session.base_url };
        let mut request = session.http.request(method, format!("{origin}{path}"))
            .header("APCA-API-KEY-ID", api_key)
            .header("APCA-API-SECRET-KEY", api_secret)
            .header(reqwest::header::ACCEPT, "application/json");
        if !query.is_empty() { request = request.query(query); }
        if let Some(body) = body { request = request.json(&body); }
        let response = request.send().await.map_err(|error|
            ContractError::ExistingOrder(format!("Alpaca request outcome may be unknown; reconcile before retry: {error}"))
        )?;
        let status = response.status();
        let bytes = response.bytes().await.map_err(|error|
            ContractError::ExistingOrder(format!("Alpaca response outcome is unknown; reconcile before retry: {error}"))
        )?;
        if bytes.len() > 2 * 1024 * 1024 {
            return Err(ContractError::Broker("Alpaca response exceeded the bounded response size".into()));
        }
        let value: Value = if bytes.is_empty() { serde_json::json!({}) } else {
            serde_json::from_slice(&bytes).map_err(|_| ContractError::Broker("Alpaca returned malformed JSON".into()))?
        };
        if !status.is_success() {
            let message = value.get("message").and_then(Value::as_str).unwrap_or("Alpaca rejected the request");
            if status == StatusCode::NOT_FOUND {
                return Err(ContractError::Rejected(format!("Alpaca resource was not found: {message}")));
            }
            return Err(ContractError::Rejected(format!("Alpaca HTTP {}: {message}", status.as_u16())));
        }
        Ok(value)
    }

    async fn account(&self, session: &AlpacaSession) -> Result<Value, ContractError> {
        self.request(session, Method::GET, "/v2/account", &[], None, false).await
    }

    async fn positions(&self, session: &AlpacaSession) -> Result<Vec<Value>, ContractError> {
        let value = self.request(session, Method::GET, "/v2/positions", &[], None, false).await?;
        value.as_array().cloned().ok_or_else(|| ContractError::Broker("Alpaca positions response was not an array".into()))
    }

    async fn open_orders(&self, session: &AlpacaSession) -> Result<Vec<Value>, ContractError> {
        // Alpaca caps one response page at 500. Continue with the last order
        // ID as page_token so the account-wide recovery inventory is complete.
        let mut rows = Vec::new();
        let mut page_token: Option<String> = None;
        let mut seen_ids = std::collections::HashSet::new();
        for _ in 0..100 {
            let mut params = vec![
                ("status", "open".to_owned()),
                ("nested", "true".to_owned()),
                ("limit", "500".to_owned()),
            ];
            if let Some(token) = page_token.as_ref() {
                params.push(("page_token", token.clone()));
            }
            let value = self.request(session, Method::GET, "/v2/orders", &params, None, false).await?;
            let page = value.as_array().cloned()
                .ok_or_else(|| ContractError::Broker("Alpaca open orders response was not an array".into()))?;
            if page.is_empty() {
                return Ok(rows);
            }
            let last_id = page.last().and_then(|order| Self::text(order, &["id"]))
                .ok_or_else(|| ContractError::Broker("Alpaca open-order page omitted its final order ID".into()))?;
            for order in page {
                let id = Self::text(&order, &["id"])
                    .ok_or_else(|| ContractError::Broker("Alpaca open order omitted its provider ID".into()))?;
                if !seen_ids.insert(id) {
                    return Err(ContractError::Broker("Alpaca open-order pagination repeated an order ID".into()));
                }
                rows.push(order);
            }
            if rows.len() % 500 != 0 {
                return Ok(rows);
            }
            page_token = Some(last_id);
        }
        Err(ContractError::Broker("Alpaca open-order inventory exceeded the bounded pagination limit; completeness is unknown".into()))
    }

    fn position(account_id: &str, value: &Value, stop_loss: Option<Decimal>) -> Result<BrokerPositionSnapshot, ContractError> {
        let symbol = Self::text(value, &["symbol"])
            .ok_or_else(|| ContractError::Broker("Alpaca position omitted symbol".into()))?;
        let side = match Self::text(value, &["side"]).unwrap_or_default().to_ascii_lowercase().as_str() {
            "long" => OrderSide::Buy, "short" => OrderSide::Sell,
            _ => return Err(ContractError::Broker("Alpaca position side is invalid".into())),
        };
        let quantity = Self::decimal(value, &["qty"]).filter(|number| *number > Decimal::ZERO)
            .ok_or_else(|| ContractError::Broker("Alpaca position quantity is invalid".into()))?;
        let entry_price = Self::decimal(value, &["avg_entry_price"])
            .filter(|number| *number > Decimal::ZERO)
            .ok_or_else(|| ContractError::Broker("Alpaca average entry price is missing".into()))?;
        let mark_price = Self::decimal(value, &["current_price"])
            .filter(|number| *number > Decimal::ZERO)
            .ok_or_else(|| ContractError::Broker("Alpaca current price is missing".into()))?;
        // Alpaca exposes a net position by symbol, not a unique position ID.
        // Keep the symbol as the inventory locator but do not promote it to a
        // provider-native fill identity; execution reports remain uncorrelated.
        let position = BrokerPositionSnapshot {
            broker_id:"alpaca".into(), account_id:account_id.into(),
            position_id:symbol.clone(), instrument_id:symbol, side, quantity, entry_price, mark_price,
            unrealized_pnl:Self::decimal(value, &["unrealized_pl"])
                .ok_or_else(|| ContractError::Broker("Alpaca position omitted unrealized PnL".into()))?,
            stop_loss, take_profit:None, observed_at_ms:chrono::Utc::now().timestamp_millis(),
        };
        position.validate("alpaca", account_id).map_err(|error| ContractError::Broker(error.to_string()))?;
        Ok(position)
    }

    fn find_stop_order<'a>(orders: &'a [Value], symbol: &str) -> Option<&'a Value> {
        for order in orders {
            let order_symbol = Self::text(order, &["symbol"]);
            if order_symbol.as_deref() == Some(symbol)
                && Self::text(order, &["type"]).is_some_and(|kind| kind.to_ascii_lowercase().contains("stop"))
            {
                return Some(order);
            }
            if let Some(legs) = order.get("legs").and_then(Value::as_array) {
                if let Some(found) = Self::find_stop_order(legs, symbol) { return Some(found); }
            }
        }
        None
    }

    async fn reserve_operation(
        &self, owner_uid: &str, account_id: &str, client_order_id: &str, operation_type: &str,
    ) -> Result<(), ContractError> {
        let operations = self.database.collection::<Document>("broker_operations");
        operations.create_index(
            mongodb::IndexModel::builder()
                .keys(doc! { "owner_uid":1,"broker_id":1,"account_id":1,"idempotency_key":1 })
                .options(mongodb::options::IndexOptions::builder().unique(true).build())
                .build(),
            None,
        ).await.map_err(|_|ContractError::Broker("Alpaca operation idempotency index is unavailable; trading is blocked".into()))?;
        if operations.find_one(doc! {
            "owner_uid":owner_uid,"broker_id":"alpaca","account_id":account_id,
            "idempotency_key":client_order_id
        }, None).await.map_err(|_| ContractError::Broker("Alpaca idempotency lookup failed".into()))?.is_some() {
            return Err(ContractError::ExistingOrder(format!(
                "Alpaca idempotency key {client_order_id} already exists; reconcile it and do not resubmit"
            )));
        }
        let now = chrono::Utc::now().timestamp_millis();
        operations.insert_one(doc! {
            "owner_uid":owner_uid,"broker_id":"alpaca","account_id":account_id,
            "idempotency_key":client_order_id,"operation_type":operation_type,
            "status":"dispatch_reserved","created_at_ms":now,"updated_at_ms":now
        }, None).await.map_err(|_| ContractError::ExistingOrder(
            "Alpaca idempotency reservation could not be confirmed; do not submit".into()
        ))?;
        Ok(())
    }

    async fn record_operation(
        &self, owner_uid: &str, account_id: &str, client_order_id: &str,
        order_id: &str, status: &str,
    ) -> Result<(), ContractError> {
        self.database.collection::<Document>("broker_operations").update_one(
            doc! {"owner_uid":owner_uid,"broker_id":"alpaca","account_id":account_id,"idempotency_key":client_order_id},
            doc! {"$set":{"provider_order_id":order_id,"status":status,"updated_at_ms":chrono::Utc::now().timestamp_millis()}},
            None,
        ).await.map_err(|_| ContractError::Broker("Alpaca order acknowledgement could not be persisted".into()))?;
        Ok(())
    }

    // Alpaca's documented order status values. Unknown states (including
    // replaced/stopped/suspended/calculated) are not promoted to terminal.
    fn canonical_order_status(value: Option<&str>) -> &'static str {
        match value {
            Some("new" | "accepted" | "accepted_for_bidding") => "accepted",
            Some("pending_new" | "pending_cancel" | "pending_replace" | "done_for_day") => "pending",
            Some("partially_filled") => "partially_filled",
            Some("filled") => "filled",
            Some("canceled" | "cancelled") => "cancelled",
            Some("expired") => "expired",
            Some("rejected") => "rejected",
            _ => "unknown",
        }
    }

    fn receipt(account_id: &str, client_order_id: &str, value: &Value) -> Result<BrokerOrderReceipt, ContractError> {
        let order_id = Self::text(value, &["id"])
            .ok_or_else(|| ContractError::ExistingOrder("Alpaca response omitted order ID; reconcile by client_order_id".into()))?;
        let native_status = Self::text(value, &["status"]);
        let canonical_status = Self::canonical_order_status(native_status.as_deref());
        let filled_quantity = Self::decimal(value, &["filled_qty"]);
        let order_quantity = Self::decimal(value, &["qty"]);
        match native_status.as_deref() {
            Some("new" | "accepted" | "accepted_for_bidding" | "pending_new")
                if filled_quantity.is_some_and(|quantity| quantity > Decimal::ZERO) => {
                return Err(ContractError::Broker("Alpaca unfilled native status contradicts a nonzero filled_qty".into()));
            }
            Some("partially_filled") => {
                let filled = filled_quantity.filter(|quantity| *quantity > Decimal::ZERO)
                    .ok_or_else(|| ContractError::Broker("Alpaca partially_filled status omitted positive filled_qty".into()))?;
                let total = order_quantity.filter(|quantity| *quantity > Decimal::ZERO)
                    .ok_or_else(|| ContractError::Broker("Alpaca partially_filled status omitted positive order qty".into()))?;
                if filled >= total {
                    return Err(ContractError::Broker("Alpaca partially_filled status contradicts filled_qty >= qty".into()));
                }
            }
            Some("filled") => {
                let filled = filled_quantity.filter(|quantity| *quantity > Decimal::ZERO)
                    .ok_or_else(|| ContractError::Broker("Alpaca filled status omitted positive filled_qty".into()))?;
                let total = order_quantity.filter(|quantity| *quantity > Decimal::ZERO)
                    .ok_or_else(|| ContractError::Broker("Alpaca filled status omitted positive order qty".into()))?;
                if filled != total {
                    return Err(ContractError::Broker("Alpaca filled status contradicts filled_qty and qty".into()));
                }
            }
            _ => {}
        }
        Ok(BrokerOrderReceipt {
            broker_id:"alpaca".into(), account_id:account_id.into(), client_order_id:client_order_id.into(),
            broker_order_id:order_id, status:canonical_status.into(),
            accepted_at_ms:Self::time_ms(value, &["submitted_at","created_at"]).filter(|value| *value > 0)
                .ok_or_else(||ContractError::Broker("Alpaca order response omitted its native submission timestamp".into()))?,
            raw_status:Self::text(value, &["status"]),
        })
    }

    async fn order_by_client_id(
        &self, session: &AlpacaSession, client_order_id: &str,
    ) -> Result<Option<Value>, ContractError> {
        let credentials = session.credentials.credentials("alpaca")
            .ok_or_else(|| ContractError::InvalidAccount("Alpaca credentials unavailable".into()))?;
        let response = session.http.get(format!("{}/v2/orders:by_client_order_id", session.base_url))
            .query(&[("client_order_id",client_order_id)])
            .header("APCA-API-KEY-ID",credentials.api_key().unwrap_or_default())
            .header("APCA-API-SECRET-KEY",credentials.api_secret().unwrap_or_default())
            .send().await.map_err(|error|ContractError::ExistingOrder(format!("Alpaca order lookup outcome unknown: {error}")))?;
        if response.status()==StatusCode::NOT_FOUND { return Ok(None); }
        if !response.status().is_success() {
            return Err(ContractError::Broker(format!("Alpaca client-order lookup failed with HTTP {}",response.status().as_u16())));
        }
        response.json::<Value>().await.map(Some).map_err(|_|ContractError::Broker("Alpaca order lookup response was invalid".into()))
    }

    fn market_entry_payload(order:&NormalizedOrder, stop_loss:Decimal)->Value{
        serde_json::json!({
            "symbol":order.instrument_id,"qty":order.quantity.normalize().to_string(),
            "side":if order.side==OrderSide::Buy{"buy"}else{"sell"},
            "type":"market","time_in_force":"day","client_order_id":order.client_order_id,
            "order_class":"oto","stop_loss":{"stop_price":stop_loss.normalize().to_string()}
        })
    }

    fn realized_long_close(entry_price: Decimal, fill_price: Decimal, quantity: Decimal)
        -> Result<Decimal, ContractError> {
        fill_price.checked_sub(entry_price).and_then(|difference|difference.checked_mul(quantity))
            .ok_or_else(||ContractError::Broker("Alpaca realized PnL arithmetic overflow".into()))
    }

    async fn operation_for_provider_order(
        &self, owner_uid:&str, account_id:&str, order_id:&str,
    )->Result<Option<Document>,ContractError>{
        self.database.collection::<Document>("broker_operations").find_one(doc!{
            "owner_uid":owner_uid,"broker_id":"alpaca","account_id":account_id,
            "provider_order_id":order_id
        },None).await.map_err(|_|ContractError::Broker("Alpaca execution audit journal lookup failed".into()))
    }

    async fn realized_for_fill(
        &self, owner_uid:&str, account_id:&str, activity:&Value,
    )->Result<Decimal,ContractError>{
        let side=Self::text(activity,&["side"]).unwrap_or_default().to_ascii_lowercase();
        if side=="buy" { return Ok(Decimal::ZERO); }
        if side!="sell" {
            return Err(ContractError::Unsupported("Alpaca fill side is not supported by the long-only execution adapter".into()));
        }
        let order_id=Self::text(activity,&["order_id"])
            .ok_or_else(||ContractError::Broker("Alpaca sell fill omitted order ID".into()))?;
        let operation=self.operation_for_provider_order(owner_uid,account_id,&order_id).await?
            .ok_or_else(||ContractError::Unsupported("Alpaca sell fill is not linked to a Qoin-managed long-position close; realized PnL cannot be inferred safely".into()))?;
        if operation.get_str("position_side").ok()!=Some("long") {
            return Err(ContractError::Unsupported("Alpaca realized PnL is only available for recorded long-position closes".into()));
        }
        let entry=operation.get_str("position_entry_price").ok()
            .and_then(|value|Decimal::from_str(value).ok())
            .ok_or_else(||ContractError::Broker("Alpaca close audit omitted entry cost basis".into()))?;
        let price=Self::decimal(activity,&["price"]).ok_or_else(||ContractError::Broker("Alpaca fill price missing".into()))?;
        let quantity=Self::decimal(activity,&["qty"]).ok_or_else(||ContractError::Broker("Alpaca fill quantity missing".into()))?;
        Self::realized_long_close(entry,price,quantity)
    }

    async fn activities(
        &self, session: &AlpacaSession, from_ms: i64, to_ms: i64,
    ) -> Result<Vec<Value>, ContractError> {
        let after=chrono::DateTime::<chrono::Utc>::from_timestamp_millis(from_ms)
            .ok_or_else(||ContractError::InvalidOrder("Alpaca activity start time is invalid".into()))?.to_rfc3339();
        let until=chrono::DateTime::<chrono::Utc>::from_timestamp_millis(to_ms)
            .ok_or_else(||ContractError::InvalidOrder("Alpaca activity end time is invalid".into()))?.to_rfc3339();
        let mut activities=Vec::new();
        let mut page_token:Option<String>=None;
        for _page in 0..100 {
            let mut query=vec![
                ("after",after.clone()),("until",until.clone()),
                ("direction","asc".into()),("page_size","100".into()),
            ];
            if let Some(token)=page_token.as_ref(){query.push(("page_token",token.clone()));}
            let value=self.request(session,Method::GET,"/v2/account/activities/FILL",&query,None,false).await?;
            let page=value.as_array().cloned()
                .ok_or_else(||ContractError::Broker("Alpaca fill activities response was not an array".into()))?;
            let page_len=page.len();
            if page_len==0{return Ok(activities);}
            let next=page.last().and_then(|activity|Self::text(activity,&["id"]))
                .ok_or_else(||ContractError::Broker("Alpaca fill activity pagination omitted its final activity ID".into()))?;
            activities.extend(page);
            if page_len<100{return Ok(activities);}
            if page_token.as_deref()==Some(next.as_str()){
                return Err(ContractError::Broker("Alpaca fill activity pagination token did not advance".into()));
            }
            page_token=Some(next);
        }
        Err(ContractError::Unsupported("Alpaca fill history exceeded the 100-page reconciliation bound".into()))
    }
}

fn alpaca_account_allows_market_data(account: &Value, account_id: &str) -> bool {
    account.get("id").and_then(Value::as_str) == Some(account_id)
        && account.get("status").and_then(Value::as_str) == Some("ACTIVE")
        && account.get("account_blocked").and_then(Value::as_bool) != Some(true)
}

#[async_trait]
impl BrokerAdapter for AlpacaBrokerAdapter {
    fn broker_id(&self) -> &'static str { "alpaca" }
    fn supports_idempotency_key(&self) -> bool { true }

    async fn authorize_account(
        &self, owner_uid: &str, account_id: &str, _environment: &BrokerEnvironment, database: &Database,
    ) -> Result<(), ContractError> {
        let mapping=database.collection::<Document>("broker_accounts").find_one(doc!{
            "owner_uid":owner_uid,"broker_id":"alpaca","account_id":account_id,
            "status":"active","trading_enabled":true
        },None).await.map_err(|_|ContractError::Broker("Alpaca account mapping lookup failed".into()))?
            .ok_or_else(||ContractError::InvalidAccount("Alpaca account is not active and enabled for this owner".into()))?;
        let session=self.session(owner_uid,account_id).await?;
        if mapping.get_str("environment").ok()!=Some(session.environment.as_str()) {
            return Err(ContractError::InvalidAccount("Alpaca credential environment does not match the linked account".into()));
        }
        let account=self.account(&session).await?;
        if Self::text(&account,&["id"]).as_deref()!=Some(account_id)
            || Self::text(&account,&["status"]).as_deref()!=Some("ACTIVE")
            || account.get("trading_blocked").and_then(Value::as_bool)!=Some(false)
            || account.get("account_blocked").and_then(Value::as_bool)!=Some(false)
        {
            return Err(ContractError::InvalidAccount("Alpaca account snapshot is not active and trade-enabled".into()));
        }
        Ok(())
    }

    async fn authorize_market_data_account(
        &self, owner_uid: &str, account_id: &str,
        _environment: &BrokerEnvironment, database: &Database,
    ) -> Result<(), ContractError> {
        let mapping = database.collection::<Document>("broker_accounts").find_one(doc! {
            "owner_uid": owner_uid,
            "broker_id": "alpaca",
            "account_id": account_id,
            "status": { "$in": ["active", "pending_verification"] }
        }, None).await.map_err(|_| ContractError::Broker("Alpaca market-data account mapping lookup failed".into()))?
            .ok_or_else(|| ContractError::InvalidAccount("Alpaca account is not linked to this owner".into()))?;
        let session = self.session(owner_uid, account_id).await?;
        if mapping.get_str("environment").ok() != Some(session.environment.as_str()) {
            return Err(ContractError::InvalidAccount("Alpaca credential environment does not match the linked account".into()));
        }
        let account = self.account(&session).await?;
        if !alpaca_account_allows_market_data(&account, account_id) {
            return Err(ContractError::InvalidAccount("Alpaca account is not active or is blocked for market-data access".into()));
        }
        // trading_blocked may be true on a read-only account; that does not grant
        // or imply any ability to submit orders.
        Ok(())
    }

    /// Enumerate this owner's already-linked Alpaca accounts. Each account is
    /// revalidated using its own encrypted credentials and paper/live environment;
    /// this does not discover arbitrary accounts outside the credential vault.
    async fn discover_accounts(
        &self, owner_uid: &str, database: &Database,
    ) -> Result<Vec<DiscoveredBrokerAccount>, ContractError> {
        use futures_util::TryStreamExt;
        if owner_uid.trim().is_empty() {
            return Err(ContractError::InvalidAccount("verified owner identity is required for Alpaca account discovery".into()));
        }
        let connections = database.collection::<Document>("broker_connections");
        let mut cursor = connections.find(doc! {
            "owner_uid": owner_uid, "broker_id": "alpaca", "status": "active"
        }, None).await.map_err(|_| ContractError::Broker(
            "Alpaca linked-account discovery query failed".into()
        ))?;
        let mut accounts = Vec::new();
        while let Some(connection) = cursor.try_next().await.map_err(|_| ContractError::Broker(
            "Alpaca linked-account discovery cursor failed".into()
        ))? {
            let account_id = connection.get_str("account_id").map_err(|_| ContractError::InvalidAccount(
                "Alpaca active connection omitted its account identity".into()
            ))?.to_owned();
            let environment = connection.get_str("environment").map_err(|_| ContractError::InvalidAccount(
                "Alpaca active connection omitted its paper/live environment".into()
            ))?.to_owned();
            let snapshot = self.account_snapshot(owner_uid, &account_id).await?;
            snapshot.validate()?;
            if !snapshot.broker_id.eq_ignore_ascii_case("alpaca") || snapshot.account_id != account_id {
                return Err(ContractError::InvalidAccount(
                    "Alpaca provider snapshot does not match the owner-linked account".into()
                ));
            }
            let account = DiscoveredBrokerAccount {
                broker_id: "alpaca".into(),
                account_id,
                display_name: connection.get_str("account_name").ok().map(str::to_owned),
                account_currency: Some(snapshot.account_currency),
                environment,
            };
            account.validate("alpaca")?;
            accounts.push(account);
        }
        accounts.sort_by(|left, right| left.account_id.cmp(&right.account_id));
        accounts.dedup_by(|left, right| left.account_id == right.account_id);
        Ok(accounts)
    }

    async fn capabilities(&self, owner_uid:&str,account_id:&str,_instrument_id:&str)
        ->Result<BrokerCapabilities,ContractError>{
        let spec=self.instrument_spec(owner_uid,account_id,_instrument_id).await?;
        Ok(BrokerCapabilities{
            market_orders:true,limit_orders:false,stop_orders:false,stop_limit_orders:false,
            native_protective_orders:true,amend_orders:true,cancel_orders:true,
            fractional_quantity:spec.quantity_step < Decimal::ONE,streaming_execution_reports:false,
            position_inventory:true,close_positions:true,partial_close_positions:true,
            position_protection:true,execution_history:true,commission_schedule:false,
            order_reconciliation:true,position_reconciliation:true,financing_costs:false,
            account_discovery:false,account_snapshots:true,instrument_discovery:true,
            instrument_specifications:true,internal_account_transfers:false,
            wallet_to_broker_funding:false,broker_to_wallet_withdrawals:false,
        })
    }

    async fn account_snapshot(&self,owner_uid:&str,account_id:&str)->Result<BrokerAccountSnapshot,ContractError>{
        let session=self.session(owner_uid,account_id).await?;
        let account=self.account(&session).await?;
        let positions=self.positions(&session).await?;
        if positions.iter().any(|position|Self::text(position,&["side"]).as_deref()==Some("short")) {
            return Err(ContractError::Unsupported("Alpaca adapter is long-only and cannot risk-manage an account containing short positions".into()));
        }
        let orders=self.open_orders(&session).await?;
        let now=chrono::Utc::now().timestamp_millis();
        let midnight=chrono::Utc::now().date_naive().and_hms_opt(0,0,0)
            .ok_or_else(||ContractError::Broker("UTC day boundary invalid".into()))?.and_utc().timestamp_millis();
        let activities=self.activities(&session,midnight,now).await?;
        let mut daily_realized_pnl=Decimal::ZERO;
        for activity in &activities {
            let pnl=self.realized_for_fill(owner_uid,account_id,activity).await?;
            daily_realized_pnl=daily_realized_pnl.checked_add(pnl)
                .ok_or_else(||ContractError::Broker("Alpaca realized PnL overflow".into()))?;
        }
        let currency=Self::text(&account,&["currency"]).unwrap_or_else(||"USD".into()).to_ascii_uppercase();
        let balance=Self::decimal(&account,&["cash"]).ok_or_else(||ContractError::Broker("Alpaca account cash balance unavailable".into()))?;
        let equity=Self::decimal(&account,&["equity"]).ok_or_else(||ContractError::Broker("Alpaca account equity unavailable".into()))?;
        let available_margin=Self::decimal(&account,&["buying_power"]).ok_or_else(||ContractError::Broker("Alpaca buying power unavailable".into()))?;
        let gross_exposure=positions.iter().try_fold(Decimal::ZERO,|sum,position|{
            let market_value=Self::decimal(position,&["market_value"]).ok_or_else(||ContractError::Broker("Alpaca position market value missing".into()))?;
            sum.checked_add(market_value.abs()).ok_or_else(||ContractError::Broker("Alpaca gross exposure overflow".into()))
        })?;
        let daily_unrealized_pnl=positions.iter().try_fold(Decimal::ZERO,|sum,position|{
            let pnl=Self::decimal(position,&["unrealized_pl"]).ok_or_else(||ContractError::Broker("Alpaca position unrealized PnL missing".into()))?;
            sum.checked_add(pnl).ok_or_else(||ContractError::Broker("Alpaca unrealized PnL overflow".into()))
        })?;
        let active=Self::text(&account,&["status"]).as_deref()==Some("ACTIVE")
            && account.get("trading_blocked").and_then(Value::as_bool)==Some(false)
            && account.get("account_blocked").and_then(Value::as_bool)==Some(false);
        let result=BrokerAccountSnapshot{
            broker_id:"alpaca".into(),account_id:account_id.into(),account_currency:currency,
            balance:Some(balance),account_healthy:active,trading_enabled:active,equity,
            available_margin,gross_exposure,daily_realized_pnl,daily_unrealized_pnl,
            open_positions:positions.len(),pending_orders:orders.len(),observed_at_ms:now,
        };
        result.validate().map_err(|error|ContractError::Broker(error.to_string()))?;
        Ok(result)
    }

    async fn pending_order_inventory(
        &self,
        owner_uid: &str,
        account_id: &str,
    ) -> Result<Vec<BrokerPendingOrderSnapshot>, ContractError> {
        let session = self.session(owner_uid, account_id).await?;
        let orders = self.open_orders(&session).await?;
        let observed_at_ms = chrono::Utc::now().timestamp_millis();
        let mut inventory = Vec::with_capacity(orders.len());
        for order in orders {
            let broker_order_id = Self::text(&order, &["id"])
                .ok_or_else(|| ContractError::Broker("Alpaca open order omitted its provider ID".into()))?;
            let client_order_id = Self::text(&order, &["client_order_id"])
                .ok_or_else(|| ContractError::Broker("Alpaca open order omitted its client order ID".into()))?;
            let instrument_id = Self::text(&order, &["symbol"])
                .ok_or_else(|| ContractError::Broker("Alpaca open order omitted its instrument symbol".into()))?;
            let provider_status = Self::text(&order, &["status"]).unwrap_or_default().to_ascii_lowercase();
            let status = match provider_status.as_str() {
                "partially_filled" => "partially_filled",
                "new" | "accepted" | "pending_new" | "accepted_for_bidding" => "accepted",
                "pending_cancel" | "pending_replace" | "held" | "done_for_day" | "stopped" | "suspended" => "pending",
                other => return Err(ContractError::Broker(format!(
                    "Alpaca returned an unrecognized open-order status {other:?}; inventory completeness is unknown"
                ))),
            };
            let requested_quantity = Self::decimal(&order, &["qty"])
                .filter(|value| *value > Decimal::ZERO)
                .ok_or_else(|| ContractError::Broker("Alpaca open order requested quantity is invalid".into()))?;
            let filled_quantity = Self::decimal(&order, &["filled_qty"])
                .filter(|value| *value >= Decimal::ZERO)
                .ok_or_else(|| ContractError::Broker("Alpaca open order filled quantity is invalid".into()))?;
            let order_type = Self::text(&order, &["type"]).unwrap_or_default().to_ascii_lowercase();
            let snapshot = BrokerPendingOrderSnapshot {
                broker_id: "alpaca".into(),
                account_id: account_id.into(),
                broker_order_id,
                client_order_id,
                instrument_id,
                status: status.into(),
                requested_quantity,
                filled_quantity,
                is_protective: order_type.contains("stop") || order_type == "trailing_stop",
                observed_at_ms,
            };
            snapshot.validate("alpaca", account_id)?;
            inventory.push(snapshot);
        }
        Ok(inventory)
    }

    async fn discover_instruments(&self,owner_uid:&str,account_id:&str)->Result<Vec<String>,ContractError>{
        let session=self.session(owner_uid,account_id).await?;
        let value=self.request(&session,Method::GET,"/v2/assets",
            &[("status","active".into()),("asset_class","us_equity".into())],None,false).await?;
        let rows=value.as_array().ok_or_else(||ContractError::Broker("Alpaca asset catalogue was not an array".into()))?;
        Ok(rows.iter().filter(|asset|asset.get("tradable").and_then(Value::as_bool)==Some(true))
            .filter_map(|asset|Self::text(asset,&["symbol"])).collect())
    }

    async fn instrument_spec(&self,owner_uid:&str,account_id:&str,instrument_id:&str)->Result<InstrumentSpec,ContractError>{
        let session=self.session(owner_uid,account_id).await?;
        let symbol=instrument_id.trim().to_ascii_uppercase();
        if symbol.is_empty()||symbol.len()>16||!symbol.bytes().all(|byte|byte.is_ascii_alphanumeric()||matches!(byte,b'.'|b'-')){
            return Err(ContractError::InvalidInstrument("Alpaca stock symbol is invalid".into()));
        }
        let asset=self.request(&session,Method::GET,&format!("/v2/assets/{symbol}"),&[],None,false).await?;
        if asset.get("tradable").and_then(Value::as_bool)!=Some(true)
            || Self::text(&asset,&["class"]).as_deref()!=Some("us_equity"){
            return Err(ContractError::InvalidInstrument("Alpaca asset is not a tradable US equity".into()));
        }
        let fractionable=asset.get("fractionable").and_then(Value::as_bool)==Some(true);
        let quantity_step=if fractionable{Decimal::new(1,6)}else{Decimal::ONE};
        let minimum_quantity=Self::decimal(&asset,&["min_order_size"]).unwrap_or(quantity_step);
        let tick_size=if let Some(value)=Self::decimal(&asset,&["price_increment","min_price_increment"]){value}else{
            let quote=self.latest_quote(owner_uid,account_id,&symbol).await?;
            if quote.ask >= Decimal::ONE { Decimal::new(1,2) } else { Decimal::new(1,4) }
        };
        let spec=InstrumentSpec{
            instrument_id:symbol.clone(),broker_id:"alpaca".into(),venue_id:"alpaca".into(),
            broker_symbol:symbol,asset_class:AssetClass::Equity,base_currency:None,
            quote_currency:"USD".into(),settlement_currency:"USD".into(),
            quantity_unit:QuantityUnit::Shares,contract_multiplier:Decimal::ONE,
            tick_size,quantity_step,minimum_quantity,minimum_notional:None,
            price_currency_to_account_rate:Decimal::ONE,
            conversion_rate_observed_at_ms:chrono::Utc::now().timestamp_millis(),
            derivative_definition: None,
        };
        spec.validate().map_err(|error|ContractError::InvalidInstrument(error.to_string()))?;
        Ok(spec)
    }

    async fn latest_quote(&self,owner_uid:&str,account_id:&str,instrument_id:&str)->Result<BrokerQuote,ContractError>{
        let session=self.session(owner_uid,account_id).await?;
        let symbol=instrument_id.to_ascii_uppercase();
        let feed=std::env::var("ALPACA_DATA_FEED").unwrap_or_else(|_|"iex".into());
        if !matches!(feed.as_str(),"iex"|"sip"|"delayed_sip"|"boats"|"overnight"){
            return Err(ContractError::Broker("ALPACA_DATA_FEED is invalid".into()));
        }
        let value=self.request(&session,Method::GET,&format!("/v2/stocks/{symbol}/quotes/latest"),
            &[("feed",feed)],None,true).await?;
        let quote=value.get("quote").ok_or_else(||ContractError::Broker("Alpaca latest quote omitted quote object".into()))?;
        let bid=Self::decimal(quote,&["bp"]).filter(|number|*number>Decimal::ZERO)
            .ok_or_else(||ContractError::Broker("Alpaca bid is unavailable".into()))?;
        let ask=Self::decimal(quote,&["ap"]).filter(|number|*number>Decimal::ZERO)
            .ok_or_else(||ContractError::Broker("Alpaca ask is unavailable".into()))?;
        let observed_at_ms=Self::time_ms(quote,&["t"]).ok_or_else(||ContractError::Broker("Alpaca quote timestamp is unavailable".into()))?;
        Ok(BrokerQuote{broker_id:"alpaca".into(),account_id:account_id.into(),instrument_id:symbol,bid,ask,observed_at_ms})
    }

    async fn authenticated_fx_quote(
        &self, owner_uid: &str, account_id: &str,
        base_currency: &str, quote_currency: &str,
    ) -> Result<crate::broker_contract::BrokerFxQuote, ContractError> {
        let normalize = |currency: &str| -> Result<String, ContractError> {
            let value = currency.trim().to_ascii_uppercase();
            if value.len() != 3 || !value.bytes().all(|byte| byte.is_ascii_uppercase()) {
                return Err(ContractError::InvalidInstrument(
                    "FX currencies must be exact three-letter ISO-style codes".into()
                ));
            }
            Ok(value)
        };
        let base = normalize(base_currency)?;
        let quote_currency = normalize(quote_currency)?;
        if base == quote_currency {
            return Err(ContractError::InvalidInstrument(
                "same-currency identity conversion does not require a provider FX quote".into()
            ));
        }

        // session() loads the encrypted credentials for this owner/account and
        // verifies the active broker connection and its paper/live environment.
        let session = self.session(owner_uid, account_id).await?;
        let account = self.account(&session).await?;
        if Self::text(&account, &["id"]).as_deref() != Some(account_id) {
            return Err(ContractError::InvalidAccount(
                "Alpaca FX credentials resolved to a different account".into()
            ));
        }

        // Alpaca's authenticated market-data API exposes the exact forex pair.
        // Preserve the endpoint's observation timestamp and use the midpoint
        // of its bid/ask as quote-currency units per base-currency unit.
        let pair = format!("{base}/{quote_currency}");
        let value = self.request(
            &session, Method::GET, "/v1beta1/forex/latest/quotes",
            &[("currency_pairs", pair.clone())], None, true,
        ).await?;
        let quote = value.get("quotes")
            .and_then(|quotes| quotes.get(&pair))
            .ok_or_else(|| ContractError::Broker(
                "Alpaca authenticated FX response omitted the exact requested currency pair".into()
            ))?;
        let bid = Self::decimal(quote, &["bp"])
            .filter(|rate| *rate > Decimal::ZERO)
            .ok_or_else(|| ContractError::Broker("Alpaca FX bid is missing or invalid".into()))?;
        let ask = Self::decimal(quote, &["ap"])
            .filter(|rate| *rate >= bid)
            .ok_or_else(|| ContractError::Broker("Alpaca FX ask is missing or crossed".into()))?;
        let rate = bid.checked_add(ask)
            .and_then(|value| value.checked_div(Decimal::from(2)))
            .filter(|value| *value > Decimal::ZERO)
            .ok_or_else(|| ContractError::Broker("Alpaca FX midpoint arithmetic failed".into()))?;
        let observed_at_ms = Self::time_ms(quote, &["t"])
            .filter(|timestamp| *timestamp > 0)
            .ok_or_else(|| ContractError::Broker("Alpaca FX observation timestamp is missing".into()))?;

        Ok(crate::broker_contract::BrokerFxQuote {
            owner_uid: owner_uid.to_owned(),
            broker_id: "alpaca".into(),
            account_id: account_id.to_owned(),
            base_currency: base,
            quote_currency,
            source_id: "alpaca:data:v1beta1:forex:latest_quotes".into(),
            rate,
            observed_at_ms,
        })
    }

    async fn ensure_quote_streams(&self,owner_uid:&str,account_id:&str,instruments:&[String])
        ->Result<(),ContractError>{
        // Alpaca's REST quote endpoint is the adapter's supported quote source;
        // require a fresh quote for every requested instrument before dispatch.
        for instrument in instruments {
            let _=self.latest_quote(owner_uid,account_id,instrument).await?;
        }
        Ok(())
    }

    async fn required_margin_account_currency(&self,owner_uid:&str,order:&NormalizedOrder,reference_price:Decimal)
        ->Result<Decimal,ContractError>{
        if order.reduce_only{return Ok(Decimal::ZERO);}
        let session=self.session(owner_uid,&order.account_id).await?;
        let account=self.account(&session).await?;
        let multiplier=Self::decimal(&account,&["multiplier"]).filter(|value|*value>=Decimal::ONE)
            .ok_or_else(||ContractError::Broker("Alpaca account margin multiplier is unavailable".into()))?;
        order.quantity.checked_mul(reference_price).and_then(|value|value.checked_div(multiplier))
            .ok_or_else(||ContractError::InvalidOrder("Alpaca margin arithmetic overflow".into()))
    }

    async fn submit_order(&self,owner_uid:&str,order:NormalizedOrder,protective_stop_price:Option<Decimal>)
        ->Result<BrokerOrderReceipt,ContractError>{
        if order.order_type!=OrderType::Market{return Err(ContractError::Unsupported("Alpaca adapter supports market orders only".into()));}
        if !order.reduce_only && order.side==OrderSide::Sell {
            return Err(ContractError::Unsupported("Alpaca adapter supports long-only entries; sell orders must reduce an existing long position".into()));
        }
        if order.reduce_only{
            let positions=self.open_positions(owner_uid,&order.account_id).await?;
            let matches:Vec<_>=positions.into_iter().filter(|position|
                position.instrument_id.eq_ignore_ascii_case(&order.instrument_id)
                    && position.side!=order.side && position.quantity>=order.quantity
            ).collect();
            if matches.len()!=1{return Err(ContractError::InvalidOrder("Alpaca reduce-only order must match exactly one position with sufficient quantity".into()));}
            return self.close_position(owner_uid,&order.account_id,&matches[0].position_id,Some(order.quantity),&order.client_order_id).await;
        }
        let stop=protective_stop_price.ok_or_else(||ContractError::InvalidOrder("Alpaca market entries require an attached OTO stop-loss".into()))?;
        let spec=self.instrument_spec(owner_uid,&order.account_id,&order.instrument_id).await?;
        if order.quantity<spec.minimum_quantity || order.quantity<=Decimal::ZERO
            || (order.quantity/spec.quantity_step).floor()*spec.quantity_step!=order.quantity {
            return Err(ContractError::InvalidOrder("Alpaca order quantity violates the asset's minimum or fractional step".into()));
        }
        let quote=self.latest_quote(owner_uid,&order.account_id,&order.instrument_id).await?;
        if stop<=Decimal::ZERO || (stop/spec.tick_size).floor()*spec.tick_size!=stop || stop>=quote.bid {
            return Err(ContractError::InvalidOrder("Alpaca long-entry OTO stop must be positive, tick-aligned and below the current bid".into()));
        }
        let session=self.session(owner_uid,&order.account_id).await?;
        self.reserve_operation(owner_uid,&order.account_id,&order.client_order_id,"market_entry").await?;
        let body=Self::market_entry_payload(&order,stop);
        let response=self.request(&session,Method::POST,"/v2/orders",&[],Some(body),false).await;
        let value=match response{
            Ok(value)=>value,
            Err(error)=>{
                if let Some(value)=self.order_by_client_id(&session,&order.client_order_id).await?{value}
                else{return Err(ContractError::ExistingOrder(format!("Alpaca entry outcome is unknown for {}; do not resubmit: {error}",order.client_order_id)));}
            }
        };
        let receipt=Self::receipt(&order.account_id,&order.client_order_id,&value)?;
        self.record_operation(owner_uid,&order.account_id,&order.client_order_id,&receipt.broker_order_id,&receipt.status).await?;
        Ok(receipt)
    }

    async fn find_order_by_client_order_id(&self,owner_uid:&str,account_id:&str,client_order_id:&str)
        ->Result<Option<BrokerOrderReceipt>,ContractError>{
        let session=self.session(owner_uid,account_id).await?;
        let journal=self.database.collection::<Document>("broker_operations").find_one(doc!{
            "owner_uid":owner_uid,"broker_id":"alpaca","account_id":account_id,"idempotency_key":client_order_id
        },None).await.map_err(|_|ContractError::Broker("Alpaca operation journal lookup failed".into()))?;
        if journal.is_none(){return Ok(None);}
        let value=if let Some(order_id)=journal.as_ref().and_then(|record|record.get_str("provider_order_id").ok()){
            self.request(&session,Method::GET,&format!("/v2/orders/{order_id}"),&[],None,false).await?
        }else if let Some(value)=self.order_by_client_id(&session,client_order_id).await?{value}
        else{return Err(ContractError::ExistingOrder("Alpaca idempotency reservation has no confirmed broker order; reconcile positions and do not resubmit".into()));};
        Ok(Some(Self::receipt(account_id,client_order_id,&value)?))
    }

    async fn execution_reports(&self,owner_uid:&str,account_id:&str,broker_order_id:&str,from_ms:i64,to_ms:i64)
        ->Result<Vec<BrokerExecutionReport>,ContractError>{
        let session=self.session(owner_uid,account_id).await?;
        let activities=self.activities(&session,from_ms,to_ms).await?;
        if activities.iter().any(|activity|Self::text(activity,&["order_id"]).is_none()) {
            return Err(ContractError::Unsupported("Alpaca fill activity omitted order identity required for reconciliation".into()));
        }
        let mut matching:Vec<_>=activities.into_iter().filter(|activity|
            Self::text(activity,&["order_id"]).as_deref()==Some(broker_order_id)
        ).collect();
        matching.sort_by_key(|activity|Self::time_ms(activity,&["transaction_time"]).unwrap_or(0));
        let mut cumulative=Decimal::ZERO;
        let mut reports=Vec::with_capacity(matching.len());
        for activity in matching{
            let quantity=Self::decimal(&activity,&["qty"]).filter(|value|*value>Decimal::ZERO)
                .ok_or_else(||ContractError::Broker("Alpaca fill activity omitted quantity".into()))?;
            let price=Self::decimal(&activity,&["price"]).filter(|value|*value>Decimal::ZERO)
                .ok_or_else(||ContractError::Broker("Alpaca fill activity omitted price".into()))?;
            cumulative=cumulative.checked_add(quantity).ok_or_else(||ContractError::Broker("Alpaca cumulative fill overflow".into()))?;
            let execution_id=Self::text(&activity,&["id"]).ok_or_else(||ContractError::Broker("Alpaca fill activity omitted execution ID".into()))?;
            let fee_amount=Self::decimal(&activity,&["fee","commission"]);
            let fee_currency=Self::text(&activity,&["fee_currency"]);
            if fee_amount.is_some()!=fee_currency.is_some(){
                return Err(ContractError::Broker("Alpaca fill fee amount/currency pair is incomplete".into()));
            }
            let activity_side=Self::text(&activity,&["side"]).unwrap_or_default().to_ascii_lowercase();
            let realized_pnl=if activity_side=="sell" {
                Some(self.realized_for_fill(owner_uid,account_id,&activity).await?)
            } else { None };
            reports.push(BrokerExecutionReport{
                broker_id:"alpaca".into(),account_id:account_id.into(),broker_order_id:broker_order_id.into(),
                execution_id,cumulative_quantity:cumulative,last_fill_quantity:quantity,last_fill_price:price,
                fee_amount,fee_currency,realized_pnl,
                provider_position_id: None, // Alpaca exposes no unique fill-linked position ID.
                event_time_ms:Self::time_ms(&activity,&["transaction_time"])
                    .ok_or_else(||ContractError::Broker("Alpaca fill activity omitted transaction time".into()))?,
            });
        }
        Ok(reports)
    }

    async fn order_status(&self,owner_uid:&str,account_id:&str,broker_order_id:&str)->Result<BrokerOrderReceipt,ContractError>{
        let session=self.session(owner_uid,account_id).await?;
        let value=self.request(&session,Method::GET,&format!("/v2/orders/{broker_order_id}"),&[],None,false).await?;
        Self::receipt(account_id,Self::text(&value,&["client_order_id"]).as_deref().unwrap_or_default(),&value)
    }

    async fn cancel_order(&self,owner_uid:&str,account_id:&str,broker_order_id:&str)->Result<BrokerOrderReceipt,ContractError>{
        let session=self.session(owner_uid,account_id).await?;
        let _=self.request(&session,Method::DELETE,&format!("/v2/orders/{broker_order_id}"),&[],None,false).await?;
        self.order_status(owner_uid,account_id,broker_order_id).await
    }

    async fn modify_order(&self,owner_uid:&str,account_id:&str,broker_order_id:&str,price:Option<Decimal>,
        stop_loss:Option<Decimal>,_take_profit:Option<Decimal>,idempotency_key:&str)->Result<BrokerOrderReceipt,ContractError>{
        if price.is_none()&&stop_loss.is_none(){return Err(ContractError::InvalidOrder("Alpaca amendment contains no supported fields".into()));}
        let mut body=serde_json::Map::new();
        if let Some(value)=price{body.insert("limit_price".into(),serde_json::json!(value.normalize().to_string()));}
        if let Some(value)=stop_loss{body.insert("stop_price".into(),serde_json::json!(value.normalize().to_string()));}
        let session=self.session(owner_uid,account_id).await?;
        self.reserve_operation(owner_uid,account_id,idempotency_key,"order_amend").await?;
        let value=self.request(&session,Method::PATCH,&format!("/v2/orders/{broker_order_id}"),&[],Some(Value::Object(body)),false).await?;
        let receipt=Self::receipt(account_id,Self::text(&value,&["client_order_id"]).as_deref().unwrap_or_default(),&value)?;
        self.record_operation(owner_uid,account_id,idempotency_key,&receipt.broker_order_id,&receipt.status).await?;
        Ok(receipt)
    }

    async fn open_positions(&self,owner_uid:&str,account_id:&str)->Result<Vec<BrokerPositionSnapshot>,ContractError>{
        let session=self.session(owner_uid,account_id).await?;
        let positions=self.positions(&session).await?;
        let orders=self.open_orders(&session).await?;
        positions.iter().map(|position|{
            let symbol=Self::text(position,&["symbol"]).unwrap_or_default();
            let stop_loss=Self::find_stop_order(&orders,&symbol)
                .and_then(|order|Self::decimal(order,&["stop_price"]));
            Self::position(account_id,position,stop_loss)
        }).collect()
    }

    async fn modify_position_protection(&self,owner_uid:&str,account_id:&str,position_id:&str,
        stop_loss:Option<Decimal>,take_profit:Option<Decimal>,idempotency_key:&str)->Result<BrokerOrderReceipt,ContractError>{
        if take_profit.is_some(){return Err(ContractError::Unsupported("Alpaca OTO protection amendment supports stop-loss only".into()));}
        let stop=stop_loss.ok_or_else(||ContractError::InvalidOrder("Alpaca stop-loss amendment is missing".into()))?;
        let session=self.session(owner_uid,account_id).await?;
        let orders=self.open_orders(&session).await?;
        let child=Self::find_stop_order(&orders,position_id)
            .ok_or_else(||ContractError::Unsupported("Alpaca has no open protective stop order to amend for this position".into()))?;
        let order_id=Self::text(child,&["id"]).ok_or_else(||ContractError::Broker("Alpaca protective order omitted ID".into()))?;
        self.reserve_operation(owner_uid,account_id,idempotency_key,"position_protection_amend").await?;
        let value=self.request(&session,Method::PATCH,&format!("/v2/orders/{order_id}"),&[],
            Some(serde_json::json!({"stop_price":stop.normalize().to_string()})),false).await?;
        let receipt=Self::receipt(account_id,Self::text(&value,&["client_order_id"]).as_deref().unwrap_or_default(),&value)?;
        self.record_operation(owner_uid,account_id,idempotency_key,&receipt.broker_order_id,&receipt.status).await?;
        Ok(receipt)
    }

    async fn close_position(&self,owner_uid:&str,account_id:&str,position_id:&str,volume:Option<Decimal>,
        idempotency_key:&str)->Result<BrokerOrderReceipt,ContractError>{
        let session=self.session(owner_uid,account_id).await?;
        let positions=self.positions(&session).await?;
        let position=positions.iter().find(|position|Self::text(position,&["symbol"]).as_deref()==Some(position_id))
            .ok_or_else(||ContractError::InvalidOrder("Alpaca position no longer exists".into()))?;
        if Self::text(position,&["side"]).as_deref()!=Some("long") {
            return Err(ContractError::Unsupported("Alpaca adapter currently closes long equity positions only".into()));
        }
        let available=Self::decimal(position,&["qty"]).ok_or_else(||ContractError::Broker("Alpaca position quantity missing".into()))?;
        if let Some(volume)=volume{
            if volume<=Decimal::ZERO||volume>available{return Err(ContractError::InvalidOrder("Alpaca close quantity exceeds the open position".into()));}
            let spec=self.instrument_spec(owner_uid,account_id,position_id).await?;
            if volume<spec.minimum_quantity || (volume/spec.quantity_step).floor()*spec.quantity_step!=volume {
                return Err(ContractError::InvalidOrder("Alpaca close quantity violates the asset's minimum or fractional step".into()));
            }
        }
        let entry_price=Self::decimal(position,&["avg_entry_price"])
            .ok_or_else(||ContractError::Broker("Alpaca close cannot be journaled without average entry price".into()))?;
        self.reserve_operation(owner_uid,account_id,idempotency_key,"position_close").await?;
        self.database.collection::<Document>("broker_operations").update_one(
            doc!{"owner_uid":owner_uid,"broker_id":"alpaca","account_id":account_id,"idempotency_key":idempotency_key},
            doc!{"$set":{"position_entry_price":entry_price.normalize().to_string(),"position_side":"long","symbol":position_id}},
            None,
        ).await.map_err(|_|ContractError::Broker("Alpaca close cost basis could not be journaled".into()))?;
        let query=volume.map(|value|vec![("qty",value.normalize().to_string())]).unwrap_or_default();
        let response=self.request(&session,Method::DELETE,&format!("/v2/positions/{position_id}"),&query,None,false).await;
        let value=match response{
            Ok(value)=>value,
            Err(error)=>return Err(ContractError::ExistingOrder(format!("Alpaca close outcome is unknown for {idempotency_key}; do not resubmit: {error}"))),
        };
        let receipt=Self::receipt(account_id,idempotency_key,&value)?;
        self.record_operation(owner_uid,account_id,idempotency_key,&receipt.broker_order_id,&receipt.status).await?;
        Ok(receipt)
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    #[ignore = "requires QOIN_TEST_MONGODB_URI; uses only the local MongoDB idempotency journal and never contacts Alpaca"]
    async fn unknown_close_reservation_survives_adapter_restart_and_blocks_resubmit() {
        let uri=std::env::var("QOIN_TEST_MONGODB_URI").expect("test MongoDB URI");
        let client=mongodb::Client::with_uri_str(&uri).await.unwrap();
        let database=client.database("qoin_alpaca_idempotency_test");
        let adapter=AlpacaBrokerAdapter::new(database.clone());
        adapter.reserve_operation("owner-1","account-1","qoin-close-unknown","position_close").await.unwrap();
        drop(adapter);

        let restarted=AlpacaBrokerAdapter::new(database.clone());
        let result=restarted.reserve_operation("owner-1","account-1","qoin-close-unknown","position_close").await;
        assert!(matches!(result,Err(ContractError::ExistingOrder(_))));
        database.collection::<Document>("broker_operations").delete_many(doc!{
            "owner_uid":"owner-1","broker_id":"alpaca","account_id":"account-1",
            "idempotency_key":"qoin-close-unknown"
        },None).await.unwrap();
    }

    #[tokio::test]
    async fn mock_server_receives_owner_scoped_alpaca_headers_and_account_path() {
        use tokio::{io::{AsyncReadExt,AsyncWriteExt},net::TcpListener};
        let listener=TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address=listener.local_addr().unwrap();
        let server=tokio::spawn(async move{
            let (mut socket,_)=listener.accept().await.unwrap();
            let mut buffer=[0u8;4096];
            let read=socket.read(&mut buffer).await.unwrap();
            let request=String::from_utf8_lossy(&buffer[..read]).into_owned();
            let body=r#"{"id":"alpaca-account","status":"ACTIVE"}"#;
            let response=format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",body.len(),body);
            socket.write_all(response.as_bytes()).await.unwrap();
            request
        });
        let credentials=BrokerEnvironment::from_user_api_credentials(
            "alpaca","api-key".into(),"api-secret".into(),"alpaca-account".into()
        ).unwrap();
        let session=AlpacaSession{
            http:reqwest::Client::new(),credentials,
            base_url:Box::leak(format!("http://{address}").into_boxed_str()),
            data_url:"http://unused".to_owned(),environment:"paper".into(),
        };
        let database=mongodb::Client::with_uri_str("mongodb://127.0.0.1:1").await.unwrap().database("qoin-test");
        let adapter=AlpacaBrokerAdapter::new(database);
        let value=adapter.request(&session,Method::GET,"/v2/account",&[],None,false).await.unwrap();
        assert_eq!(value["id"],"alpaca-account");
        let request=server.await.unwrap();
        assert!(request.starts_with("GET /v2/account HTTP/1.1"));
        assert!(request.to_ascii_lowercase().contains("apca-api-key-id: api-key"));
        assert!(request.to_ascii_lowercase().contains("apca-api-secret-key: api-secret"));
    }

    #[tokio::test]
    async fn mock_server_reconciles_alpaca_order_by_client_order_id() {
        use tokio::{io::{AsyncReadExt,AsyncWriteExt},net::TcpListener};
        let listener=TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address=listener.local_addr().unwrap();
        let server=tokio::spawn(async move{
            let (mut socket,_)=listener.accept().await.unwrap();
            let mut buffer=[0u8;4096];
            let read=socket.read(&mut buffer).await.unwrap();
            let request=String::from_utf8_lossy(&buffer[..read]).into_owned();
            let body=r#"{"id":"order-123","client_order_id":"qoin-client-2","status":"filled"}"#;
            let response=format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",body.len(),body);
            socket.write_all(response.as_bytes()).await.unwrap();
            request
        });
        let credentials=BrokerEnvironment::from_user_api_credentials(
            "alpaca","api-key".into(),"api-secret".into(),"alpaca-account".into()
        ).unwrap();
        let session=AlpacaSession{
            http:reqwest::Client::new(),credentials,
            base_url:Box::leak(format!("http://{address}").into_boxed_str()),
            data_url:"http://unused".to_owned(),environment:"paper".into(),
        };
        let database=mongodb::Client::with_uri_str("mongodb://127.0.0.1:1").await.unwrap().database("qoin-test");
        let adapter=AlpacaBrokerAdapter::new(database);
        let order=adapter.order_by_client_id(&session,"qoin-client-2").await.unwrap().unwrap();
        assert_eq!(order["id"],"order-123");
        let request=server.await.unwrap();
        assert!(request.starts_with("GET /v2/orders:by_client_order_id?client_order_id=qoin-client-2"));
    }

    #[test]
    fn missing_native_order_status_stays_unknown_and_nonterminal() {
        let response = serde_json::json!({
            "id": "order-unknown",
            "client_order_id": "qoin-client-unknown",
            "filled_qty": "0.5",
            "submitted_at": "2026-12-30T12:00:00Z"
        });
        let receipt = AlpacaBrokerAdapter::receipt(
            "account-1", "qoin-client-unknown", &response,
        ).unwrap();
        assert_eq!(receipt.status, "unknown");
        assert!(!receipt.is_terminal());
        assert_eq!(receipt.broker_order_id, "order-unknown");
        assert_eq!(receipt.client_order_id, "qoin-client-unknown");
    }

    #[test]
    fn alpaca_native_order_statuses_are_normalized_without_terminal_guessing() {
        for (native, expected) in [
            ("new", "accepted"),
            ("accepted", "accepted"),
            ("accepted_for_bidding", "accepted"),
            ("pending_new", "pending"),
            ("pending_cancel", "pending"),
            ("pending_replace", "pending"),
            ("done_for_day", "pending"),
            ("partially_filled", "partially_filled"),
            ("filled", "filled"),
            ("canceled", "cancelled"),
            ("expired", "expired"),
            ("rejected", "rejected"),
        ] {
            assert_eq!(AlpacaBrokerAdapter::canonical_order_status(Some(native)), expected);
        }
        for unknown in [None, Some("replaced"), Some("stopped"), Some("suspended"), Some("calculated"), Some("mystery")] {
            assert_eq!(AlpacaBrokerAdapter::canonical_order_status(unknown), "unknown");
        }
    }

    #[test]
    fn alpaca_receipt_rejects_status_and_fill_quantity_contradictions() {
        let timestamp = "2026-12-30T12:00:00Z";
        let partial_without_fill = serde_json::json!({
            "id":"order-partial","status":"partially_filled","qty":"2","filled_qty":"0",
            "submitted_at":timestamp
        });
        assert!(AlpacaBrokerAdapter::receipt("account-1","client-1",&partial_without_fill).is_err());
        let partial_full_quantity = serde_json::json!({
            "id":"order-partial-full","status":"partially_filled","qty":"2","filled_qty":"2",
            "submitted_at":timestamp
        });
        assert!(AlpacaBrokerAdapter::receipt("account-1","client-2",&partial_full_quantity).is_err());
        let filled_short = serde_json::json!({
            "id":"order-filled-short","status":"filled","qty":"2","filled_qty":"1",
            "submitted_at":timestamp
        });
        assert!(AlpacaBrokerAdapter::receipt("account-1","client-3",&filled_short).is_err());
        let new_with_fill = serde_json::json!({
            "id":"order-new-filled","status":"new","qty":"2","filled_qty":"1",
            "submitted_at":timestamp
        });
        assert!(AlpacaBrokerAdapter::receipt("account-1","client-4",&new_with_fill).is_err());
    }

    #[test]
    fn missing_native_order_timestamp_is_not_replaced_with_local_now() {
        let response = serde_json::json!({
            "id": "order-no-time",
            "client_order_id": "qoin-client-no-time",
            "status": "filled"
        });
        assert!(AlpacaBrokerAdapter::receipt(
            "account-1", "qoin-client-no-time", &response,
        ).is_err());
    }

    #[test]
    fn market_entry_is_an_oto_with_client_order_id_and_native_stop() {
        let order=NormalizedOrder{
            account_id:"account-1".into(),instrument_id:"AAPL".into(),
            side:OrderSide::Buy,order_type:OrderType::Market,quantity:Decimal::from(2),
            limit_price:None,stop_price:None,client_order_id:"qoin-client-1".into(),
            reduce_only:false,time_in_force:Some("day".into()),
        };
        let payload=AlpacaBrokerAdapter::market_entry_payload(&order,Decimal::from(95));
        assert_eq!(payload["order_class"],"oto");
        assert_eq!(payload["stop_loss"]["stop_price"],"95");
        assert_eq!(payload["client_order_id"],"qoin-client-1");
    }

    #[test]
    fn realized_long_close_uses_recorded_cost_basis_and_signed_pnl() {
        assert_eq!(
            AlpacaBrokerAdapter::realized_long_close(
                Decimal::from(100), Decimal::from(112), Decimal::from(3),
            ).unwrap(),
            Decimal::from(36),
        );
        assert_eq!(
            AlpacaBrokerAdapter::realized_long_close(
                Decimal::from(100), Decimal::from(90), Decimal::from(2),
            ).unwrap(),
            Decimal::from(-20),
        );
    }

    #[test]
    fn position_parser_rejects_unknown_side_and_requires_mark_to_market() {
        let account_id = "alpaca-account";
        let valid = serde_json::json!({
            "symbol":"AAPL","side":"long","qty":"2","avg_entry_price":"100",
            "current_price":"101","unrealized_pl":"2"
        });
        let position = AlpacaBrokerAdapter::position(account_id,&valid,None).unwrap();
        assert_eq!(position.instrument_id, "AAPL");
        assert_eq!(position.position_id, "AAPL");
        // The provider position is symbol-addressed and does not expose a
        // unique position ID that can be linked to an individual fill.
        let no_native_identity = serde_json::json!({
            "symbol":"AAPL","side":"long","qty":"2","avg_entry_price":"100",
            "current_price":"101","unrealized_pl":"2"
        });
        assert!(AlpacaBrokerAdapter::position(account_id,&no_native_identity,None).is_ok());
        let unknown_side = serde_json::json!({
            "symbol":"AAPL","side":"flat","qty":"2","avg_entry_price":"100",
            "current_price":"101","unrealized_pl":"2"
        });
        assert!(AlpacaBrokerAdapter::position(account_id,&unknown_side,None).is_err());
    }
}


#[cfg(test)]
mod alpaca_market_data_authorization_tests {
    use super::alpaca_account_allows_market_data;

    #[test]
    fn read_only_alpaca_account_can_supply_market_data_without_trading_permission() {
        let account = serde_json::json!({
            "id":"paper-account-1",
            "status":"ACTIVE",
            "trading_blocked":true,
            "account_blocked":false
        });
        assert!(alpaca_account_allows_market_data(&account, "paper-account-1"));
        assert!(!alpaca_account_allows_market_data(&account, "other-account"));
        let blocked = serde_json::json!({
            "id":"paper-account-1",
            "status":"ACTIVE",
            "trading_blocked":false,
            "account_blocked":true
        });
        assert!(!alpaca_account_allows_market_data(&blocked, "paper-account-1"));
    }
}
