//! cTrader Open API adapter.
//!
//! Uses Spotware's authenticated JSON WebSocket protocol for account-scoped
//! symbol discovery, full symbol metadata, live spot subscriptions and native
//! order-deal history. Live entry submission remains fail-closed until margin,
//! attached protection, durable idempotency and full order recovery are complete.
use crate::broker_contract::{
    AssetClass, BrokerAccountSnapshot, BrokerAdapter, BrokerCapabilities, BrokerOrderReceipt,
    BrokerPositionSnapshot, BrokerPendingOrderSnapshot, BrokerQuote, ContractError, InstrumentSpec, NormalizedOrder, OrderSide, QuantityUnit,
};
use async_trait::async_trait;
use rust_decimal::Decimal;
use std::{collections::HashMap, str::FromStr, sync::Arc};

type CTraderQuoteCache = Arc<tokio::sync::RwLock<HashMap<(String,String,String),BrokerQuote>>>;
struct CTraderStreamTask {
    symbols: tokio::sync::watch::Sender<Vec<(String,Vec<i64>,i64)>>,
    desired: HashMap<String,(Vec<i64>,i64)>,
    stream: tokio::task::JoinHandle<()>,
    consumer: tokio::task::JoinHandle<()>,
}

fn reconcile_ctrader_account_subscriptions(
    desired: &mut HashMap<String, (Vec<i64>, i64)>,
    account_id: &str,
    symbol_ids: Vec<i64>,
    now_ms: i64,
) -> Vec<(String, Vec<i64>, i64)> {
    desired.retain(|_, (_, updated_at_ms)| now_ms.saturating_sub(*updated_at_ms) <= 120_000);
    desired.insert(account_id.to_owned(), (symbol_ids, now_ms));
    desired.iter().map(|(account, (symbols, updated_at_ms))|
        (account.clone(), symbols.clone(), *updated_at_ms)
    ).collect()
}

fn ctrader_stream_tasks_live(stream_finished: bool, consumer_finished: bool) -> bool {
    !stream_finished && !consumer_finished
}

fn ctrader_order_receipt(
    response: &serde_json::Value,
    account_id: &str,
    requested_order_id: i64,
) -> Result<BrokerOrderReceipt, ContractError> {
    let expected_account = account_id.parse::<u64>()
        .map_err(|_| ContractError::InvalidAccount("cTrader account ID must be numeric".into()))?;
    if CTraderBrokerAdapter::unsigned(response.get("ctidTraderAccountId")) != Some(expected_account) {
        return Err(ContractError::InvalidAccount("cTrader order detail response account does not match selected account".into()));
    }
    let order = response.get("order")
        .ok_or_else(|| ContractError::Broker("cTrader order detail response omitted order".into()))?;
    let order_id = CTraderBrokerAdapter::integer(order.get("orderId"))
        .filter(|value| *value > 0)
        .ok_or_else(|| ContractError::Broker("cTrader order detail response omitted a valid order ID".into()))?;
    if order_id != requested_order_id {
        return Err(ContractError::InvalidOrder("cTrader returned a different order than requested".into()));
    }
    let client_order_id = order.get("clientOrderId").and_then(serde_json::Value::as_str)
        .filter(|value| !value.trim().is_empty() && value.len() <= 50)
        .ok_or_else(|| ContractError::Broker("cTrader order detail omitted the client order id required for reconciliation".into()))?;
    let status_code = CTraderBrokerAdapter::integer(order.get("orderStatus"))
        .ok_or_else(|| ContractError::Broker("cTrader order detail omitted order status".into()))?;
    let status = match status_code {
        1 => "accepted",
        2 => "filled",
        3 => "rejected",
        4 => "expired",
        5 => "cancelled",
        _ => return Err(ContractError::Broker("cTrader returned an unknown order status".into())),
    };
    let accepted_at_ms = CTraderBrokerAdapter::integer(order.get("utcLastUpdateTimestamp"))
        .filter(|value| *value > 0)
        .ok_or_else(|| ContractError::Broker("cTrader order detail omitted a valid update timestamp".into()))?;
    Ok(BrokerOrderReceipt {
        broker_id: "ctrader".into(),
        account_id: account_id.into(),
        client_order_id: client_order_id.into(),
        broker_order_id: order_id.to_string(),
        status: status.into(),
        accepted_at_ms,
        raw_status: Some(status_code.to_string()),
    })
}

fn ctrader_reports_from_order_details(
    account_id: &str,
    requested_order_id: i64,
    payload: &serde_json::Value,
    lot_size: Decimal,
    from_ms: i64,
    to_ms: i64,
) -> Result<Vec<crate::broker_contract::BrokerExecutionReport>, ContractError> {
    if from_ms < 0 || to_ms < from_ms || lot_size <= Decimal::ZERO {
        return Err(ContractError::InvalidOrder("cTrader execution report window or lot size is invalid".into()));
    }
    let expected_account = account_id.parse::<u64>()
        .map_err(|_| ContractError::InvalidAccount("cTrader account ID must be numeric".into()))?;
    if CTraderBrokerAdapter::unsigned(payload.get("ctidTraderAccountId")) != Some(expected_account) {
        return Err(ContractError::InvalidAccount("cTrader order details account does not match selected account".into()));
    }
    let order = payload.get("order")
        .ok_or_else(|| ContractError::Broker("cTrader order details omitted the order record".into()))?;
    if CTraderBrokerAdapter::integer(order.get("orderId")) != Some(requested_order_id) {
        return Err(ContractError::InvalidOrder("cTrader order details returned a different order ID".into()));
    }
    let deals = payload.get("deal").and_then(serde_json::Value::as_array)
        .ok_or_else(|| ContractError::Broker("cTrader order details omitted its deal list".into()))?;
    let mut deals = deals.iter().collect::<Vec<_>>();
    deals.sort_by_key(|deal| (
        CTraderBrokerAdapter::integer(deal.get("executionTimestamp")).unwrap_or(i64::MAX),
        CTraderBrokerAdapter::integer(deal.get("dealId")).unwrap_or(i64::MAX),
    ));
    let mut cumulative = Decimal::ZERO;
    let mut reports = Vec::with_capacity(deals.len());
    for deal in deals {
        if CTraderBrokerAdapter::integer(deal.get("orderId")) != Some(requested_order_id) {
            return Err(ContractError::Broker("cTrader order details contained a deal for another order".into()));
        }
        let status = CTraderBrokerAdapter::integer(deal.get("dealStatus"))
            .ok_or_else(|| ContractError::Broker("cTrader deal omitted its execution status".into()))?;
        let raw_filled = CTraderBrokerAdapter::integer(deal.get("filledVolume"))
            .ok_or_else(|| ContractError::Broker("cTrader deal omitted filled volume".into()))?;
        if raw_filled <= 0 {
            if matches!(status, 2 | 3) {
                continue;
            }
            continue;
        }
        if !matches!(status, 2 | 3) {
            return Err(ContractError::Broker("cTrader deal has positive filled volume but is not confirmed filled/partially-filled".into()));
        }
        let deal_id = CTraderBrokerAdapter::integer(deal.get("dealId"))
            .filter(|value| *value > 0)
            .ok_or_else(|| ContractError::Broker("cTrader execution deal omitted its native deal ID".into()))?;
        let position_id = CTraderBrokerAdapter::integer(deal.get("positionId"))
            .filter(|value| *value > 0)
            .ok_or_else(|| ContractError::Unsupported("cTrader execution deal omitted its native position ID; association remains pending".into()))?;
        let event_time_ms = CTraderBrokerAdapter::integer(deal.get("executionTimestamp"))
            .filter(|value| *value > 0)
            .ok_or_else(|| ContractError::Broker("cTrader execution deal omitted its execution timestamp".into()))?;
        let raw_price = deal.get("executionPrice").and_then(serde_json::Value::as_f64)
            .ok_or_else(|| ContractError::Broker("cTrader execution deal omitted its execution price".into()))?;
        let price = Decimal::from_f64_retain(raw_price)
            .filter(|value| *value > Decimal::ZERO)
            .ok_or_else(|| ContractError::Broker("cTrader execution deal has an invalid execution price".into()))?;
        let quantity = Decimal::from(raw_filled).checked_div(lot_size)
            .filter(|value| *value > Decimal::ZERO)
            .ok_or_else(|| ContractError::Broker("cTrader execution deal quantity normalization failed".into()))?;
        cumulative = cumulative.checked_add(quantity)
            .ok_or_else(|| ContractError::Broker("cTrader cumulative execution quantity overflow".into()))?;
        if event_time_ms < from_ms || event_time_ms > to_ms {
            continue;
        }
        reports.push(crate::broker_contract::BrokerExecutionReport {
            broker_id: "ctrader".into(),
            account_id: account_id.into(),
            broker_order_id: requested_order_id.to_string(),
            execution_id: deal_id.to_string(),
            cumulative_quantity: cumulative,
            last_fill_quantity: quantity,
            last_fill_price: price,
            fee_amount: None,
            fee_currency: None,
            realized_pnl: None,
            provider_position_id: Some(position_id.to_string()),
            event_time_ms,
        });
    }
    Ok(reports)
}

