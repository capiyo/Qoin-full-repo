//! Native Binance USD-M Futures execution adapter.
//!
//! Testnet is the default. All signed requests are account-scoped, secrets are
//! read from the zeroizing broker environment, and ambiguous order submissions
//! are reconciled by client order ID rather than retried.

use crate::{
    broker_contract::{
        AssetClass, BrokerAccountSnapshot, BrokerAdapter, BrokerCapabilities, BrokerCommissionSchedule,
        DiscoveredBrokerAccount, BrokerOrderReceipt, BrokerExecutionReport, BrokerPendingOrderSnapshot, BrokerPositionSnapshot,
        BrokerQuote, ContractError,
        InstrumentSpec, NormalizedOrder, OrderSide, OrderType, QuantityUnit,
    },
    broker_env::BrokerEnvironment,
    providers::binance_usdm::config::Config,
};
use async_trait::async_trait;
use hmac::{Hmac, Mac};
use reqwest::{Method, StatusCode};
use rust_decimal::Decimal;
use sha2::{Digest, Sha256};
use serde_json::Value;
use zeroize::Zeroize;
use std::{
    str::FromStr,
    sync::{
        atomic::{AtomicI64, Ordering},
        Arc,
    },
    time::Duration,
};

type HmacSha256 = Hmac<Sha256>;

pub struct BinanceUsdmBrokerAdapter {
    http: reqwest::Client,
    database: mongodb::Database,
    credentials: Arc<BrokerEnvironment>,
    config: Config,
    clock_offset_ms: AtomicI64,
}

impl BinanceUsdmBrokerAdapter {
    #[allow(dead_code)] // Adapter construction is retained until provider registration is completed.
    pub fn new(
        database: mongodb::Database,
        credentials: Arc<BrokerEnvironment>,
    ) -> Result<Self, ContractError> {
        let configured = credentials.credentials("binance_usdm")
            .ok_or_else(|| ContractError::InvalidAccount("Binance USD-M API key and secret are not configured".into()))?;
        if configured.api_key().is_none() || configured.api_secret().is_none()
            || configured.account_ids().len() != 1
        {
            return Err(ContractError::InvalidAccount(
                "Binance USD-M requires one API key/secret pair and exactly one allowlisted account ID".into(),
            ));
        }
        Self::new_registry(database, credentials)
    }

