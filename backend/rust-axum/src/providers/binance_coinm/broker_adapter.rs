use async_trait::async_trait;
use mongodb::{bson::{doc, Document}, Database};
use reqwest::Client;
use rust_decimal::Decimal;
use std::{str::FromStr, sync::Arc, time::Duration};

use crate::{
    broker_contract::{
        AssetClass, BrokerAccountSnapshot, BrokerAdapter, BrokerCapabilities, BrokerOrderReceipt,
        BrokerQuote, ContractError, InstrumentSpec, NormalizedOrder, QuantityUnit,
    },
    broker_env::BrokerEnvironment,
    market_instrument::{InstrumentDefinition, MarketClass, SettlementType},
};

const EXCHANGE_INFO_URL: &str = "https://dapi.binance.com/dapi/v1/exchangeInfo";
const PREMIUM_INDEX_URL: &str = "https://dapi.binance.com/dapi/v1/premiumIndex";

fn eligible_coinm_symbols(payload:&serde_json::Value,account_currency:&str)->Result<Vec<String>,ContractError>{
    let rows=payload.get("symbols").and_then(serde_json::Value::as_array).ok_or_else(||ContractError::Broker("Binance COIN-M exchangeInfo omitted symbols".into()))?;
    let mut symbols=rows.iter().filter(|row|row.get("status").and_then(serde_json::Value::as_str)==Some("TRADING")&&row.get("contractType").and_then(serde_json::Value::as_str)==Some("PERPETUAL")&&row.get("marginAsset").and_then(serde_json::Value::as_str).is_some_and(|currency|currency.eq_ignore_ascii_case(account_currency))).filter_map(|row|row.get("symbol").and_then(serde_json::Value::as_str).map(str::to_owned)).collect::<Vec<_>>();
    symbols.sort();symbols.dedup();Ok(symbols)
}

#[derive(Clone, Default)]
pub struct BinanceCoinMBrokerAdapter;

impl BinanceCoinMBrokerAdapter {
    pub fn new() -> Self { Self }

    async fn linked_account_currency(
        owner_uid: &str,
        account_id: &str,
        database: &Database,
    ) -> Result<String, ContractError> {
        if owner_uid.trim().is_empty() || account_id.trim().is_empty() {
            return Err(ContractError::InvalidAccount("verified owner and COIN-M account are required".into()));
        }
        let row = database.collection::<Document>("broker_accounts").find_one(doc! {
            "owner_uid": owner_uid,
            "broker_id": "binance_coinm",
            "account_id": account_id,
            "$or": [
                { "market_data_verified": true, "status": { "$in": ["active", "pending_verification"] } },
                { "status": "active", "account_verified": true, "provider_account_healthy": true }
            ],
        }, None).await.map_err(|_| ContractError::Broker("Binance COIN-M linked account lookup failed".into()))?
            .ok_or_else(|| ContractError::InvalidAccount("Binance COIN-M account is not active, verified and healthy for this owner".into()))?;
        row.get_str("base_currency").or_else(|_|row.get_str("account_currency")).or_else(|_|row.get_str("currency")).map(str::trim).map(str::to_ascii_uppercase)
            .map_err(|_| ContractError::InvalidAccount("Binance COIN-M account settlement currency is unavailable".into()))
    }
}

struct BinanceCoinMAccountAdapter {
    owner_uid: String,
    account_id: String,
    account_currency: String,
    http: Client,
}

impl BinanceCoinMAccountAdapter {
    fn new(owner_uid: String, account_id: String, account_currency: String) -> Result<Self, ContractError> {
        let http = Client::builder().timeout(Duration::from_secs(15))
            .redirect(reqwest::redirect::Policy::none()).build()
            .map_err(|_| ContractError::Broker("Binance COIN-M market-data client initialization failed".into()))?;
        Ok(Self { owner_uid, account_id, account_currency, http })
    }