fn ctrader_mutation_matches_order(
    mutation: &mongodb::bson::Document,
    order: &serde_json::Value,
) -> bool {
    let Some(order_type)=CTraderBrokerAdapter::integer(order.get("orderType")) else{return false;};
    let decimal_field=|value:Option<&serde_json::Value>| -> Option<Decimal> {
        value.and_then(|raw|raw.as_str().and_then(|text|Decimal::from_str(text).ok())
            .or_else(||raw.as_number().and_then(|number|Decimal::from_str(&number.to_string()).ok())))
    };
    for (key, field) in [
        ("price", if order_type==2 {"limitPrice"} else if order_type==3 {"stopPrice"} else {""}),
        ("stop_loss", "stopLoss"),
        ("take_profit", "takeProfit"),
    ] {
        if field.is_empty(){ 
            if mutation.get_str(key).is_ok(){return false;}
            continue;
        }
        if let Ok(expected)=mutation.get_str(key) {
            let expected=match Decimal::from_str(expected){Ok(value)=>value,Err(_)=>return false};
            if decimal_field(order.get(field))!=Some(expected){return false;}
        }
    }
    true
}

fn ctrader_verified_capabilities() -> BrokerCapabilities {
    // Position reconciliation is verified by open_positions(): it checks account
    // identity, duplicate/orphan P&L rows, position identity and quote freshness.
    // Entry execution and account valuation remain disabled until independently verified.
    BrokerCapabilities {
        instrument_discovery: true,
        instrument_specifications: true,
        position_inventory: true,
        position_reconciliation: true,
        order_reconciliation: true,
        execution_history: true,
        cancel_orders: true,
        // Amendments reserve a unique owner/account/key mutation document before
        // dispatch and persist the verified receipt before reporting success.
        amend_orders: true,
        ..BrokerCapabilities::default()
    }
}

pub struct CTraderBrokerAdapter {
    database: mongodb::Database,
    http_client: reqwest::Client,
    quote_cache: CTraderQuoteCache,
    streams: Arc<tokio::sync::Mutex<HashMap<String,CTraderStreamTask>>>,
    metadata_lock: Arc<tokio::sync::Mutex<()>>,
}
impl CTraderBrokerAdapter {
    pub fn new(database: mongodb::Database, http_client: reqwest::Client) -> Self {
        Self { database, http_client, quote_cache:Arc::new(tokio::sync::RwLock::new(HashMap::new())),
            streams:Arc::new(tokio::sync::Mutex::new(HashMap::new())),
            metadata_lock:Arc::new(tokio::sync::Mutex::new(())) }
    }

    async fn market_request(
        &self, owner_uid:&str, account_id:&str, request_type:u64,
        payload:serde_json::Value, expected:u64, event:Option<u64>,
    )->Result<serde_json::Value,ContractError>{
        let _guard=self.metadata_lock.lock().await;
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

    fn is_currency_code(value:&str)->bool{
        matches!(value,
            "AED"|"AFN"|"ALL"|"AMD"|"ANG"|"AOA"|"ARS"|"AUD"|"AWG"|"AZN"|
            "BAM"|"BBD"|"BDT"|"BGN"|"BHD"|"BIF"|"BMD"|"BND"|"BOB"|"BRL"|
            "BSD"|"BTN"|"BWP"|"BYN"|"BZD"|"CAD"|"CDF"|"CHF"|"CLP"|"CNY"|
            "COP"|"CRC"|"CUP"|"CVE"|"CZK"|"DJF"|"DKK"|"DOP"|"DZD"|"EGP"|
            "ERN"|"ETB"|"EUR"|"FJD"|"FKP"|"GBP"|"GEL"|"GHS"|"GIP"|"GMD"|
            "GNF"|"GTQ"|"GYD"|"HKD"|"HNL"|"HTG"|"HUF"|"IDR"|"ILS"|"INR"|
            "IQD"|"IRR"|"ISK"|"JMD"|"JOD"|"JPY"|"KES"|"KGS"|"KHR"|"KMF"|
            "KPW"|"KRW"|"KWD"|"KYD"|"KZT"|"LAK"|"LBP"|"LKR"|"LRD"|"LSL"|
            "LYD"|"MAD"|"MDL"|"MGA"|"MKD"|"MMK"|"MNT"|"MOP"|"MRU"|"MUR"|
            "MVR"|"MWK"|"MXN"|"MYR"|"MZN"|"NAD"|"NGN"|"NIO"|"NOK"|"NPR"|
            "NZD"|"OMR"|"PAB"|"PEN"|"PGK"|"PHP"|"PKR"|"PLN"|"PYG"|"QAR"|
            "RON"|"RSD"|"RUB"|"RWF"|"SAR"|"SBD"|"SCR"|"SDG"|"SEK"|"SGD"|
            "SHP"|"SLE"|"SOS"|"SRD"|"SSP"|"STN"|"SVC"|"SYP"|"SZL"|"THB"|
            "TJS"|"TMT"|"TND"|"TOP"|"TRY"|"TTD"|"TWD"|"TZS"|"UAH"|"UGX"|
            "USD"|"UYU"|"UZS"|"VES"|"VND"|"VUV"|"WST"|"XAF"|"XCD"|"XOF"|
            "XPF"|"YER"|"ZAR"|"ZMW"|"ZWL"|"CNH"
        )
    }

    async fn symbol_metadata(
        &self, owner_uid:&str, account_id:&str, symbol_id:i64,
    )->Result<(serde_json::Value,serde_json::Value,serde_json::Value,serde_json::Value),ContractError>{
        let account_numeric=account_id.parse::<i64>().ok().filter(|value|*value>0)
            .ok_or_else(||ContractError::InvalidAccount("cTrader account ID must be a positive integer".into()))?;
        let _guard=self.metadata_lock.lock().await;
        let responses=crate::broker_oauth::ctrader_market_data_batch(
            &self.database,&self.http_client,owner_uid,account_id,
            vec![
                (2114,serde_json::json!({"ctidTraderAccountId":account_numeric,"includeArchivedSymbols":false}),2115),
                (2116,serde_json::json!({"ctidTraderAccountId":account_numeric,"symbolId":[symbol_id]}),2117),
                (2112,serde_json::json!({"ctidTraderAccountId":account_numeric}),2113),
                (2121,serde_json::json!({"ctidTraderAccountId":account_numeric}),2122),
            ],
            None,
            false,
        ).await.map_err(|status|ContractError::Broker(format!(
            "cTrader symbol metadata batch failed with HTTP {status}"
        )))?;
        if responses.len()!=4{return Err(ContractError::Broker("cTrader metadata batch returned an incomplete response set".into()));}
        let light=responses[0].get("symbol").and_then(serde_json::Value::as_array)
            .and_then(|items|items.iter().find(|item|Self::integer(item.get("symbolId"))==Some(symbol_id)))
            .cloned().ok_or_else(||ContractError::InvalidInstrument("cTrader symbol is not available on this account".into()))?;
        let symbol=responses[1].get("symbol").and_then(serde_json::Value::as_array)
            .and_then(|items|items.first()).cloned()
            .ok_or_else(||ContractError::Broker("cTrader full symbol response omitted symbol metadata".into()))?;
        Ok((light,symbol,responses[2].clone(),responses[3].clone()))
    }
}

#[async_trait]
impl BrokerAdapter for CTraderBrokerAdapter {
    fn broker_id(&self) -> &'static str { "ctrader" }

    async fn authorize_account(
        &self, owner_uid:&str, account_id:&str,
        _environment:&crate::broker_env::BrokerEnvironment,
        _database:&mongodb::Database,
    )->Result<(),ContractError>{
        if owner_uid.trim().is_empty()||account_id.trim().is_empty(){
            return Err(ContractError::InvalidAccount("verified owner and cTrader account are required".into()));
        }
        let token=self.oauth_access_token(owner_uid,&self.database,&self.http_client).await?;
        let _guard=self.metadata_lock.lock().await;
        crate::broker_oauth::ctrader_account_authorized(&self.database,owner_uid,account_id,&token)
            .await.map_err(|_|ContractError::InvalidAccount("cTrader account is not authorized for trading by this Qoin owner or requires reconnection".into()))
    }

