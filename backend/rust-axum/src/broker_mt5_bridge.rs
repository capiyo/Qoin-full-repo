//! Shared authenticated transport adapter for broker accounts hosted on MT5.
use crate::broker_contract::{
    BrokerAccountSnapshot, BrokerAdapter, BrokerCapabilities, BrokerOrderReceipt,
    BrokerQuote, ContractError, InstrumentSpec, NormalizedOrder,
};
use crate::broker_env::BrokerEnvironment;
use async_trait::async_trait;
use rust_decimal::Decimal;
use serde::de::DeserializeOwned;
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;

pub struct Mt5BridgeAdapter {
    id: &'static str,
    environment: Arc<BrokerEnvironment>,
    http: reqwest::Client,
}

impl Mt5BridgeAdapter {
    pub fn new(id: &'static str, environment: Arc<BrokerEnvironment>) -> Self {
        Self {
            id,
            environment,
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(12))
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .expect("MT5 bridge HTTP client configuration is valid"),
        }
    }

    fn account_path(&self, account_id: &str, suffix: &str) -> Result<String, ContractError> {
        if account_id.trim().is_empty() || account_id.len() > 64
            || !account_id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        {
            return Err(ContractError::InvalidAccount("invalid MT5 account identifier".into()));
        }
        Ok(format!("/v1/accounts/{account_id}/{suffix}"))
    }

    fn validate_identity(&self, owner_uid: &str, account_id: &str) -> Result<(String, String), ContractError> {
        if owner_uid.trim().is_empty() {
            return Err(ContractError::InvalidAccount("verified Qoin owner identity is required".into()));
        }
        if !self.environment.account_authorized(self.id, account_id) {
            return Err(ContractError::InvalidAccount("MT5 account is not in the server-side provider allowlist".into()));
        }
        let credentials = self.environment.credentials(self.id)
            .ok_or_else(|| ContractError::Unsupported("MT5 bridge credentials are not configured".into()))?;
        let token = credentials.api_token()
            .ok_or_else(|| ContractError::Unsupported("MT5 bridge bearer token is not configured".into()))?;
        let base_url = credentials.base_url()
            .ok_or_else(|| ContractError::Unsupported("MT5 bridge HTTPS URL is not configured".into()))?;
        Ok((token.to_owned(), base_url.trim_end_matches('/').to_owned()))
    }

    async fn request<T: DeserializeOwned>(
        &self,
        owner_uid: &str,
        account_id: &str,
        method: reqwest::Method,
        suffix: &str,
        body: Option<Value>,
        allow_not_found: bool,
    ) -> Result<Option<T>, ContractError> {
        let (token, base_url) = self.validate_identity(owner_uid, account_id)?;
        let path = self.account_path(account_id, suffix)?;
        let url = format!("{base_url}{path}");
        let mut request = self.http.request(method, url)
            .bearer_auth(token)
            .header("X-Qoin-Broker-ID", self.id);
        if let Some(body) = body { request = request.json(&body); }
        let response = request.send().await
            .map_err(|error| ContractError::Broker(format!("MT5 bridge transport failed: {error}")))?;
        if allow_not_found && response.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(None);
        }
        let status = response.status();
        let bytes = response.bytes().await
            .map_err(|error| ContractError::Broker(format!("MT5 bridge response failed: {error}")))?;
        if bytes.len() > 1_000_000 {
            return Err(ContractError::Broker("MT5 bridge response exceeded the safety limit".into()));
        }
        if !status.is_success() {
            let message = serde_json::from_slice::<Value>(&bytes).ok()
                .and_then(|value| value.get("error").and_then(Value::as_str).map(str::to_owned))
                .unwrap_or_else(|| "provider bridge returned an error".into());
            return Err(ContractError::Broker(format!("MT5 bridge HTTP {}: {}", status.as_u16(), message)));
        }
        let value = serde_json::from_slice::<T>(&bytes)
            .map_err(|_| ContractError::Broker("MT5 bridge returned an invalid response shape".into()))?;
        Ok(Some(value))
    }

    fn symbol_suffix(symbol: &str, endpoint: &str) -> Result<String, ContractError> {
        if symbol.is_empty() || symbol.len() > 32
            || !symbol.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
        {
            return Err(ContractError::InvalidInstrument("invalid MT5 broker symbol".into()));
        }
        Ok(format!("instruments/{symbol}/{endpoint}"))
    }
}

#[async_trait]
impl BrokerAdapter for Mt5BridgeAdapter {
    fn broker_id(&self) -> &'static str { self.id }

    async fn capabilities(
        &self, owner_uid: &str, account_id: &str, instrument_id: &str,
    ) -> Result<BrokerCapabilities, ContractError> {
        let _: BrokerAccountSnapshot = self.request(
            owner_uid, account_id, reqwest::Method::GET, "snapshot", None, false
        ).await?.ok_or_else(|| ContractError::Broker("MT5 account snapshot missing".into()))?;
        let _ = Self::symbol_suffix(instrument_id, "spec")?;
        Ok(BrokerCapabilities {
            market_orders: true,
            limit_orders: true,
            stop_orders: true,
            stop_limit_orders: false,
            native_protective_orders: true,
            amend_orders: false,
            cancel_orders: true,
            fractional_quantity: true,
            streaming_execution_reports: false,
        })
    }

