//! IG REST session-v3 adapter boundary.
//!
//! Read-only market discovery and pricing use IG's account-enabled categories,
//! market details and selected-account session context. Execution remains fail-closed.
use crate::broker_contract::{
    AssetClass, BrokerAccountSnapshot, BrokerAdapter, BrokerCapabilities, BrokerOrderReceipt,
    BrokerQuote, ContractError, InstrumentSpec, NormalizedOrder,
};
use async_trait::async_trait;
use mongodb::bson::doc;
use rust_decimal::{prelude::FromPrimitive, Decimal};
use std::{collections::HashMap, str::FromStr, sync::Arc};

type IgQuoteCache = Arc<tokio::sync::RwLock<HashMap<(String,String,String),BrokerQuote>>>;

pub struct IgBrokerAdapter {
    database: mongodb::Database,
    http_client: reqwest::Client,
    quote_cache: IgQuoteCache,
}

impl IgBrokerAdapter {
    pub fn new(database: mongodb::Database, http_client: reqwest::Client) -> Self {
        Self { database, http_client, quote_cache:Arc::new(tokio::sync::RwLock::new(HashMap::new())) }
    }

    async fn get_for_account(
        &self, owner_uid: &str, account_id: &str, path: &str, version: &str,
        query: &[(&str, String)],
    ) -> Result<serde_json::Value, ContractError> {
        // OAuth v3 access tokens identify the client; IG-ACCOUNT-ID selects
        // the exact subaccount on each request. This avoids mutable session
        // switching and is safe for concurrent multi-account quote requests.
        let linked = self.database.collection::<mongodb::bson::Document>("broker_accounts")
            .find_one(doc!{"owner_uid":owner_uid,"broker_id":"ig","account_id":account_id,"oauth_authorized":true},None)
            .await.map_err(|_| ContractError::Broker("IG owner/account mapping lookup failed".into()))?;
        if linked.is_none() {
            return Err(ContractError::InvalidAccount("IG account is not linked to this owner".into()));
        }
        let token = self.oauth_access_token(owner_uid, &self.database, &self.http_client).await?;
        let (api_key, base) = crate::broker_oauth::ig_session_api_context(&self.database, owner_uid)
            .await.map_err(|_| ContractError::InvalidAccount("IG session requires reconnection".into()))?;
        let response = self.http_client.get(format!("{}{path}", base.trim_end_matches('/')))
            .header("X-IG-API-KEY", api_key)
            .header("Authorization", format!("Bearer {token}"))
            .header("IG-ACCOUNT-ID", account_id)
            .header("Version", version)
            .header("Accept", "application/json; charset=UTF-8")
            .query(query)
            .send().await.map_err(|_| ContractError::Broker("IG market-data request failed".into()))?;
        if !response.status().is_success() {
            return Err(ContractError::Broker(format!("IG market-data endpoint returned HTTP {}", response.status())));
        }
        response.json().await.map_err(|_| ContractError::Broker("IG returned malformed market data".into()))
    }

    async fn market_details(&self, owner_uid: &str, account_id: &str, epic: &str)
        -> Result<serde_json::Value, ContractError> {
        if epic.trim().is_empty() || epic.len() > 30
            || !epic.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"._".contains(&byte)) {
            return Err(ContractError::InvalidInstrument("invalid IG market epic".into()));
        }
        self.get_for_account(owner_uid, account_id, &format!("/markets/{epic}"), "4", &[]).await
    }

    fn parse_price(value:Option<&serde_json::Value>)->Option<Decimal>{
        value.and_then(|value|{
            value.as_str().and_then(|text|Decimal::from_str(text).ok())
                .or_else(||value.as_f64().and_then(Decimal::from_f64_retain))
        })
    }

    fn snapshot_timestamp(snapshot:&serde_json::Value)->Option<i64>{
        snapshot.get("updateTimestampUTC").and_then(serde_json::Value::as_i64)
            .map(|seconds|seconds.saturating_mul(1_000))
            .filter(|value|*value>0)
            .or_else(||snapshot.get("updateTime").and_then(serde_json::Value::as_str)
                .and_then(|value|value.parse::<i64>().ok()).filter(|value|*value>0))
            .or_else(||snapshot.get("updateTimeUTC").and_then(serde_json::Value::as_str)
                .and_then(|value|chrono::DateTime::parse_from_rfc3339(value).ok())
                .map(|value|value.timestamp_millis()))
    }

    async fn selected_account_currency(&self, owner_uid: &str, account_id: &str)
        -> Result<String, ContractError> {
        let payload = self.get_for_account(owner_uid, account_id, "/accounts", "1", &[]).await?;
        let accounts = payload.get("accounts").and_then(serde_json::Value::as_array)
            .ok_or_else(|| ContractError::Broker("IG account response omitted accounts".into()))?;
        accounts.iter().find(|account|
            account.get("accountId").and_then(serde_json::Value::as_str) == Some(account_id))
            .and_then(|account| account.get("currency").and_then(serde_json::Value::as_str))
            .map(str::to_owned)
            .ok_or_else(|| ContractError::InvalidAccount("IG selected account currency is unavailable".into()))
    }
}