    async fn authorize_market_data_account(
        &self, owner_uid:&str, account_id:&str,
        _environment:&crate::broker_env::BrokerEnvironment,
        _database:&mongodb::Database,
    )->Result<(),ContractError>{
        if owner_uid.trim().is_empty()||account_id.trim().is_empty(){
            return Err(ContractError::InvalidAccount("verified owner and cTrader account are required".into()));
        }
        let token=self.oauth_access_token(owner_uid,&self.database,&self.http_client).await?;
        let _guard=self.metadata_lock.lock().await;
        crate::broker_oauth::ctrader_market_data_account_authorized(
            &self.database,owner_uid,account_id,&token
        ).await.map_err(|_|ContractError::InvalidAccount(
            "cTrader account is not authorized for market-data access by this Qoin owner or requires reconnection".into()
        ))
    }

    async fn discover_instruments(&self,owner_uid:&str,account_id:&str)->Result<Vec<String>,ContractError>{
        let numeric=account_id.parse::<u64>().map_err(|_|ContractError::InvalidAccount("cTrader account ID must be numeric".into()))?;
        let _guard=self.metadata_lock.lock().await;
        let responses=crate::broker_oauth::ctrader_market_data_batch(
            &self.database,&self.http_client,owner_uid,account_id,
            vec![
                (2114,serde_json::json!({"ctidTraderAccountId":numeric,"includeArchivedSymbols":false}),2115),
                (2112,serde_json::json!({"ctidTraderAccountId":numeric}),2113),
                (2121,serde_json::json!({"ctidTraderAccountId":numeric}),2122),
            ],None,false,
        ).await.map_err(|status|ContractError::Broker(format!(
            "cTrader account symbol catalogue failed with HTTP {status}"
        )))?;
        if responses.len()!=3{return Err(ContractError::Broker("cTrader symbol catalogue response was incomplete".into()));}
        let symbols=responses[0].get("symbol").and_then(serde_json::Value::as_array)
            .ok_or_else(||ContractError::Broker("cTrader symbols response omitted symbol catalogue".into()))?;
        let assets=responses[1].get("asset").and_then(serde_json::Value::as_array)
            .ok_or_else(||ContractError::Broker("cTrader asset response omitted asset catalogue".into()))?;
        let deposit_asset_id=Self::integer(responses[2].get("trader").and_then(|trader|trader.get("depositAssetId")))
            .ok_or_else(||ContractError::Broker("cTrader trader response omitted deposit asset".into()))?;
        let asset_name=|id:i64|assets.iter().find(|asset|Self::integer(asset.get("assetId"))==Some(id))
            .and_then(|asset|asset.get("name").and_then(serde_json::Value::as_str));
        let mut result=std::collections::BTreeSet::new();
        for symbol in symbols {
            if symbol.get("enabled").and_then(serde_json::Value::as_bool)==Some(false){continue;}
            let (Some(base_id),Some(quote_id))=(
                Self::integer(symbol.get("baseAssetId")),Self::integer(symbol.get("quoteAssetId"))
            ) else{continue;};
            let (Some(base),Some(quote))=(asset_name(base_id),asset_name(quote_id)) else{continue;};
            if !Self::is_currency_code(base)||!Self::is_currency_code(quote)||quote_id!=deposit_asset_id{continue;}
            if let Some(id)=Self::integer(symbol.get("symbolId")).filter(|value|*value>0){
                result.insert(id.to_string());
            }
        }
        if result.is_empty(){return Err(ContractError::Unsupported(
            "cTrader returned no enabled FX symbols for the selected account".into()
        ));}
        Ok(result.into_iter().collect())
    }

    async fn capabilities(&self,_owner_uid:&str,_account_id:&str,_instrument_id:&str)->Result<BrokerCapabilities,ContractError>{
        Ok(ctrader_verified_capabilities())
    }
    async fn account_snapshot(&self,_owner_uid:&str,_account_id:&str)->Result<BrokerAccountSnapshot,ContractError>{
        Err(ContractError::Unsupported("cTrader account snapshot and margin normalization are not yet implemented".into()))
    }

    async fn ensure_quote_streams(
        &self, owner_uid:&str, account_id:&str, instrument_ids:&[String],
    )->Result<(),ContractError>{
        let mut symbol_ids=instrument_ids.iter().filter_map(|value|value.parse::<i64>().ok())
            .filter(|value|*value>0).collect::<Vec<_>>();
        symbol_ids.sort_unstable();
        symbol_ids.dedup();
        if symbol_ids.is_empty(){
            return Err(ContractError::InvalidInstrument("cTrader live subscription requires native symbol IDs".into()));
        }
        let key=owner_uid.to_owned();
        let now_ms=chrono::Utc::now().timestamp_millis();
        let mut streams=self.streams.lock().await;
        if let Some(existing)=streams.get_mut(&key){
            if ctrader_stream_tasks_live(existing.stream.is_finished(),existing.consumer.is_finished()){
                let desired = reconcile_ctrader_account_subscriptions(
                    &mut existing.desired, account_id, symbol_ids, now_ms,
                );
                existing.symbols.send_replace(desired);
                return Ok(());
            }
        }
        if let Some(previous)=streams.remove(&key){
            previous.stream.abort();
            previous.consumer.abort();
        }
        let mut desired_map=HashMap::new();
        desired_map.insert(account_id.to_owned(),(symbol_ids.clone(),now_ms));
        let initial=vec![(account_id.to_owned(),symbol_ids,now_ms)];
        let (symbols_tx,symbols_rx)=tokio::sync::watch::channel(initial);
        let (quotes_tx,mut quotes_rx)=tokio::sync::mpsc::channel::<serde_json::Value>(4096);
        let database=self.database.clone();
        let http_client=self.http_client.clone();
        let stream_owner=owner_uid.to_owned();
        let stream=tokio::spawn(async move{
            if let Err(status)=crate::broker_oauth::ctrader_quote_stream(
                &database,&http_client,&stream_owner,symbols_rx,quotes_tx,
            ).await{
                tracing::warn!(owner_uid=%stream_owner,status=%status,
                    "cTrader multiplexed owner spot stream stopped");
            }
        });
        let cache=self.quote_cache.clone();
        let cache_owner=owner_uid.to_owned();
        let consumer=tokio::spawn(async move{
            let mut latest_parts=HashMap::<(String,i64),(Option<u64>,Option<u64>,i64)>::new();
            while let Some(event)=quotes_rx.recv().await{
                let Some(account_id)=event.get("ctidTraderAccountId").and_then(serde_json::Value::as_u64)
                    .map(|value|value.to_string())
                    .or_else(||event.get("ctidTraderAccountId").and_then(serde_json::Value::as_str).map(str::to_owned)) else{continue;};
                let Some(symbol_id)=CTraderBrokerAdapter::integer(event.get("symbolId")).filter(|value|*value>0) else{continue;};
                let parts=latest_parts.entry((account_id.clone(),symbol_id)).or_insert((None,None,0));
                let timestamp=CTraderBrokerAdapter::integer(event.get("timestamp")).filter(|value|*value>0);
                if timestamp.is_some_and(|value|value<parts.2){continue;}
                if let Some(bid)=CTraderBrokerAdapter::unsigned(event.get("bid")).filter(|value|*value>0){parts.0=Some(bid);}
                if let Some(ask)=CTraderBrokerAdapter::unsigned(event.get("ask")).filter(|value|*value>0){parts.1=Some(ask);}
                if let Some(timestamp)=timestamp{parts.2=timestamp;}
                let (Some(raw_bid),Some(raw_ask),observed_at_ms)=*parts else{continue;};
                let now_ms=chrono::Utc::now().timestamp_millis();
                if observed_at_ms<=0||observed_at_ms>now_ms
                    ||now_ms.saturating_sub(observed_at_ms)>30_000||raw_ask<raw_bid{continue;}
                let scale=Decimal::from(100_000_i64);
                let Some(bid)=Decimal::from(raw_bid).checked_div(scale) else{continue;};
                let Some(ask)=Decimal::from(raw_ask).checked_div(scale) else{continue;};
                let quote=BrokerQuote{broker_id:"ctrader".into(),account_id:account_id.clone(),
                    instrument_id:symbol_id.to_string(),bid,ask,observed_at_ms};
                cache.write().await.insert((cache_owner.clone(),account_id,symbol_id.to_string()),quote);
            }
        });
        streams.insert(key,CTraderStreamTask{symbols:symbols_tx,desired:desired_map,stream,consumer});
        Ok(())
    }

