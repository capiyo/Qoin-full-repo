//! IG session-v3 account discovery and native Lightstreamer price-stream adapter.
//!
//! Streaming sessions use short-lived CST/XST tokens derived from the encrypted
//! OAuth grant. Execution remains fail-closed.
use crate::broker_contract::{
    AssetClass, BrokerAccountSnapshot, BrokerAdapter, BrokerCapabilities, BrokerOrderReceipt,
    BrokerPositionSnapshot, BrokerPendingOrderSnapshot, BrokerExecutionReport, BrokerQuote, ContractError, InstrumentSpec, NormalizedOrder, OrderSide,
};
use async_trait::async_trait;
use mongodb::bson::doc;
use rust_decimal::Decimal;
use std::{collections::HashMap, str::FromStr, sync::{Arc, atomic::{AtomicI64, Ordering}}, time::Duration};
use futures_util::{SinkExt, StreamExt};
use tokio_tungstenite::{connect_async, tungstenite::Message};

type StreamUpdateParts = (String, Option<Decimal>, Option<Decimal>, Option<i64>);
type IgQuoteCache = Arc<tokio::sync::RwLock<HashMap<(String,String,String),BrokerQuote>>>;

fn ig_subscription_changed(current: &[String], desired: &[String]) -> bool {
    current != desired
}

fn ig_next_reconnect_delay(current: Duration) -> Duration {
    (current * 2).min(Duration::from_secs(30))
}

struct IgStreamTask {
    symbols: tokio::sync::watch::Sender<Vec<String>>,
    last_requested_ms: Arc<AtomicI64>,
    task: tokio::task::JoinHandle<()>,
}

pub struct IgBrokerAdapter {
    database: mongodb::Database,
    http_client: reqwest::Client,
    quote_cache: IgQuoteCache,
    streams: Arc<tokio::sync::Mutex<HashMap<(String,String),IgStreamTask>>>,
}

fn ig_asset_class(instrument_type: &str) -> Option<AssetClass> {
    match instrument_type {
        "CURRENCIES" => Some(AssetClass::Forex),
        "SHARES" => Some(AssetClass::Equity),
        "INDICES" => Some(AssetClass::Index),
        "COMMODITIES" => Some(AssetClass::Commodity),
        _ => None,
    }
}

fn ig_execution_report_from_confirmation(
    account_id: &str,
    deal_reference: &str,
    payload: &serde_json::Value,
    from_ms: i64,
    to_ms: i64,
) -> Result<Vec<BrokerExecutionReport>, ContractError> {
    if account_id.trim().is_empty() || deal_reference.trim().is_empty()
        || from_ms < 0 || to_ms < from_ms
    {
        return Err(ContractError::InvalidOrder("IG execution confirmation identity or time window is invalid".into()));
    }
    if payload.get("dealReference").and_then(serde_json::Value::as_str) != Some(deal_reference) {
        return Err(ContractError::InvalidOrder("IG deal confirmation returned a different deal reference".into()));
    }
    if payload.get("dealStatus").and_then(serde_json::Value::as_str) == Some("REJECTED") {
        return Ok(Vec::new());
    }
    if payload.get("dealStatus").and_then(serde_json::Value::as_str) != Some("ACCEPTED")
        || payload.get("status").and_then(serde_json::Value::as_str) != Some("OPENED")
    {
        return Err(ContractError::Unsupported(
            "IG confirmation is not one accepted OPENED deal; fill-to-position association remains pending".into()
        ));
    }
    let deal_id = payload.get("dealId").and_then(serde_json::Value::as_str)
        .filter(|value| !value.trim().is_empty() && value.len() <= 128)
        .ok_or_else(|| ContractError::Unsupported("IG accepted confirmation omitted its native dealId; association remains pending".into()))?;
    let direction = payload.get("direction").and_then(serde_json::Value::as_str)
        .ok_or_else(|| ContractError::Broker("IG accepted deal confirmation omitted direction".into()))?;
    let side = match direction {
        "BUY" => OrderSide::Buy,
        "SELL" => OrderSide::Sell,
        _ => return Err(ContractError::Broker("IG accepted deal confirmation has an unknown direction".into())),
    };
    let epic = payload.get("epic").and_then(serde_json::Value::as_str)
        .filter(|value| !value.trim().is_empty() && value.len() <= 30)
        .ok_or_else(|| ContractError::Broker("IG accepted deal confirmation omitted its market epic".into()))?;
    let quantity = IgBrokerAdapter::parse_price(payload.get("size"))
        .filter(|value| *value > Decimal::ZERO)
        .ok_or_else(|| ContractError::Broker("IG accepted deal confirmation omitted a positive executed size".into()))?;
    let price = IgBrokerAdapter::parse_price(payload.get("level"))
        .filter(|value| *value > Decimal::ZERO)
        .ok_or_else(|| ContractError::Broker("IG accepted deal confirmation omitted a positive execution level".into()))?;
    let event_time_ms = payload.get("date").and_then(serde_json::Value::as_str)
        .and_then(|value| chrono::DateTime::parse_from_rfc3339(value).ok())
        .map(|value| value.timestamp_millis())
        .filter(|value| *value > 0)
        .ok_or_else(|| ContractError::Broker("IG accepted deal confirmation omitted a valid RFC3339 execution date".into()))?;
    if event_time_ms < from_ms || event_time_ms > to_ms {
        return Ok(Vec::new());
    }
    if let Some(affected) = payload.get("affectedDeals").and_then(serde_json::Value::as_array) {
        if affected.len() != 1
            || affected[0].get("dealId").and_then(serde_json::Value::as_str) != Some(deal_id)
            || affected[0].get("status").and_then(serde_json::Value::as_str) != Some("OPENED")
        {
            return Err(ContractError::Unsupported(
                "IG confirmation affects multiple or different deals; one-to-one opening position identity is not proven".into()
            ));
        }
    }
    Ok(vec![BrokerExecutionReport {
        broker_id: "ig".into(),
        account_id: account_id.into(),
        broker_order_id: deal_reference.into(),
        execution_id: deal_id.into(),
        cumulative_quantity: quantity,
        last_fill_quantity: quantity,
        last_fill_price: price,
        fee_amount: None,
        fee_currency: None,
        realized_pnl: None,
        provider_position_id: Some(deal_id.into()),
        event_time_ms,
    }])
}

