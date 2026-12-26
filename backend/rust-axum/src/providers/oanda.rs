//! Owner-scoped, read-only OANDA v20 market-data adapter.
//! This adapter deliberately exposes no order, funding, withdrawal or position authority.
use crate::broker_contract::{
    BrokerCapabilities, AssetClass, BrokerAdapter, BrokerOrderReceipt, BrokerQuote, ContractError,
    InstrumentSpec, NormalizedOrder,
};
use crate::broker_credentials::load_user_credentials;
use crate::broker_env::BrokerEnvironment;
use async_trait::async_trait;
use mongodb::{bson::{doc, Document}, Database};
use reqwest::Client;
use rust_decimal::Decimal;
use zeroize::Zeroizing;
use serde_json::Value;
use std::{collections::HashMap, str::FromStr, sync::Arc, time::Duration};
use tokio::sync::RwLock;

struct OandaSession {
    owner_uid: String,
    token: Zeroizing<String>,
    base_url: String,
    account_id: String,
    account_currency: String,
}

#[derive(Clone)]
struct OandaQuoteSnapshot {
    bid: Decimal,
    ask: Decimal,
    observed_at_ms: i64,
    quote_to_account_rate: Option<Decimal>,
}

type OandaCacheKey = (String, String, String);

pub struct OandaBrokerAdapter {
    database: Database,
    http_client: Client,
    instruments: Arc<RwLock<HashMap<OandaCacheKey, (Value, i64)>>>,
    quotes: Arc<RwLock<HashMap<OandaCacheKey, OandaQuoteSnapshot>>>,
}