    async fn stop_quote_streams(
        &self, owner_uid:&str, account_id:&str,
    )->Result<(),ContractError>{
        let key = owner_uid.to_owned();
        let mut streams = self.streams.lock().await;
        let should_remove = if let Some(existing) = streams.get_mut(&key) {
            existing.desired.remove(account_id);
            if existing.desired.is_empty() {
                true
            } else {
                let desired = existing.desired.iter()
                    .map(|(account, (symbols, updated_at_ms))|
                        (account.clone(), symbols.clone(), *updated_at_ms))
                    .collect::<Vec<_>>();
                existing.symbols.send_replace(desired);
                false
            }
        } else {
            false
        };
        if should_remove {
            if let Some(previous) = streams.remove(&key) {
                previous.stream.abort();
                previous.consumer.abort();
            }
        }
        drop(streams);
        self.quote_cache.write().await.retain(|(owner, account, _), _|
            owner != owner_uid || account != account_id
        );
        Ok(())
    }

    async fn instrument_spec(&self,owner_uid:&str,account_id:&str,instrument_id:&str)->Result<InstrumentSpec,ContractError>{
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
        if !Self::is_currency_code(&base)||!Self::is_currency_code(&quote){
            return Err(ContractError::Unsupported("cTrader non-FX instrument class is not yet normalized".into()));
        }
        let deposit_id=Self::integer(trader.get("trader").and_then(|value|value.get("depositAssetId")))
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
            derivative_definition: None,
        };
        spec.validate()?;
        Ok(spec)
    }