    async fn get_json(&self, url: &str) -> Result<serde_json::Value, ContractError> {
        let response = self.http.get(url).header(reqwest::header::ACCEPT, "application/json")
            .send().await.map_err(|error| ContractError::Broker(format!("Binance COIN-M market-data request failed: {error}")))?;
        let status = response.status();
        let bytes = response.bytes().await.map_err(|error| ContractError::Broker(format!("Binance COIN-M response read failed: {error}")))?;
        if bytes.len() > 12_000_000 { return Err(ContractError::Broker("Binance COIN-M response exceeded the size limit".into())); }
        if !status.is_success() { return Err(ContractError::Broker(format!("Binance COIN-M returned HTTP {}", status.as_u16()))); }
        serde_json::from_slice(&bytes).map_err(|_| ContractError::Broker("Binance COIN-M returned invalid JSON".into()))
    }

    fn require_account(&self, owner_uid: &str, account_id: &str) -> Result<(), ContractError> {
        if owner_uid != self.owner_uid || account_id != self.account_id {
            return Err(ContractError::InvalidAccount("COIN-M account adapter cannot be reused for another account".into()));
        }
        Ok(())
    }

    async fn contract_spec(&self, symbol: &str) -> Result<crate::providers::binance_coinm::historical_stream::BinanceCoinMContractSpec, ContractError> {
        crate::providers::binance_coinm::historical_stream::fetch_coinm_contract_spec(symbol).await
            .map_err(ContractError::Broker)
    }
}

#[async_trait]
impl BrokerAdapter for BinanceCoinMBrokerAdapter {
    fn broker_id(&self) -> &'static str { "binance_coinm" }

    // COIN-M is registered here for verified read-only historical discovery.
    // Live order entry remains explicitly unsupported and fails closed.
    async fn authorize_account(
        &self, _owner_uid: &str, _account_id: &str,
        _environment: &BrokerEnvironment, _database: &Database,
    ) -> Result<(), ContractError> {
        Err(ContractError::Unsupported("Binance COIN-M account adapter is research-only; live trading authorization is not implemented".into()))
    }

    async fn authorize_market_data_account(
        &self, owner_uid: &str, account_id: &str,
        _environment: &BrokerEnvironment, database: &Database,
    ) -> Result<(), ContractError> {
        Self::linked_account_currency(owner_uid, account_id, database).await.map(|_| ())
    }

    async fn account_scoped_adapter(
        &self, owner_uid: &str, account_id: &str, database: &Database,
    ) -> Result<Option<Arc<dyn BrokerAdapter>>, ContractError> {
        let currency=Self::linked_account_currency(owner_uid,account_id,database).await?;
        let scoped=BinanceCoinMAccountAdapter::new(owner_uid.to_owned(),account_id.to_owned(),currency)?;
        Ok(Some(Arc::new(scoped)))
    }

    async fn capabilities(&self, _owner_uid:&str, _account_id:&str, _instrument_id:&str)->Result<BrokerCapabilities,ContractError>{
        Err(ContractError::Unsupported("Binance COIN-M live trading capabilities are not enabled".into()))
    }
    async fn account_snapshot(&self,_owner_uid:&str,_account_id:&str)->Result<BrokerAccountSnapshot,ContractError>{
        Err(ContractError::Unsupported("Binance COIN-M account snapshots are not enabled".into()))
    }
    async fn instrument_spec(&self,_owner_uid:&str,_account_id:&str,_instrument_id:&str)->Result<InstrumentSpec,ContractError>{
        Err(ContractError::Unsupported("Binance COIN-M instrument specs require an owner-scoped account adapter".into()))
    }
    async fn latest_quote(&self,_owner_uid:&str,_account_id:&str,_instrument_id:&str)->Result<BrokerQuote,ContractError>{
        Err(ContractError::Unsupported("Binance COIN-M account quote adapter is not enabled".into()))
    }
    async fn required_margin_account_currency(&self,_owner_uid:&str,_order:&NormalizedOrder,_reference_price:Decimal)->Result<Decimal,ContractError>{
        Err(ContractError::Unsupported("Binance COIN-M live margin calculation is not enabled".into()))
    }
    async fn submit_order(&self,_owner_uid:&str,_order:NormalizedOrder,_protective_stop_price:Option<Decimal>)->Result<BrokerOrderReceipt,ContractError>{
        Err(ContractError::Unsupported("Binance COIN-M live order submission is disabled".into()))
    }
    async fn order_status(&self,_owner_uid:&str,_account_id:&str,_broker_order_id:&str)->Result<BrokerOrderReceipt,ContractError>{
        Err(ContractError::Unsupported("Binance COIN-M live order status is disabled".into()))
    }
    async fn cancel_order(&self,_owner_uid:&str,_account_id:&str,_broker_order_id:&str)->Result<BrokerOrderReceipt,ContractError>{
        Err(ContractError::Unsupported("Binance COIN-M live order cancellation is disabled".into()))
    }
}