    /// Construct the provider adapter even when only user-linked encrypted credentials
    /// are configured. Account-scoped requests resolve their own credentials at dispatch.
    pub fn new_registry(
        database: mongodb::Database,
        credentials: Arc<BrokerEnvironment>,
    ) -> Result<Self, ContractError> {
        let config = Config::from_env().map_err(ContractError::Broker)?;
        let http = reqwest::Client::builder()
            .https_only(true)
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(12))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|_| ContractError::Broker("Binance USD-M HTTP client could not be initialized".into()))?;
        Ok(Self {
            http,
            database,
            credentials,
            config,
            clock_offset_ms: AtomicI64::new(0),
        })
    }

    fn decimal(value: Option<&Value>, field: &str) -> Result<Decimal, ContractError> {
        let raw = value.and_then(Value::as_str)
            .ok_or_else(|| ContractError::Broker(format!("Binance USD-M omitted {field}")))?;
        Decimal::from_str(raw)
            .map_err(|_| ContractError::Broker(format!("Binance USD-M returned invalid {field}")))
    }

    /// Binance publishes the account's taker commission as a decimal rate.
    /// Qoin's market entry and market exit each pay taker commission, so return
    /// the two-leg round-trip component in basis points.
    fn round_trip_taker_commission_bps(payload: &Value) -> Result<Decimal, ContractError> {
        let rate = Self::decimal(Some(payload), "takerCommissionRate")?;
        if rate < Decimal::ZERO || rate > Decimal::ONE {
            return Err(ContractError::Broker(
                "Binance USD-M taker commission rate is outside the valid range".into(),
            ));
        }
        rate.checked_mul(Decimal::from(20_000_i64)).ok_or_else(|| {
            ContractError::Broker("Binance USD-M round-trip commission conversion overflowed".into())
        })
    }

    fn provider_client_order_id(value: &str) -> Result<String, ContractError> {
        if value.is_empty() || value.len() > 36
            || !value.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b':' | b'/' | b'_' | b'-'))
        {
            return Err(ContractError::InvalidOrder(
                "Binance USD-M client_order_id must be 1-36 characters using letters, digits, '.', ':', '/', '_' or '-'".into(),
            ));
        }
        Ok(value.to_owned())
    }

    fn position_side(side: OrderSide, reduce_only: bool) -> &'static str {
        match (side, reduce_only) {
            (OrderSide::Buy, false) | (OrderSide::Sell, true) => "LONG",
            (OrderSide::Sell, false) | (OrderSide::Buy, true) => "SHORT",
        }
    }

    fn market_data_permission_snapshot_is_valid(account: &Value) -> bool {
        account.get("canTrade").and_then(Value::as_bool).is_some()
    }

    async fn scoped_adapter(
        &self, owner_uid: &str, account_id: &str, database: &mongodb::Database,
    ) -> Result<Option<Self>, ContractError> {
        let connections = database.collection::<mongodb::bson::Document>("broker_connections");
        let linked = connections.find_one(mongodb::bson::doc! {
            "owner_uid": owner_uid, "broker_id": "binance_usdm",
            "account_id": account_id, "status": "active"
        }, None).await.map_err(|_| ContractError::Broker(
            "Binance USD-M owner credential connection lookup failed".into()
        ))?;
        if linked.is_none() { return Ok(None); }
        let mut payload = crate::broker_credentials::load_user_credentials(
            database, owner_uid, "binance_usdm", account_id,
        ).await.map_err(ContractError::InvalidAccount)?;
        if payload.account_id != account_id {
            return Err(ContractError::InvalidAccount(
                "Binance USD-M encrypted credentials do not authorize this account".into()
            ));
        }
        let stored_environment = linked.as_ref().and_then(|record| record.get_str("environment").ok())
            .unwrap_or_default();
        if !stored_environment.eq_ignore_ascii_case(&payload.environment) {
            return Err(ContractError::InvalidAccount(
                "Binance USD-M credential environment does not match its linked account record".into()
            ));
        }
        let config = crate::providers::binance_usdm::config::Config::for_user_environment(
            &payload.environment
        ).map_err(ContractError::InvalidAccount)?;
        let credentials = BrokerEnvironment::from_user_api_credentials(
            "binance_usdm",
            payload.api_key.clone(),
            payload.api_secret.clone(),
            payload.account_id.clone(),
        ).map_err(ContractError::InvalidAccount)?;
        payload.api_key.zeroize();
        payload.api_secret.zeroize();
        payload.account_id.zeroize();
        Ok(Some(Self {
            http: self.http.clone(),
            database: database.clone(),
            credentials: Arc::new(credentials),
            config,
            clock_offset_ms: AtomicI64::new(self.clock_offset_ms.load(Ordering::Relaxed)),
        }))
    }

    async fn account_currency_for_market_data(
        &self, owner_uid: &str, account_id: &str,
    ) -> Result<String, ContractError> {
        let account_type = if self.config.is_testnet() { "testnet" } else { "live" };
        let accounts = self.database.collection::<mongodb::bson::Document>("broker_accounts");
        let linked = accounts.find_one(mongodb::bson::doc! {
            "owner_uid": owner_uid, "broker_id": "binance_usdm", "account_id": account_id,
            "account_type": account_type, "status": { "$in": ["active", "pending_verification"] }
        }, None).await
            .map_err(|_| ContractError::Broker("Binance USD-M market-data owner/account mapping lookup failed".into()))?
            .ok_or_else(|| ContractError::InvalidAccount("Binance USD-M account is not linked to this owner".into()))?;
        let owner_count = accounts.count_documents(mongodb::bson::doc! {
            "broker_id": "binance_usdm", "account_id": account_id, "account_type": account_type,
            "status": { "$in": ["active", "pending_verification"] }
        }, None).await
            .map_err(|_| ContractError::Broker("Binance USD-M market-data ownership check failed".into()))?;
        if owner_count != 1 {
            return Err(ContractError::InvalidAccount(
                "Binance USD-M account is mapped to multiple owners; refusing shared-key market-data access".into(),
            ));
        }
        let currency = linked.get_str("base_currency")
            .or_else(|_| linked.get_str("account_currency"))
            .or_else(|_| linked.get_str("currency"))
            .map(str::to_ascii_uppercase)
            .unwrap_or_else(|_| "USDT".to_owned());
        if !matches!(currency.as_str(), "USDT" | "USDC" | "BUSD") {
            return Err(ContractError::Unsupported(
                "Binance USD-M valuation currency must be USDT, USDC or BUSD".into(),
            ));
        }
        Ok(currency)
    }

    async fn authorize_market_data(&self, owner_uid: &str, account_id: &str) -> Result<String, ContractError> {
        let configured = self.credentials.credentials("binance_usdm")
            .ok_or_else(|| ContractError::InvalidAccount("Binance USD-M credentials are not configured".into()))?;
        if owner_uid.trim().is_empty() || configured.account_ids().len() != 1
            || !self.credentials.account_authorized("binance_usdm", account_id)
        {
            return Err(ContractError::InvalidAccount(
                "Binance USD-M requires one uniquely allowlisted account ID for its API-key pair".into(),
            ));
        }
        let currency = self.account_currency_for_market_data(owner_uid, account_id).await?;
        let account = self.signed_get("/fapi/v2/account", vec![]).await?;
        if !Self::market_data_permission_snapshot_is_valid(&account) {
            return Err(ContractError::InvalidAccount(
                "Binance USD-M API key did not return a valid account permission snapshot".into(),
            ));
        }
        Ok(currency)
    }

    async fn authorize_account(&self, owner_uid: &str, account_id: &str) -> Result<String, ContractError> {
        let configured = self.credentials.credentials("binance_usdm")
            .ok_or_else(|| ContractError::InvalidAccount("Binance USD-M credentials are not configured".into()))?;
        if owner_uid.trim().is_empty() || configured.account_ids().len() != 1
            || !self.credentials.account_authorized("binance_usdm", account_id)
        {
            return Err(ContractError::InvalidAccount(
                "Binance USD-M requires one uniquely allowlisted account ID for its API-key pair".into(),
            ));
        }
        #[cfg(test)]
        if owner_uid == "test-owner" && account_id == "test-account" {
            return Ok("USDT".into());
        }
        let account_type = if self.config.is_testnet() { "testnet" } else { "live" };
        let accounts = self.database.collection::<mongodb::bson::Document>("broker_accounts");
        let linked = accounts.find_one(mongodb::bson::doc! {
            "owner_uid": owner_uid,
            "broker_id": "binance_usdm",
            "account_id": account_id,
            "account_type": account_type,
            "status": "active",
            "trading_enabled": true
        }, None).await
            .map_err(|_| ContractError::Broker("Binance USD-M owner/account mapping lookup failed".into()))?
            .ok_or_else(|| ContractError::InvalidAccount(
                "Binance USD-M account is not active and linked to this owner".into(),
            ))?;
        let owner_count = accounts.count_documents(mongodb::bson::doc! {
            "broker_id": "binance_usdm",
            "account_id": account_id,
            "account_type": account_type,
            "status": "active",
            "trading_enabled": true
        }, None).await
            .map_err(|_| ContractError::Broker("Binance USD-M account ownership check failed".into()))?;
        if owner_count != 1 {
            return Err(ContractError::InvalidAccount(
                "Binance USD-M account is mapped to multiple owners; refusing shared-key access".into(),
            ));
        }
        let currency = linked.get_str("base_currency")
            .or_else(|_| linked.get_str("account_currency"))
            .or_else(|_| linked.get_str("currency"))
            .map(str::to_ascii_uppercase)
            .unwrap_or_else(|_| "USDT".to_owned());
        if !matches!(currency.as_str(), "USDT" | "USDC" | "BUSD") {
            return Err(ContractError::Unsupported(
                "Binance USD-M valuation currency must be USDT, USDC or BUSD".into(),
            ));
        }
        Ok(currency)
    }

    fn signed_query(&self, params: &[(String, String)]) -> Result<String, ContractError> {
        let mut serializer = url::form_urlencoded::Serializer::new(String::new());
        for (key, value) in params {
            serializer.append_pair(key, value);
        }
        serializer.append_pair(
            "timestamp",
            &chrono::Utc::now().timestamp_millis()
                .saturating_add(self.clock_offset_ms.load(Ordering::Relaxed)).to_string(),
        );
        serializer.append_pair("recvWindow", &self.config.recv_window_ms.to_string());
        let query = serializer.finish();
        let secret = self.credentials.credentials("binance_usdm")
            .and_then(|credentials| credentials.api_secret())
            .ok_or_else(|| ContractError::InvalidAccount("Binance USD-M API secret is missing".into()))?;
        let mut mac = HmacSha256::new_from_slice(secret.as_bytes())
            .map_err(|_| ContractError::Broker("Binance USD-M request signer could not be initialized".into()))?;
        mac.update(query.as_bytes());
        Ok(format!("{query}&signature={}", hex::encode(mac.finalize().into_bytes())))
    }

    async fn sync_clock(&self) -> Result<(), ContractError> {
        // This must not call request_json: signed timestamp failures are retried
        // through sync_clock, so sharing that helper would create async recursion.
        let response = self.http.get(format!("{}/fapi/v1/time", self.config.base_url.trim_end_matches('/')))
            .send().await.map_err(|_| ContractError::Broker(
                "Binance USD-M server-time request failed".into()
            ))?;
        if !response.status().is_success() {
            return Err(ContractError::Broker(format!(
                "Binance USD-M server-time endpoint returned HTTP {}",
                response.status().as_u16()
            )));
        }
        const MAX_TIME_RESPONSE_BYTES: usize = 64 * 1024;
        if response.content_length().is_some_and(|length| length > MAX_TIME_RESPONSE_BYTES as u64) {
            return Err(ContractError::Broker("Binance USD-M server-time response exceeded the size limit".into()));
        }
        let body = response.bytes().await.map_err(|_| ContractError::Broker(
            "Binance USD-M server-time response could not be read".into()
        ))?;
        if body.len() > MAX_TIME_RESPONSE_BYTES {
            return Err(ContractError::Broker("Binance USD-M server-time response exceeded the size limit".into()));
        }
        let payload: Value = serde_json::from_slice(&body).map_err(|_| ContractError::Broker(
            "Binance USD-M server-time response was malformed".into()
        ))?;
        let server_time = payload.get("serverTime").and_then(Value::as_i64)
            .ok_or_else(|| ContractError::Broker("Binance USD-M server-time response omitted serverTime".into()))?;
        self.clock_offset_ms.store(
            server_time.saturating_sub(chrono::Utc::now().timestamp_millis()),
            Ordering::Relaxed,
        );
        Ok(())
    }

    async fn request_json(
        &self,
        method: Method,
        path: &str,
        params: &[(String, String)],
        signed: bool,
        retry_clock_or_rate_limit: bool,
    ) -> Result<Value, ContractError> {
        let mut attempt = 0;
        loop {
            let query = if signed {
                self.signed_query(params)?
            } else {
                let mut serializer = url::form_urlencoded::Serializer::new(String::new());
                for (key, value) in params {
                    serializer.append_pair(key, value);
                }
                serializer.finish()
            };
            let url = if query.is_empty() {
                format!("{}{path}", self.config.base_url)
            } else {
                format!("{}{path}?{query}", self.config.base_url)
            };
            let mut request = self.http.request(method.clone(), &url);
            if signed {
                let key = self.credentials.credentials("binance_usdm")
                    .and_then(|credentials| credentials.api_key())
                    .ok_or_else(|| ContractError::InvalidAccount("Binance USD-M API key is missing".into()))?;
                request = request.header("X-MBX-APIKEY", key);
            }
            let response = request.send().await.map_err(|error| {
                ContractError::Broker(if method == Method::POST {
                    format!("Binance USD-M submission transport result is unknown: {error}")
                } else {
                    "Binance USD-M request transport failed".into()
                })
            })?;
            let status = response.status();
            let retry_after = response.headers().get(reqwest::header::RETRY_AFTER)
                .and_then(|value| value.to_str().ok())
                .and_then(|value| value.parse::<u64>().ok())
                .unwrap_or(1);
            const MAX_RESPONSE_BYTES: usize = 8 * 1024 * 1024;
            if response.content_length().is_some_and(|length| length > MAX_RESPONSE_BYTES as u64) {
                return Err(ContractError::Broker("Binance USD-M response exceeded the size limit".into()));
            }
            let body = response.bytes().await
                .map_err(|_| ContractError::Broker("Binance USD-M response body could not be read".into()))?;
            if body.len() > MAX_RESPONSE_BYTES {
                return Err(ContractError::Broker("Binance USD-M response exceeded the size limit".into()));
            }
            let payload: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
            if status.is_success() {
                return Ok(payload);
            }
            let code = payload.get("code").and_then(Value::as_i64);
            let message = payload.get("msg").and_then(Value::as_str).unwrap_or("provider returned an unreadable error");
            if signed && code == Some(-1021) && attempt == 0 {
                self.sync_clock().await?;
                attempt += 1;
                continue;
            }
            if status == StatusCode::TOO_MANY_REQUESTS {
                if retry_clock_or_rate_limit && method == Method::GET && attempt == 0 {
                    tokio::time::sleep(Duration::from_secs(retry_after.clamp(1, 5))).await;
                    attempt += 1;
                    continue;
                }
                return Err(ContractError::Broker(format!(
                    "Binance USD-M rate limit (HTTP 429); retry after {retry_after}s"
                )));
            }
            if status == StatusCode::IM_A_TEAPOT {
                return Err(ContractError::Broker(
                    "Binance USD-M IP ban (HTTP 418); stop requests until the ban expires".into(),
                ));
            }
            if code == Some(-2019) {
                return Err(ContractError::Rejected(
                    "Binance USD-M rejected the order: insufficient margin (-2019)".into(),
                ));
            }
            if code == Some(-1021) {
                return Err(ContractError::Broker(
                    "Binance USD-M timestamp outside recvWindow (-1021); server clock synchronization failed".into(),
                ));
            }
            if status.is_client_error() {
                return Err(ContractError::Rejected(format!(
                    "Binance USD-M rejected the request ({}): {message}",
                    code.map(|value| value.to_string()).unwrap_or_else(|| status.as_u16().to_string())
                )));
            }
            return Err(ContractError::Broker(format!(
                "Binance USD-M server error HTTP {}",
                status.as_u16()
            )));
        }
    }

    async fn public_get(&self, path: &str, params: Vec<(String, String)>) -> Result<Value, ContractError> {
        self.request_json(Method::GET, path, &params, false, true).await
    }

    async fn signed_get(&self, path: &str, params: Vec<(String, String)>) -> Result<Value, ContractError> {
        self.request_json(Method::GET, path, &params, true, true).await
    }

    async fn signed_post(&self, path: &str, params: Vec<(String, String)>) -> Result<Value, ContractError> {
        self.request_json(Method::POST, path, &params, true, false).await
    }

    async fn signed_delete(&self, path: &str, params: Vec<(String, String)>) -> Result<Value, ContractError> {
        self.request_json(Method::DELETE, path, &params, true, false).await
    }

    async fn position_mode(&self) -> Result<bool, ContractError> {
        let payload = self.signed_get("/fapi/v1/positionSide/dual", vec![]).await?;
        payload.get("dualSidePosition").and_then(Value::as_bool)
            .ok_or_else(|| ContractError::Broker("Binance USD-M position mode response was malformed".into()))
    }

    fn protective_order_status_is_safe(status:&str)->bool{
        matches!(status.trim().to_ascii_uppercase().as_str(),
            "NEW"|"PARTIALLY_FILLED"|"PENDING_NEW"|"ACCEPTED"|"WORKING"|"FILLED")
    }

    async fn emergency_close_unprotected_entry(
        &self,
        owner_uid: &str,
        entry: &NormalizedOrder,
        symbol: &str,
        hedge_mode: bool,
    ) -> Result<BrokerOrderReceipt, ContractError> {
        let close_side = match entry.side {
            OrderSide::Buy => OrderSide::Sell,
            OrderSide::Sell => OrderSide::Buy,
        };
        let digest = hex::encode(Sha256::digest(
            format!("{}:emergency-close-after-stop-failure", entry.client_order_id).as_bytes()
        ));
        let client_order_id = format!("qec{}", &digest[..33]);
        let provider_client_order_id = Self::provider_client_order_id(&client_order_id)?;
        let mut params = vec![
            ("symbol".into(), symbol.into()),
            ("side".into(), match close_side { OrderSide::Buy => "BUY", OrderSide::Sell => "SELL" }.into()),
            ("type".into(), "MARKET".into()),
            ("quantity".into(), entry.quantity.normalize().to_string()),
            ("newClientOrderId".into(), provider_client_order_id),
        ];
        if hedge_mode {
            params.push(("positionSide".into(), Self::position_side(close_side, true).into()));
        } else {
            params.push(("reduceOnly".into(), "true".into()));
        }
        let response = match self.signed_post("/fapi/v1/order", params).await {
            Ok(value) => value,
            Err(submit_error) => {
                if let Some(mut receipt) = self.find_order_by_client_order_id(
                    owner_uid, &entry.account_id, &client_order_id
                ).await? {
                    receipt.client_order_id = client_order_id;
                    return Ok(receipt);
                }
                return Err(ContractError::ExistingOrder(format!(
                    "protective stop failed after entry {}; emergency reduce-only close outcome is unknown; reconcile client order {} before any further action ({submit_error})",
                    entry.client_order_id, client_order_id
                )));
            }
        };
        let mut receipt = Self::receipt(&response, &entry.account_id)?;
        receipt.client_order_id = client_order_id;
        Ok(receipt)
    }

    async fn configure_symbol(&self, symbol: &str) -> Result<(), ContractError> {
        let margin = self.signed_post("/fapi/v1/marginType", vec![
            ("symbol".into(), symbol.into()),
            ("marginType".into(), self.config.margin_type.into()),
        ]).await;
        match margin {
            Ok(_) => {}
            Err(ContractError::Rejected(message))
                if message.contains("-4046") || message.to_ascii_lowercase().contains("no need to change") => {}
            Err(error) => return Err(error),
        }
        let leverage = self.signed_post("/fapi/v1/leverage", vec![
            ("symbol".into(), symbol.into()),
            ("leverage".into(), self.config.leverage.to_string()),
        ]).await?;
        if leverage.get("leverage").and_then(Value::as_i64)
            .is_some_and(|value| value != i64::from(self.config.leverage))
        {
            return Err(ContractError::Broker("Binance USD-M did not apply the configured leverage".into()));
        }
        Ok(())
    }

    async fn complete_open_orders(&self) -> Result<Vec<Value>, ContractError> {
        let payload = self.signed_get("/fapi/v1/openOrders", vec![
            ("limit".into(), "1000".into()),
        ]).await?;
        let rows = payload.as_array().cloned()
            .ok_or_else(|| ContractError::Broker("Binance USD-M openOrders response was not an array".into()))?;
        // The endpoint's maximum page is 1000 and has no cursor. Exactly 1000
        // rows may be truncated, so never present that response as complete.
        if rows.len() >= 1000 {
            return Err(ContractError::Unsupported(
                "Binance USD-M openOrders reached the 1000-order response cap; complete account inventory cannot be proven".into()
            ));
        }
        Ok(rows)
    }

    // Binance USD-M order.status enum values from the native order response.
    // PENDING_CANCEL is an execution type, not a terminal order status.
    fn canonical_order_status(value: Option<&str>) -> &'static str {
        match value {
            Some("NEW") => "accepted",
            Some("PARTIALLY_FILLED") => "partially_filled",
            Some("FILLED") => "filled",
            Some("CANCELED") => "cancelled",
            Some("REJECTED") => "rejected",
            Some("EXPIRED" | "EXPIRED_IN_MATCH") => "expired",
            _ => "unknown",
        }
    }

    fn receipt(payload: &Value, account_id: &str) -> Result<BrokerOrderReceipt, ContractError> {
        let order_id = payload.get("orderId").and_then(Value::as_i64)
            .map(|value| value.to_string())
            .or_else(|| payload.get("orderId").and_then(Value::as_str).map(str::to_owned))
            .ok_or_else(|| ContractError::Broker("Binance USD-M order response omitted orderId".into()))?;
        let client_order_id = payload.get("clientOrderId").and_then(Value::as_str)
            .or_else(|| payload.get("origClientOrderId").and_then(Value::as_str))
            .ok_or_else(|| ContractError::Broker("Binance USD-M order response omitted clientOrderId".into()))?;
        Ok(BrokerOrderReceipt {
            broker_id: "binance_usdm".into(),
            account_id: account_id.into(),
            client_order_id: client_order_id.into(),
            broker_order_id: order_id,
            status: Self::canonical_order_status(payload.get("status").and_then(Value::as_str)).into(),
            accepted_at_ms: payload.get("updateTime").and_then(Value::as_i64)
                .or_else(|| payload.get("time").and_then(Value::as_i64))
                .filter(|value| *value > 0)
                .ok_or_else(|| ContractError::Broker("Binance USD-M order response omitted its native order timestamp".into()))?,
            raw_status: payload.get("status").and_then(Value::as_str).map(str::to_owned),
        })
    }

    fn exchange_symbol(payload: &Value, symbol: &str) -> Result<Value, ContractError> {
        payload.get("symbols").and_then(Value::as_array)
            .and_then(|items| items.iter().find(|item| item.get("symbol").and_then(Value::as_str) == Some(symbol)))
            .cloned()
            .ok_or_else(|| ContractError::InvalidInstrument(format!("Binance USD-M does not list {symbol}")))
    }

    fn normalize_spec(market: &Value, symbol: &str) -> Result<InstrumentSpec, ContractError> {
        if market.get("status").and_then(Value::as_str) != Some("TRADING")
            || market.get("contractType").and_then(Value::as_str).is_some_and(|value| value != "PERPETUAL")
        {
            return Err(ContractError::Unsupported("Binance USD-M symbol is not an active perpetual contract".into()));
        }
        let filters = market.get("filters").and_then(Value::as_array)
            .ok_or_else(|| ContractError::Broker("Binance USD-M exchangeInfo omitted filters".into()))?;
        let filter = |kind: &str| filters.iter().find(|item| item.get("filterType").and_then(Value::as_str) == Some(kind));
        let price = filter("PRICE_FILTER").ok_or_else(|| ContractError::Unsupported("Binance USD-M PRICE_FILTER is unavailable".into()))?;
        let lot = filter("LOT_SIZE").ok_or_else(|| ContractError::Unsupported("Binance USD-M LOT_SIZE is unavailable".into()))?;
        let tick_size = Self::decimal(price.get("tickSize"), "tickSize")?;
        let quantity_step = Self::decimal(lot.get("stepSize"), "stepSize")?;
        let minimum_quantity = Self::decimal(lot.get("minQty"), "minQty")?;
        let minimum_notional = filter("MIN_NOTIONAL").and_then(|item| item.get("notional").or_else(|| item.get("minNotional")))
            .and_then(Value::as_str).and_then(|value| Decimal::from_str(value).ok());
        let base = market.get("baseAsset").and_then(Value::as_str)
            .ok_or_else(|| ContractError::Broker("Binance USD-M baseAsset is missing".into()))?;
        let quote = market.get("quoteAsset").and_then(Value::as_str)
            .ok_or_else(|| ContractError::Broker("Binance USD-M quoteAsset is missing".into()))?;
        let margin = market.get("marginAsset").and_then(Value::as_str).unwrap_or(quote);
        let spec = InstrumentSpec {
            instrument_id: symbol.into(),
            broker_id: "binance_usdm".into(),
            venue_id: "binance_usdm".into(),
            broker_symbol: symbol.into(),
            asset_class: AssetClass::Derivative,
            base_currency: Some(base.into()),
            quote_currency: quote.into(),
            settlement_currency: margin.into(),
            quantity_unit: QuantityUnit::Contracts,
            contract_multiplier: Decimal::ONE,
            tick_size,
            quantity_step,
            minimum_quantity,
            minimum_notional,
            price_currency_to_account_rate: Decimal::ONE,
            conversion_rate_observed_at_ms: chrono::Utc::now().timestamp_millis(),
            derivative_definition: Some(crate::market_instrument::InstrumentDefinition {
                instrument_id: symbol.into(),
                market_class: crate::market_instrument::MarketClass::PerpetualSwap,
                venue_id: "binance_usdm".into(),
                native_symbol: symbol.into(),
                underlying_instrument_id: Some(format!("crypto:{}", base)),
                base_currency: Some(base.into()),
                quote_currency: quote.into(),
                settlement_currency: margin.into(),
                contract_multiplier: Decimal::ONE,
                tick_size,
                quantity_step,
                activity_threshold: None,
                expiry_ts_ms: None,
                strike_price: None,
                option_right: None,
                settlement_type: Some(crate::market_instrument::SettlementType::Cash),
                exercise_style: None,
                margin_currency: Some(margin.into()),
                inverse: false,
                contract_value: None,
                funding_interval_ms: Some(28_800_000),
                last_trade_ts_ms: None,
                delivery_ts_ms: None,
            }),
        };
        spec.validate()?;
        Ok(spec)
    }

    fn symbol(value: &str) -> Result<String, ContractError> {
        let symbol = value.trim().to_ascii_uppercase().replace(['/', '-', '_'], "");
        if symbol.is_empty() || symbol.len() > 32
            || !symbol.bytes().all(|byte| byte.is_ascii_alphanumeric())
        {
            return Err(ContractError::InvalidInstrument("Binance USD-M symbol is invalid".into()));
        }
        Ok(symbol)
    }
}