#[async_trait]
impl BrokerAdapter for IgBrokerAdapter {
    fn broker_id(&self) -> &'static str { "ig" }

    async fn authorize_account(
        &self, owner_uid: &str, account_id: &str,
        _environment: &crate::broker_env::BrokerEnvironment,
    ) -> Result<(), ContractError> {
        if owner_uid.trim().is_empty() || account_id.trim().is_empty() {
            return Err(ContractError::InvalidAccount("verified owner and IG account are required".into()));
        }
        let token = self.oauth_access_token(owner_uid, &self.database, &self.http_client).await?;
        let (api_key, base) = crate::broker_oauth::ig_session_api_context(&self.database, owner_uid)
            .await.map_err(|_| ContractError::InvalidAccount("IG session requires reconnection".into()))?;
        let response = self.http_client.get(format!("{}/accounts", base.trim_end_matches('/')))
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

    async fn discover_instruments(&self, owner_uid: &str, account_id: &str)
        -> Result<Vec<String>, ContractError> {
        let categories = self.get_for_account(owner_uid, account_id, "/categories", "1", &[]).await?;
        let categories = categories.get("categories").and_then(serde_json::Value::as_array)
            .ok_or_else(|| ContractError::Broker("IG category response omitted categories".into()))?;
        let mut epics = std::collections::BTreeSet::new();
        for category in categories {
            let Some(category_id) = category.get("id").and_then(serde_json::Value::as_str)
                .or_else(|| category.get("categoryId").and_then(serde_json::Value::as_str)) else { continue; };
            if category_id.is_empty() || category_id.len() > 128
                || !category_id.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"_-".contains(&byte)) { continue; }
            for page in 0..20_u32 {
                let payload = self.get_for_account(
                    owner_uid, account_id, &format!("/categories/{category_id}/instruments"), "1",
                    &[("pageNumber", page.to_string()), ("pageSize", "1000".to_owned())],
                ).await?;
                let instruments = payload.get("instruments").and_then(serde_json::Value::as_array)
                    .ok_or_else(|| ContractError::Broker("IG category instrument response omitted instruments".into()))?;
                for instrument in instruments {
                    if instrument.get("otcTradeable").and_then(serde_json::Value::as_bool) != Some(true) { continue; }
                    let instrument_type=instrument.get("instrumentType").and_then(serde_json::Value::as_str).unwrap_or_default();
                    // Only include IG classes whose canonical metadata is normalized below.
                    if !matches!(instrument_type,"CURRENCIES"|"SHARES"){continue;}
                    if let Some(epic) = instrument.get("epic").and_then(serde_json::Value::as_str) {
                        if !epic.is_empty() && epic.len() <= 30 { epics.insert(epic.to_owned()); }
                    }
                }
                let metadata = payload.get("metadata");
                let page_number = metadata.and_then(|value| value.get("pageNumber")).and_then(serde_json::Value::as_u64);
                let page_size = metadata.and_then(|value| value.get("pageSize")).and_then(serde_json::Value::as_u64);
                if instruments.len() < page_size.unwrap_or(1000) as usize
                    || page_number.is_some_and(|current| current + 1 >= 20) { break; }
            }
        }
        if epics.is_empty() {
            return Err(ContractError::Unsupported("IG returned no OTC-tradeable instruments for the selected account".into()));
        }
        Ok(epics.into_iter().collect())
    }