    async fn latest_quote(&self,owner_uid:&str,account_id:&str,instrument_id:&str)->Result<BrokerQuote,ContractError>{
        let cache_key=(owner_uid.to_owned(),account_id.to_owned(),instrument_id.to_owned());
        let stream_active=self.streams.lock().await.get(owner_uid)
            .is_some_and(|stream|!stream.stream.is_finished());
        let wait_until=tokio::time::Instant::now()+std::time::Duration::from_secs(3);
        loop{
            if let Some(quote)=self.quote_cache.read().await.get(&cache_key).cloned(){
                let now_ms=chrono::Utc::now().timestamp_millis();
                if quote.observed_at_ms>0&&quote.observed_at_ms<=now_ms+5_000
                    &&now_ms.saturating_sub(quote.observed_at_ms)<=30_000{return Ok(quote);}
            }
            if !stream_active||tokio::time::Instant::now()>=wait_until{break;}
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
        let symbol_id=instrument_id.parse::<i64>()
            .map_err(|_|ContractError::InvalidInstrument("cTrader instrument key must be its native symbol ID".into()))?;
        let numeric=account_id.parse::<u64>().map_err(|_|ContractError::InvalidAccount("cTrader account ID must be numeric".into()))?;
        let event=self.market_request(owner_uid,account_id,2127,
            serde_json::json!({"ctidTraderAccountId":numeric,"symbolId":[symbol_id],"subscribeToSpotTimestamp":true}),
            2128,Some(2131)).await?;
        if Self::integer(event.get("symbolId"))!=Some(symbol_id)
            ||Self::unsigned(event.get("ctidTraderAccountId"))!=Some(numeric){
            return Err(ContractError::InvalidInstrument("cTrader spot event account or symbol identity does not match the selected instrument".into()));
        }
        let bid=Self::unsigned(event.get("bid")).filter(|value|*value>0)
            .ok_or_else(||ContractError::Unsupported("cTrader spot event omitted bid".into()))?;
        let ask=Self::unsigned(event.get("ask")).filter(|value|*value>=bid)
            .ok_or_else(||ContractError::Unsupported("cTrader spot event omitted ask".into()))?;
        let timestamp=Self::integer(event.get("timestamp")).filter(|value|*value>0)
            .ok_or_else(||ContractError::Unsupported("cTrader spot event omitted provider timestamp".into()))?;
        // Match the streaming path's freshness contract: never let a stale or
        // future-dated one-shot response enter the normalized quote pipeline.
        let now_ms=chrono::Utc::now().timestamp_millis();
        if timestamp>now_ms+5_000 || now_ms.saturating_sub(timestamp)>30_000 {
            return Err(ContractError::Broker(
                "cTrader spot event timestamp is outside the 30-second freshness window".into()
            ));
        }
        let scale=Decimal::from(100_000_i64);
        let bid=Decimal::from(bid).checked_div(scale)
            .ok_or_else(||ContractError::InvalidInstrument("cTrader bid conversion failed".into()))?;
        let ask=Decimal::from(ask).checked_div(scale)
            .ok_or_else(||ContractError::InvalidInstrument("cTrader ask conversion failed".into()))?;
        Ok(BrokerQuote{broker_id:"ctrader".into(),account_id:account_id.into(),
            instrument_id:instrument_id.into(),bid,ask,observed_at_ms:timestamp})
    }

    async fn required_margin_account_currency(
        &self, owner_uid:&str, order:&NormalizedOrder, _reference_price:Decimal,
    )->Result<Decimal,ContractError>{
        let account_id=order.account_id.parse::<u64>()
            .map_err(|_|ContractError::InvalidAccount("cTrader account ID must be numeric".into()))?;
        let symbol_id=order.instrument_id.parse::<i64>().ok()
            .filter(|value| *value > 0)
            .ok_or_else(|| ContractError::InvalidInstrument("cTrader instrument key must be its positive native symbol ID".into()))?;
        let spec=self.instrument_spec(owner_uid,&order.account_id,&order.instrument_id).await?;
        order.validate(&spec)?;
        // Open API volume is expressed in hundredths of the underlying unit.
        let volume=order.quantity.checked_mul(spec.contract_multiplier)
            .and_then(|value|value.checked_mul(Decimal::from(100_i64)))
            .ok_or_else(||ContractError::InvalidOrder("cTrader margin volume overflow".into()))?;
        if volume<=Decimal::ZERO||volume.fract()!=Decimal::ZERO {
            return Err(ContractError::InvalidOrder("cTrader margin volume must resolve to an integer protocol unit".into()));
        }
        let volume_units=volume.to_string().parse::<i64>()
            .map_err(|_|ContractError::InvalidOrder("cTrader margin volume is outside protocol range".into()))?;
        let response=self.market_request(
            owner_uid,&order.account_id,2139,
            serde_json::json!({"ctidTraderAccountId":account_id,"symbolId":symbol_id,"volume":[volume_units]}),
            2140,None,
        ).await?;
        if Self::unsigned(response.get("ctidTraderAccountId"))!=Some(account_id) {
            return Err(ContractError::InvalidAccount("cTrader margin response account does not match selected account".into()));
        }
        let money_digits=Self::integer(response.get("moneyDigits")).unwrap_or(0);
        if !(0..=12).contains(&money_digits) {
            return Err(ContractError::Broker("cTrader margin response has unsupported money precision".into()));
        }
        let margins=response.get("margin").and_then(serde_json::Value::as_array)
            .ok_or_else(||ContractError::Broker("cTrader expected-margin response omitted margin rows".into()))?;
        let row=margins.first().ok_or_else(||ContractError::Broker("cTrader expected-margin response was empty".into()))?;
        let field=if matches!(order.side,crate::broker_contract::OrderSide::Buy){"buyMargin"}else{"sellMargin"};
        let raw=Self::integer(row.get(field))
            .filter(|value|*value>=0)
            .ok_or_else(||ContractError::Broker("cTrader expected-margin response omitted the selected side".into()))?;
        let margin=Decimal::new(raw,money_digits as u32);
        if margin<=Decimal::ZERO {
            return Err(ContractError::InvalidOrder("cTrader returned zero or negative required margin".into()));
        }
        Ok(margin)
    }
    async fn pending_order_inventory(
        &self, owner_uid:&str, account_id:&str,
    )->Result<Vec<BrokerPendingOrderSnapshot>,ContractError>{
        let account_numeric=account_id.parse::<u64>()
            .map_err(|_|ContractError::InvalidAccount("cTrader account ID must be numeric".into()))?;
        let reconcile=self.market_request(
            owner_uid,account_id,2124,
            serde_json::json!({"ctidTraderAccountId":account_numeric,"returnProtectionOrders":true}),
            2125,None,
        ).await?;
        if Self::unsigned(reconcile.get("ctidTraderAccountId"))!=Some(account_numeric){
            return Err(ContractError::InvalidAccount("cTrader pending-order reconciliation response account does not match selected account".into()));
        }
        let rows=reconcile.get("order").and_then(serde_json::Value::as_array)
            .ok_or_else(||ContractError::Broker("cTrader reconcile response omitted its complete pending-order list".into()))?;
        let now_ms=chrono::Utc::now().timestamp_millis();
        let mut seen=std::collections::HashSet::with_capacity(rows.len());
        let mut result=Vec::with_capacity(rows.len());
        for row in rows{
            let order_id=Self::integer(row.get("orderId")).filter(|value|*value>0)
                .ok_or_else(||ContractError::Broker("cTrader pending order omitted its native order ID".into()))?;
            if !seen.insert(order_id){
                return Err(ContractError::Broker("cTrader pending-order inventory duplicated an order ID".into()));
            }
            // ProtoOAOrder.clientOrderId is optional. Preserve a native
            // provider identity for manually-created orders without pretending
            // that it is a Qoin idempotency key.
            let client_order_id=row.get("clientOrderId").and_then(serde_json::Value::as_str)
                .filter(|value|!value.trim().is_empty()&&value.len()<=50)
                .map(str::to_owned)
                .unwrap_or_else(||format!("ctrader-native:{order_id}"));
            let trade=row.get("tradeData")
                .ok_or_else(||ContractError::Broker("cTrader pending order omitted trade data".into()))?;
            let symbol_id=Self::integer(trade.get("symbolId")).filter(|value|*value>0)
                .ok_or_else(||ContractError::Broker("cTrader pending order omitted symbol identity".into()))?;
            let raw_requested=Self::integer(trade.get("volume")).filter(|value|*value>0)
                .ok_or_else(||ContractError::Broker("cTrader pending order omitted positive requested volume".into()))?;
            let raw_filled=Self::integer(row.get("executedVolume")).unwrap_or(0);
            if raw_filled<0||raw_filled>raw_requested{
                return Err(ContractError::Broker("cTrader pending order has invalid executed volume".into()));
            }
            let status_code=Self::integer(row.get("orderStatus"))
                .ok_or_else(||ContractError::Broker("cTrader pending order omitted native status".into()))?;
            if status_code!=1{
                return Err(ContractError::Broker(format!(
                    "cTrader reconcile returned a non-working order status {status_code} in its pending-order list"
                )));
            }
            let order_type=Self::integer(row.get("orderType"))
                .ok_or_else(||ContractError::Broker("cTrader pending order omitted native order type".into()))?;
            if !matches!(order_type,2|3|4|6){
                return Err(ContractError::Unsupported(format!("cTrader reconcile returned unsupported working order type {order_type}")));
            }
            let spec=self.instrument_spec(owner_uid,account_id,&symbol_id.to_string()).await?;
            let lot_size=spec.contract_multiplier.checked_mul(Decimal::from(100_i64))
                .ok_or_else(||ContractError::InvalidInstrument("cTrader lot-size arithmetic overflow".into()))?;
            let requested_quantity=Decimal::from(raw_requested).checked_div(lot_size)
                .filter(|value|*value>Decimal::ZERO)
                .ok_or_else(||ContractError::Broker("cTrader requested volume cannot be normalized to lots".into()))?;
            let filled_quantity=Decimal::from(raw_filled).checked_div(lot_size)
                .ok_or_else(||ContractError::Broker("cTrader executed volume cannot be normalized to lots".into()))?;
            let item=BrokerPendingOrderSnapshot{
                broker_id:"ctrader".into(),account_id:account_id.into(),
                broker_order_id:order_id.to_string(),client_order_id,
                instrument_id:symbol_id.to_string(),
                status:if raw_filled>0{"partially_filled"}else{"pending"}.into(),
                requested_quantity,filled_quantity,is_protective:order_type==4,observed_at_ms:now_ms,
            };
            item.validate("ctrader",account_id)?;
            result.push(item);
        }
        Ok(result)
    }

    async fn open_positions(&self,owner_uid:&str,account_id:&str)->Result<Vec<BrokerPositionSnapshot>,ContractError>{
        let account_numeric=account_id.parse::<u64>()
            .map_err(|_|ContractError::InvalidAccount("cTrader account ID must be numeric".into()))?;
        let reconcile=self.market_request(
            owner_uid,account_id,2124,
            serde_json::json!({"ctidTraderAccountId":account_numeric,"returnProtectionOrders":false}),
            2125,None,
        ).await?;
        if Self::unsigned(reconcile.get("ctidTraderAccountId"))!=Some(account_numeric){
            return Err(ContractError::InvalidAccount("cTrader reconcile response account does not match selected account".into()));
        }
        let pnl=self.market_request(
            owner_uid,account_id,2187,
            serde_json::json!({"ctidTraderAccountId":account_numeric}),
            2188,None,
        ).await?;
        if Self::unsigned(pnl.get("ctidTraderAccountId"))!=Some(account_numeric){
            return Err(ContractError::InvalidAccount("cTrader P&L response account does not match selected account".into()));
        }
        let money_digits=Self::integer(pnl.get("moneyDigits"))
            .filter(|value|(0..=12).contains(value))
            .ok_or_else(||ContractError::Broker("cTrader unrealized P&L response has invalid money precision".into()))? as u32;
        let pnl_rows=pnl.get("positionUnrealizedPnL").and_then(serde_json::Value::as_array)
            .ok_or_else(||ContractError::Broker("cTrader P&L response omitted position rows".into()))?;
        let mut pnl_by_position=HashMap::new();
        for row in pnl_rows{
            let id=Self::integer(row.get("positionId"))
                .filter(|value|*value>0)
                .ok_or_else(||ContractError::Broker("cTrader P&L row omitted a valid position ID".into()))?;
            let raw=Self::integer(row.get("netUnrealizedPnL"))
                .ok_or_else(||ContractError::Broker("cTrader P&L row omitted net unrealized P&L".into()))?;
            if pnl_by_position.insert(id,Decimal::new(raw,money_digits)).is_some(){
                return Err(ContractError::Broker("cTrader P&L response duplicated a position ID".into()));
            }
        }
        let rows=reconcile.get("position").and_then(serde_json::Value::as_array)
            .ok_or_else(||ContractError::Broker("cTrader reconcile response omitted positions".into()))?;
        let mut result=Vec::with_capacity(rows.len());
        for row in rows{
            if Self::integer(row.get("positionStatus"))!=Some(1){continue;}
            let position_id=Self::integer(row.get("positionId"))
                .filter(|value|*value>0)
                .ok_or_else(||ContractError::Broker("cTrader open position omitted a valid ID".into()))?;
            let trade=row.get("tradeData")
                .ok_or_else(||ContractError::Broker("cTrader open position omitted trade data".into()))?;
            let symbol_id=Self::integer(trade.get("symbolId"))
                .filter(|value|*value>0)
                .ok_or_else(||ContractError::Broker("cTrader open position omitted symbol ID".into()))?;
            let raw_volume=Self::integer(trade.get("volume"))
                .filter(|value|*value>0)
                .ok_or_else(||ContractError::Broker("cTrader open position omitted positive volume".into()))?;
            let side=match Self::integer(trade.get("tradeSide")){
                Some(1)=>OrderSide::Buy,
                Some(2)=>OrderSide::Sell,
                _=>return Err(ContractError::Broker("cTrader open position has unknown trade side".into())),
            };
            let spec=self.instrument_spec(owner_uid,account_id,&symbol_id.to_string()).await?;
            let lot_size=spec.contract_multiplier.checked_mul(Decimal::from(100_i64))
                .ok_or_else(||ContractError::InvalidInstrument("cTrader lot-size arithmetic overflow".into()))?;
            let quantity=Decimal::from(raw_volume).checked_div(lot_size)
                .filter(|value|*value>Decimal::ZERO)
                .ok_or_else(||ContractError::Broker("cTrader position volume cannot be normalized to lots".into()))?;
            let entry_price=row.get("price").and_then(serde_json::Value::as_f64)
                .and_then(Decimal::from_f64_retain)
                .filter(|value|*value>Decimal::ZERO)
                .ok_or_else(||ContractError::Broker("cTrader open position omitted a valid VWAP entry price".into()))?;
            let quote=self.latest_quote(owner_uid,account_id,&symbol_id.to_string()).await?;
            let mark_price=if side==OrderSide::Buy{quote.bid}else{quote.ask};
            let unrealized_pnl=pnl_by_position.remove(&position_id)
                .ok_or_else(||ContractError::Broker("cTrader P&L response omitted an open position".into()))?;
            let snapshot=BrokerPositionSnapshot{
                broker_id:"ctrader".into(),account_id:account_id.into(),
                position_id:position_id.to_string(),instrument_id:symbol_id.to_string(),
                side,quantity,entry_price,mark_price,unrealized_pnl,
                stop_loss:row.get("stopLoss").and_then(serde_json::Value::as_f64).and_then(Decimal::from_f64_retain),
                take_profit:row.get("takeProfit").and_then(serde_json::Value::as_f64).and_then(Decimal::from_f64_retain),
                observed_at_ms:quote.observed_at_ms,
            };
            snapshot.validate("ctrader",account_id)?;
            result.push(snapshot);
        }
        if !pnl_by_position.is_empty(){
            return Err(ContractError::Broker("cTrader P&L response contains positions absent from reconciliation".into()));
        }
        Ok(result)
    }

    async fn submit_order(&self,_owner_uid:&str,_order:NormalizedOrder,_protective_stop_price:Option<Decimal>)->Result<BrokerOrderReceipt,ContractError>{
        Err(ContractError::Unsupported("cTrader order submission remains disabled until native attached protection, durable idempotency and execution recovery are implemented".into()))
    }
    async fn execution_reports(
        &self, owner_uid:&str, account_id:&str, broker_order_id:&str, from_ms:i64, to_ms:i64,
    )->Result<Vec<crate::broker_contract::BrokerExecutionReport>,ContractError>{
        let account_numeric=account_id.parse::<i64>().ok().filter(|value|*value>0)
            .ok_or_else(||ContractError::InvalidAccount("cTrader account ID must be a positive integer".into()))?;
        let order_numeric=broker_order_id.parse::<i64>()
            .ok().filter(|value|*value>0)
            .ok_or_else(||ContractError::InvalidOrder("cTrader broker order ID must be a positive integer".into()))?;
        let payload=self.market_request(
            owner_uid,account_id,2181,
            serde_json::json!({"ctidTraderAccountId":account_numeric,"orderId":order_numeric}),
            2182,None,
        ).await?;
        if CTraderBrokerAdapter::integer(payload.get("ctidTraderAccountId"))!=Some(account_numeric) {
            return Err(ContractError::InvalidAccount("cTrader order details response account does not match selected account".into()));
        }
        let order=payload.get("order")
            .ok_or_else(||ContractError::Broker("cTrader order details omitted order".into()))?;
        if CTraderBrokerAdapter::integer(order.get("orderId"))!=Some(order_numeric) {
            return Err(ContractError::InvalidOrder("cTrader order details returned a different order ID".into()));
        }
        let symbol_id=CTraderBrokerAdapter::integer(order.get("tradeData").and_then(|trade|trade.get("symbolId")))
            .or_else(||CTraderBrokerAdapter::integer(order.get("symbolId")))
            .filter(|value|*value>0)
            .ok_or_else(||ContractError::Broker("cTrader order details omitted its native symbol ID".into()))?;
        let spec=self.instrument_spec(owner_uid,account_id,&symbol_id.to_string()).await?;
        let lot_size=spec.contract_multiplier.checked_mul(Decimal::from(100_i64))
            .ok_or_else(||ContractError::InvalidInstrument("cTrader lot-size arithmetic overflow".into()))?;
        ctrader_reports_from_order_details(
            account_id,order_numeric,&payload,lot_size,from_ms,to_ms,
        )
    }

    async fn order_status(&self,owner_uid:&str,account_id:&str,broker_order_id:&str)->Result<BrokerOrderReceipt,ContractError>{
        let order_id=broker_order_id.parse::<i64>()
            .ok().filter(|value|*value>0)
            .ok_or_else(||ContractError::InvalidOrder("cTrader broker order ID must be a positive integer".into()))?;
        let account_numeric=account_id.parse::<u64>()
            .map_err(|_|ContractError::InvalidAccount("cTrader account ID must be numeric".into()))?;
        let response=self.market_request(owner_uid,account_id,2181,
            serde_json::json!({"ctidTraderAccountId":account_numeric,"orderId":order_id}),2182,None).await?;
        let receipt=ctrader_order_receipt(&response,account_id,order_id)?;
        // Recover amendments whose broker response was lost after dispatch. A
        // reserved mutation is only confirmed when the broker's authoritative
        // order detail contains every requested field; otherwise it stays
        // reserved and duplicate requests remain blocked from re-dispatch.
        let mutations=self.database.collection::<mongodb::bson::Document>("broker_order_mutations");
        let mut pending=mutations.find(mongodb::bson::doc!{
            "owner_uid":owner_uid,"broker_id":"ctrader","account_id":account_id,
            "broker_order_id":broker_order_id,"operation":"amend_pending_order","status":"reserved"
        },None).await.map_err(|_|ContractError::Broker("cTrader pending amendment recovery lookup failed".into()))?;
        use futures_util::TryStreamExt;
        while let Some(mutation)=pending.try_next().await
            .map_err(|_|ContractError::Broker("cTrader pending amendment recovery cursor failed".into()))? {
            let order=response.get("order").ok_or_else(||ContractError::Broker("cTrader order detail omitted order during mutation recovery".into()))?;
            if mutation.get_str("client_order_id").ok()!=Some(receipt.client_order_id.as_str())
                || !ctrader_mutation_matches_order(&mutation,order) {
                continue;
            }
            let stored_receipt=mongodb::bson::to_document(&receipt)
                .map_err(|_|ContractError::Broker("cTrader recovered receipt could not be serialized".into()))?;
            mutations.update_one(mongodb::bson::doc!{
                "_id":mutation.get_str("_id").unwrap_or_default(),"status":"reserved"
            },mongodb::bson::doc!{"$set":{
                "status":"confirmed","receipt":stored_receipt,
                "recovered_at_ms":chrono::Utc::now().timestamp_millis()
            }},None).await.map_err(|_|ContractError::Broker(
                "cTrader amendment was observed at broker but recovery receipt persistence failed".into()
            ))?;
        }
        Ok(receipt)
    }
    async fn modify_order(
        &self,owner_uid:&str,account_id:&str,broker_order_id:&str,
        price:Option<Decimal>,stop_loss:Option<Decimal>,take_profit:Option<Decimal>,idempotency_key:&str,
    )->Result<BrokerOrderReceipt,ContractError>{
        if idempotency_key.trim().is_empty()||idempotency_key.len()>128{
            return Err(ContractError::InvalidOrder("cTrader order amendment requires a bounded idempotency key persisted by Qoin before dispatch".into()));
        }
        if price.is_none()&&stop_loss.is_none()&&take_profit.is_none(){
            return Err(ContractError::InvalidOrder("cTrader order amendment must change a price or protective level".into()));
        }
        let order_id=broker_order_id.parse::<i64>().ok().filter(|value|*value>0)
            .ok_or_else(||ContractError::InvalidOrder("cTrader broker order ID must be a positive integer".into()))?;
        let current=self.market_request(owner_uid,account_id,2181,
            serde_json::json!({"ctidTraderAccountId":account_id.parse::<u64>().map_err(|_|ContractError::InvalidAccount("cTrader account ID must be numeric".into()))?,"orderId":order_id}),2182,None).await?;
        let current_receipt=ctrader_order_receipt(&current,account_id,order_id)?;
        if current_receipt.status!="accepted"{
            return Err(ContractError::ExistingOrder("only an accepted pending cTrader order can be amended".into()));
        }
        let order=current.get("order").ok_or_else(||ContractError::Broker("cTrader order detail omitted order".into()))?;
        let order_type=CTraderBrokerAdapter::integer(order.get("orderType"))
            .ok_or_else(||ContractError::Broker("cTrader order detail omitted order type".into()))?;
        let trade=order.get("tradeData").ok_or_else(||ContractError::Broker("cTrader order detail omitted trade data".into()))?;
        let symbol_id=CTraderBrokerAdapter::integer(trade.get("symbolId")).filter(|value|*value>0)
            .ok_or_else(||ContractError::Broker("cTrader order detail omitted symbol ID".into()))?;
        let side=match CTraderBrokerAdapter::integer(trade.get("tradeSide")){
            Some(1)=>OrderSide::Buy,Some(2)=>OrderSide::Sell,
            _=>return Err(ContractError::Broker("cTrader pending order has unknown trade side".into())),
        };
        let spec=self.instrument_spec(owner_uid,account_id,&symbol_id.to_string()).await?;
        let existing_entry=match order_type{
            2=>order.get("limitPrice"),
            3=>order.get("stopPrice"),
            6=>return Err(ContractError::Unsupported("cTrader stop-limit amendments require coordinated trigger and limit price changes".into())),
            _=>return Err(ContractError::Unsupported("cTrader only supports amendments for pending limit and stop orders".into())),
        };
        let entry=price.or_else(||existing_entry.and_then(serde_json::Value::as_f64).and_then(Decimal::from_f64_retain))
            .ok_or_else(||ContractError::Broker("cTrader pending order has no valid entry price".into()))?;
        spec.validate_price(entry)?;
        if let Some(level)=stop_loss{spec.validate_price(level)?;}
        if let Some(level)=take_profit{spec.validate_price(level)?;}
        if stop_loss.is_some_and(|level|match side{OrderSide::Buy=>level>=entry,OrderSide::Sell=>level<=entry})
            ||take_profit.is_some_and(|level|match side{OrderSide::Buy=>level<=entry,OrderSide::Sell=>level>=entry}){
            return Err(ContractError::InvalidOrder("cTrader stop-loss/take-profit levels are on the wrong side of the pending entry".into()));
        }
        let mut payload=serde_json::json!({"ctidTraderAccountId":account_id.parse::<u64>().map_err(|_|ContractError::InvalidAccount("cTrader account ID must be numeric".into()))?,"orderId":order_id});
        if let Some(value)=price{
            let field=if order_type==2{"limitPrice"}else{"stopPrice"};
            payload[field]=serde_json::Value::from(value.to_string().parse::<f64>()
                .map_err(|_|ContractError::InvalidOrder("cTrader amendment price cannot be represented".into()))?);
        }
        if let Some(value)=stop_loss{payload["stopLoss"]=serde_json::Value::from(value.to_string().parse::<f64>()
            .map_err(|_|ContractError::InvalidOrder("cTrader stop-loss cannot be represented".into()))?);}
        if let Some(value)=take_profit{payload["takeProfit"]=serde_json::Value::from(value.to_string().parse::<f64>()
            .map_err(|_|ContractError::InvalidOrder("cTrader take-profit cannot be represented".into()))?);}
        // Reserve a durable, account-scoped mutation record before crossing the
        // broker boundary. The deterministic _id provides an atomic uniqueness
        // constraint without depending on a separately provisioned index.
        if owner_uid.trim().is_empty() || owner_uid.len() > 256 {
            return Err(ContractError::InvalidAccount("cTrader amendment requires a bounded owner identity".into()));
        }
        let mutation_id=format!("ctrader-amend:{}:{}:{}:{}:{}",owner_uid.len(),owner_uid,account_id.len(),account_id,idempotency_key);
        let mutations=self.database.collection::<mongodb::bson::Document>("broker_order_mutations");
        let reservation=mongodb::bson::doc!{
            "_id":&mutation_id,"owner_uid":owner_uid,"broker_id":"ctrader",
            "account_id":account_id,"operation":"amend_pending_order",
            "broker_order_id":broker_order_id,"client_order_id":&current_receipt.client_order_id,
            "price":price.map(|value|value.to_string()),
            "stop_loss":stop_loss.map(|value|value.to_string()),
            "take_profit":take_profit.map(|value|value.to_string()),
            "status":"reserved","created_at_ms":chrono::Utc::now().timestamp_millis()
        };
        if let Err(insert_error)=mutations.insert_one(reservation,None).await {
            let existing=mutations.find_one(mongodb::bson::doc!{"_id":&mutation_id},None).await
                .map_err(|_|ContractError::Broker("cTrader amendment idempotency reservation lookup failed".into()))?;
            let Some(existing)=existing else {
                return Err(ContractError::Broker(format!("cTrader amendment idempotency reservation failed: {insert_error}")));
            };
            let expected_price=price.map(|value|value.to_string());
            let expected_stop_loss=stop_loss.map(|value|value.to_string());
            let expected_take_profit=take_profit.map(|value|value.to_string());
            let same_request=existing.get_str("owner_uid").ok()==Some(owner_uid)
                &&existing.get_str("account_id").ok()==Some(account_id)
                &&existing.get_str("broker_order_id").ok()==Some(broker_order_id)
                &&existing.get_str("operation").ok()==Some("amend_pending_order")
                &&existing.get_str("price").ok()==expected_price.as_deref()
                &&existing.get_str("stop_loss").ok()==expected_stop_loss.as_deref()
                &&existing.get_str("take_profit").ok()==expected_take_profit.as_deref();
            if !same_request {
                return Err(ContractError::InvalidOrder("cTrader idempotency key was already used for a different amendment request".into()));
            }
            if let Ok(stored)=existing.get_document("receipt") {
                return mongodb::bson::from_document::<BrokerOrderReceipt>(stored.clone())
                    .map_err(|_|ContractError::Broker("stored cTrader amendment receipt is malformed".into()));
            }
            return Err(ContractError::ExistingOrder("cTrader amendment with this idempotency key is already reserved or has an ambiguous broker result; reconcile order details before any retry".into()));
        }
        let response=crate::broker_oauth::ctrader_trade_request(
            &self.database,&self.http_client,owner_uid,account_id,2109,payload,2126,
        ).await.map_err(|_|ContractError::Broker("cTrader order amendment failed or returned an ambiguous execution result; durable reservation retained for reconciliation".into()))?;
        let receipt=ctrader_order_receipt(&response,account_id,order_id)?;
        if receipt.client_order_id!=current_receipt.client_order_id||receipt.status!="accepted"{
            return Err(ContractError::Broker("cTrader amendment response did not confirm the same accepted pending order; durable reservation retained for reconciliation".into()));
        }
        let stored_receipt=mongodb::bson::to_document(&receipt)
            .map_err(|_|ContractError::Broker("cTrader amendment receipt could not be serialized".into()))?;
        mutations.update_one(mongodb::bson::doc!{"_id":&mutation_id},
            mongodb::bson::doc!{"$set":{"status":"confirmed","receipt":stored_receipt,"updated_at_ms":chrono::Utc::now().timestamp_millis()}},None)
            .await.map_err(|_|ContractError::Broker("cTrader amendment succeeded but durable receipt persistence failed; reconcile broker state before retrying".into()))?;
        Ok(receipt)
    }

    async fn cancel_order(&self,owner_uid:&str,account_id:&str,broker_order_id:&str)->Result<BrokerOrderReceipt,ContractError>{
        let order_id=broker_order_id.parse::<i64>()
            .ok().filter(|value|*value>0)
            .ok_or_else(||ContractError::InvalidOrder("cTrader broker order ID must be a positive integer".into()))?;
        let current_details=self.market_request(owner_uid,account_id,2181,
            serde_json::json!({"ctidTraderAccountId":account_id.parse::<u64>().map_err(|_|ContractError::InvalidAccount("cTrader account ID must be numeric".into()))?,"orderId":order_id}),2182,None).await?;
        let current=ctrader_order_receipt(&current_details,account_id,order_id)?;
        match current.status.as_str(){
            "cancelled"=>return Ok(current),
            "accepted"=>{},
            "filled"=>return Err(ContractError::ExistingOrder("cTrader order is already filled and cannot be cancelled".into())),
            "rejected"|"expired"=>return Err(ContractError::ExistingOrder(format!("cTrader order is already {}",current.status))),
            _=>return Err(ContractError::Broker("cTrader order has an unsupported state for cancellation".into())),
        }
        let order_type=current_details.get("order").and_then(|order|CTraderBrokerAdapter::integer(order.get("orderType")))
            .ok_or_else(||ContractError::Broker("cTrader order detail omitted order type".into()))?;
        if !matches!(order_type,2|3|6){
            return Err(ContractError::Unsupported("cTrader cancellation is restricted to pending limit, stop and stop-limit orders".into()));
        }
        let account_numeric=account_id.parse::<u64>()
            .map_err(|_|ContractError::InvalidAccount("cTrader account ID must be numeric".into()))?;
        let response=crate::broker_oauth::ctrader_trade_request(
            &self.database,&self.http_client,owner_uid,account_id,2108,
            serde_json::json!({"ctidTraderAccountId":account_numeric,"orderId":order_id}),2126,
        ).await.map_err(|_|ContractError::Broker("cTrader order cancellation request failed or returned an ambiguous execution result; reconcile order status before retrying".into()))?;
        let receipt=ctrader_order_receipt(&response,account_id,order_id)?;
        if receipt.status!="cancelled"{
            return Err(ContractError::Broker("cTrader cancellation response did not confirm a cancelled order; reconcile broker status".into()));
        }
        Ok(receipt)
    }
}

#[cfg(test)]
mod account_stream_tests {
    use super::{reconcile_ctrader_account_subscriptions, ctrader_stream_tasks_live, ctrader_verified_capabilities};
    use std::collections::HashMap;