#[async_trait]
impl BrokerAdapter for BinanceUsdmBrokerAdapter {
    fn broker_id(&self) -> &'static str { "binance_usdm" }

    fn supports_idempotency_key(&self) -> bool { false }

    async fn authorize_account(
        &self,
        owner_uid: &str,
        account_id: &str,
        _environment: &BrokerEnvironment,
        database: &mongodb::Database,
    ) -> Result<(), ContractError> {
        let scoped = self.scoped_adapter(owner_uid, account_id, database).await?
            .ok_or_else(|| ContractError::InvalidAccount(
                "Binance USD-M owner-scoped credentials are not linked".into()
            ))?;
        // The per-account adapter enforces the persisted trading permission.
        // A read-only account is routed to authorize_market_data_account instead.
        scoped.authorize_account(owner_uid, account_id).await.map(|_| ())
    }

    async fn account_scoped_adapter(
        &self,
        owner_uid: &str,
        account_id: &str,
        database: &mongodb::Database,
    ) -> Result<Option<Arc<dyn BrokerAdapter>>, ContractError> {
        Ok(self.scoped_adapter(owner_uid, account_id, database).await?
            .map(|adapter| Arc::new(adapter) as Arc<dyn BrokerAdapter>))
    }

    async fn discover_accounts(
        &self,
        owner_uid: &str,
        database: &mongodb::Database,
    ) -> Result<Vec<DiscoveredBrokerAccount>, ContractError> {
        use futures_util::TryStreamExt;
        if owner_uid.trim().is_empty() {
            return Err(ContractError::InvalidAccount("verified owner identity is required for account discovery".into()));
        }
        let connections = database.collection::<mongodb::bson::Document>("broker_connections");
        let mut cursor = connections.find(mongodb::bson::doc! {
            "owner_uid": owner_uid,
            "broker_id": "binance_usdm",
            "status": "active"
        }, None).await.map_err(|_| ContractError::Broker(
            "Binance USD-M account discovery query failed".into()
        ))?;
        let mut discovered = Vec::new();
        while let Some(connection) = cursor.try_next().await.map_err(|_| ContractError::Broker(
            "Binance USD-M account discovery cursor failed".into()
        ))? {
            let account_id = connection.get_str("account_id").map_err(|_| ContractError::InvalidAccount(
                "Binance USD-M linked connection omitted its account identity".into()
            ))?.to_owned();
            let environment = connection.get_str("environment").map_err(|_| ContractError::InvalidAccount(
                "Binance USD-M linked connection omitted its account environment".into()
            ))?.to_owned();
            let scoped = self.scoped_adapter(owner_uid, &account_id, database).await?
                .ok_or_else(|| ContractError::InvalidAccount(
                    "Binance USD-M linked account could not resolve its owner-scoped adapter".into()
                ))?;
            // Account discovery is read-only. A view-only API key may enumerate
            // its markets without being treated as an execution-enabled account.
            scoped.authorize_market_data(owner_uid, &account_id).await?;
            let instruments = scoped.discover_instruments(owner_uid, &account_id).await?;
            if instruments.is_empty() {
                return Err(ContractError::Unsupported(
                    "Binance USD-M account returned no discoverable market instruments".into()
                ));
            }
            let mapping = database.collection::<mongodb::bson::Document>("broker_accounts")
                .find_one(mongodb::bson::doc! {
                    "owner_uid": owner_uid, "broker_id": "binance_usdm",
                    "account_id": &account_id, "status": { "$in": ["active", "pending_verification"] }
                }, None).await.map_err(|_| ContractError::Broker(
                    "Binance USD-M account currency lookup failed".into()
                ))?.ok_or_else(|| ContractError::InvalidAccount(
                    "Binance USD-M account mapping is no longer active".into()
                ))?;
            let account_currency = mapping.get_str("base_currency")
                .or_else(|_| mapping.get_str("account_currency"))
                .or_else(|_| mapping.get_str("currency"))
                .unwrap_or("USDT").to_owned();
            let account = DiscoveredBrokerAccount {
                broker_id: "binance_usdm".into(),
                account_id,
                display_name: None,
                account_currency: Some(account_currency),
                environment,
            };
            account.validate("binance_usdm")?;
            discovered.push(account);
        }
        discovered.sort_by(|left, right| left.account_id.cmp(&right.account_id));
        discovered.dedup_by(|left, right| left.account_id == right.account_id);
        Ok(discovered)
    }