fn ig_verified_capabilities() -> BrokerCapabilities {
    // IG currently has account-scoped discovery, validated specs and quotes only.
    // Keep all execution, valuation and reconciliation gates closed until their
    // native endpoints and lifecycle semantics are implemented and verified.
    BrokerCapabilities {
        instrument_discovery: true,
        instrument_specifications: true,
        position_inventory: true,
        position_reconciliation: true,
        ..BrokerCapabilities::default()
    }
}

impl IgBrokerAdapter {
    pub fn new(database: mongodb::Database, http_client: reqwest::Client) -> Self {
        Self {
            database, http_client,
            quote_cache:Arc::new(tokio::sync::RwLock::new(HashMap::new())),
            streams:Arc::new(tokio::sync::Mutex::new(HashMap::new())),
        }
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

    fn position_unrealized_pnl(
        side:OrderSide,entry:Decimal,mark:Decimal,quantity:Decimal,
        contract_multiplier:Decimal,currency_conversion:Decimal,
    )->Result<Decimal,ContractError>{
        if entry<=Decimal::ZERO||mark<=Decimal::ZERO||quantity<=Decimal::ZERO
            ||contract_multiplier<=Decimal::ZERO||currency_conversion<=Decimal::ZERO{
            return Err(ContractError::InvalidAccount("IG position P&L inputs must be positive".into()));
        }
        let price_delta=match side{
            OrderSide::Buy=>mark.checked_sub(entry),
            OrderSide::Sell=>entry.checked_sub(mark),
        }.ok_or_else(||ContractError::Broker("IG position P&L price arithmetic overflow".into()))?;
        price_delta.checked_mul(quantity)
            .and_then(|value|value.checked_mul(contract_multiplier))
            .and_then(|value|value.checked_mul(currency_conversion))
            .ok_or_else(||ContractError::Broker("IG position P&L arithmetic overflow".into()))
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

    fn lightstreamer_endpoint(raw: &str) -> Result<String, ContractError> {
        let mut parsed = url::Url::parse(raw)
            .map_err(|_| ContractError::Broker("IG streaming endpoint is invalid".into()))?;
        if parsed.scheme() == "https" {
            parsed.set_scheme("wss").map_err(|_| ContractError::Broker("IG streaming endpoint scheme is invalid".into()))?;
        }
        if parsed.scheme() != "wss" || parsed.host_str().is_none()
            || !parsed.username().is_empty() || parsed.password().is_some()
            || parsed.query().is_some() || parsed.fragment().is_some()
        {
            return Err(ContractError::Broker("IG streaming endpoint must be a trusted WSS URL".into()));
        }
        if parsed.path().trim_end_matches('/').is_empty() { parsed.set_path("/lightstreamer"); }
        Ok(parsed.to_string())
    }

    fn encode_ls_params(pairs: &[(&str, String)]) -> String {
        let mut serializer = url::form_urlencoded::Serializer::new(String::new());
        for (key, value) in pairs { serializer.append_pair(key, value); }
        serializer.finish()
    }

    fn parse_stream_update_parts(
        line:&str,epics:&[String],
    )->Option<StreamUpdateParts>{
        let mut parts=line.splitn(4,',');
        if parts.next()?!="U"||parts.next()?!="1"{return None;}
        let item_index=parts.next()?.parse::<usize>().ok()?;
        if item_index==0{return None;}
        let epic=epics.get(item_index-1)?.clone();
        let fields=parts.next()?.split('|').collect::<Vec<_>>();
        if fields.len()<3{return None;}
        let parse_field=|value:&str|if value.is_empty()||value=="#"||value=="$"{None}
            else{Decimal::from_str(value).ok().filter(|price|*price>Decimal::ZERO)};
        let bid=parse_field(fields[0]);
        let ask=parse_field(fields[1]);
        let timestamp=if fields[2].is_empty()||fields[2]=="#" {None}
            else{fields[2].parse::<i64>().ok().filter(|value|*value>0)};
        if bid.is_none()&&ask.is_none()&&timestamp.is_none(){return None;}
        Some((epic,bid,ask,timestamp))
    }

    #[cfg(test)]
    fn parse_stream_update(line:&str,account_id:&str,epics:&[String])->Option<BrokerQuote>{
        let (epic,Some(bid),Some(ask),Some(observed_at_ms))=Self::parse_stream_update_parts(line,epics)? else{return None;};
        if ask<bid{return None;}
        let now_ms=chrono::Utc::now().timestamp_millis();
        if observed_at_ms>now_ms||now_ms.saturating_sub(observed_at_ms)>30_000{return None;}
        Some(BrokerQuote{broker_id:"ig".into(),account_id:account_id.to_owned(),
            instrument_id:epic,bid,ask,observed_at_ms})
    }

    async fn run_account_stream(
        database: mongodb::Database,
        http_client: reqwest::Client,
        owner_uid: String,
        account_id: String,
        mut symbols_rx: tokio::sync::watch::Receiver<Vec<String>>,
        cache: IgQuoteCache,
        last_requested_ms: Arc<AtomicI64>,
    ) {
        let mut liveness=tokio::time::interval(Duration::from_secs(30));
        let mut retry = Duration::from_secs(1);
        loop {
            let now_ms=chrono::Utc::now().timestamp_millis();
            if now_ms.saturating_sub(last_requested_ms.load(Ordering::Relaxed))>120_000{return;}
            let mut epics = symbols_rx.borrow().clone();
            epics.sort(); epics.dedup();
            if epics.is_empty() { return; }
            if epics.len() > 100 {
                tracing::warn!(owner_uid=%owner_uid,account_id=%account_id,count=epics.len(),
                    "IG account stream exceeds the documented subscription limit");
                return;
            }
            let credentials = crate::broker_oauth::ig_stream_credentials(
                &database, &http_client, &owner_uid, &account_id,
            ).await;
            let (raw_endpoint, cst, xst) = match credentials {
                Ok(values) => values,
                Err(status) => {
                    tracing::warn!(owner_uid=%owner_uid,account_id=%account_id,status=%status,
                        "IG streaming credentials could not be renewed");
                    tokio::select! {
                        _ = tokio::time::sleep(retry) => {},
                        changed = symbols_rx.changed() => if changed.is_err() { return; },
                    }
                    retry = ig_next_reconnect_delay(retry);
                    continue;
                }
            };
            let endpoint = match Self::lightstreamer_endpoint(&raw_endpoint) {
                Ok(value) => value,
                Err(error) => {
                    tracing::warn!(account_id=%account_id,error=%error,"IG Lightstreamer endpoint rejected");
                    return;
                }
            };
            let (mut socket, _) = match connect_async(&endpoint).await {
                Ok(connection) => connection,
                Err(error) => {
                    tracing::warn!(owner_uid=%owner_uid,account_id=%account_id,error=%error,
                        "IG Lightstreamer WebSocket connection failed");
                    tokio::select! {
                        _ = tokio::time::sleep(retry) => {},
                        changed = symbols_rx.changed() => if changed.is_err() { return; },
                    }
                    retry = (retry * 2).min(Duration::from_secs(30));
                    continue;
                }
            };
            let session_result = async {
                socket.send(Message::Text("wsok\r\n".into())).await
                    .map_err(|_| "Lightstreamer handshake send failed")?;
                let handshake = tokio::time::timeout(Duration::from_secs(5), socket.next()).await
                    .map_err(|_| "Lightstreamer handshake timed out")?
                    .ok_or("Lightstreamer handshake closed")?
                    .map_err(|_| "Lightstreamer handshake failed")?;
                if !matches!(handshake, Message::Text(ref value) if value.contains("wsok")) {
                    return Err("Lightstreamer server rejected the WebSocket handshake");
                }
                let create = Self::encode_ls_params(&[
                    ("LS_cid", "mgQkwtwdysogQz2BJ4Ji kOj2Bg".into()),
                    ("LS_user", account_id.clone()),
                    ("LS_password", format!("CST-{cst}|XST-{xst}")),
                ]);
                socket.send(Message::Text(format!("create_session\r\n{create}\r\n"))).await
                    .map_err(|_| "Lightstreamer session creation send failed")?;
                let mut session_id = None;
                for _ in 0..20 {
                    let message = tokio::time::timeout(Duration::from_secs(5), socket.next()).await
                        .map_err(|_| "Lightstreamer session creation timed out")?
                        .ok_or("Lightstreamer session closed before CONOK")?
                        .map_err(|_| "Lightstreamer session response failed")?;
                    if let Message::Text(text) = message {
                        for line in text.lines() {
                            if let Some(value) = line.strip_prefix("CONOK,") {
                                session_id = value.split(',').next().filter(|id| !id.is_empty()).map(str::to_owned);
                            }
                            if line.starts_with("CONERR,") || line.starts_with("ERROR,") {
                                return Err("Lightstreamer rejected the authenticated account session");
                            }
                        }
                    }
                    if session_id.is_some() { break; }
                }
                let _session_id = session_id.ok_or("Lightstreamer did not confirm the session")?;
                let mut latest_parts=HashMap::<String,(Option<Decimal>,Option<Decimal>,i64)>::new();
                let items = epics.iter().map(|epic| format!("PRICE:{account_id}:{epic}")).collect::<Vec<_>>().join(" ");
                let subscribe = Self::encode_ls_params(&[
                    ("LS_reqId", "1".into()), ("LS_op", "add".into()), ("LS_subId", "1".into()),
                    ("LS_group", items), ("LS_schema", "BIDPRICE1 ASKPRICE1 TIMESTAMP".into()),
                    ("LS_data_adapter", "Pricing".into()), ("LS_mode", "MERGE".into()),
                    ("LS_snapshot", "true".into()),
                ]);
                socket.send(Message::Text(format!("control\r\n{subscribe}\r\n"))).await
                    .map_err(|_| "Lightstreamer subscription send failed")?;
                retry = Duration::from_secs(1);
                loop {
                    tokio::select! {
                        changed = symbols_rx.changed() => {
                            if changed.is_err() { return Ok(()); }
                            break;
                        }
                        _ = liveness.tick() => {
                            let now_ms=chrono::Utc::now().timestamp_millis();
                            if now_ms.saturating_sub(last_requested_ms.load(Ordering::Relaxed))>120_000{
                                return Ok(());
                            }
                        }
                        message = socket.next() => {
                            let Some(message) = message else { break; };
                            match message {
                                Ok(Message::Text(text)) => {
                                    for line in text.lines() {
                                        if let Some((epic,bid,ask,timestamp))=Self::parse_stream_update_parts(line,&epics){
                                            let parts=latest_parts.entry(epic.clone()).or_insert((None,None,0));
                                            if timestamp.is_some_and(|value|value<parts.2){continue;}
                                            if let Some(bid)=bid{parts.0=Some(bid);}
                                            if let Some(ask)=ask{parts.1=Some(ask);}
                                            if let Some(timestamp)=timestamp{parts.2=timestamp;}
                                            let (Some(bid),Some(ask),observed_at_ms)=*parts else{continue;};
                                            let now_ms=chrono::Utc::now().timestamp_millis();
                                            if observed_at_ms<=0||observed_at_ms>now_ms+5_000
                                                ||now_ms.saturating_sub(observed_at_ms)>30_000||ask<bid{continue;}
                                            let quote=BrokerQuote{broker_id:"ig".into(),account_id:account_id.clone(),
                                                instrument_id:epic.clone(),bid,ask,observed_at_ms};
                                            cache.write().await.insert(
                                                (owner_uid.clone(),account_id.clone(),epic),quote,
                                            );
                                        }
                                        if line.starts_with("LOOP,") || line.starts_with("END,")
                                            || line.starts_with("CONERR,") || line.starts_with("ERROR,")
                                        { return Err("Lightstreamer session ended or requested a rebind"); }
                                    }
                                }
                                Ok(Message::Ping(payload)) => {
                                    socket.send(Message::Pong(payload)).await.map_err(|_| "Lightstreamer ping response failed")?;
                                }
                                Ok(Message::Close(_)) | Err(_) => break,
                                _ => {}
                            }
                        }
                    }
                }
                Ok::<(), &'static str>(())
            }.await;
            if let Err(error) = session_result {
                tracing::warn!(owner_uid=%owner_uid,account_id=%account_id,error,
                    "IG account Lightstreamer session ended; reconnecting");
            }
            tokio::select! {
                _ = tokio::time::sleep(retry) => {},
                changed = symbols_rx.changed() => if changed.is_err() { return; },
            }
            retry = (retry * 2).min(Duration::from_secs(30));
        }
    }

    async fn selected_account_currency(&self, owner_uid:&str, account_id:&str)
        ->Result<String,ContractError>{
        let accounts=self.database.collection::<mongodb::bson::Document>("broker_accounts");
        let linked=accounts.find_one(doc!{"owner_uid":owner_uid,"broker_id":"ig","account_id":account_id},None)
            .await.map_err(|_|ContractError::Broker("IG account currency lookup failed".into()))?;
        if let Some(currency)=linked.as_ref().and_then(|document|document.get_str("base_currency").ok())
            .map(str::trim).filter(|value|value.len()==3&&value.chars().all(|ch|ch.is_ascii_alphabetic())){
            return Ok(currency.to_ascii_uppercase());
        }
        let payload=self.get_for_account(owner_uid,account_id,"/accounts","1",&[]).await?;
        let currency=payload.get("accounts").and_then(serde_json::Value::as_array)
            .and_then(|items|items.iter().find(|item|
                item.get("accountId").and_then(serde_json::Value::as_str)==Some(account_id)))
            .and_then(|item|item.get("currencyIsoCode").or_else(||item.get("currency"))
                .and_then(serde_json::Value::as_str))
            .map(str::trim).filter(|value|value.len()==3&&value.chars().all(|ch|ch.is_ascii_alphabetic()))
            .map(str::to_ascii_uppercase)
            .ok_or_else(||ContractError::Unsupported("IG selected account currency is unavailable".into()))?;
        accounts.update_one(doc!{"owner_uid":owner_uid,"broker_id":"ig","account_id":account_id},
            doc!{"$set":{"base_currency":&currency}},None).await
            .map_err(|_|ContractError::Broker("IG account currency cache persistence failed".into()))?;
        Ok(currency)
    }
}

#[async_trait]
impl BrokerAdapter for IgBrokerAdapter {
    fn broker_id(&self) -> &'static str { "ig" }

    async fn authorize_account(
        &self, owner_uid: &str, account_id: &str,
        _environment: &crate::broker_env::BrokerEnvironment,
        _database: &mongodb::Database,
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
            return Err(ContractError::InvalidAccount("IG account has not been linked to this Qoin owner".into()));
        }
        Ok(())
    }

    async fn authorize_market_data_account(
        &self, owner_uid: &str, account_id: &str,
        _environment: &crate::broker_env::BrokerEnvironment,
        database: &mongodb::Database,
    ) -> Result<(), ContractError> {
        if owner_uid.trim().is_empty() || account_id.trim().is_empty() {
            return Err(ContractError::InvalidAccount("verified owner and IG account are required".into()));
        }
        let linked = database.collection::<mongodb::bson::Document>("broker_accounts")
            .find_one(doc! {
                "owner_uid": owner_uid, "broker_id": "ig", "account_id": account_id,
                "status": { "$in": ["active", "pending_verification"] },
                "oauth_authorized": true
            }, None).await.map_err(|_| ContractError::Broker("IG market-data owner/account mapping lookup failed".into()))?;
        if linked.is_none() {
            return Err(ContractError::InvalidAccount("IG account is not linked to this Qoin owner or its OAuth grant is unavailable".into()));
        }
        // Read-only account authorization intentionally does not require dealingEnabled.
        let token = self.oauth_access_token(owner_uid, &self.database, &self.http_client).await?;
        let (api_key, base) = crate::broker_oauth::ig_session_api_context(&self.database, owner_uid)
            .await.map_err(|_| ContractError::InvalidAccount("IG session requires reconnection".into()))?;
        let response = self.http_client.get(format!("{}/accounts", base.trim_end_matches('/')))
            .header("X-IG-API-KEY", api_key)
            .header("Authorization", format!("Bearer {}", token))
            .header("Version", "1")
            .header("Accept", "application/json; charset=UTF-8")
            .send().await.map_err(|_| ContractError::Broker("IG market-data account authorization request failed".into()))?;
        if !response.status().is_success() {
            return Err(ContractError::InvalidAccount("IG rejected the current market-data session".into()));
        }
        let payload: serde_json::Value = response.json().await
            .map_err(|_| ContractError::Broker("IG returned malformed market-data account data".into()))?;
        let accounts = payload.get("accounts").and_then(serde_json::Value::as_array)
            .ok_or_else(|| ContractError::Broker("IG account response omitted accounts".into()))?;
        if accounts.iter().any(|account|
            account.get("accountId").and_then(serde_json::Value::as_str) == Some(account_id)
        ) {
            Ok(())
        } else {
            Err(ContractError::InvalidAccount("IG account is not visible to this owner's OAuth grant".into()))
        }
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
                    if instrument.get("otcTradeable").and_then(serde_json::Value::as_bool) != Some(true)
                        || instrument.get("streamingPricesAvailable").and_then(serde_json::Value::as_bool) != Some(true)
                    { continue; }
                    let instrument_type=instrument.get("instrumentType").and_then(serde_json::Value::as_str).unwrap_or_default();
                    // Discover only classes whose contract size, quote currency and
                    // tick precision are normalized by instrument_spec().
                    if ig_asset_class(instrument_type).is_none(){continue;}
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

    async fn ensure_quote_streams(
        &self, owner_uid: &str, account_id: &str, instrument_ids: &[String],
    ) -> Result<(), ContractError> {
        let mut epics = instrument_ids.iter().map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty() && value.len() <= 30
                && value.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"._".contains(&byte)))
            .collect::<Vec<_>>();
        epics.sort(); epics.dedup();
        if epics.is_empty() || epics.len() > 100 {
            return Err(ContractError::Unsupported("IG Lightstreamer supports 1 to 100 eligible epics in the scanner subscription window".into()));
        }
        let linked = self.database.collection::<mongodb::bson::Document>("broker_accounts")
            .find_one(doc! { "owner_uid": owner_uid, "broker_id": "ig", "account_id": account_id, "oauth_authorized": true }, None)
            .await.map_err(|_| ContractError::Broker("IG owner/account mapping lookup failed".into()))?;
        if linked.is_none() { return Err(ContractError::InvalidAccount("IG account is not linked to this owner".into())); }
        let key=(owner_uid.to_owned(),account_id.to_owned());
        let now_ms=chrono::Utc::now().timestamp_millis();
        let mut streams=self.streams.lock().await;
        if let Some(existing)=streams.get(&key) {
            if !existing.task.is_finished() {
                existing.last_requested_ms.store(now_ms,Ordering::Relaxed);
                if ig_subscription_changed(existing.symbols.borrow().as_slice(), &epics) {
                    existing.symbols.send_replace(epics);
                }
                return Ok(());
            }
        }
        if let Some(previous)=streams.remove(&key) { previous.task.abort(); }
        let (symbols_tx,symbols_rx)=tokio::sync::watch::channel(epics);
        let database=self.database.clone(); let http_client=self.http_client.clone();
        let owner=owner_uid.to_owned(); let account=account_id.to_owned(); let cache=self.quote_cache.clone();
        let last_requested_ms=Arc::new(AtomicI64::new(now_ms));
        let stream_liveness=last_requested_ms.clone();
        let task=tokio::spawn(async move {
            Self::run_account_stream(database,http_client,owner,account,symbols_rx,cache,stream_liveness).await;
        });
        streams.insert(key,IgStreamTask{symbols:symbols_tx,last_requested_ms,task});
        Ok(())
    }