    async fn account_snapshot(
        &self, owner_uid: &str, account_id: &str,
    ) -> Result<BrokerAccountSnapshot, ContractError> {
        self.request(owner_uid, account_id, reqwest::Method::GET, "snapshot", None, false)
            .await?.ok_or_else(|| ContractError::Broker("MT5 account snapshot missing".into()))
    }

    async fn instrument_spec(
        &self, owner_uid: &str, account_id: &str, instrument_id: &str,
    ) -> Result<InstrumentSpec, ContractError> {
        let suffix = Self::symbol_suffix(instrument_id, "spec")?;
        self.request(owner_uid, account_id, reqwest::Method::GET, &suffix, None, false)
            .await?.ok_or_else(|| ContractError::Broker("MT5 instrument specification missing".into()))
    }

    async fn latest_quote(
        &self, owner_uid: &str, account_id: &str, instrument_id: &str,
    ) -> Result<BrokerQuote, ContractError> {
        let suffix = Self::symbol_suffix(instrument_id, "quote")?;
        self.request(owner_uid, account_id, reqwest::Method::GET, &suffix, None, false)
            .await?.ok_or_else(|| ContractError::Broker("MT5 quote missing".into()))
    }

    async fn required_margin_account_currency(
        &self, owner_uid: &str, order: &NormalizedOrder, reference_price: Decimal,
    ) -> Result<Decimal, ContractError> {
        let body = json!({"order":order,"reference_price":reference_price.to_string()});
        let result: Value = self.request(
            owner_uid, &order.account_id, reqwest::Method::POST, "margin", Some(body), false
        ).await?.ok_or_else(|| ContractError::Broker("MT5 margin result missing".into()))?;
        result.get("margin").and_then(Value::as_str)
            .or_else(|| result.get("margin").and_then(Value::as_f64).map(|_| ""))
            .and_then(|raw| if raw.is_empty() { result.get("margin").and_then(Value::as_f64).map(|v| v.to_string()) } else { Some(raw.to_owned()) }.as_deref())
            .ok_or_else(|| ContractError::Broker("MT5 bridge returned no margin amount".into()))?
            .parse::<Decimal>()
            .map_err(|_| ContractError::Broker("MT5 bridge returned invalid margin decimal".into()))
    }

    async fn submit_order(
        &self, owner_uid: &str, order: NormalizedOrder, protective_stop_price: Option<Decimal>,
    ) -> Result<BrokerOrderReceipt, ContractError> {
        let body = json!({"order":order,"protective_stop_price":protective_stop_price.map(|value| value.to_string())});
        self.request(
            owner_uid, &order.account_id, reqwest::Method::POST, "orders", Some(body), false
        ).await?.ok_or_else(|| ContractError::Broker("MT5 order acknowledgement missing".into()))
    }

    async fn find_order_by_client_order_id(
        &self, owner_uid: &str, account_id: &str, client_order_id: &str,
    ) -> Result<Option<BrokerOrderReceipt>, ContractError> {
        if client_order_id.is_empty() || client_order_id.len() > 128
            || !client_order_id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b,b'-'|b'_'|b'.'|b'~'))
        {
            return Err(ContractError::InvalidOrder("invalid MT5 client order ID".into()));
        }
        let suffix = format!("orders/by-client-id/{client_order_id}");
        self.request(owner_uid, account_id, reqwest::Method::GET, &suffix, None, true).await
            .map(|value| value)
    }

    async fn order_status(
        &self, owner_uid: &str, account_id: &str, broker_order_id: &str,
    ) -> Result<BrokerOrderReceipt, ContractError> {
        if broker_order_id.is_empty() || !broker_order_id.bytes().all(|b| b.is_ascii_digit()) {
            return Err(ContractError::InvalidOrder("invalid MT5 broker order ID".into()));
        }
        let suffix = format!("orders/{broker_order_id}");
        self.request(owner_uid, account_id, reqwest::Method::GET, &suffix, None, false).await?
            .ok_or_else(|| ContractError::Broker("MT5 order status missing".into()))
    }

    async fn cancel_order(
        &self, owner_uid: &str, account_id: &str, broker_order_id: &str,
    ) -> Result<BrokerOrderReceipt, ContractError> {
        if broker_order_id.is_empty() || !broker_order_id.bytes().all(|b| b.is_ascii_digit()) {
            return Err(ContractError::InvalidOrder("invalid MT5 broker order ID".into()));
        }
        let suffix = format!("orders/{broker_order_id}");
        self.request(owner_uid, account_id, reqwest::Method::DELETE, &suffix, None, false).await?
            .ok_or_else(|| ContractError::Broker("MT5 cancellation acknowledgement missing".into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mt5_symbols_and_account_paths_are_strictly_bounded() {
        assert!(Mt5BridgeAdapter::symbol_suffix("EURUSD.a", "quote").is_ok());
        assert!(Mt5BridgeAdapter::symbol_suffix("../secret", "quote").is_err());
        assert!(Mt5BridgeAdapter::symbol_suffix("EURUSD?x=1", "quote").is_err());
    }
}