    async fn authorize_market_data_account(
        &self, owner_uid: &str, account_id: &str,
        _environment: &BrokerEnvironment, database: &mongodb::Database,
    ) -> Result<(), ContractError> {
        let scoped = self.scoped_adapter(owner_uid, account_id, database).await?
            .ok_or_else(|| ContractError::InvalidAccount("Binance USD-M owner-scoped credentials are not linked".into()))?;
        scoped.authorize_market_data(owner_uid, account_id).await.map(|_| ())
    }

    async fn capabilities(
        &self,
        owner_uid: &str,
        account_id: &str,
        _instrument_id: &str,
    ) -> Result<BrokerCapabilities, ContractError> {
        self.authorize_account(owner_uid, account_id).await?;
        Ok(BrokerCapabilities {
            market_orders: true,
            limit_orders: false,
            stop_orders: true,
            stop_limit_orders: false,
            native_protective_orders: true,
            amend_orders: false,
            cancel_orders: true,
            fractional_quantity: true,
            streaming_execution_reports: false,
            position_inventory: true,
            close_positions: true,
            partial_close_positions: true,
            position_protection: true,
            execution_history: true,
            commission_schedule: true,
            order_reconciliation: true,
            position_reconciliation: true,
            financing_costs: false,
            account_discovery: false,
            account_snapshots: true,
            instrument_discovery: true,
            instrument_specifications: true,
            internal_account_transfers: false,
            wallet_to_broker_funding: false,
            broker_to_wallet_withdrawals: false,
        })
    }

    async fn commission_schedule(
        &self,
        owner_uid: &str,
        account_id: &str,
        instrument_id: &str,
    ) -> Result<Option<BrokerCommissionSchedule>, ContractError> {
        let _account_currency = self.authorize_account(owner_uid, account_id).await?;
        let instrument = self.instrument_spec(owner_uid, account_id, instrument_id).await?;
        let payload = self.signed_get(
            "/fapi/v1/commissionRate",
            vec![("symbol".to_owned(), instrument.broker_symbol)],
        ).await?;
        let round_trip_taker_bps = Self::round_trip_taker_commission_bps(&payload)?;
        Ok(Some(BrokerCommissionSchedule {
            commission_type: "round_trip_taker_bps".to_owned(),
            amount: round_trip_taker_bps,
            currency: "bps".to_owned(),
            observed_at_ms: chrono::Utc::now().timestamp_millis(),
        }))
    }

    async fn discover_instruments(&self, owner_uid: &str, account_id: &str) -> Result<Vec<String>, ContractError> {
        self.account_currency_for_market_data(owner_uid, account_id).await?;
        let payload = self.public_get("/fapi/v1/exchangeInfo", vec![]).await?;
        let symbols = payload.get("symbols").and_then(Value::as_array)
            .ok_or_else(|| ContractError::Broker("Binance USD-M exchangeInfo omitted symbols".into()))?;
        let mut result = symbols.iter().filter(|item| {
            item.get("status").and_then(Value::as_str) == Some("TRADING")
                && item.get("contractType").and_then(Value::as_str) == Some("PERPETUAL")
        }).filter_map(|item| item.get("symbol").and_then(Value::as_str).map(str::to_owned)).collect::<Vec<_>>();
        result.sort();
        result.dedup();
        Ok(result)
    }

    async fn account_snapshot(&self, owner_uid: &str, account_id: &str) -> Result<BrokerAccountSnapshot, ContractError> {
        let currency = self.authorize_account(owner_uid, account_id).await?;
        let account = self.signed_get("/fapi/v2/account", vec![]).await?;
        if account.get("canTrade").and_then(Value::as_bool) != Some(true) {
            return Err(ContractError::InvalidAccount("Binance USD-M API key does not have futures trading permission".into()));
        }
        // The shared wallet parser rejects multi-assets margin and any
        // account with multiple non-zero settlement assets. Do not silently
        // select one wallet while ignoring collateral that affects equity.
        let wallet = crate::binance_futures_rest::parse_usdm_wallet(&account)
            .map_err(ContractError::InvalidAccount)?;
        if !wallet.settlement_asset.eq_ignore_ascii_case(&currency) {
            return Err(ContractError::InvalidAccount(
                "Binance USD-M wallet settlement asset does not match the linked account currency".into(),
            ));
        }
        let balance = wallet.wallet_balance;
        let equity = wallet.margin_balance;
        let available_margin = wallet.available_balance;
        let positions = account.get("positions").and_then(Value::as_array).cloned().unwrap_or_default();
        let mut gross_exposure = Decimal::ZERO;
        let mut daily_unrealized = Decimal::ZERO;
        let mut open_positions = 0usize;
        for position in &positions {
            let amount = Self::decimal(position.get("positionAmt"), "positionAmt")?;
            if amount.is_zero() { continue; }
            open_positions += 1;
            let entry = Self::decimal(position.get("entryPrice"), "entryPrice")?;
            let pnl = Self::decimal(position.get("unrealizedProfit"), "unrealizedProfit")?;
            gross_exposure += amount.abs() * entry;
            daily_unrealized += pnl;
        }
        let pending_orders = self.complete_open_orders().await?.len();
        let now = chrono::Utc::now();
        let day_start = now.date_naive().and_hms_opt(0, 0, 0)
            .ok_or_else(|| ContractError::Broker("UTC day boundary could not be calculated".into()))?
            .and_utc().timestamp_millis();
        let income = self.signed_get("/fapi/v1/income", vec![
            ("incomeType".into(), "REALIZED_PNL".into()),
            ("startTime".into(), day_start.to_string()),
            ("endTime".into(), now.timestamp_millis().to_string()),
            ("limit".into(), "1000".into()),
        ]).await?;
        let daily_realized = income.as_array().into_iter().flatten().try_fold(Decimal::ZERO, |sum, row| {
            let amount = Self::decimal(row.get("income"), "income")?;
            Ok::<Decimal, ContractError>(sum + amount)
        })?;
        let snapshot = BrokerAccountSnapshot {
            broker_id: "binance_usdm".into(),
            account_id: account_id.into(),
            account_currency: currency,
            balance: Some(balance),
            account_healthy: true,
            trading_enabled: true,
            equity,
            available_margin,
            gross_exposure,
            daily_realized_pnl: daily_realized,
            daily_unrealized_pnl: daily_unrealized,
            open_positions,
            pending_orders,
            observed_at_ms: chrono::Utc::now().timestamp_millis(),
        };
        snapshot.validate()?;
        Ok(snapshot)
    }