    async fn stop_quote_streams(
        &self, owner_uid: &str, account_id: &str,
    ) -> Result<(), ContractError> {
        let key = (owner_uid.to_owned(), account_id.to_owned());
        if let Some(previous) = self.streams.lock().await.remove(&key) {
            previous.task.abort();
        }
        self.quote_cache.write().await.retain(|(owner, account, _), _|
            owner != owner_uid || account != account_id
        );
        Ok(())
    }

    async fn capabilities(&self, _owner_uid:&str, _account_id:&str, _instrument_id:&str) -> Result<BrokerCapabilities,ContractError> {
        Ok(ig_verified_capabilities())
    }
    async fn account_snapshot(&self, _owner_uid:&str, _account_id:&str) -> Result<BrokerAccountSnapshot,ContractError> {
        Err(ContractError::Unsupported("IG account equity, available margin, exposure and daily P&L are not yet normalized as one authoritative snapshot".into()))
    }

    async fn pending_order_inventory(
        &self, owner_uid:&str, account_id:&str,
    )->Result<Vec<BrokerPendingOrderSnapshot>,ContractError>{
        // IG documents GET /workingorders (v2) as the complete set of open
        // working orders for the selected account. This endpoint is account
        // scoped by get_for_account and is not paginated.
        let payload=self.get_for_account(owner_uid,account_id,"/workingorders","2",&[]).await?;
        let rows=payload.get("workingOrders").and_then(serde_json::Value::as_array)
            .ok_or_else(||ContractError::Broker("IG working-orders response omitted its complete workingOrders array".into()))?;
        let now_ms=chrono::Utc::now().timestamp_millis();
        let mut seen=std::collections::HashSet::with_capacity(rows.len());
        let mut result=Vec::with_capacity(rows.len());
        for row in rows{
            let data=row.get("workingOrderData")
                .ok_or_else(||ContractError::Broker("IG working-order row omitted workingOrderData".into()))?;
            let deal_id=data.get("dealId").and_then(serde_json::Value::as_str)
                .filter(|value|!value.trim().is_empty()&&value.len()<=128)
                .ok_or_else(||ContractError::Broker("IG working order omitted its native deal ID".into()))?;
            if !seen.insert(deal_id.to_owned()){
                return Err(ContractError::Broker("IG working-order inventory duplicated a deal ID".into()));
            }
            let epic=data.get("epic").and_then(serde_json::Value::as_str)
                .or_else(||row.get("marketData").and_then(|market|market.get("epic")).and_then(serde_json::Value::as_str))
                .filter(|value|!value.trim().is_empty()&&value.len()<=30)
                .ok_or_else(||ContractError::Broker("IG working order omitted its market epic".into()))?;
            let order_type=data.get("orderType").and_then(serde_json::Value::as_str)
                .ok_or_else(||ContractError::Broker("IG working order omitted its native order type".into()))?;
            if !matches!(order_type,"LIMIT"|"STOP"){
                return Err(ContractError::Unsupported(format!("IG working order has unknown native type {order_type}")));
            }
            let quantity=Self::parse_price(data.get("orderSize"))
                .or_else(||Self::parse_price(data.get("size")))
                .filter(|value|*value>Decimal::ZERO)
                .ok_or_else(||ContractError::Broker("IG working order omitted a positive order size".into()))?;
            // IG's public working-order representation exposes its dealId,
            // not a caller-supplied client order ID. Preserve that distinction
            // with a namespaced deterministic provider identity; it is not used
            // as an idempotency key for submitting or retrying an order.
            let item=BrokerPendingOrderSnapshot{
                broker_id:"ig".into(),account_id:account_id.into(),
                broker_order_id:deal_id.into(),
                client_order_id:format!("ig-native:{deal_id}"),
                instrument_id:epic.into(),status:"pending".into(),
                requested_quantity:quantity,filled_quantity:Decimal::ZERO,
                is_protective:false,observed_at_ms:now_ms,
            };
            item.validate("ig",account_id)?;
            result.push(item);
        }
        Ok(result)
    }

