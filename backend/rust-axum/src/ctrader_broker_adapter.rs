//! cTrader Open API adapter boundary.
//!
//! Uses the shared encrypted OAuth vault and Spotware's official JSON
//! WebSocket account-list flow. Trading stays fail-closed until the complete
//! account, symbol, pricing, margin, protection and reconciliation contract
//! is implemented and conformance-tested.
use crate::broker_contract::{
    BrokerAccountSnapshot, BrokerAdapter, BrokerCapabilities, BrokerOrderReceipt,
    BrokerQuote, ContractError, InstrumentSpec, NormalizedOrder,
};
use async_trait::async_trait;
use rust_decimal::Decimal;

pub struct CTraderBrokerAdapter {
    database: mongodb::Database,
    http_client: reqwest::Client,
}
impl CTraderBrokerAdapter {
    pub fn new(database: mongodb::Database, http_client: reqwest::Client) -> Self {
        Self { database, http_client }
    }
}
#[async_trait]
impl BrokerAdapter for CTraderBrokerAdapter {
    fn broker_id(&self) -> &'static str { "ctrader" }

    async fn authorize_account(
        &self, owner_uid:&str, account_id:&str,
        _environment:&crate::broker_env::BrokerEnvironment,
    )->Result<(),ContractError>{
        if owner_uid.trim().is_empty()||account_id.trim().is_empty(){
            return Err(ContractError::InvalidAccount("verified owner and cTrader account are required".into()));
        }
        let token=self.oauth_access_token(owner_uid,&self.database,&self.http_client).await?;
        crate::broker_oauth::ctrader_account_authorized(&self.database,owner_uid,account_id,&token)
            .await.map_err(|_|ContractError::InvalidAccount("cTrader account is not authorized for this Funspot owner or requires reconnection".into()))
    }

    async fn capabilities(&self,_owner_uid:&str,_account_id:&str,_instrument_id:&str)->Result<BrokerCapabilities,ContractError>{
        Err(ContractError::Unsupported("cTrader execution remains disabled until native order, margin, protection and reconciliation conformance is complete".into()))
    }
    async fn account_snapshot(&self,_owner_uid:&str,_account_id:&str)->Result<BrokerAccountSnapshot,ContractError>{
        Err(ContractError::Unsupported("cTrader account snapshot and margin normalization are not yet implemented".into()))
    }
    async fn instrument_spec(&self,_owner_uid:&str,_account_id:&str,_instrument_id:&str)->Result<InstrumentSpec,ContractError>{
        Err(ContractError::Unsupported("cTrader symbol metadata and dealing rules are not yet normalized".into()))
    }
    async fn latest_quote(&self,_owner_uid:&str,_account_id:&str,_instrument_id:&str)->Result<BrokerQuote,ContractError>{
        Err(ContractError::Unsupported("cTrader live spot subscription and quote normalization are not yet implemented".into()))
    }
    async fn required_margin_account_currency(&self,_owner_uid:&str,_order:&NormalizedOrder,_reference_price:Decimal)->Result<Decimal,ContractError>{
        Err(ContractError::Unsupported("cTrader expected-margin calculation is not yet implemented".into()))
    }
    async fn submit_order(&self,_owner_uid:&str,_order:NormalizedOrder,_protective_stop_price:Option<Decimal>)->Result<BrokerOrderReceipt,ContractError>{
        Err(ContractError::Unsupported("cTrader order submission is disabled until native protection and reconciliation are verified".into()))
    }
    async fn order_status(&self,_owner_uid:&str,_account_id:&str,_broker_order_id:&str)->Result<BrokerOrderReceipt,ContractError>{
        Err(ContractError::Unsupported("cTrader order reconciliation is not yet implemented".into()))
    }
    async fn cancel_order(&self,_owner_uid:&str,_account_id:&str,_broker_order_id:&str)->Result<BrokerOrderReceipt,ContractError>{
        Err(ContractError::Unsupported("cTrader order cancellation is not yet implemented".into()))
    }
}