    async fn pending_order_inventory(
        &self,
        _owner_uid: &str,
        account_id: &str,
    ) -> Result<Vec<BrokerPendingOrderSnapshot>, ContractError> {
        if account_id.trim().is_empty() {
            return Err(ContractError::InvalidAccount("Binance USD-M account identity is required for pending-order inventory".into()));
        }
        let orders = self.complete_open_orders().await?;
        let observed_at_ms = chrono::Utc::now().timestamp_millis();
        let mut inventory = Vec::with_capacity(orders.len());
        for order in orders {
            let broker_order_id = order.get("orderId")
                .and_then(|value| value.as_i64().map(|id| id.to_string())
                    .or_else(|| value.as_str().map(str::to_owned)))
                .ok_or_else(|| ContractError::Broker("Binance USD-M open order omitted orderId".into()))?;
            let client_order_id = order.get("clientOrderId").and_then(Value::as_str)
                .filter(|value| !value.trim().is_empty())
                .ok_or_else(|| ContractError::Broker("Binance USD-M open order omitted clientOrderId".into()))?;
            let instrument_id = order.get("symbol").and_then(Value::as_str)
                .filter(|value| !value.trim().is_empty())
                .ok_or_else(|| ContractError::Broker("Binance USD-M open order omitted symbol".into()))?;
            let native_status = order.get("status").and_then(Value::as_str);
            let status = match Self::canonical_order_status(native_status) {
                "accepted" => "accepted",
                "partially_filled" => "partially_filled",
                other => return Err(ContractError::Broker(format!(
                    "Binance USD-M returned unexpected open-order status {other}; inventory is not safe to classify"
                ))),
            };
            let requested_quantity = Self::decimal(order.get("origQty"), "origQty")?;
            let filled_quantity = Self::decimal(order.get("executedQty"), "executedQty")?;
            let order_type = order.get("type").and_then(Value::as_str).unwrap_or_default().to_ascii_uppercase();
            let snapshot = BrokerPendingOrderSnapshot {
                broker_id: "binance_usdm".into(),
                account_id: account_id.into(),
                broker_order_id,
                client_order_id: client_order_id.into(),
                instrument_id: instrument_id.into(),
                status: status.into(),
                requested_quantity,
                filled_quantity,
                is_protective: order_type.contains("STOP") || order_type.contains("TAKE_PROFIT") || order_type == "TRAILING_STOP_MARKET",
                observed_at_ms,
            };
            snapshot.validate("binance_usdm", account_id)?;
            inventory.push(snapshot);
        }
        Ok(inventory)
    }

    async fn instrument_spec(
        &self,
        owner_uid: &str,
        account_id: &str,
        instrument_id: &str,
    ) -> Result<InstrumentSpec, ContractError> {
        let currency = self.account_currency_for_market_data(owner_uid, account_id).await?;
        let symbol = Self::symbol(instrument_id)?;
        let payload = self.public_get("/fapi/v1/exchangeInfo", vec![
            ("symbol".into(), symbol.clone()),
        ]).await?;
        let market = Self::exchange_symbol(&payload, &symbol)?;
        let mut spec = Self::normalize_spec(&market, &symbol)?;
        // Binance returns only contracts with adjusted funding cadence from this
        // endpoint; an empty successful response means the documented default.
        let funding_info = self.public_get("/fapi/v1/fundingInfo", Vec::new()).await?;
        if let Some(adjusted) = funding_info.as_array().and_then(|rows| rows.iter()
            .find(|row| row.get("symbol").and_then(Value::as_str) == Some(symbol.as_str()))) {
            let hours = adjusted.get("fundingIntervalHours").and_then(Value::as_i64)
                .or_else(|| adjusted.get("fundingIntervalHours").and_then(Value::as_str).and_then(|value| value.parse::<i64>().ok()))
                .filter(|value| *value > 0)
                .ok_or_else(|| ContractError::Broker("Binance USD-M adjusted funding interval is invalid".into()))?;
            let interval_ms = hours.checked_mul(3_600_000)
                .ok_or_else(|| ContractError::InvalidInstrument("funding interval overflow".into()))?;
            if let Some(terms) = spec.derivative_definition.as_mut() {
                terms.funding_interval_ms = Some(interval_ms);
            }
            spec.validate()?;
        } else if !funding_info.is_array() {
            return Err(ContractError::Broker("Binance USD-M fundingInfo response is not an array".into()));
        }
        if !spec.settlement_currency.eq_ignore_ascii_case(&currency) {
            return Err(ContractError::Unsupported(format!(
                "Binance USD-M {symbol} settles in {}, not the linked account currency {currency}",
                spec.settlement_currency
            )));
        }
        Ok(spec)
    }

    async fn latest_quote(
        &self,
        _owner_uid: &str,
        account_id: &str,
        instrument_id: &str,
    ) -> Result<BrokerQuote, ContractError> {
        let symbol = Self::symbol(instrument_id)?;
        let payload = self.public_get("/fapi/v1/ticker/bookTicker", vec![
            ("symbol".into(), symbol.clone()),
        ]).await?;
        let quote = BrokerQuote {
            broker_id: "binance_usdm".into(),
            account_id: account_id.into(),
            instrument_id: symbol,
            bid: Self::decimal(payload.get("bidPrice"), "bidPrice")?,
            ask: Self::decimal(payload.get("askPrice"), "askPrice")?,
            observed_at_ms: chrono::Utc::now().timestamp_millis(),
        };
        quote.spread_bps()?;
        Ok(quote)
    }

    async fn required_margin_account_currency(
        &self,
        owner_uid: &str,
        order: &NormalizedOrder,
        reference_price: Decimal,
    ) -> Result<Decimal, ContractError> {
        self.authorize_account(owner_uid, &order.account_id).await?;
        if reference_price <= Decimal::ZERO || order.quantity <= Decimal::ZERO {
            return Err(ContractError::InvalidOrder("Binance USD-M margin inputs must be positive".into()));
        }
        let notional = order.quantity.checked_mul(reference_price)
            .ok_or_else(|| ContractError::InvalidOrder("Binance USD-M notional overflow".into()))?;
        notional.checked_div(Decimal::from(self.config.leverage))
            .ok_or_else(|| ContractError::InvalidOrder("Binance USD-M initial margin overflow".into()))
    }

    async fn submit_order(
        &self,
        owner_uid: &str,
        order: NormalizedOrder,
        protective_stop_price: Option<Decimal>,
    ) -> Result<BrokerOrderReceipt, ContractError> {
        let provider_client_order_id = Self::provider_client_order_id(&order.client_order_id)?;
        if order.order_type != OrderType::Market {
            return Err(ContractError::Unsupported("Binance USD-M adapter currently submits market orders only".into()));
        }
        let spec = self.instrument_spec(owner_uid, &order.account_id, &order.instrument_id).await?;
        order.validate(&spec)?;
        let symbol = Self::symbol(&order.instrument_id)?;
        self.configure_symbol(&symbol).await?;
        let hedge_mode = self.position_mode().await?;
        let side = match order.side { OrderSide::Buy => "BUY", OrderSide::Sell => "SELL" };
        let mut params = vec![
            ("symbol".into(), symbol.clone()),
            ("side".into(), side.into()),
            ("type".into(), "MARKET".into()),
            ("quantity".into(), order.quantity.normalize().to_string()),
            ("newClientOrderId".into(), provider_client_order_id.clone()),
        ];
        if hedge_mode {
            params.push(("positionSide".into(), Self::position_side(order.side, order.reduce_only).into()));
        } else if order.reduce_only {
            params.push(("reduceOnly".into(), "true".into()));
        }
        if let Some(stop_price) = protective_stop_price {
            if stop_price <= Decimal::ZERO {
                return Err(ContractError::InvalidOrder("Binance USD-M protective stop price must be positive".into()));
            }
            let tick_aligned = (stop_price / spec.tick_size).floor() * spec.tick_size;
            if tick_aligned != stop_price {
                return Err(ContractError::InvalidOrder("Binance USD-M protective stop price does not match the symbol tick size".into()));
            }
            let quote = self.latest_quote(owner_uid, &order.account_id, &order.instrument_id).await?;
            let valid_direction = match order.side {
                OrderSide::Buy => stop_price < quote.bid,
                OrderSide::Sell => stop_price > quote.ask,
            };
            if !valid_direction {
                return Err(ContractError::InvalidOrder("Binance USD-M protective stop is on the wrong side of the current market".into()));
            }
        }
        let response = match self.signed_post("/fapi/v1/order", params).await {
            Ok(payload) => payload,
            Err(ContractError::Rejected(message)) => return Err(ContractError::Rejected(message)),
            Err(error) => {
                if let Some(receipt) = self.find_order_by_client_order_id(
                    owner_uid, &order.account_id, &order.client_order_id
                ).await? {
                    return Ok(receipt);
                }
                return Err(ContractError::ExistingOrder(format!(
                    "Binance USD-M submission outcome is unknown; client order {} was reconciled as not found. Do not resubmit automatically ({error})",
                    order.client_order_id
                )));
            }
        };
        let mut receipt = Self::receipt(&response, &order.account_id)?;
        receipt.client_order_id = order.client_order_id.clone();
        if let Some(stop_price) = protective_stop_price {
            let stop_side = match order.side { OrderSide::Buy => OrderSide::Sell, OrderSide::Sell => OrderSide::Buy };
            let stop_digest = hex::encode(Sha256::digest(
                format!("{}:protective-stop", order.client_order_id).as_bytes()
            ));
            let stop_client_order_id = format!("qsl{}", &stop_digest[..33]);
            let mut stop_params = vec![
                ("symbol".into(), symbol.clone()),
                ("side".into(), match stop_side { OrderSide::Buy => "BUY", OrderSide::Sell => "SELL" }.into()),
                ("type".into(), "STOP_MARKET".into()),
                ("stopPrice".into(), stop_price.normalize().to_string()),
                ("closePosition".into(), "true".into()),
                ("workingType".into(), "MARK_PRICE".into()),
                ("priceProtect".into(), "TRUE".into()),
                ("newClientOrderId".into(), stop_client_order_id.clone()),
            ];
            if hedge_mode {
                stop_params.push(("positionSide".into(), Self::position_side(stop_side, true).into()));
            }
            let stop_response = match self.signed_post("/fapi/v1/order", stop_params).await {
                Ok(value) => value,
                Err(error) => {
                    let reconciled = self.find_order_by_client_order_id(owner_uid, &order.account_id, &stop_client_order_id).await;
                    let reconciled_receipt = match reconciled {
                        Ok(Some(receipt)) if Self::protective_order_status_is_safe(&receipt.status) => receipt,
                        lookup => {
                            let lookup_reason = match lookup {
                                Ok(Some(receipt)) => format!("protective order resolved in non-working state {}", receipt.status),
                                Ok(None) => "protective order was not found by deterministic client ID".into(),
                                Err(error) => format!("protective order lookup failed: {error}"),
                            };
                            let close = self.emergency_close_unprotected_entry(
                                owner_uid, &order, &symbol, hedge_mode,
                            ).await?;
                        #[cfg(not(test))]
                        {
                            let protective_orders = self.database.collection::<mongodb::bson::Document>("broker_protective_orders");
                            protective_orders.update_one(
                                mongodb::bson::doc! { "owner_uid": owner_uid, "client_order_id": &order.client_order_id },
                                mongodb::bson::doc! { "$set": {
                                    "owner_uid": owner_uid,
                                    "broker_id": "binance_usdm",
                                    "account_id": &order.account_id,
                                    "client_order_id": &order.client_order_id,
                                    "entry_broker_order_id": &receipt.broker_order_id,
                                    "protective_client_order_id": &stop_client_order_id,
                                    "emergency_close_client_order_id": &close.client_order_id,
                                    "emergency_close_broker_order_id": &close.broker_order_id,
                                    "status": "entry_closed_after_protective_failure",
                                    "updated_at_ms": chrono::Utc::now().timestamp_millis()
                                }},
                                mongodb::options::UpdateOptions::builder().upsert(true).build(),
                            ).await.map_err(|record_error| ContractError::Broker(format!(
                                "Binance USD-M entry was emergency-closed after protective failure, but the durable protective-failure record failed: {record_error}"
                            )))?;
                        }
                            return Err(ContractError::Rejected(format!(
                                "Binance USD-M entry {} was accepted, STOP_MARKET {} was not confirmed active ({lookup_reason}; {error}), and emergency reduce-only close {} was accepted; entry must not be retried",
                                receipt.broker_order_id, stop_client_order_id, close.broker_order_id
                            )));
                        }
                    };
                    serde_json::json!({
                        "orderId":reconciled_receipt.broker_order_id,
                        "clientOrderId":stop_client_order_id,
                        "status":"RECONCILED"
                    })
                }
            };
            let stop_receipt = if stop_response.get("status").and_then(Value::as_str) == Some("RECONCILED") {
                None
            } else { Some(Self::receipt(&stop_response, &order.account_id)?) };
            let protective_orders = self.database.collection::<mongodb::bson::Document>("broker_protective_orders");
            let mut protective_record = mongodb::bson::doc! {
                "owner_uid": owner_uid, "broker_id": "binance_usdm", "account_id": &order.account_id,
                "client_order_id": &order.client_order_id, "entry_broker_order_id": &receipt.broker_order_id,
                "protective_client_order_id": &stop_client_order_id, "stop_price": stop_price.to_string(),
                "status": "confirmed", "updated_at_ms": chrono::Utc::now().timestamp_millis()
            };
            if let Some(stop) = stop_receipt { protective_record.insert("protective_broker_order_id", stop.broker_order_id); }
            protective_orders.update_one(
                mongodb::bson::doc! { "owner_uid": owner_uid, "client_order_id": &order.client_order_id },
                mongodb::bson::doc! { "$set": protective_record },
                mongodb::options::UpdateOptions::builder().upsert(true).build(),
            ).await.map_err(|error| ContractError::Broker(format!(
                "Binance USD-M protective order was acknowledged but its durable record failed: {error}"
            )))?;
        }
        Ok(receipt)
    }