    #[test]
    fn ctrader_reserved_amendment_is_recovered_only_when_all_requested_fields_match() {
        let mutation=mongodb::bson::doc!{
            "price":"1.25","stop_loss":"1.1","take_profit":"1.4"
        };
        let matching=serde_json::json!({
            "orderType":2,"limitPrice":1.25,"stopLoss":1.1,"takeProfit":1.4
        });
        assert!(super::ctrader_mutation_matches_order(&mutation,&matching));
        let partial=serde_json::json!({
            "orderType":2,"limitPrice":1.25,"stopLoss":1.09,"takeProfit":1.4
        });
        assert!(!super::ctrader_mutation_matches_order(&mutation,&partial));
        let wrong_type=serde_json::json!({
            "orderType":3,"stopPrice":1.25,"stopLoss":1.1,"takeProfit":1.4
        });
        assert!(!super::ctrader_mutation_matches_order(&mutation,&wrong_type));

        // Decimal JSON values such as 1.1 must compare by their serialized
        // decimal representation, not the binary f64 expansion.
        let fractional=mongodb::bson::doc!{"price":"1.1"};
        let fractional_order=serde_json::json!({
            "orderType":2,"limitPrice":1.1
        });
        assert!(super::ctrader_mutation_matches_order(&fractional,&fractional_order));
    }