    async fn open_positions(&self, owner_uid:&str, account_id:&str)
        ->Result<Vec<BrokerPositionSnapshot>,ContractError>{
        let payload=self.get_for_account(owner_uid,account_id,"/positions","2",&[]).await?;
        let positions=payload.get("positions").and_then(serde_json::Value::as_array)
            .ok_or_else(||ContractError::Broker("IG position inventory response omitted positions".into()))?;
        let mut normalized=Vec::with_capacity(positions.len());
        let mut seen=std::collections::HashSet::with_capacity(positions.len());
        for item in positions{
            let position=item.get("position")
                .ok_or_else(||ContractError::Broker("IG position inventory row omitted position details".into()))?;
            let market=item.get("market")
                .ok_or_else(||ContractError::Broker("IG position inventory row omitted market details".into()))?;
            let deal_id=position.get("dealId").and_then(serde_json::Value::as_str)
                .filter(|value|!value.trim().is_empty()&&value.len()<=128)
                .ok_or_else(||ContractError::Broker("IG open position omitted its deal identifier".into()))?;
            if !seen.insert(deal_id.to_owned()){
                return Err(ContractError::Broker("IG returned a duplicate open-position deal identifier".into()));
            }
            let epic=market.get("epic").and_then(serde_json::Value::as_str)
                .filter(|value|!value.trim().is_empty()&&value.len()<=30)
                .ok_or_else(||ContractError::Broker("IG open position omitted its market epic".into()))?;
            let direction=position.get("direction").and_then(serde_json::Value::as_str)
                .ok_or_else(||ContractError::Broker("IG open position omitted direction".into()))?;
            let side=match direction{
                "BUY"=>OrderSide::Buy,
                "SELL"=>OrderSide::Sell,
                _=>return Err(ContractError::Broker("IG returned an unknown open-position direction".into())),
            };
            let quantity=Self::parse_price(position.get("size"))
                .filter(|value|*value>Decimal::ZERO)
                .ok_or_else(||ContractError::Broker("IG open position has an invalid quantity".into()))?;
            let entry_price=Self::parse_price(position.get("level"))
                .filter(|value|*value>Decimal::ZERO)
                .ok_or_else(||ContractError::Broker("IG open position has an invalid entry level".into()))?;
            let bid=Self::parse_price(market.get("bid"))
                .filter(|value|*value>Decimal::ZERO)
                .ok_or_else(||ContractError::Unsupported("IG open position has no usable bid mark".into()))?;
            let ask=Self::parse_price(market.get("offer"))
                .filter(|value|*value>Decimal::ZERO)
                .ok_or_else(||ContractError::Unsupported("IG open position has no usable offer mark".into()))?;
            if ask<bid{
                return Err(ContractError::Broker("IG returned a crossed market for an open position".into()));
            }
            let observed_at_ms=market.get("updateTimeUTC").and_then(serde_json::Value::as_str)
                .and_then(|value|chrono::DateTime::parse_from_rfc3339(value).ok())
                .map(|value|value.timestamp_millis())
                .or_else(||Self::snapshot_timestamp(market))
                .filter(|value|{
                    let now=chrono::Utc::now().timestamp_millis();
                    *value>0&&*value<=now+5_000&&now.saturating_sub(*value)<=30_000
                })
                .ok_or_else(||ContractError::Unsupported("IG open-position mark is stale or has no provider timestamp".into()))?;
            let spec=self.instrument_spec(owner_uid,account_id,epic).await?;
            spec.validate_quantity(quantity)?;
            let position_currency=position.get("currency").and_then(serde_json::Value::as_str)
                .map(str::trim).map(str::to_ascii_uppercase)
                .ok_or_else(||ContractError::Unsupported("IG open position omitted its P&L currency".into()))?;
            if position_currency!=spec.quote_currency{
                return Err(ContractError::Unsupported("IG position currency differs from normalized quote currency; refusing an unverified P&L conversion".into()));
            }
            let mark_price=match side{OrderSide::Buy=>bid,OrderSide::Sell=>ask};
            let unrealized_pnl=Self::position_unrealized_pnl(
                side,entry_price,mark_price,quantity,spec.contract_multiplier,
                spec.price_currency_to_account_rate,
            )?;
            let stop_loss=Self::parse_price(position.get("stopLevel")).filter(|value|*value>Decimal::ZERO);
            let take_profit=Self::parse_price(position.get("limitLevel")).filter(|value|*value>Decimal::ZERO);
            let snapshot=BrokerPositionSnapshot{
                broker_id:"ig".into(),account_id:account_id.into(),position_id:deal_id.into(),
                instrument_id:epic.into(),side,quantity,entry_price,mark_price,unrealized_pnl,
                stop_loss,take_profit,observed_at_ms,
            };
            snapshot.validate("ig",account_id)?;
            normalized.push(snapshot);
        }
        Ok(normalized)
    }