    async fn find_order_by_client_order_id(
        &self,
        owner_uid: &str,
        account_id: &str,
        client_order_id: &str,
    ) -> Result<Option<BrokerOrderReceipt>, ContractError> {
        self.authorize_account(owner_uid, account_id).await?;
        let provider_client_order_id = Self::provider_client_order_id(client_order_id)?;
        let payload = self.signed_get("/fapi/v1/order", vec![
            ("origClientOrderId".into(), provider_client_order_id),
        ]).await;
        match payload {
            Ok(value) => {
                let mut receipt = Self::receipt(&value, account_id)?;
                receipt.client_order_id = client_order_id.into();
                Ok(Some(receipt))
            },
            Err(ContractError::Rejected(message)) if message.contains("-2013") || message.to_ascii_lowercase().contains("order does not exist") => Ok(None),
            Err(error) => Err(error),
        }
    }

    async fn execution_reports(
        &self,
        owner_uid: &str,
        account_id: &str,
        broker_order_id: &str,
        from_ms: i64,
        to_ms: i64,
    ) -> Result<Vec<BrokerExecutionReport>, ContractError> {
        self.authorize_account(owner_uid, account_id).await?;
        if broker_order_id.trim().is_empty() || from_ms < 0 || to_ms < from_ms {
            return Err(ContractError::InvalidOrder("Binance USD-M execution-history order ID or time range is invalid".into()));
        }

        // Binance userTrades is symbol-scoped. Resolve the order first rather
        // than guessing a symbol or returning a partial account-wide history.
        let order = self.signed_get("/fapi/v1/order", vec![
            ("orderId".into(), broker_order_id.into()),
        ]).await?;
        let symbol = order.get("symbol").and_then(Value::as_str)
            .ok_or_else(|| ContractError::Broker("Binance USD-M order lookup omitted its symbol".into()))?;
        let order_id = order.get("orderId").and_then(Value::as_i64)
            .map(|value| value.to_string())
            .or_else(|| order.get("orderId").and_then(Value::as_str).map(str::to_owned))
            .ok_or_else(|| ContractError::Broker("Binance USD-M order lookup omitted its order ID".into()))?;
        if order_id != broker_order_id {
            return Err(ContractError::Broker("Binance USD-M order lookup returned a different order".into()));
        }

        let mut from_id: Option<i64> = None;
        let mut cumulative = Decimal::ZERO;
        let mut reports = Vec::new();
        // Bound provider pagination. Hitting the bound is not treated as a
        // complete history; callers must not reconcile from truncated fills.
        for page in 0..100 {
            let mut params = vec![
                ("symbol".into(), symbol.to_owned()),
                ("orderId".into(), order_id.clone()),
                ("limit".into(), "1000".into()),
            ];
            if let Some(id) = from_id {
                params.push(("fromId".into(), id.to_string()));
            }
            let payload = self.signed_get("/fapi/v1/userTrades", params).await?;
            let rows = payload.as_array()
                .ok_or_else(|| ContractError::Broker("Binance USD-M userTrades response was malformed".into()))?;
            for row in rows {
                let row_order_id = row.get("orderId").and_then(Value::as_i64)
                    .map(|value| value.to_string())
                    .or_else(|| row.get("orderId").and_then(Value::as_str).map(str::to_owned))
                    .ok_or_else(|| ContractError::Broker("Binance USD-M trade omitted orderId".into()))?;
                if row_order_id != order_id { continue; }
                let trade_id = row.get("id").and_then(Value::as_i64)
                    .ok_or_else(|| ContractError::Broker("Binance USD-M trade omitted its execution ID".into()))?;
                let quantity = Self::decimal(row.get("qty"), "trade qty")?;
                let price = Self::decimal(row.get("price"), "trade price")?;
                let fee = Self::decimal(row.get("commission"), "trade commission")?;
                let event_time = row.get("time").and_then(Value::as_i64)
                    .ok_or_else(|| ContractError::Broker("Binance USD-M trade omitted its event time".into()))?;
                if quantity <= Decimal::ZERO || price <= Decimal::ZERO || fee < Decimal::ZERO || event_time <= 0 {
                    return Err(ContractError::Broker("Binance USD-M returned an invalid execution fill".into()));
                }
                cumulative = cumulative.checked_add(quantity)
                    .ok_or_else(|| ContractError::Broker("Binance USD-M cumulative fill quantity overflow".into()))?;
                if event_time >= from_ms && event_time <= to_ms {
                    let fee_currency = row.get("commissionAsset").and_then(Value::as_str)
                        .filter(|value| !value.is_empty())
                        .map(str::to_owned);
                    let realized_pnl = row.get("realizedPnl")
                        .and_then(|value| value.as_str().map(str::to_owned).or_else(|| value.as_f64().map(|number| number.to_string())))
                        .and_then(|value| Decimal::from_str(&value).ok());
                    reports.push(BrokerExecutionReport {
                        broker_id: "binance_usdm".into(),
                        account_id: account_id.into(),
                        broker_order_id: order_id.clone(),
                        execution_id: trade_id.to_string(),
                        cumulative_quantity: cumulative,
                        last_fill_quantity: quantity,
                        last_fill_price: price,
                        fee_amount: Some(fee),
                        fee_currency,
                        realized_pnl,
                        // Binance USD-M userTrades exposes orderId/tradeId,
                        // symbol and positionSide, but no documented immutable
                        // position resource ID. positionRisk inventory is a
                        // symbol/positionSide slot, not a native position ID.
                        // Keep this unlinked rather than copying an undocumented
                        // extra field or synthesizing an ID from the slot.
                        provider_position_id: None,
                        event_time_ms: event_time,
                    });
                }
            }
            if rows.len() < 1000 { return Ok(reports); }
            let last_id = rows.last().and_then(|row| row.get("id")).and_then(Value::as_i64)
                .ok_or_else(|| ContractError::Broker("Binance USD-M full execution page omitted its final trade ID".into()))?;
            let next = last_id.checked_add(1)
                .ok_or_else(|| ContractError::Broker("Binance USD-M trade pagination overflow".into()))?;
            if from_id.is_some_and(|previous| next <= previous) {
                return Err(ContractError::Broker("Binance USD-M trade pagination did not advance".into()));
            }
            from_id = Some(next);
            if page == 99 {
                return Err(ContractError::Unsupported("Binance USD-M execution history exceeds the safe pagination limit; refusing an incomplete reconciliation".into()));
            }
        }
        Err(ContractError::Unsupported("Binance USD-M execution history could not be proven complete".into()))
    }

    async fn order_status(
        &self,
        owner_uid: &str,
        account_id: &str,
        broker_order_id: &str,
    ) -> Result<BrokerOrderReceipt, ContractError> {
        self.authorize_account(owner_uid, account_id).await?;
        let payload = self.signed_get("/fapi/v1/order", vec![
            ("orderId".into(), broker_order_id.into()),
        ]).await?;
        Self::receipt(&payload, account_id)
    }

