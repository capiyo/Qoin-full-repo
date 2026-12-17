//! cTrader Open API adapter.
//!
//! Uses Spotware's authenticated JSON WebSocket protocol for account-scoped
//! symbol discovery, full symbol metadata and live spot subscriptions. Execution
//! remains fail-closed until margin, protection and reconciliation are complete.
use crate::broker_contract::{
    AssetClass, BrokerAccountSnapshot, BrokerAdapter, BrokerCapabilities, BrokerOrderReceipt,
    BrokerQuote, ContractError, InstrumentSpec, NormalizedOrder, QuantityUnit,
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

    fn api_error(status: reqwest::StatusCode) -> ContractError {
        ContractError::Broker(format!("cTrader Open API market-data request failed: HTTP {status}"))
    }

    async fn market_request(
        &self, owner_uid:&str, account_id:&str, request_type:u64,
        payload:serde_json::Value, expected:u64, event:Option<u64>,
    )->Result<serde_json::Value,ContractError>{
        crate::broker_oauth::ctrader_market_data_request(
            &self.database,&self.http_client,owner_uid,account_id,request_type,payload,expected,event,
        ).await.map_err(|status|ContractError::Broker(format!(
            "cTrader Open API request failed with HTTP {status}"
        )))
    }

    fn integer(value:Option<&serde_json::Value>)->Option<i64>{
        value.and_then(|v|v.as_i64().or_else(||v.as_str().and_then(|s|s.parse::<i64>().ok())))
    }

    fn unsigned(value:Option<&serde_json::Value>)->Option<u64>{
        value.and_then(|v|v.as_u64().or_else(||v.as_str().and_then(|s|s.parse::<u64>().ok())))
    }

    async fn light_symbol(
        &self, owner_uid:&str, account_id:&str, symbol_id:i64,
    )->Result<serde_json::Value,ContractError>{
        let payload=self.market_request(owner_uid,account_id,2114,
            serde_json::json!({"ctidTraderAccountId":account_id.parse::<u64>().map_err(|_|ContractError::InvalidAccount("cTrader account ID must be numeric".into()))?,
                "includeArchivedSymbols":false}),2115,None).await?;
        payload.get("symbol").and_then(serde_json::Value::as_array)
            .and_then(|items|items.iter().find(|item|Self::integer(item.get("symbolId"))==Some(symbol_id)))
            .cloned().ok_or_else(||ContractError::InvalidInstrument("cTrader symbol is not available on this account".into()))
    }

    async fn symbol_metadata(
        &self, owner_uid:&str, account_id:&str, symbol_id:i64,
    )->Result<(serde_json::Value,serde_json::Value,serde_json::Value,serde_json::Value),ContractError>{
        let account_numeric=account_id.parse::<u64>()
            .map_err(|_|ContractError::InvalidAccount("cTrader account ID must be numeric".into()))?;
        let light=self.light_symbol(owner_uid,account_id,symbol_id).await?;
        let full=self.market_request(owner_uid,account_id,2116,
            serde_json::json!({"ctidTraderAccountId":account_numeric,"symbolId":[symbol_id]}),2117,None).await?;
        let symbol=full.get("symbol").and_then(serde_json::Value::as_array)
            .and_then(|items|items.first()).cloned()
            .ok_or_else(||ContractError::Broker("cTrader full symbol response omitted symbol metadata".into()))?;
        let assets=self.market_request(owner_uid,account_id,2112,
            serde_json::json!({"ctidTraderAccountId":account_numeric}),2113,None).await?;
        let trader=self.market_request(owner_uid,account_id,2121,
            serde_json::json!({"ctidTraderAccountId":account_numeric}),2122,None).await?;
        Ok((light,symbol,assets,trader))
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

    async fn discover_instruments(&self,owner_uid:&str,account_id:&str)->Result<Vec<String>,ContractError>{
        let environment=crate::broker_env::BrokerEnvironment::from_env()
            .map_err(|_|ContractError::InvalidAccount("broker environment configuration is invalid".into()))?;
        self.authorize_account(owner_uid,account_id,&environment).await?;
        let numeric=account_id.parse::<u64>().map_err(|_|ContractError::InvalidAccount("cTrader account ID must be numeric".into()))?;
        let payload=self.market_request(owner_uid,account_id,2114,
            serde_json::json!({"ctidTraderAccountId":numeric,"includeArchivedSymbols":false}),2115,None).await?;
        let symbols=payload.get("symbol").and_then(serde_json::Value::as_array)
            .ok_or_else(||ContractError::Broker("cTrader symbols response omitted symbol catalogue".into()))?;
        let mut result=std::collections::BTreeSet::new();
        for symbol in symbols {
            if symbol.get("enabled").and_then(serde_json::Value::as_bool)==Some(false){continue;}
            if let Some(id)=Self::integer(symbol.get("symbolId")).filter(|value|*value>0){
                result.insert(id.to_string());
            }
        }
        if result.is_empty(){return Err(ContractError::Unsupported("cTrader returned no enabled account symbols".into()));}
        Ok(result.into_iter().collect())
    }

    async fn capabilities(&self,_owner_uid:&str,_account_id:&str,_instrument_id:&str)->Result<BrokerCapabilities,ContractError>{
        Err(ContractError::Unsupported("cTrader execution remains disabled until native order, margin, protection and reconciliation conformance is complete".into()))
    }
    async fn account_snapshot(&self,_owner_uid:&str,_account_id:&str)->Result<BrokerAccountSnapshot,ContractError>{
        Err(ContractError::Unsupported("cTrader account snapshot and margin normalization are not yet implemented".into()))
    }

    async fn instrument_spec(&self,owner_uid:&str,account_id:&str,instrument_id:&str)->Result<InstrumentSpec,ContractError>{
        let environment=crate::broker_env::BrokerEnvironment::from_env()
            .map_err(|_|ContractError::InvalidAccount("broker environment configuration is invalid".into()))?;
        self.authorize_account(owner_uid,account_id,&environment).await?;
        let symbol_id=instrument_id.parse::<i64>()
            .map_err(|_|ContractError::InvalidInstrument("cTrader instrument key must be its native symbol ID".into()))?;
        let (light,symbol,assets,trader)=self.symbol_metadata(owner_uid,account_id,symbol_id).await?;
        let asset_rows=assets.get("asset").and_then(serde_json::Value::as_array)
            .ok_or_else(||ContractError::Broker("cTrader asset catalogue omitted assets".into()))?;
        let base_id=Self::integer(light.get("baseAssetId"))
            .ok_or_else(||ContractError::Unsupported("cTrader symbol has no base asset mapping".into()))?;
        let quote_id=Self::integer(light.get("quoteAssetId"))
            .ok_or_else(||ContractError::Unsupported("cTrader symbol has no quote asset mapping".into()))?;
        let asset_name=|id:i64|asset_rows.iter().find(|asset|Self::integer(asset.get("assetId"))==Some(id))
            .and_then(|asset|asset.get("name").and_then(serde_json::Value::as_str)).map(str::to_owned);
        let base=asset_name(base_id).ok_or_else(||ContractError::Unsupported("cTrader base asset metadata is unavailable".into()))?;
        let quote=asset_name(quote_id).ok_or_else(||ContractError::Unsupported("cTrader quote asset metadata is unavailable".into()))?;
        if base.len()!=3||quote.len()!=3
            ||!base.bytes().all(|value|value.is_ascii_uppercase())
            ||!quote.bytes().all(|value|value.is_ascii_uppercase()){
            return Err(ContractError::Unsupported("cTrader non-FX instrument class is not yet normalized".into()));
        }
        let deposit_id=Self::integer(trader.get("depositAssetId"))
            .ok_or_else(||ContractError::Broker("cTrader trader response omitted deposit asset".into()))?;
        if quote_id!=deposit_id {
            return Err(ContractError::Unsupported("cTrader quote-to-account conversion is not yet available for this currency pair".into()));
        }
        let digits=Self::integer(symbol.get("digits")).filter(|value|*value>=0&&*value<=12)
            .ok_or_else(||ContractError::Unsupported("cTrader symbol price precision is unavailable".into()))? as u32;
        let lot_size=Self::integer(symbol.get("lotSize")).filter(|value|*value>0)
            .ok_or_else(||ContractError::Unsupported("cTrader lot size is unavailable".into()))?;
        let minimum_volume=Self::integer(symbol.get("minVolume")).filter(|value|*value>0)
            .ok_or_else(||ContractError::Unsupported("cTrader minimum volume is unavailable".into()))?;
        let step_volume=Self::integer(symbol.get("stepVolume")).filter(|value|*value>0)
            .ok_or_else(||ContractError::Unsupported("cTrader volume step is unavailable".into()))?;
        let hundred=Decimal::from(100_i64);
        let multiplier=Decimal::from(lot_size).checked_div(hundred)
            .ok_or_else(||ContractError::InvalidInstrument("cTrader lot-size conversion failed".into()))?;
        // cTrader expresses minVolume/stepVolume/lotSize in cents of
        // the underlying unit. Normalize minimum and step into lots, while
        // retaining the underlying-unit multiplier for exposure calculations.
        let minimum=Decimal::from(minimum_volume).checked_div(Decimal::from(lot_size))
            .ok_or_else(||ContractError::InvalidInstrument("cTrader minimum-volume conversion failed".into()))?;
        let step=Decimal::from(step_volume).checked_div(Decimal::from(lot_size))
            .ok_or_else(||ContractError::InvalidInstrument("cTrader volume-step conversion failed".into()))?;
        let tick=Decimal::new(1,digits);
        let spec=InstrumentSpec{
            instrument_id:instrument_id.to_owned(),broker_id:"ctrader".into(),venue_id:"ctrader".into(),
            broker_symbol:light.get("symbolName").and_then(serde_json::Value::as_str)
                .ok_or_else(||ContractError::Broker("cTrader symbol name is unavailable".into()))?.to_owned(),
            asset_class:AssetClass::Forex,base_currency:Some(base),quote_currency:quote.clone(),
            settlement_currency:quote,quantity_unit:QuantityUnit::Lots,contract_multiplier:multiplier,
            tick_size:tick,quantity_step:step,minimum_quantity:minimum,minimum_notional:None,
            price_currency_to_account_rate:Decimal::ONE,
            conversion_rate_observed_at_ms:chrono::Utc::now().timestamp_millis(),
        };
        spec.validate()?;
        Ok(spec)
    }

    async fn latest_quote(&self,owner_uid:&str,account_id:&str,instrument_id:&str)->Result<BrokerQuote,ContractError>{
        let environment=crate::broker_env::BrokerEnvironment::from_env()
            .map_err(|_|ContractError::InvalidAccount("broker environment configuration is invalid".into()))?;
        self.authorize_account(owner_uid,account_id,&environment).await?;
        let symbol_id=instrument_id.parse::<i64>()
            .map_err(|_|ContractError::InvalidInstrument("cTrader instrument key must be its native symbol ID".into()))?;
        let numeric=account_id.parse::<u64>().map_err(|_|ContractError::InvalidAccount("cTrader account ID must be numeric".into()))?;
        let event=self.market_request(owner_uid,account_id,2127,
            serde_json::json!({"ctidTraderAccountId":numeric,"symbolId":[symbol_id],"subscribeToSpotTimestamp":true}),
            2128,Some(2131)).await?;
        if Self::integer(event.get("symbolId"))!=Some(symbol_id){
            return Err(ContractError::InvalidInstrument("cTrader spot event symbol ID does not match the selected instrument".into()));
        }
        let bid=Self::unsigned(event.get("bid")).filter(|value|*value>0)
            .ok_or_else(||ContractError::Unsupported("cTrader spot event omitted bid".into()))?;
        let ask=Self::unsigned(event.get("ask")).filter(|value|*value>=bid)
            .ok_or_else(||ContractError::Unsupported("cTrader spot event omitted ask".into()))?;
        let timestamp=Self::integer(event.get("timestamp")).filter(|value|*value>0)
            .ok_or_else(||ContractError::Unsupported("cTrader spot event omitted provider timestamp".into()))?;
        let scale=Decimal::from(100_000_i64);
        let bid=Decimal::from(bid).checked_div(scale)
            .ok_or_else(||ContractError::InvalidInstrument("cTrader bid conversion failed".into()))?;
        let ask=Decimal::from(ask).checked_div(scale)
            .ok_or_else(||ContractError::InvalidInstrument("cTrader ask conversion failed".into()))?;
        Ok(BrokerQuote{broker_id:"ctrader".into(),account_id:account_id.into(),
            instrument_id:instrument_id.into(),bid,ask,observed_at_ms:timestamp})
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