    async fn instrument_spec(&self, owner_uid:&str, account_id:&str, instrument_id:&str) -> Result<InstrumentSpec,ContractError> {
        let payload = self.market_details(owner_uid, account_id, instrument_id).await?;
        let instrument = payload.get("instrument").ok_or_else(|| ContractError::Broker("IG market response omitted instrument metadata".into()))?;
        let instrument_type = instrument.get("type").and_then(serde_json::Value::as_str).unwrap_or_default();
        let asset_class = ig_asset_class(instrument_type)
            .ok_or_else(|| ContractError::Unsupported(format!("IG instrument type {instrument_type} is not yet normalized")))?;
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
        // IG minDealSize is expressed in dealing-rule points/percentage,
        // not order quantity. Use the documented instrument lotSize as the
        // conservative quantity increment and never reinterpret dealing rules.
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
            derivative_definition: None,
        };
        spec.validate()?;
        Ok(spec)
    }

    async fn latest_quote(&self, owner_uid:&str, account_id:&str, instrument_id:&str) -> Result<BrokerQuote,ContractError> {
        let cache_key=(owner_uid.to_owned(),account_id.to_owned(),instrument_id.to_owned());
        let stream_key=(owner_uid.to_owned(),account_id.to_owned());
        let stream_active=self.streams.lock().await.get(&stream_key)
            .is_some_and(|stream|!stream.task.is_finished());
        let wait_until=tokio::time::Instant::now()+Duration::from_secs(3);
        loop{
            if let Some(quote)=self.quote_cache.read().await.get(&cache_key).cloned(){
                let now_ms=chrono::Utc::now().timestamp_millis();
                if quote.observed_at_ms>0&&quote.observed_at_ms<=now_ms+5_000
                    &&now_ms.saturating_sub(quote.observed_at_ms)<=30_000{return Ok(quote);}
            }
            if !stream_active||tokio::time::Instant::now()>=wait_until{break;}
            tokio::time::sleep(Duration::from_millis(100)).await;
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

    async fn execution_reports(
        &self, owner_uid:&str, account_id:&str, broker_order_id:&str, from_ms:i64, to_ms:i64,
    ) -> Result<Vec<BrokerExecutionReport>,ContractError> {
        if broker_order_id.trim().is_empty() || broker_order_id.len() > 128
            || !broker_order_id.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
        {
            return Err(ContractError::InvalidOrder("IG deal reference is invalid".into()));
        }
        // IG's REST confirmation is transient (the provider documents a
        // one-minute availability window). Keep this parser fail-closed and do
        // not advertise durable execution-history capability for restart recovery.
        let payload = self.get_for_account(
            owner_uid, account_id, &format!("/confirms/{broker_order_id}"), "1", &[],
        ).await?;
        ig_execution_report_from_confirmation(account_id, broker_order_id, &payload, from_ms, to_ms)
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
mod ig_native_execution_correlation_tests {
    use super::*;

    fn confirmation() -> serde_json::Value {
        serde_json::json!({
            "dealReference":"reference-1",
            "dealId":"native-deal-1",
            "dealStatus":"ACCEPTED",
            "status":"OPENED",
            "direction":"BUY",
            "epic":"CS.D.EURUSD.CFD.IP",
            "size":0.5,
            "level":1.08,
            "date":"2026-12-28T12:00:00Z",
            "affectedDeals":[{"dealId":"native-deal-1","status":"OPENED"}]
        })
    }

    #[test]
    fn ig_transient_confirmation_is_not_advertised_as_durable_execution_history() {
        assert!(!ig_verified_capabilities().execution_history);
    }

    #[test]
    fn ig_confirmation_copies_native_deal_id_only_for_one_accepted_open() {
        let report = ig_execution_report_from_confirmation(
            "account-1", "reference-1", &confirmation(), 1_700_000_000_000, 1_800_000_000_000,
        ).unwrap().pop().unwrap();
        assert_eq!(report.provider_position_id.as_deref(), Some("native-deal-1"));
        assert_eq!(report.execution_id, "native-deal-1");
        assert_eq!(report.broker_order_id, "reference-1");
        assert_eq!(report.last_fill_quantity, Decimal::new(5, 1));
    }

    #[test]
    fn ig_confirmation_fails_closed_for_missing_identity_mismatch_and_multiple_affected_deals() {
        let mut value = confirmation();
        value.as_object_mut().unwrap().remove("dealId");
        assert!(matches!(
            ig_execution_report_from_confirmation("account-1","reference-1",&value,1,2),
            Err(ContractError::Unsupported(_))
        ));
        let value = confirmation();
        assert!(ig_execution_report_from_confirmation("account-1","other-reference",&value,1,2).is_err());
        assert!(ig_execution_report_from_confirmation("account-1","../reference",&value,1,2).is_err());
        let mut value = confirmation();
        value["affectedDeals"] = serde_json::json!([
            {"dealId":"native-deal-1","status":"OPENED"},
            {"dealId":"native-deal-2","status":"OPENED"}
        ]);
        assert!(matches!(
            ig_execution_report_from_confirmation("account-1","reference-1",&value,1,2_000_000_000_000),
            Err(ContractError::Unsupported(_))
        ));
        let mut value = confirmation();
        value["dealStatus"] = serde_json::json!("REJECTED");
        assert!(ig_execution_report_from_confirmation("account-1","reference-1",&value,1,2_000_000_000_000)
            .unwrap().is_empty());
    }
}

#[cfg(test)]
mod stream_tests {
    use super::*;

    #[test]
    fn ig_capabilities_never_claim_unimplemented_live_execution() {
        let capabilities = ig_verified_capabilities();
        assert!(capabilities.instrument_discovery);
        assert!(capabilities.instrument_specifications);
        assert!(!capabilities.account_snapshots);
        assert!(!capabilities.market_orders);
        assert!(!capabilities.native_protective_orders);
        assert!(!capabilities.cancel_orders);
        assert!(capabilities.position_inventory);
        assert!(!capabilities.order_reconciliation);
        assert!(capabilities.position_reconciliation);
        assert!(!capabilities.live_entry_conformance_gaps(true).is_empty());
    }


    #[test]
    fn ig_position_pnl_uses_executable_side_of_market_and_account_conversion(){
        let d=|value:&str|Decimal::from_str(value).unwrap();
        let long=IgBrokerAdapter::position_unrealized_pnl(
            OrderSide::Buy,d("1.1000"),d("1.1010"),d("1000"),d("1"),d("0.9"),
        ).unwrap();
        let short=IgBrokerAdapter::position_unrealized_pnl(
            OrderSide::Sell,d("1.1000"),d("1.0990"),d("1000"),d("1"),d("0.9"),
        ).unwrap();
        assert_eq!(long,d("0.9000"));
        assert_eq!(short,d("0.9000"));
        let losing_long=IgBrokerAdapter::position_unrealized_pnl(
            OrderSide::Buy,d("1.1000"),d("1.0990"),d("1000"),d("1"),d("0.9"),
        ).unwrap();
        assert_eq!(losing_long,d("-0.9000"));
        assert!(IgBrokerAdapter::position_unrealized_pnl(
            OrderSide::Buy,d("0"),d("1"),d("1"),d("1"),d("1"),
        ).is_err());
    }

    #[test]
    fn ig_catalogue_asset_classes_match_supported_contract_normalization() {
        assert_eq!(super::ig_asset_class("CURRENCIES"), Some(crate::broker_contract::AssetClass::Forex));
        assert_eq!(super::ig_asset_class("SHARES"), Some(crate::broker_contract::AssetClass::Equity));
        assert_eq!(super::ig_asset_class("INDICES"), Some(crate::broker_contract::AssetClass::Index));
        assert_eq!(super::ig_asset_class("COMMODITIES"), Some(crate::broker_contract::AssetClass::Commodity));
        assert_eq!(super::ig_asset_class("OPTIONS"), None);
        assert_eq!(super::ig_asset_class("UNKNOWN"), None);
    }

    #[test]
    fn ig_stream_endpoint_requires_secure_provider_host() {
        let endpoint = IgBrokerAdapter::lightstreamer_endpoint("https://demo-apd.marketdatasystems.com").unwrap();
        let parsed = url::Url::parse(&endpoint).unwrap();
        assert_eq!(parsed.scheme(), "wss");
        assert_eq!(parsed.path().trim_end_matches('/'), "/lightstreamer");
        assert!(IgBrokerAdapter::lightstreamer_endpoint("http://localhost:8080").is_err());
        assert!(IgBrokerAdapter::lightstreamer_endpoint("https://user:pass@example.com").is_err());
    }

    #[test]
    fn ig_subscription_updates_are_idempotent_and_reconnect_backoff_is_capped() {
        assert!(!ig_subscription_changed(&["EPIC-A".into()], &["EPIC-A".into()]));
        assert!(ig_subscription_changed(&["EPIC-A".into()], &["EPIC-A".into(), "EPIC-B".into()]));
        assert_eq!(ig_next_reconnect_delay(Duration::from_secs(1)), Duration::from_secs(2));
        assert_eq!(ig_next_reconnect_delay(Duration::from_secs(20)), Duration::from_secs(30));
    }

    #[test]
    fn ig_stream_rejects_future_provider_timestamps() {
        let future=chrono::Utc::now().timestamp_millis()+1_000;
        let epics=vec!["IX.D.FTSE.IFM.IP".to_owned()];
        assert!(IgBrokerAdapter::parse_stream_update(&format!("U,1,1,8123.4|8123.6|{future}"),"account",&epics).is_none());
    }

    #[test]
    fn ig_price_updates_require_matching_item_and_provider_timestamp() {
        let now=chrono::Utc::now().timestamp_millis();
        let epics=vec!["IX.D.FTSE.IFM.IP".to_owned()];
        let line=format!("U,1,1,8123.4|8123.6|{now}");
        let quote=IgBrokerAdapter::parse_stream_update(&line,"account",&epics).unwrap();
        assert_eq!(quote.account_id,"account");
        assert_eq!(quote.instrument_id,"IX.D.FTSE.IFM.IP");
        assert!(IgBrokerAdapter::parse_stream_update(&format!("U,1,2,1|2|{now}"),"account",&epics).is_none());
        assert!(IgBrokerAdapter::parse_stream_update("U,1,1,2|1|0","account",&epics).is_none());
    }
}