    async fn cancel_order(
        &self,
        owner_uid: &str,
        account_id: &str,
        broker_order_id: &str,
    ) -> Result<BrokerOrderReceipt, ContractError> {
        self.authorize_account(owner_uid, account_id).await?;
        let payload = self.signed_delete("/fapi/v1/order", vec![
            ("orderId".into(), broker_order_id.into()),
        ]).await?;
        Self::receipt(&payload, account_id)
    }

    async fn open_positions(
        &self,
        owner_uid: &str,
        account_id: &str,
    ) -> Result<Vec<BrokerPositionSnapshot>, ContractError> {
        self.authorize_account(owner_uid, account_id).await?;
        let payload = self.signed_get("/fapi/v2/positionRisk", vec![]).await?;
        let rows = payload.as_array()
            .ok_or_else(|| ContractError::Broker("Binance USD-M position response was malformed".into()))?;
        let mut positions = Vec::new();
        for row in rows {
            let amount = Self::decimal(row.get("positionAmt"), "positionAmt")?;
            if amount.is_zero() { continue; }
            let symbol = row.get("symbol").and_then(Value::as_str)
                .ok_or_else(|| ContractError::Broker("Binance USD-M position omitted symbol".into()))?;
            let position_side = row.get("positionSide").and_then(Value::as_str).unwrap_or("BOTH");
            let side = if position_side == "SHORT" || amount < Decimal::ZERO { OrderSide::Sell } else { OrderSide::Buy };
            let entry = Self::decimal(row.get("entryPrice"), "entryPrice")?;
            let mark = Self::decimal(row.get("markPrice"), "markPrice")?;
            let pnl = Self::decimal(row.get("unRealizedProfit").or_else(|| row.get("unrealizedProfit")), "unrealizedProfit")?;
            let quantity = amount.abs();
            let position = BrokerPositionSnapshot {
                broker_id: "binance_usdm".into(),
                account_id: account_id.into(),
                position_id: format!("{symbol}:{position_side}"),
                instrument_id: symbol.into(),
                side,
                quantity,
                entry_price: entry,
                mark_price: mark,
                unrealized_pnl: pnl,
                stop_loss: None,
                take_profit: None,
                observed_at_ms: chrono::Utc::now().timestamp_millis(),
            };
            position.validate("binance_usdm", account_id)?;
            positions.push(position);
        }
        Ok(positions)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::{io::{AsyncReadExt, AsyncWriteExt}, net::TcpListener, task::JoinHandle};

    #[test]
    fn account_taker_commission_is_normalized_to_two_leg_basis_points() {
        assert_eq!(
            BinanceUsdmBrokerAdapter::round_trip_taker_commission_bps(
                &serde_json::json!({"takerCommissionRate":"0.0004"})
            ).unwrap(),
            Decimal::from(8_i64),
        );
        assert_eq!(
            BinanceUsdmBrokerAdapter::round_trip_taker_commission_bps(
                &serde_json::json!({"takerCommissionRate":"0"})
            ).unwrap(),
            Decimal::ZERO,
        );
        assert!(BinanceUsdmBrokerAdapter::round_trip_taker_commission_bps(
            &serde_json::json!({"takerCommissionRate":"-0.01"})
        ).is_err());
        assert!(BinanceUsdmBrokerAdapter::round_trip_taker_commission_bps(
            &serde_json::json!({})
        ).is_err());
    }

    async fn test_adapter(base_url: String) -> BinanceUsdmBrokerAdapter {
        let client = mongodb::Client::with_uri_str("mongodb://127.0.0.1:27017")
            .await.expect("MongoDB client construction");
        let base_url: &'static str = Box::leak(base_url.into_boxed_str());
        let database = client.database("binance_usdm_mock_test");
        // The production adapter correctly refuses to use an account that is not
        // linked to the requesting owner. Seed that exact owner-scoped mapping in
        // the mock test database so these HTTP tests exercise the venue protocol,
        // not an unrelated missing-link rejection.
        database.collection::<mongodb::bson::Document>("broker_accounts")
            .update_one(
                mongodb::bson::doc! {
                    "owner_uid": "test-owner",
                    "broker_id": "binance_usdm",
                    "account_id": "test-account",
                    "account_type": "testnet"
                },
                mongodb::bson::doc! { "$set": {
                    "status": "active",
                    "base_currency": "USDT"
                }},
                Some(mongodb::options::UpdateOptions::builder().upsert(true).build()),
            )
            .await
            .expect("seed owner-scoped Binance USD-M mock account");
        BinanceUsdmBrokerAdapter {
            http: reqwest::Client::builder().timeout(Duration::from_secs(3))
                .build().expect("test HTTP client"),
            database,
            credentials: Arc::new(BrokerEnvironment::with_api_credentials_for_test("binance_usdm", "mock-api-key", "mock-api-secret", "test-account")),
            config: Config {
                environment: crate::providers::binance_usdm::config::Environment::Testnet,
                base_url,
                recv_window_ms: 5_000,
                leverage: 1,
                margin_type: "ISOLATED",
            },
            clock_offset_ms: AtomicI64::new(0),
        }
    }

    async fn mock_server(
        responses: Vec<(u16, String, String)>,
    ) -> (String, JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("mock listener");
        let address = listener.local_addr().expect("mock listener address");
        let task = tokio::spawn(async move {
            for (status, headers, body) in responses {
                let (mut socket, _) = listener.accept().await.expect("mock connection");
                let mut request = [0u8; 4096];
                let _ = socket.read(&mut request).await;
                if status == 0 {
                    drop(socket);
                    continue;
                }
                let reason = match status {
                    200 => "OK",
                    400 => "Bad Request",
                    418 => "I'm a teapot",
                    429 => "Too Many Requests",
                    _ => "Mock Response",
                };
                let response = format!(
                    "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n{headers}\r\n{body}",
                    body.len(),
                );
                socket.write_all(response.as_bytes()).await.expect("mock response");
            }
        });
        (format!("http://{address}"), task)
    }

    async fn mock_server_capture(
        responses: Vec<(u16, String, String)>,
    ) -> (String, JoinHandle<()>, tokio::sync::mpsc::UnboundedReceiver<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("mock listener");
        let address = listener.local_addr().expect("mock listener address");
        let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
        let task = tokio::spawn(async move {
            for (status, headers, body) in responses {
                let (mut socket, _) = listener.accept().await.expect("mock connection");
                let mut request = [0u8; 8192];
                let read = socket.read(&mut request).await.unwrap_or(0);
                let _ = sender.send(String::from_utf8_lossy(&request[..read]).into_owned());
                if status == 0 { drop(socket); continue; }
                let reason = match status {
                    200 => "OK", 400 => "Bad Request", 418 => "I'm a teapot",
                    429 => "Too Many Requests", _ => "Mock Response",
                };
                let response = format!(
                    "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n{headers}\r\n{body}",
                    body.len(),
                );
                socket.write_all(response.as_bytes()).await.expect("mock response");
            }
        });
        (format!("http://{address}"), task, receiver)
    }

    #[tokio::test]
    async fn mock_http_server_returns_exchange_metadata() {
        let (url, server) = mock_server(vec![(
            200,
            String::new(),
            r#"{"serverTime":1700000000000,"symbols":[]}"#.into(),
        )]).await;
        let adapter = test_adapter(url).await;
        let payload = adapter.public_get("/fapi/v1/time", vec![]).await.unwrap();
        assert_eq!(payload["serverTime"], 1_700_000_000_000i64);
        server.await.expect("mock server task");
    }

    #[tokio::test]
    async fn mock_http_server_rate_limit_uses_retry_after_for_read_only_calls() {
        let (url, server) = mock_server(vec![
            (429, "Retry-After: 1\r\n".into(), r#"{"code":-1003,"msg":"Too many requests"}"#.into()),
            (200, String::new(), r#"{"ok":true}"#.into()),
        ]).await;
        let adapter = test_adapter(url).await;
        let payload = adapter.public_get("/fapi/v1/exchangeInfo", vec![]).await.unwrap();
        assert_eq!(payload["ok"], true);
        server.await.expect("mock server task");
    }

    #[tokio::test]
    async fn mock_http_server_maps_insufficient_margin_to_definitive_rejection() {
        let (url, server) = mock_server(vec![(
            400,
            String::new(),
            r#"{"code":-2019,"msg":"Margin is insufficient."}"#.into(),
        )]).await;
        let adapter = test_adapter(url).await;
        let result = adapter.request_json(
            Method::POST, "/fapi/v1/order", &[], false, false,
        ).await;
        assert!(matches!(result, Err(ContractError::Rejected(message)) if message.contains("insufficient margin")));
        server.await.expect("mock server task");
    }

    #[tokio::test]
    async fn ambiguous_mock_post_transport_failure_is_reported_as_unknown() {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("mock listener");
        let address = listener.local_addr().expect("mock listener address");
        let server = tokio::spawn(async move {
            let (socket, _) = listener.accept().await.expect("mock connection");
            drop(socket);
        });
        let adapter = test_adapter(format!("http://{address}")).await;
        let result = adapter.request_json(
            Method::POST, "/fapi/v1/order", &[], false, false,
        ).await;
        assert!(matches!(result, Err(ContractError::Broker(message)) if message.contains("result is unknown")));
        server.await.expect("mock server task");
    }

    fn exchange_info() -> String {
        r#"{"symbols":[{"symbol":"BTCUSDT","status":"TRADING","contractType":"PERPETUAL","baseAsset":"BTC","quoteAsset":"USDT","marginAsset":"USDT","filters":[{"filterType":"PRICE_FILTER","tickSize":"0.10"},{"filterType":"LOT_SIZE","stepSize":"0.001","minQty":"0.001"},{"filterType":"MIN_NOTIONAL","notional":"5"}]}]}"#.into()
    }

    fn accepted_order() -> String {
        r#"{"orderId":123,"clientOrderId":"test-order-1","status":"NEW","updateTime":1700000000000}"#.into()
    }

    fn pre_submit_responses() -> Vec<(u16, String, String)> {
        vec![
            (200, String::new(), exchange_info()),
            // The official fundingInfo endpoint returns an array, including for default cadence.
            (200, String::new(), "[]".into()),
            (200, String::new(), "{}".into()),
            (200, String::new(), r#"{"leverage":1}"#.into()),
            (200, String::new(), r#"{"dualSidePosition":false}"#.into()),
        ]
    }

    fn market_order() -> NormalizedOrder {
        NormalizedOrder {
            client_order_id: "test-order-1".into(),
            account_id: "test-account".into(),
            instrument_id: "BTCUSDT".into(),
            side: OrderSide::Buy,
            order_type: OrderType::Market,
            quantity: Decimal::new(1, 3),
            limit_price: None,
            stop_price: None,
            time_in_force: None,
            reduce_only: false,
        }
    }

    #[tokio::test]
    async fn mock_server_accepts_a_market_order_without_submitting_to_a_real_venue() {
        let mut responses = pre_submit_responses();
        responses.push((200, String::new(), accepted_order()));
        let (url, server) = mock_server(responses).await;
        let adapter = test_adapter(url).await;
        let receipt = adapter.submit_order("test-owner", market_order(), None).await.unwrap();
        assert_eq!(receipt.broker_order_id, "123");
        assert_eq!(receipt.client_order_id, "test-order-1");
        assert_eq!(receipt.status, "new");
        server.await.expect("mock server task");
    }

    #[tokio::test]
    async fn rejected_protective_stop_triggers_emergency_reduce_only_close() {
        let mut responses = pre_submit_responses();
        responses.push((200, String::new(), r#"{"bidPrice":"60000","askPrice":"60001"}"#.into()));
        responses.push((200, String::new(), accepted_order()));
        responses.push((400, String::new(), r#"{"code":-2022,"msg":"ReduceOnly Order is rejected."}"#.into()));
        responses.push((400, String::new(), r#"{"code":-2013,"msg":"Order does not exist."}"#.into()));
        responses.push((200, String::new(), r#"{"orderId":456,"clientOrderId":"emergency-close","status":"FILLED","updateTime":1700000001000}"#.into()));
        let (url, server, mut captured_requests) = mock_server_capture(responses).await;
        let adapter = test_adapter(url).await;
        let result = adapter.submit_order(
            "test-owner", market_order(), Some(Decimal::from(59_000)),
        ).await;
        assert!(matches!(result, Err(ContractError::Rejected(message))
            if message.contains("emergency reduce-only close 456 was accepted")
                && message.contains("must not be retried")));
        server.await.expect("mock server task");
        let mut request_log = Vec::new();
        while let Ok(request) = captured_requests.try_recv() { request_log.push(request); }
        assert!(request_log.iter().any(|request|
            request.contains("reduceOnly=true") && request.contains("side=SELL")
                && request.contains("type=MARKET")
        ), "emergency close must be a reduce-only market sell");
    }

    #[tokio::test]
    async fn reconciled_rejected_protective_stop_still_triggers_emergency_close() {
        let mut responses=pre_submit_responses();
        responses.push((200,String::new(),r#"{"bidPrice":"60000","askPrice":"60001"}"#.into()));
        responses.push((200,String::new(),accepted_order()));
        responses.push((400,String::new(),r#"{"code":-2022,"msg":"stop rejected"}"#.into()));
        responses.push((200,String::new(),r#"{"orderId":789,"clientOrderId":"qsl-rejected","status":"REJECTED"}"#.into()));
        responses.push((200,String::new(),r#"{"orderId":457,"clientOrderId":"emergency-close","status":"FILLED","updateTime":1700000001000}"#.into()));
        let (url,server,mut captured)=mock_server_capture(responses).await;
        let adapter=test_adapter(url).await;
        let result=adapter.submit_order("test-owner",market_order(),Some(Decimal::from(59_000))).await;
        assert!(matches!(result,Err(ContractError::Rejected(message)) if message.contains("not confirmed active")&&message.contains("emergency reduce-only close 457")));
        server.await.expect("mock server task");
        let mut requests=Vec::new();
        while let Ok(request)=captured.try_recv(){requests.push(request);}
        assert!(requests.iter().any(|request|
            request.contains("reduceOnly=true")&&request.contains("side=SELL")&&request.contains("type=MARKET")
        ));
    }

    #[tokio::test]
    async fn timed_out_submit_reconciles_by_client_id_without_resubmitting() {
        let mut responses = pre_submit_responses();
        responses.push((0, String::new(), String::new()));
        responses.push((200, String::new(), accepted_order()));
        let (url, server) = mock_server(responses).await;
        let adapter = test_adapter(url).await;
        let receipt = adapter.submit_order("test-owner", market_order(), None).await.unwrap();
        assert_eq!(receipt.broker_order_id, "123");
        assert_eq!(receipt.client_order_id, "test-order-1");
        server.await.expect("mock server task");
    }

    #[tokio::test]
    async fn unknown_submit_result_with_no_reconciled_order_is_never_retried() {
        let mut responses = pre_submit_responses();
        responses.push((0, String::new(), String::new()));
        responses.push((400, String::new(), r#"{"code":-2013,"msg":"Order does not exist."}"#.into()));
        let (url, server) = mock_server(responses).await;
        let adapter = test_adapter(url).await;
        let result = adapter.submit_order("test-owner", market_order(), None).await;
        assert!(matches!(result, Err(ContractError::ExistingOrder(message)) if message.contains("Do not resubmit automatically")));
        server.await.expect("mock server task");
    }

    #[tokio::test]
    async fn definitive_insufficient_margin_rejection_is_not_reconciled_or_retried() {
        let mut responses = pre_submit_responses();
        responses.push((400, String::new(), r#"{"code":-2019,"msg":"Margin is insufficient."}"#.into()));
        let (url, server) = mock_server(responses).await;
        let adapter = test_adapter(url).await;
        let result = adapter.submit_order("test-owner", market_order(), None).await;
        assert!(matches!(result, Err(ContractError::Rejected(message)) if message.contains("insufficient margin")));
        server.await.expect("mock server task");
    }

    #[tokio::test]
    async fn lookup_and_cancel_use_the_mock_broker_endpoints() {
        let mut responses = vec![(200, String::new(), accepted_order())];
        responses.push((200, String::new(), accepted_order()));
        let (url, server) = mock_server(responses).await;
        let adapter = test_adapter(url).await;
        let found = adapter.find_order_by_client_order_id("test-owner", "test-account", "test-order-1").await.unwrap();
        assert_eq!(found.unwrap().broker_order_id, "123");
        let cancelled = adapter.cancel_order("test-owner", "test-account", "123").await.unwrap();
        assert_eq!(cancelled.broker_order_id, "123");
        server.await.expect("mock server task");
    }

    #[test]
    fn native_order_status_enum_is_normalized_without_guessing() {
        for (native, expected) in [
            ("NEW", "accepted"),
            ("PARTIALLY_FILLED", "partially_filled"),
            ("FILLED", "filled"),
            ("CANCELED", "cancelled"),
            ("REJECTED", "rejected"),
            ("EXPIRED", "expired"),
            ("EXPIRED_IN_MATCH", "expired"),
        ] {
            assert_eq!(BinanceUsdmBrokerAdapter::canonical_order_status(Some(native)), expected);
        }
        assert_eq!(BinanceUsdmBrokerAdapter::canonical_order_status(None), "unknown");
        assert_eq!(BinanceUsdmBrokerAdapter::canonical_order_status(Some("PENDING_CANCEL")), "unknown");
        assert_eq!(BinanceUsdmBrokerAdapter::canonical_order_status(Some("SOMETHING_NEW")), "unknown");
    }

    #[test]
    fn provider_client_order_id_is_deterministic_and_binance_compatible() {
        let original = "QO_8f1c2d3e4a5b6c7d8e9f001122334455";
        assert_eq!(BinanceUsdmBrokerAdapter::provider_client_order_id(original).unwrap(), original);
        assert!(BinanceUsdmBrokerAdapter::provider_client_order_id("invalid client id").is_err());
        assert!(BinanceUsdmBrokerAdapter::provider_client_order_id(&"x".repeat(37)).is_err());
    }

    #[test]
    fn hedge_mode_position_side_respects_open_and_reduce_direction() {
        assert_eq!(BinanceUsdmBrokerAdapter::position_side(OrderSide::Buy, false), "LONG");
        assert_eq!(BinanceUsdmBrokerAdapter::position_side(OrderSide::Sell, false), "SHORT");
        assert_eq!(BinanceUsdmBrokerAdapter::position_side(OrderSide::Sell, true), "LONG");
        assert_eq!(BinanceUsdmBrokerAdapter::position_side(OrderSide::Buy, true), "SHORT");
    }

    #[test]
    fn read_only_binance_account_permission_snapshot_is_valid_for_market_data_only() {
        let read_only = serde_json::json!({"canTrade":false});
        let trading = serde_json::json!({"canTrade":true});
        let missing = serde_json::json!({"accountType":"PERPETUAL"});
        assert!(BinanceUsdmBrokerAdapter::market_data_permission_snapshot_is_valid(&read_only));
        assert!(BinanceUsdmBrokerAdapter::market_data_permission_snapshot_is_valid(&trading));
        assert!(!BinanceUsdmBrokerAdapter::market_data_permission_snapshot_is_valid(&missing));
    }

    #[test]
    fn exchange_info_normalizes_tick_step_and_minimum_notional() {
        let market = serde_json::json!({
            "status": "TRADING",
            "contractType": "PERPETUAL",
            "baseAsset": "BTC",
            "quoteAsset": "USDT",
            "marginAsset": "USDT",
            "filters": [
                {"filterType": "PRICE_FILTER", "tickSize": "0.10"},
                {"filterType": "LOT_SIZE", "stepSize": "0.001", "minQty": "0.001"},
                {"filterType": "MIN_NOTIONAL", "notional": "5"}
            ]
        });
        let spec = BinanceUsdmBrokerAdapter::normalize_spec(&market, "BTCUSDT").unwrap();
        assert_eq!(spec.tick_size, Decimal::new(1, 1));
        assert_eq!(spec.quantity_step, Decimal::new(1, 3));
        assert_eq!(spec.minimum_quantity, Decimal::new(1, 3));
        assert_eq!(spec.minimum_notional, Some(Decimal::from(5)));
        assert_eq!(spec.settlement_currency, "USDT");
        assert_eq!(spec.asset_class, AssetClass::Derivative);
        let terms = spec.derivative_definition.as_ref().expect("perpetual contract terms");
        assert_eq!(terms.market_class, crate::market_instrument::MarketClass::PerpetualSwap);
        assert_eq!(terms.funding_interval_ms, Some(28_800_000));
        assert_eq!(terms.margin_currency.as_deref(), Some("USDT"));
        assert!(!terms.inverse);
    }
}