impl OandaBrokerAdapter {
    pub fn new(database: Database) -> Result<Self, ContractError> {
        let http_client = Client::builder()
            .https_only(true)
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(10))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|_| ContractError::Broker("secure OANDA HTTP client could not be initialized".into()))?;
        Ok(Self {
            database,
            http_client,
            instruments: Arc::new(RwLock::new(HashMap::new())),
            quotes: Arc::new(RwLock::new(HashMap::new())),
        })
    }

    fn base_url(environment: &str) -> Result<&'static str, ContractError> {
        match environment.trim().to_ascii_lowercase().as_str() {
            "practice" => Ok("https://api-fxpractice.oanda.com"),
            "live" => Ok("https://api-fxtrade.oanda.com"),
            _ => Err(ContractError::InvalidAccount("OANDA environment must be practice or live".into())),
        }
    }

    async fn credentials(
        &self, owner_uid: &str, account_id: &str,
    ) -> Result<(Zeroizing<String>, String), ContractError> {
        if owner_uid.trim().is_empty() || account_id.trim().is_empty() {
            return Err(ContractError::InvalidAccount("OANDA owner and account identity are required".into()));
        }
        let credentials = load_user_credentials(&self.database, owner_uid, "oanda", account_id)
            .await.map_err(ContractError::InvalidAccount)?;
        if credentials.account_id != account_id || credentials.api_token.trim().len() < 16 {
            return Err(ContractError::InvalidAccount("OANDA token or account identity is invalid".into()));
        }
        let base = Self::base_url(&credentials.environment)?;
        Ok((Zeroizing::new(credentials.api_token.clone()), base.to_owned()))
    }

    async fn session(
        &self, owner_uid: &str, account_id: &str,
    ) -> Result<OandaSession, ContractError> {
        let (token, base_url) = self.credentials(owner_uid, account_id).await?;
        let mapping = self.database.collection::<Document>("broker_accounts").find_one(doc! {
            "owner_uid": owner_uid,
            "broker_id": "oanda",
            "account_id": account_id,
            "status": { "$in": ["active", "pending_verification"] }
        }, None).await.map_err(|_| ContractError::Broker("OANDA owner/account mapping lookup failed".into()))?
            .ok_or_else(|| ContractError::InvalidAccount("OANDA account is not linked to this owner".into()))?;
        let account_currency = mapping.get_str("account_currency")
            .or_else(|_| mapping.get_str("currency"))
            .or_else(|_| mapping.get_str("base_currency"))
            .map(str::to_ascii_uppercase)
            .map_err(|_| ContractError::InvalidAccount("OANDA account currency has not been verified".into()))?;
        if account_currency.len() < 3 || account_currency.len() > 12
            || !account_currency.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
            return Err(ContractError::InvalidAccount("OANDA account currency is invalid".into()));
        }
        Ok(OandaSession { owner_uid: owner_uid.to_owned(), token, base_url, account_id: account_id.to_owned(), account_currency })
    }

    async fn get_json(
        &self, session: &OandaSession, path: &str,
    ) -> Result<Value, ContractError> {
        if !path.starts_with("/v3/") || path.starts_with("//") || path.len() > 4096 {
            return Err(ContractError::InvalidInstrument("OANDA request path is invalid".into()));
        }
        let response = tokio::time::timeout(
            Duration::from_secs(10),
            self.http_client.get(format!("{}{}", session.base_url, path))
                .bearer_auth(session.token.as_str())
                .header("Accept", "application/json")
                .send(),
        ).await.map_err(|_| ContractError::Broker("OANDA market-data request timed out".into()))?
            .map_err(|_| ContractError::Broker("OANDA market-data request failed".into()))?;
        if !response.status().is_success() {
            return Err(ContractError::Broker(format!(
                "OANDA market-data endpoint returned HTTP {}", response.status()
            )));
        }
        response.json::<Value>().await
            .map_err(|_| ContractError::Broker("OANDA returned malformed market-data JSON".into()))
    }

    async fn account_summary(
        &self, owner_uid: &str, account_id: &str,
    ) -> Result<String, ContractError> {
        let (token, base_url) = self.credentials(owner_uid, account_id).await?;
        let session = OandaSession {
            owner_uid: owner_uid.to_owned(),
            token, base_url, account_id: account_id.to_owned(), account_currency: String::new(),
        };
        let payload = self.get_json(&session, &format!("/v3/accounts/{}/summary", account_id)).await?;
        let account = payload.get("account")
            .ok_or_else(|| ContractError::Broker("OANDA account summary omitted account data".into()))?;
        if account.get("id").and_then(Value::as_str) != Some(account_id)
            || account.get("status").and_then(Value::as_str) != Some("OPEN") {
            return Err(ContractError::InvalidAccount("OANDA account identity or open status could not be verified".into()));
        }
        let currency = account.get("currency").and_then(Value::as_str)
            .ok_or_else(|| ContractError::Broker("OANDA account summary omitted currency".into()))?
            .to_ascii_uppercase();
        if currency.len() < 3 || currency.len() > 12
            || !currency.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
            return Err(ContractError::InvalidAccount("OANDA account currency is invalid".into()));
        }
        Ok(currency)
    }

    fn cache_key(owner_uid: &str, account_id: &str, instrument_id: &str) -> OandaCacheKey {
        (owner_uid.to_owned(), account_id.to_owned(), instrument_id.to_owned())
    }

    fn instruments_path(account_id: &str, instruments: &[String]) -> Result<String, ContractError> {
        if instruments.is_empty() || instruments.len() > 100 {
            return Err(ContractError::InvalidInstrument("OANDA pricing batch must contain 1 to 100 instruments".into()));
        }
        if instruments.iter().any(|symbol| !valid_oanda_symbol(symbol)) {
            return Err(ContractError::InvalidInstrument("OANDA instrument identifier is invalid".into()));
        }
        let joined = instruments.join(",");
        let mut serializer = url::form_urlencoded::Serializer::new(String::new());
        serializer.append_pair("instruments", &joined);
        Ok(format!("/v3/accounts/{}/pricing?{}", account_id, serializer.finish()))
    }

    async fn pricing(
        &self, session: &OandaSession, instruments: &[String],
    ) -> Result<Vec<Value>, ContractError> {
        let path = Self::instruments_path(&session.account_id, instruments)?;
        let payload = self.get_json(session, &path).await?;
        payload.get("prices").and_then(Value::as_array).cloned()
            .ok_or_else(|| ContractError::Broker("OANDA pricing response omitted prices".into()))
    }

    async fn instrument_metadata(
        &self, session: &OandaSession, instrument_id: &str,
    ) -> Result<Value, ContractError> {
        if !valid_oanda_symbol(instrument_id) {
            return Err(ContractError::InvalidInstrument("OANDA instrument identifier is invalid".into()));
        }
        let query = {
            let mut serializer = url::form_urlencoded::Serializer::new(String::new());
            serializer.append_pair("instruments", instrument_id);
            serializer.finish()
        };
        let payload = self.get_json(session, &format!(
            "/v3/accounts/{}/instruments?{}", session.account_id, query
        )).await?;
        let instruments = payload.get("instruments").and_then(Value::as_array)
            .ok_or_else(|| ContractError::Broker("OANDA instrument response omitted instruments".into()))?;
        instruments.iter().find(|value|
            value.get("name").and_then(Value::as_str) == Some(instrument_id)
        ).cloned().ok_or_else(|| ContractError::InvalidInstrument("OANDA instrument is not available to this account".into()))
    }

    async fn pricing_snapshot(
        &self, session: &OandaSession, instrument_id: &str,
    ) -> Result<OandaQuoteSnapshot, ContractError> {
        let rows = self.pricing(session, &[instrument_id.to_owned()]).await?;
        let row = rows.iter().find(|value|
            value.get("instrument").and_then(Value::as_str) == Some(instrument_id)
        ).ok_or_else(|| ContractError::InvalidInstrument("OANDA returned no price for the requested instrument".into()))?;
        parse_oanda_quote(row)
    }

    async fn spec_from_metadata(
        &self, session: &OandaSession, instrument_id: &str, metadata: &Value,
    ) -> Result<InstrumentSpec, ContractError> {
        if metadata.get("type").and_then(Value::as_str) != Some("CURRENCY") {
            return Err(ContractError::Unsupported("OANDA adapter currently ingests currency instruments only".into()));
        }
        let (base, quote) = split_oanda_symbol(instrument_id)
            .ok_or_else(|| ContractError::InvalidInstrument("OANDA currency instrument must be BASE_QUOTE".into()))?;
        let display_precision = metadata.get("displayPrecision").and_then(Value::as_i64)
            .filter(|value| (0..=12).contains(value))
            .ok_or_else(|| ContractError::Broker("OANDA instrument displayPrecision is invalid".into()))?;
        let trade_precision = metadata.get("tradeUnitsPrecision").and_then(Value::as_i64)
            .filter(|value| (0..=12).contains(value))
            .ok_or_else(|| ContractError::Broker("OANDA instrument tradeUnitsPrecision is invalid".into()))?;
        let minimum_quantity = metadata.get("minimumTradeSize")
            .and_then(json_decimal)
            .filter(|value| *value > Decimal::ZERO)
            .ok_or_else(|| ContractError::Broker("OANDA instrument minimumTradeSize is invalid".into()))?;
        // displayPrecision is the minimum quoted price increment; pipLocation
        // describes a larger trading pip and must not be used as the tick size.
        let tick_size = decimal_precision_tick(display_precision)
            .ok_or_else(|| ContractError::Broker("OANDA displayPrecision is outside supported precision".into()))?;
        let quantity_step = Decimal::new(1, trade_precision as u32);
        let key = Self::cache_key(&session.owner_uid, &session.account_id, instrument_id);
        let cached_snapshot = self.quotes.read().await.get(&key).cloned()
            .filter(|value| chrono::Utc::now().timestamp_millis().saturating_sub(value.observed_at_ms) <= 30_000);
        let snapshot = match cached_snapshot {
            Some(value) => value,
            None => {
                let value = self.pricing_snapshot(session, instrument_id).await?;
                self.quotes.write().await.insert(key, value.clone());
                value
            }
        };
        let conversion = if quote.eq_ignore_ascii_case(&session.account_currency) {
            Decimal::ONE
        } else {
            snapshot.quote_to_account_rate.ok_or_else(|| ContractError::Unsupported(
                format!("OANDA did not provide a quote-to-account conversion for {instrument_id}")
            ))?
        };
        let spec = InstrumentSpec {
            instrument_id: instrument_id.to_owned(),
            broker_id: "oanda".into(),
            venue_id: "oanda".into(),
            broker_symbol: instrument_id.to_owned(),
            asset_class: AssetClass::Forex,
            base_currency: Some(base),
            quote_currency: quote,
            settlement_currency: session.account_currency.clone(),
            quantity_unit: crate::broker_contract::QuantityUnit::Units,
            contract_multiplier: Decimal::ONE,
            tick_size,
            quantity_step,
            minimum_quantity,
            minimum_notional: None,
            price_currency_to_account_rate: conversion,
            conversion_rate_observed_at_ms: snapshot.observed_at_ms,
            derivative_definition: None,
        };
        spec.validate()?;
        Ok(spec)
    }
}