#[async_trait]
impl BrokerAdapter for BinanceCoinMAccountAdapter {
    fn broker_id(&self) -> &'static str { "binance_coinm" }

    async fn authorize_account(&self,owner_uid:&str,account_id:&str,_environment:&BrokerEnvironment,_database:&Database)->Result<(),ContractError>{
        self.require_account(owner_uid,account_id)?;
        Err(ContractError::Unsupported("Binance COIN-M account adapter is research-only; live trading authorization is not implemented".into()))
    }

    async fn authorize_market_data_account(&self,owner_uid:&str,account_id:&str,_environment:&BrokerEnvironment,_database:&Database)->Result<(),ContractError>{
        if owner_uid.trim().is_empty(){return Err(ContractError::InvalidAccount("verified owner identity is required".into()));}
        self.require_account(owner_uid,account_id)
    }

    async fn discover_instruments(&self,owner_uid:&str,account_id:&str)->Result<Vec<String>,ContractError>{
        self.require_account(owner_uid,account_id)?;
        let payload=self.get_json(EXCHANGE_INFO_URL).await?;
        eligible_coinm_symbols(&payload,&self.account_currency)
    }

    async fn instrument_spec(&self,owner_uid:&str,account_id:&str,instrument_id:&str)->Result<InstrumentSpec,ContractError>{
        self.require_account(owner_uid,account_id)?;
        let symbol=instrument_id.trim().to_ascii_uppercase();
        if symbol.is_empty()||symbol.len()>64||!symbol.bytes().all(|byte|byte.is_ascii_alphanumeric()||byte==b'_'){
            return Err(ContractError::InvalidInstrument("Binance COIN-M perpetual symbol is invalid".into()));
        }
        let native=self.contract_spec(&symbol).await?;
        if !native.margin_asset.eq_ignore_ascii_case(&self.account_currency)||native.margin_asset!=native.base_asset{
            return Err(ContractError::InvalidAccount("COIN-M contract settlement asset does not match the linked account currency".into()));
        }
        let mark_url=format!("{PREMIUM_INDEX_URL}?symbol={symbol}");
        let mark_payload=self.get_json(&mark_url).await?;
        let mark=mark_payload.get("markPrice").and_then(serde_json::Value::as_str)
            .and_then(|value|Decimal::from_str(value).ok()).filter(|value|*value>Decimal::ZERO)
            .ok_or_else(||ContractError::InvalidInstrument("Binance COIN-M mark price is unavailable for currency conversion".into()))?;
        let conversion=Decimal::ONE.checked_div(mark)
            .ok_or_else(||ContractError::InvalidInstrument("Binance COIN-M settlement conversion overflow".into()))?;
        let now=chrono::Utc::now().timestamp_millis();
        let instrument_id=format!("binance_coinm:{symbol}");
        let definition=InstrumentDefinition{
            instrument_id:instrument_id.clone(),market_class:MarketClass::PerpetualSwap,venue_id:"binance_coinm".into(),
            native_symbol:symbol.clone(),underlying_instrument_id:Some(format!("spot:{}{}",native.base_asset,native.quote_asset)),
            base_currency:Some(native.base_asset.clone()),quote_currency:native.quote_asset.clone(),settlement_currency:native.margin_asset.clone(),
            contract_multiplier:native.contract_size_quote,tick_size:native.tick_size,quantity_step:native.quantity_step,
            activity_threshold:None,expiry_ts_ms:None,strike_price:None,option_right:None,settlement_type:Some(SettlementType::Cash),exercise_style:None,
            margin_currency:Some(native.margin_asset.clone()),inverse:true,contract_value:Some(native.contract_size_quote),
            funding_interval_ms:Some(native.funding_interval_ms),last_trade_ts_ms:None,delivery_ts_ms:None,
        };
        let spec=InstrumentSpec{
            instrument_id,broker_id:"binance_coinm".into(),venue_id:"binance_coinm".into(),broker_symbol:symbol,
            asset_class:AssetClass::Derivative,base_currency:Some(native.base_asset),quote_currency:native.quote_asset,
            settlement_currency:native.margin_asset,quantity_unit:QuantityUnit::Contracts,contract_multiplier:native.contract_size_quote,
            tick_size:native.tick_size,quantity_step:native.quantity_step,minimum_quantity:native.minimum_quantity,
            minimum_notional:native.minimum_notional,price_currency_to_account_rate:conversion,conversion_rate_observed_at_ms:now,
            derivative_definition:Some(definition),
        };
        spec.validate()?;Ok(spec)
    }

