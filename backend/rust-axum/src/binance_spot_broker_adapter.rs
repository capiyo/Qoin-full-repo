//! Binance Spot public market-data adapter.
//!
//! This adapter deliberately exposes only verified public quote data. It is
//! not an execution adapter: account valuation, exchange filters, native
//! protective orders, order submission and reconciliation remain fail-closed.
use crate::{
    broker_contract::{
        BrokerAccountSnapshot, BrokerAdapter, BrokerCapabilities, BrokerOrderReceipt,
        BrokerQuote, ContractError, InstrumentSpec, NormalizedOrder,
    },
    broker_env::BrokerEnvironment,
};
use async_trait::async_trait;
use rust_decimal::Decimal;
use std::str::FromStr;

const DEFAULT_BASE_URL: &str = "https://api.binance.com";

pub struct BinanceSpotBrokerAdapter {
    http: reqwest::Client,
    credentials: BrokerEnvironment,
    base_url: String,
}

impl BinanceSpotBrokerAdapter {
    pub fn from_env() -> Result<Self, ContractError> {
        let credentials = BrokerEnvironment::from_env()
            .map_err(ContractError::Broker)?;
        let base_url = credentials.credentials("binance_spot")
            .and_then(|value| value.base_url())
            .unwrap_or(DEFAULT_BASE_URL)
            .trim_end_matches('/')
            .to_owned();
        let parsed = url::Url::parse(&base_url)
            .map_err(|_| ContractError::Broker("Binance Spot base URL is invalid".into()))?;
        if parsed.scheme() != "https" || parsed.host_str().is_none() {
            return Err(ContractError::Broker("Binance Spot requires an HTTPS API endpoint".into()));
        }
        let http = reqwest::Client::builder()
            .https_only(true)
            .connect_timeout(std::time::Duration::from_secs(5))
            .timeout(std::time::Duration::from_secs(10))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|_| ContractError::Broker("Binance Spot HTTP client could not be initialized".into()))?;
        Ok(Self { http, credentials, base_url })
    }

    fn authorize_account(&self, account_id: &str) -> Result<(), ContractError> {
        if account_id.trim().is_empty()
            || !self.credentials.account_authorized("binance_spot", account_id)
        {
            return Err(ContractError::InvalidAccount(
                "Binance Spot account is not present in the deployment account allowlist".into(),
            ));
        }
        Ok(())
    }

    fn symbol(instrument_id: &str) -> Result<String, ContractError> {
        let raw = instrument_id.trim();
        let candidate = raw.strip_prefix("BINANCE_SPOT:")
            .or_else(|| raw.strip_prefix("binance_spot:"))
            .unwrap_or(raw)
            .chars().filter(|character| !matches!(character, '/' | '-' | '_'))
            .collect::<String>()
            .to_ascii_uppercase();
        if candidate.is_empty() || candidate.len() > 30
            || !candidate.bytes().all(|byte| byte.is_ascii_alphanumeric())
        {
            return Err(ContractError::InvalidInstrument(
                "instrument ID is not a valid Binance Spot symbol".into(),
            ));
        }
        Ok(candidate)
    }

    async fn get_json(&self, path: &str, symbol: &str) -> Result<serde_json::Value, ContractError> {
        let mut response = self.http.get(format!("{}{path}", self.base_url))
            .query(&[("symbol", symbol)])
            .send().await
            .map_err(|_| ContractError::Broker("Binance Spot market-data request failed".into()))?;
        let status = response.status();
        if !status.is_success() {
            return Err(ContractError::Broker(format!(
                "Binance Spot returned HTTP status {}", status.as_u16()
            )));
        }
        const MAX_RESPONSE_BYTES: usize = 256 * 1024;
        if response.content_length().is_some_and(|length| length > MAX_RESPONSE_BYTES as u64) {
            return Err(ContractError::Broker("Binance Spot response exceeded the size limit".into()));
        }
        let mut body = Vec::with_capacity(
            response.content_length().unwrap_or(0).min(MAX_RESPONSE_BYTES as u64) as usize
        );
        while let Some(chunk) = response.chunk().await
            .map_err(|_| ContractError::Broker("Binance Spot response could not be read".into()))?
        {
            if body.len().saturating_add(chunk.len()) > MAX_RESPONSE_BYTES {
                return Err(ContractError::Broker("Binance Spot response exceeded the size limit".into()));
            }
            body.extend_from_slice(&chunk);
        }
        serde_json::from_slice(&body)
            .map_err(|_| ContractError::Broker("Binance Spot returned malformed market data".into()))
    }

    fn decimal_field(value: &serde_json::Value, field: &str) -> Result<Decimal, ContractError> {
        let raw = value.get(field).and_then(serde_json::Value::as_str)
            .ok_or_else(|| ContractError::Broker(format!("Binance Spot response omitted {field}")))?;
        Decimal::from_str(raw)
            .map_err(|_| ContractError::Broker(format!("Binance Spot returned invalid {field}")))
    }
}