fn valid_oanda_symbol(value: &str) -> bool {
    let Some((base, quote)) = split_oanda_symbol(value) else { return false; };
    base.len() == 3 && quote.len() == 3
        && base.bytes().all(|byte| byte.is_ascii_uppercase())
        && quote.bytes().all(|byte| byte.is_ascii_uppercase())
}

fn split_oanda_symbol(value: &str) -> Option<(String, String)> {
    let mut parts = value.split('_');
    let base = parts.next()?;
    let quote = parts.next()?;
    if parts.next().is_some() || base.is_empty() || quote.is_empty() { return None; }
    Some((base.to_owned(), quote.to_owned()))
}

fn decimal_precision_tick(precision: i64) -> Option<Decimal> {
    (0..=12).contains(&precision).then(|| Decimal::new(1, precision as u32))
}

fn json_decimal(value: &Value) -> Option<Decimal> {
    value.as_str().and_then(|raw| Decimal::from_str(raw).ok())
        .or_else(|| value.as_f64().and_then(Decimal::from_f64_retain))
}

fn timestamp_ms(value: Option<&Value>) -> Option<i64> {
    value?.as_str().and_then(|raw| chrono::DateTime::parse_from_rfc3339(raw).ok())
        .map(|time| time.timestamp_millis()).filter(|time| *time > 0)
}