    async fn refresh_quote_batch(
        &self, owner_uid:&str, account_id:&str, instrument_ids:&[String],
    )->Result<(),ContractError>{
        let mut received=0usize;
        for chunk in instrument_ids.chunks(50){
            if chunk.is_empty(){continue;}
            let epics=chunk.join(",");
            let payload=self.get_for_account(owner_uid,account_id,"/markets","2",
                &[("epics",epics),("filter","SNAPSHOT_ONLY".to_owned())]).await?;
            let markets=payload.get("marketDetails").and_then(serde_json::Value::as_array)
                .ok_or_else(||ContractError::Broker("IG batch market response omitted marketDetails".into()))?;
            let mut cache=self.quote_cache.write().await;
            for market in markets{
                let epic=market.get("instrument").and_then(|value|value.get("epic"))
                    .and_then(serde_json::Value::as_str)
                    .or_else(||market.get("epic").and_then(serde_json::Value::as_str));
                let Some(epic)=epic else{continue;};
                if !chunk.iter().any(|requested|requested==epic){continue;}
                let Some(snapshot)=market.get("snapshot") else{continue;};
                let Some(bid)=Self::parse_price(snapshot.get("bid")) else{continue;};
                let Some(ask)=Self::parse_price(snapshot.get("offer").or_else(||snapshot.get("ask"))) else{continue;};
                let Some(observed_at_ms)=Self::snapshot_timestamp(snapshot) else{continue;};
                if bid<=Decimal::ZERO||ask<bid{continue;}
                cache.insert((owner_uid.to_owned(),account_id.to_owned(),epic.to_owned()),
                    BrokerQuote{broker_id:"ig".into(),account_id:account_id.into(),
                        instrument_id:epic.to_owned(),bid,ask,observed_at_ms});
                received+=1;
            }
        }
        if received==0{
            return Err(ContractError::Unsupported("IG returned no timestamped quotes for the selected account batch".into()));
        }
        Ok(())
    }

    async fn capabilities(&self, _owner_uid:&str, _account_id:&str, _instrument_id:&str) -> Result<BrokerCapabilities,ContractError> {
        Err(ContractError::Unsupported("IG live execution remains disabled until native instrument, margin, protective-order and reconciliation conformance is complete".into()))
    }
    async fn account_snapshot(&self, _owner_uid:&str, _account_id:&str) -> Result<BrokerAccountSnapshot,ContractError> {
        Err(ContractError::Unsupported("IG account valuation and margin snapshot normalization is not yet implemented".into()))
    }