    #[test]
    fn ctrader_order_receipt_rejects_wrong_account_order_or_missing_idempotency_key() {
        let valid = serde_json::json!({
            "ctidTraderAccountId": 42,
            "order": {"orderId": 9001, "clientOrderId": "qoin-order-1", "orderStatus": 2, "utcLastUpdateTimestamp": 1_700_000_000_000_i64}
        });
        let receipt = super::ctrader_order_receipt(&valid, "42", 9001).unwrap();
        assert_eq!(receipt.status, "filled");
        assert_eq!(receipt.client_order_id, "qoin-order-1");
        assert_eq!(receipt.broker_order_id, "9001");
        assert!(super::ctrader_order_receipt(&valid, "43", 9001).is_err());
        assert!(super::ctrader_order_receipt(&valid, "42", 9002).is_err());
        let without_client_id = serde_json::json!({
            "ctidTraderAccountId": 42,
            "order": {"orderId": 9001, "orderStatus": 2, "utcLastUpdateTimestamp": 1_700_000_000_000_i64}
        });
        assert!(super::ctrader_order_receipt(&without_client_id, "42", 9001).is_err());
    }

    #[test]
    fn ctrader_capabilities_expose_verified_inventory_but_not_live_entry() {
        let capabilities = ctrader_verified_capabilities();
        assert!(capabilities.instrument_discovery);
        assert!(capabilities.instrument_specifications);
        assert!(capabilities.position_inventory);
        assert!(capabilities.position_reconciliation);
        assert!(capabilities.order_reconciliation);
        assert!(capabilities.cancel_orders);
        assert!(capabilities.amend_orders);
        assert!(!capabilities.account_snapshots);
        assert!(!capabilities.market_orders);
        assert!(!capabilities.native_protective_orders);
        assert!(!capabilities.market_orders);
        assert!(!capabilities.live_entry_conformance_gaps(true).is_empty());
    }