fn parse_oanda_quote(value: &Value) -> Result<OandaQuoteSnapshot, ContractError> {
    if value.get("status").and_then(Value::as_str).is_some_and(|status| status != "tradeable") {
        return Err(ContractError::InvalidInstrument("OANDA instrument is not currently tradeable".into()));
    }
    let bid = value.get("bids").and_then(Value::as_array).and_then(|rows| rows.first())
        .and_then(|row| row.get("price")).and_then(json_decimal)
        .ok_or_else(|| ContractError::Broker("OANDA pricing response omitted bid".into()))?;
    let ask = value.get("asks").and_then(Value::as_array).and_then(|rows| rows.first())
        .and_then(|row| row.get("price")).and_then(json_decimal)
        .ok_or_else(|| ContractError::Broker("OANDA pricing response omitted ask".into()))?;
    if bid <= Decimal::ZERO || ask < bid {
        return Err(ContractError::InvalidInstrument("OANDA bid/ask is invalid".into()));
    }
    let observed_at_ms = timestamp_ms(value.get("time"))
        .ok_or_else(|| ContractError::Broker("OANDA pricing timestamp is invalid".into()))?;
    let quote_to_account_rate = value.get("quoteHomeConversionFactors")
        .and_then(|factors| factors.get("positiveUnits"))
        .and_then(json_decimal)
        .filter(|rate| *rate > Decimal::ZERO);
    Ok(OandaQuoteSnapshot { bid, ask, observed_at_ms, quote_to_account_rate })
}

#[async_trait]
impl BrokerAdapter for OandaBrokerAdapter {
    fn broker_id(&self) -> &'static str { "oanda" }

    async fn authorize_account(
        &self, _owner_uid: &str, _account_id: &str,
        _environment: &BrokerEnvironment, _database: &Database,
    ) -> Result<(), ContractError> {
        Err(ContractError::Unsupported("OANDA is currently registered for read-only market data; trading authorization is not implemented".into()))
    }

    async fn authorize_market_data_account(
        &self, owner_uid: &str, account_id: &str,
        _environment: &BrokerEnvironment, _database: &Database,
    ) -> Result<(), ContractError> {
        let currency = self.account_summary(owner_uid, account_id).await?;
        let accounts = self.database.collection::<Document>("broker_accounts");
        let result = accounts.update_one(doc! {
            "owner_uid": owner_uid, "broker_id": "oanda", "account_id": account_id,
            "status": { "$in": ["active", "pending_verification"] }
        }, doc! { "$set": {
            "account_currency": &currency,
            "market_data_last_authorized_at_ms": chrono::Utc::now().timestamp_millis(),
            "market_data_authorization_source": "oanda_v20_account_summary"
        }}, None).await.map_err(|_| ContractError::Broker("OANDA account currency could not be persisted".into()))?;
        if result.matched_count != 1 {
            return Err(ContractError::InvalidAccount("OANDA account mapping changed during authorization".into()));
        }
        Ok(())
    }

