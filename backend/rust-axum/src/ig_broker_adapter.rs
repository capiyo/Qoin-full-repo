//! IG REST session-v3 adapter boundary.
//!
//! This adapter consumes the owner-scoped encrypted IG OAuth token vault and
//! verifies linked account ownership. Trading methods remain fail-closed until
//! IG instrument, margin, protection and reconciliation conformance is complete.
use crate::broker_contract::{
    BrokerAccountSnapshot, BrokerAdapter, BrokerCapabilities, BrokerOrderReceipt,
    BrokerQuote, ContractError, InstrumentSpec, NormalizedOrder,
};
use async_trait::async_trait;
use mongodb::bson::doc;
use rust_decimal::Decimal;

pub struct IgBrokerAdapter {
    database: mongodb::Database,
    http_client: reqwest::Client,
}

impl IgBrokerAdapter {
    pub fn new(database: mongodb::Database, http_client: reqwest::Client) -> Self {
        Self { database, http_client }
    }
}

#[async_trait]
impl BrokerAdapter for IgBrokerAdapter {
    fn broker_id(&self) -> &'static str { "ig" }

    async fn authorize_account(
        &self,
        owner_uid: &str,
        account_id: &str,
        _environment: &crate::broker_env::BrokerEnvironment,
    ) -> Result<(), ContractError> {
        if owner_uid.trim().is_empty() || account_id.trim().is_empty() {
            return Err(ContractError::InvalidAccount("verified owner and IG account are required".into()));
        }
        let token = self.oauth_access_token(owner_uid, &self.database, &self.http_client).await?;
        let (api_key, base) = crate::broker_oauth::ig_session_api_context(&self.database, owner_uid)
            .await.map_err(|_| ContractError::InvalidAccount("IG session requires reconnection".into()))?;
        let response = self.http_client.get(format!("{}/accounts", base))
            .header("X-IG-API-KEY", api_key)
            .header("Authorization", format!("Bearer {}", token))
            .header("Version", "1")
            .header("Accept", "application/json; charset=UTF-8")
            .send().await.map_err(|_| ContractError::Broker("IG account authorization request failed".into()))?;
        if !response.status().is_success() {
            return Err(ContractError::InvalidAccount("IG rejected the current session or account access".into()));
        }
        let payload: serde_json::Value = response.json().await
            .map_err(|_| ContractError::Broker("IG returned malformed account data".into()))?;
        let accounts = payload.get("accounts").and_then(serde_json::Value::as_array)
            .ok_or_else(|| ContractError::Broker("IG account response omitted accounts".into()))?;
        let permitted = accounts.iter().any(|account| {
            account.get("accountId").and_then(serde_json::Value::as_str) == Some(account_id)
                && account.get("dealingEnabled").and_then(serde_json::Value::as_bool).unwrap_or(false)
        });
        if !permitted {
            return Err(ContractError::InvalidAccount("IG account is not present, is not dealing-enabled, or is not authorized for this owner".into()));
        }
        let linked = self.database.collection::<mongodb::bson::Document>("broker_accounts")
            .find_one(doc!{"owner_uid":owner_uid,"broker_id":"ig","account_id":account_id,"oauth_authorized":true},None)
            .await.map_err(|_| ContractError::Broker("IG owner/account mapping lookup failed".into()))?;
        if linked.is_none() {
            return Err(ContractError::InvalidAccount("IG account has not been linked to this Funspot owner".into()));
        }
        Ok(())
    }

    async fn capabilities(&self, _owner_uid:&str, _account_id:&str, _instrument_id:&str) -> Result<BrokerCapabilities,ContractError> {
        Err(ContractError::Unsupported("IG live execution remains disabled until native instrument, margin, protective-order and reconciliation conformance is complete".into()))
    }
    async fn account_snapshot(&self, _owner_uid:&str, _account_id:&str) -> Result<BrokerAccountSnapshot,ContractError> {
        Err(ContractError::Unsupported("IG account valuation and margin snapshot normalization is not yet implemented".into()))
    }
    async fn instrument_spec(&self, _owner_uid:&str, _account_id:&str, _instrument_id:&str) -> Result<InstrumentSpec,ContractError> {
        Err(ContractError::Unsupported("IG market metadata and dealing rules are not yet normalized".into()))
    }
    async fn latest_quote(&self, _owner_uid:&str, _account_id:&str, _instrument_id:&str) -> Result<BrokerQuote,ContractError> {
        Err(ContractError::Unsupported("IG authenticated pricing and quote normalization are not yet implemented".into()))
    }
    async fn required_margin_account_currency(&self, _owner_uid:&str, _order:&NormalizedOrder, _reference_price:Decimal) -> Result<Decimal,ContractError> {
        Err(ContractError::Unsupported("IG margin calculation is not yet implemented".into()))
    }
    async fn submit_order(&self, _owner_uid:&str, _order:NormalizedOrder, _protective_stop_price:Option<Decimal>) -> Result<BrokerOrderReceipt,ContractError> {
        Err(ContractError::Unsupported("IG order submission is disabled until native attached protection and reconciliation are verified".into()))
    }
    async fn order_status(&self, _owner_uid:&str, _account_id:&str, _broker_order_id:&str) -> Result<BrokerOrderReceipt,ContractError> {
        Err(ContractError::Unsupported("IG order reconciliation is not yet implemented".into()))
    }
    async fn cancel_order(&self, _owner_uid:&str, _account_id:&str, _broker_order_id:&str) -> Result<BrokerOrderReceipt,ContractError> {
        Err(ContractError::Unsupported("IG order cancellation is not yet implemented".into()))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn ig_adapter_identity_is_stable() {
        assert_eq!("ig", super::IgBrokerAdapter::new(
            mongodb::Client::with_uri_str("mongodb://localhost:27017").now_or_never().unwrap().unwrap().database("test"),
            reqwest::Client::new(),
        ).broker_id());
    }
}