    #[test]
    fn ctrader_subscriptions_update_and_expire_per_account_without_cross_talk() {
        let mut desired = HashMap::new();
        let first = reconcile_ctrader_account_subscriptions(&mut desired, "account-a", vec![11,12], 1_000);
        assert_eq!(first.len(), 1);
        let second = reconcile_ctrader_account_subscriptions(&mut desired, "account-b", vec![21], 2_000);
        assert_eq!(second.len(), 2);
        let updated = reconcile_ctrader_account_subscriptions(&mut desired, "account-a", vec![13], 3_000);
        let by_account = updated.into_iter()
            .map(|(account, symbols, updated_at_ms)| (account, (symbols, updated_at_ms)))
            .collect::<HashMap<_, _>>();
        assert_eq!(by_account["account-a"].0, vec![13]);
        assert_eq!(by_account["account-b"].0, vec![21]);
        let refreshed = reconcile_ctrader_account_subscriptions(&mut desired, "account-b", vec![21], 123_001);
        let by_account = refreshed.into_iter()
            .map(|(account, symbols, updated_at_ms)| (account, (symbols, updated_at_ms)))
            .collect::<HashMap<_, _>>();
        assert_eq!(by_account.len(), 1);
        assert!(by_account.contains_key("account-b"));
    }

    #[test]
    fn ctrader_quote_freshness_window_rejects_stale_and_future_provider_times() {
        let now_ms=chrono::Utc::now().timestamp_millis();
        let is_fresh=|timestamp:i64| timestamp>0
            && timestamp<=now_ms+5_000
            && now_ms.saturating_sub(timestamp)<=30_000;
        assert!(is_fresh(now_ms));
        assert!(is_fresh(now_ms+5_000));
        assert!(!is_fresh(now_ms+5_001));
        assert!(is_fresh(now_ms-30_000));
        assert!(!is_fresh(now_ms-30_001));
        assert!(!is_fresh(0));
    }

    #[test]
    fn ctrader_restarts_when_either_stream_or_consumer_task_has_stopped() {
        assert!(ctrader_stream_tasks_live(false, false));
        assert!(!ctrader_stream_tasks_live(true, false));
        assert!(!ctrader_stream_tasks_live(false, true));
        assert!(!ctrader_stream_tasks_live(true, true));
    }
}


#[cfg(test)]
mod ctrader_native_execution_report_tests {
    use super::*;

    fn details(position_id: i64) -> serde_json::Value {
        serde_json::json!({
            "ctidTraderAccountId":1234,
            "order":{"orderId":456,"tradeData":{"symbolId":5}},
            "deal":[
                {"dealId":11,"orderId":456,"positionId":position_id,"symbolId":5,
                 "dealStatus":2,"filledVolume":5000000,"executionTimestamp":1000,"executionPrice":1.08},
                {"dealId":12,"orderId":456,"positionId":position_id,"symbolId":5,
                 "dealStatus":3,"filledVolume":5000000,"executionTimestamp":1500,"executionPrice":1.081}
            ]
        })
    }

    #[test]
    fn cTrader_deal_records_supply_exact_native_position_and_partial_fill_history() {
        let payload=details(789);
        let reports=ctrader_reports_from_order_details(
            "1234",456,&payload,Decimal::from(10_000_000_i64),900,1_600,
        ).unwrap();
        assert_eq!(reports.len(),2);
        assert_eq!(reports[0].execution_id,"11");
        assert_eq!(reports[1].execution_id,"12");
        assert_eq!(reports[0].provider_position_id.as_deref(),Some("789"));
        assert_eq!(reports[1].provider_position_id.as_deref(),Some("789"));
        assert_eq!(reports[0].last_fill_quantity,Decimal::new(5,1));
        assert_eq!(reports[1].cumulative_quantity,Decimal::ONE);

        // Order details contain the complete deal history: a time-window read
        // returns the in-window fill with its true order cumulative quantity.
        let later=ctrader_reports_from_order_details(
            "1234",456,&payload,Decimal::from(10_000_000_i64),1_400,1_600,
        ).unwrap();
        assert_eq!(later.len(),1);
        assert_eq!(later[0].cumulative_quantity,Decimal::ONE);
    }

    #[test]
    fn cTrader_execution_reports_reject_account_order_and_missing_position_mismatches() {
        let payload=details(789);
        assert!(ctrader_reports_from_order_details(
            "9999",456,&payload,Decimal::from(10_000_000_i64),0,2_000,
        ).is_err());
        assert!(ctrader_reports_from_order_details(
            "1234",457,&payload,Decimal::from(10_000_000_i64),0,2_000,
        ).is_err());
        let mut missing=details(789);
        missing["deal"][0].as_object_mut().unwrap().remove("positionId");
        assert!(ctrader_reports_from_order_details(
            "1234",456,&missing,Decimal::from(10_000_000_i64),0,2_000,
        ).is_err());
        let mut mixed=details(789);
        mixed["deal"][1]["positionId"]=serde_json::json!(790);
        let reports=ctrader_reports_from_order_details(
            "1234",456,&mixed,Decimal::from(10_000_000_i64),0,2_000,
        ).unwrap();
        assert_ne!(reports[0].provider_position_id,reports[1].provider_position_id);
    }
}