    async fn capabilities(
        &self, _owner_uid: &str, _account_id: &str, _instrument_id: &str,
    ) -> Result<BrokerCapabilities, ContractError> {
        Err(ContractError::Unsupported("OANDA adapter is read-only; execution capabilities are disabled".into()))
    }

    async fn account_snapshot(
        &self, _owner_uid: &str, _account_id: &str,
    ) -> Result<crate::broker_contract::BrokerAccountSnapshot, ContractError> {
        Err(ContractError::Unsupported("OANDA financial account snapshots are not implemented".into()))
    }

    async fn discover_instruments(
        &self, owner_uid: &str, account_id: &str,
    ) -> Result<Vec<String>, ContractError> {
        let session = self.session(owner_uid, account_id).await?;
        let payload = self.get_json(&session, &format!("/v3/accounts/{}/instruments", account_id)).await?;
        let rows = payload.get("instruments").and_then(Value::as_array)
            .ok_or_else(|| ContractError::Broker("OANDA instrument catalogue omitted instruments".into()))?;
        let now_ms = chrono::Utc::now().timestamp_millis();
        let mut result = Vec::new();
        let mut cache = self.instruments.write().await;
        for row in rows {
            let Some(name) = row.get("name").and_then(Value::as_str) else { continue; };
            if row.get("type").and_then(Value::as_str) != Some("CURRENCY") || !valid_oanda_symbol(name) {
                continue;
            }
            cache.insert(Self::cache_key(owner_uid, account_id, name), (row.clone(), now_ms + 300_000));
            result.push(name.to_owned());
        }
        result.sort();
        result.dedup();
        Ok(result)
    }

    async fn instrument_spec(
        &self, owner_uid: &str, account_id: &str, instrument_id: &str,
    ) -> Result<InstrumentSpec, ContractError> {
        let session = self.session(owner_uid, account_id).await?;
        let key = Self::cache_key(owner_uid, account_id, instrument_id);
        let cached = self.instruments.read().await.get(&key).cloned()
            .filter(|(_, expires)| *expires > chrono::Utc::now().timestamp_millis());
        let metadata = if let Some((value, _)) = cached {
            value
        } else {
            let value = self.instrument_metadata(&session, instrument_id).await?;
            self.instruments.write().await.insert(key, (value.clone(), chrono::Utc::now().timestamp_millis() + 300_000));
            value
        };
        self.spec_from_metadata(&session, instrument_id, &metadata).await
    }

    async fn latest_quote(
        &self, owner_uid: &str, account_id: &str, instrument_id: &str,
    ) -> Result<BrokerQuote, ContractError> {
        let session = self.session(owner_uid, account_id).await?;
        let key = Self::cache_key(owner_uid, account_id, instrument_id);
        let now_ms = chrono::Utc::now().timestamp_millis();
        let cached = self.quotes.read().await.get(&key).cloned()
            .filter(|quote| now_ms.saturating_sub(quote.observed_at_ms) <= 30_000);
        let quote = match cached {
            Some(value) => value,
            None => {
                let value = self.pricing_snapshot(&session, instrument_id).await?;
                self.quotes.write().await.insert(key, value.clone());
                value
            }
        };
        Ok(BrokerQuote {
            broker_id: "oanda".into(),
            account_id: account_id.to_owned(),
            instrument_id: instrument_id.to_owned(),
            bid: quote.bid,
            ask: quote.ask,
            observed_at_ms: quote.observed_at_ms,
        })
    }

    async fn refresh_quote_batch(
        &self, owner_uid: &str, account_id: &str, instrument_ids: &[String],
    ) -> Result<(), ContractError> {
        let session = self.session(owner_uid, account_id).await?;
        for chunk in instrument_ids.chunks(50) {
            if chunk.is_empty() { continue; }
            let rows = self.pricing(&session, chunk).await?;
            let mut cache = self.quotes.write().await;
            for row in rows {
                let Some(instrument) = row.get("instrument").and_then(Value::as_str) else { continue; };
                if !chunk.iter().any(|candidate| candidate == instrument) { continue; }
                if let Ok(quote) = parse_oanda_quote(&row) {
                    cache.insert(Self::cache_key(owner_uid, account_id, instrument), quote);
                }
            }
        }
        Ok(())
    }