    async fn capabilities(&self,_owner_uid:&str,_account_id:&str,_instrument_id:&str)->Result<BrokerCapabilities,ContractError>{
        Err(ContractError::Unsupported("Binance COIN-M live trading capabilities are not enabled".into()))
    }
    async fn account_snapshot(&self,_owner_uid:&str,_account_id:&str)->Result<BrokerAccountSnapshot,ContractError>{
        Err(ContractError::Unsupported("Binance COIN-M account snapshots are not enabled".into()))
    }
    async fn latest_quote(&self,_owner_uid:&str,_account_id:&str,_instrument_id:&str)->Result<BrokerQuote,ContractError>{
        Err(ContractError::Unsupported("Binance COIN-M account quote adapter is not enabled".into()))
    }
    async fn required_margin_account_currency(&self,_owner_uid:&str,_order:&NormalizedOrder,_reference_price:Decimal)->Result<Decimal,ContractError>{
        Err(ContractError::Unsupported("Binance COIN-M live margin calculation is not enabled".into()))
    }
    async fn submit_order(&self,_owner_uid:&str,_order:NormalizedOrder,_protective_stop_price:Option<Decimal>)->Result<BrokerOrderReceipt,ContractError>{
        Err(ContractError::Unsupported("Binance COIN-M live order submission is disabled".into()))
    }
    async fn order_status(&self,_owner_uid:&str,_account_id:&str,_broker_order_id:&str)->Result<BrokerOrderReceipt,ContractError>{
        Err(ContractError::Unsupported("Binance COIN-M live order status is disabled".into()))
    }
    async fn cancel_order(&self,_owner_uid:&str,_account_id:&str,_broker_order_id:&str)->Result<BrokerOrderReceipt,ContractError>{
        Err(ContractError::Unsupported("Binance COIN-M live order cancellation is disabled".into()))
    }
}

#[cfg(test)]
mod tests{
 use super::{eligible_coinm_symbols,BinanceCoinMBrokerAdapter};
 use crate::broker_contract::BrokerAdapter;
 use serde_json::json;
 #[test]
 fn registered_adapter_has_the_coinm_provider_identity(){
  assert_eq!(BinanceCoinMBrokerAdapter::new().broker_id(),"binance_coinm");
 }
 #[test]
 fn coinm_discovery_filters_status_contract_type_and_settlement_currency(){
  let payload=json!({"symbols":[
   {"symbol":"BTCUSD_PERP","status":"TRADING","contractType":"PERPETUAL","marginAsset":"BTC"},
   {"symbol":"ETHUSD_PERP","status":"TRADING","contractType":"PERPETUAL","marginAsset":"ETH"},
   {"symbol":"BTCUSD_240628","status":"TRADING","contractType":"CURRENT_QUARTER","marginAsset":"BTC"},
   {"symbol":"BTCUSD_DEL","status":"DELIVERING","contractType":"PERPETUAL","marginAsset":"BTC"},
   {"symbol":"BTCUSD_PERP","status":"TRADING","contractType":"PERPETUAL","marginAsset":"BTC"}
  ]});
  assert_eq!(eligible_coinm_symbols(&payload,"btc").unwrap(),vec!["BTCUSD_PERP".to_owned()]);
 }
 #[test]
 fn coinm_discovery_rejects_missing_native_catalogue(){
  assert!(eligible_coinm_symbols(&json!({"symbols":null}),"BTC").is_err());
 }
}