    async fn instrument_spec(&self, owner_uid:&str, account_id:&str, instrument_id:&str) -> Result<InstrumentSpec,ContractError> {
        let payload = self.market_details(owner_uid, account_id, instrument_id).await?;
        let instrument = payload.get("instrument").ok_or_else(|| ContractError::Broker("IG market response omitted instrument metadata".into()))?;
        let instrument_type = instrument.get("type").and_then(serde_json::Value::as_str).unwrap_or_default();
        let asset_class = match instrument_type {
            "CURRENCIES" => AssetClass::Forex,
            "SHARES" => AssetClass::Equity,
            _ => return Err(ContractError::Unsupported(format!("IG instrument type {instrument_type} is not yet normalized"))),
        };
        let account_currency = self.selected_account_currency(owner_uid, account_id).await?;
        let currencies = instrument.get("currencies").and_then(serde_json::Value::as_array);
        let quote_currency = if asset_class == AssetClass::Forex {
            instrument.get("name").and_then(serde_json::Value::as_str)
                .and_then(|name| name.split('/').nth(1)).map(str::trim).filter(|v| v.len() == 3)
                .map(str::to_owned)
                .ok_or_else(|| ContractError::Unsupported("IG forex market name does not expose a canonical currency pair".into()))?
        } else {
            currencies.and_then(|values| values.iter().find(|value| value.get("isDefault").and_then(serde_json::Value::as_bool)==Some(true)))
                .and_then(|value| value.get("code").and_then(serde_json::Value::as_str))
                .map(str::to_owned)
                .ok_or_else(|| ContractError::Unsupported("IG market does not expose its default quote currency".into()))?
        };
        let base_currency = if asset_class == AssetClass::Forex {
            instrument.get("name").and_then(serde_json::Value::as_str)
                .and_then(|name| name.split('/').next()).map(str::trim).filter(|v| v.len() == 3)
                .map(str::to_owned)
        } else { None };
        let conversion = if quote_currency == account_currency {
            Decimal::ONE
        } else {
            currencies.and_then(|values| values.iter().find(|value|
                value.get("code").and_then(serde_json::Value::as_str)==Some(account_currency.as_str())))
                .and_then(|value| value.get("exchangeRate").and_then(serde_json::Value::as_f64))
                .and_then(Decimal::from_f64_retain)
                .filter(|rate| *rate > Decimal::ZERO)
                .ok_or_else(|| ContractError::Unsupported("IG quote-to-account currency conversion is unavailable".into()))?
        };
        // IG minDealSize is expressed in dealing-rule POINTS/PERCENTAGE,
        // not order quantity. Use the documented instrument lotSize as the
        // conservative quantity increment and do not reinterpret stop rules.
        let lot_size=instrument.get("lotSize").and_then(serde_json::Value::as_f64)
            .and_then(Decimal::from_f64_retain)
            .filter(|value|*value>Decimal::ZERO)
            .ok_or_else(||ContractError::Unsupported("IG instrument lot size is unavailable".into()))?;
        let (quantity_unit,multiplier)=match instrument.get("unit").and_then(serde_json::Value::as_str).unwrap_or_default(){
            "AMOUNT"=>(crate::broker_contract::QuantityUnit::BaseUnits,Decimal::ONE),
            "SHARES"=>(crate::broker_contract::QuantityUnit::Shares,Decimal::ONE),
            "CONTRACTS"=>{
                let value=instrument.get("contractSize").and_then(serde_json::Value::as_str)
                    .and_then(|value|Decimal::from_str(value).ok())
                    .filter(|value|*value>Decimal::ZERO)
                    .ok_or_else(||ContractError::Unsupported("IG contract size is unavailable".into()))?;
                (crate::broker_contract::QuantityUnit::Contracts,value)
            }
            _=>return Err(ContractError::Unsupported("IG instrument quantity unit is not normalized".into())),
        };
        let factor = payload.get("snapshot").and_then(|value| value.get("decimalPlacesFactor"))
            .and_then(serde_json::Value::as_i64).filter(|value| *value > 0)
            .ok_or_else(|| ContractError::Unsupported("IG market tick precision is unavailable".into()))?;
        let tick_size = Decimal::ONE.checked_div(Decimal::from(factor))
            .filter(|value| *value > Decimal::ZERO)
            .ok_or_else(|| ContractError::Unsupported("IG market tick size is invalid".into()))?;
        let now_ms = chrono::Utc::now().timestamp_millis();
        let spec = InstrumentSpec {
            instrument_id: instrument_id.to_owned(), broker_id: "ig".into(), venue_id: "ig".into(),
            broker_symbol: instrument_id.to_owned(), asset_class, base_currency,
            quote_currency: quote_currency.clone(), settlement_currency: quote_currency,
            quantity_unit,
            contract_multiplier: multiplier, tick_size, quantity_step: lot_size,
            minimum_quantity: lot_size, minimum_notional: None,
            price_currency_to_account_rate: conversion, conversion_rate_observed_at_ms: now_ms,
        };
        spec.validate()?;
        Ok(spec)
    }

    async fn latest_quote(&self, owner_uid:&str, account_id:&str, instrument_id:&str) -> Result<BrokerQuote,ContractError> {
        let cache_key=(owner_uid.to_owned(),account_id.to_owned(),instrument_id.to_owned());
        if let Some(quote)=self.quote_cache.read().await.get(&cache_key).cloned(){
            let now_ms=chrono::Utc::now().timestamp_millis();
            if quote.observed_at_ms>0&&quote.observed_at_ms<=now_ms+5_000
                &&now_ms.saturating_sub(quote.observed_at_ms)<=30_000{return Ok(quote);}
        }
        let payload = self.market_details(owner_uid, account_id, instrument_id).await?;
        let snapshot = payload.get("snapshot").ok_or_else(|| ContractError::Broker("IG market response omitted quote snapshot".into()))?;
        let bid = Self::parse_price(snapshot.get("bid"))
            .ok_or_else(|| ContractError::Unsupported("IG bid quote is unavailable".into()))?;
        let ask = Self::parse_price(snapshot.get("offer").or_else(|| snapshot.get("ask")))
            .ok_or_else(|| ContractError::Unsupported("IG offer quote is unavailable".into()))?;
        let timestamp = Self::snapshot_timestamp(snapshot)
            .ok_or_else(|| ContractError::Unsupported("IG quote timestamp is unavailable".into()))?;
        if bid <= Decimal::ZERO || ask < bid {
            return Err(ContractError::InvalidInstrument("IG returned an invalid bid/offer market".into()));
        }
        Ok(BrokerQuote { broker_id:"ig".into(), account_id:account_id.into(),
            instrument_id:instrument_id.into(), bid, ask, observed_at_ms:timestamp })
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