#[async_trait]
impl BrokerAdapter for BinanceSpotBrokerAdapter {
    fn broker_id(&self) -> &'static str { "binance_spot" }

    async fn capabilities(
        &self, _owner_uid: &str, account_id: &str, _instrument_id: &str,
    ) -> Result<BrokerCapabilities, ContractError> {
        self.authorize_account(account_id)?;
        Err(ContractError::Unsupported(
            "Binance Spot execution capabilities are not enabled until account, margin and atomic protection conformance is complete".into(),
        ))
    }

    async fn account_snapshot(
        &self, _owner_uid: &str, account_id: &str,
    ) -> Result<BrokerAccountSnapshot, ContractError> {
        self.authorize_account(account_id)?;
        Err(ContractError::Unsupported(
            "Binance Spot account valuation and margin snapshot are not implemented".into(),
        ))
    }

    async fn instrument_spec(
        &self, _owner_uid: &str, account_id: &str, _instrument_id: &str,
    ) -> Result<InstrumentSpec, ContractError> {
        self.authorize_account(account_id)?;
        Err(ContractError::Unsupported(
            "Binance Spot exchange filters and account-currency conversion are not yet normalized".into(),
        ))
    }

    async fn latest_quote(
        &self, _owner_uid: &str, account_id: &str, instrument_id: &str,
    ) -> Result<BrokerQuote, ContractError> {
        self.authorize_account(account_id)?;
        let symbol = Self::symbol(instrument_id)?;
        let payload = self.get_json("/api/v3/ticker/bookTicker", &symbol).await?;
        let bid = Self::decimal_field(&payload, "bidPrice")?;
        let ask = Self::decimal_field(&payload, "askPrice")?;
        let observed_at_ms = i64::try_from(
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
                .map_err(|_| ContractError::Broker("system clock is before Unix epoch".into()))?
                .as_millis()
        ).map_err(|_| ContractError::Broker("quote timestamp overflow".into()))?;
        let quote = BrokerQuote {
            broker_id: self.broker_id().into(),
            account_id: account_id.into(),
            instrument_id: instrument_id.into(),
            bid,
            ask,
            observed_at_ms,
        };
        quote.spread_bps()?;
        Ok(quote)
    }

    async fn required_margin_account_currency(
        &self, _owner_uid: &str, _order: &NormalizedOrder, _reference_price: Decimal,
    ) -> Result<Decimal, ContractError> {
        Err(ContractError::Unsupported("Binance Spot margin calculation is not implemented".into()))
    }

    async fn submit_order(
        &self, _owner_uid: &str, _order: NormalizedOrder, _protective_stop_price: Option<Decimal>,
    ) -> Result<BrokerOrderReceipt, ContractError> {
        Err(ContractError::Unsupported(
            "Binance Spot order submission is disabled until native protective-order and reconciliation guarantees are implemented".into(),
        ))
    }

    async fn order_status(
        &self, _owner_uid: &str, account_id: &str, _broker_order_id: &str,
    ) -> Result<BrokerOrderReceipt, ContractError> {
        self.authorize_account(account_id)?;
        Err(ContractError::Unsupported(
            "Binance Spot order reconciliation is disabled until authenticated account and order-history conformance is complete".into(),
        ))
    }

    async fn cancel_order(
        &self, _owner_uid: &str, account_id: &str, _broker_order_id: &str,
    ) -> Result<BrokerOrderReceipt, ContractError> {
        self.authorize_account(account_id)?;
        Err(ContractError::Unsupported(
            "Binance Spot order cancellation is disabled until authenticated order-state and cancellation conformance is complete".into(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn symbol_normalization_accepts_common_spot_notations() {
        assert_eq!(BinanceSpotBrokerAdapter::symbol("BTC/USDT").unwrap(), "BTCUSDT");
        assert_eq!(BinanceSpotBrokerAdapter::symbol("binance_spot:ETH-USDT").unwrap(), "ETHUSDT");
        assert_eq!(BinanceSpotBrokerAdapter::symbol("SOL_USDT").unwrap(), "SOLUSDT");
    }

    #[test]
    fn symbol_normalization_rejects_query_and_path_injection() {
        assert!(BinanceSpotBrokerAdapter::symbol("BTCUSDT?foo=bar").is_err());
        assert!(BinanceSpotBrokerAdapter::symbol("../account").is_err());
        assert!(BinanceSpotBrokerAdapter::symbol("").is_err());
    }

    #[test]
    fn decimal_parser_rejects_missing_and_malformed_prices() {
        assert!(BinanceSpotBrokerAdapter::decimal_field(&serde_json::json!({}), "bidPrice").is_err());
        assert!(BinanceSpotBrokerAdapter::decimal_field(&serde_json::json!({"bidPrice":"NaN"}), "bidPrice").is_err());
        assert_eq!(
            BinanceSpotBrokerAdapter::decimal_field(&serde_json::json!({"bidPrice":"65000.10"}), "bidPrice").unwrap(),
            Decimal::from_str("65000.10").unwrap(),
        );
    }
}