    async fn stop_quote_streams(
        &self, owner_uid: &str, account_id: &str,
    ) -> Result<(), ContractError> {
        self.instruments.write().await.retain(|(owner, account, _), _|
            owner != owner_uid || account != account_id
        );
        self.quotes.write().await.retain(|(owner, account, _), _|
            owner != owner_uid || account != account_id
        );
        Ok(())
    }

    async fn required_margin_account_currency(
        &self, _owner_uid: &str, _order: &NormalizedOrder, _reference_price: Decimal,
    ) -> Result<Decimal, ContractError> {
        Err(ContractError::Unsupported("OANDA margin calculation is disabled until the native execution adapter is implemented".into()))
    }

    async fn submit_order(
        &self, _owner_uid: &str, _order: NormalizedOrder, _protective_stop_price: Option<Decimal>,
    ) -> Result<BrokerOrderReceipt, ContractError> {
        Err(ContractError::Unsupported("OANDA order submission is disabled; no live execution adapter is registered".into()))
    }

    async fn order_status(
        &self, _owner_uid: &str, _account_id: &str, _broker_order_id: &str,
    ) -> Result<BrokerOrderReceipt, ContractError> {
        Err(ContractError::Unsupported("OANDA order status is unavailable without a live execution adapter".into()))
    }

    async fn cancel_order(
        &self, _owner_uid: &str, _account_id: &str, _broker_order_id: &str,
    ) -> Result<BrokerOrderReceipt, ContractError> {
        Err(ContractError::Unsupported("OANDA order cancellation is disabled; no live execution adapter is registered".into()))
    }
}

#[cfg(test)]
mod tests {
    use super::{decimal_precision_tick, parse_oanda_quote, split_oanda_symbol, valid_oanda_symbol, OandaBrokerAdapter};
    use rust_decimal::Decimal;

    #[test]
    fn oanda_currency_symbol_and_precision_parsing_are_strict() {
        assert!(valid_oanda_symbol("EUR_USD"));
        assert!(!valid_oanda_symbol("EUR_USD_EXTRA"));
        assert!(!valid_oanda_symbol("EURUSD"));
        assert_eq!(split_oanda_symbol("GBP_JPY").unwrap(), ("GBP".into(), "JPY".into()));
        assert_eq!(decimal_precision_tick(5), Some(Decimal::new(1, 5)));
        assert_eq!(decimal_precision_tick(3), Some(Decimal::new(1, 3)));
        assert_eq!(decimal_precision_tick(13), None);
    }

    #[test]
    fn oanda_environment_urls_are_allowlisted() {
        assert_eq!(
            OandaBrokerAdapter::base_url("practice").unwrap(),
            "https://api-fxpractice.oanda.com"
        );
        assert_eq!(
            OandaBrokerAdapter::base_url("live").unwrap(),
            "https://api-fxtrade.oanda.com"
        );
        assert!(OandaBrokerAdapter::base_url("https://attacker.example").is_err());
    }

    #[test]
    fn oanda_quote_parser_rejects_stale_shape_and_accepts_valid_prices() {
        let quote = serde_json::json!({
            "status":"tradeable",
            "time":"2026-12-23T12:00:00.000000000Z",
            "bids":[{"price":"1.10000"}],
            "asks":[{"price":"1.10020"}],
            "quoteHomeConversionFactors":{"positiveUnits":"0.91"}
        });
        let parsed = parse_oanda_quote(&quote).unwrap();
        assert_eq!(parsed.bid, Decimal::new(110000, 5));
        assert_eq!(parsed.ask, Decimal::new(110020, 5));
        assert_eq!(parsed.quote_to_account_rate, Some(Decimal::new(91, 2)));
        assert!(parse_oanda_quote(&serde_json::json!({"status":"non-tradeable"})).is_err());
    }
}

/// Validate the account identity returned by OANDA's account-list endpoint.
pub fn validate_account_snapshot(
    expected_account_id: &str,
    snapshot: &serde_json::Value,
    _data: &serde_json::Value,
) -> Result<(), String> {
    if snapshot.get("accounts").and_then(serde_json::Value::as_array).is_some_and(|accounts|
        accounts.iter().any(|account|
            account.get("id").and_then(serde_json::Value::as_str) == Some(expected_account_id)
        )
    ) {
        Ok(())
    } else {
        Err("OANDA account identity was not returned for this token".into())
    }
}
