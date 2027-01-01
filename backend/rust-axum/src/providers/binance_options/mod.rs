//! Binance European options public market-data capability contract.
//!
//! The catalogue and live child scanner publish signed trade and validated
//! top-of-book MarketEvents into the canonical SymbolState reducer. Do not advertise
//! implied volatility, put/call pressure or other chain-derived features until
//! those calculations have a validated underlying/chain data feeder.
pub fn adaptive_feature_keys() -> &'static [&'static str] {
    &["derivative_order_flow", "liquidity_spread", "realized_volatility"]
}
/// Validate a native Binance Options instrument identifier before it is
/// admitted to the shared canonical instrument catalogue.
pub fn valid_native_symbol(value:&str)->bool{
    !value.is_empty() && value.len()<=96
        && value.bytes().all(|byte|byte.is_ascii_alphanumeric() || matches!(byte,b'_'|b'-'))
}

/// Binance asset identifiers are ASCII alphanumeric codes, never display pairs.
pub fn valid_asset_code(value:&str)->bool{
    (2..=12).contains(&value.len())
        && value.bytes().all(|byte|byte.is_ascii_alphanumeric())
}

#[cfg(test)]
mod tests {
    use super::{adaptive_feature_keys,market_data_endpoints,valid_asset_code,valid_native_symbol};

    #[test]
    fn provider_advertises_only_implemented_adaptive_features_and_native_endpoints(){
        assert_eq!(adaptive_feature_keys(),&[
            "derivative_order_flow","liquidity_spread","realized_volatility"
        ]);
        let (base,trades,depth)=market_data_endpoints();
        assert_eq!(base,"https://eapi.binance.com");
        assert_eq!(trades,"/eapi/v1/trades");
        assert_eq!(depth,"/eapi/v1/depth");
    }

    #[test]
    fn native_option_identifiers_reject_display_pairs_and_unsafe_symbols() {
        assert!(valid_native_symbol("BTC-260626-100000-C"));
        assert!(valid_native_symbol("ETH_USDT-260626-3000-P"));
        assert!(!valid_native_symbol(""));
        assert!(!valid_native_symbol("BTC/USDT"));
        assert!(!valid_native_symbol("BTC USDT"));
        assert!(valid_asset_code("BTC"));
        assert!(valid_asset_code("USDT"));
        assert!(!valid_asset_code(""));
        assert!(!valid_asset_code("BTC/USD"));
        assert!(!valid_asset_code("BTC USDT"));
    }
}
/// Parse the native EAPI depth payload, retaining only finite positive
/// price/quantity levels and the exchange event timestamp.
pub fn parse_depth_book(book:&serde_json::Value)->(Option<f64>,Option<f64>,Option<f64>,Option<f64>,i64){
    let best_level=|name:&str,highest:bool| -> Option<(f64,f64)> {
        let levels=book.get(name)?.as_array()?;
        levels.iter().filter_map(|level| {
            let pair=level.as_array()?;
            let price=pair.first()?.as_str()?.parse::<f64>().ok()?;
            let quantity=pair.get(1)?.as_str()?.parse::<f64>().ok()?;
            (price.is_finite() && price>0.0 && quantity.is_finite() && quantity>0.0)
                .then_some((price,quantity))
        }).reduce(|best,next|if (highest && next.0>best.0)||(!highest && next.0<best.0){next}else{best})
    };
    let bid=best_level("bids",true);
    let ask=best_level("asks",false);
    (bid.map(|value|value.0),ask.map(|value|value.0),
        bid.map(|value|value.1),ask.map(|value|value.1),
        book.get("T").and_then(|value|value.as_i64()).unwrap_or_default())
}


#[cfg(test)]
mod depth_tests {
    use super::parse_depth_book;

    #[test]
    fn options_depth_adapter_selects_best_valid_levels_and_preserves_timestamp() {
        let book=serde_json::json!({
            "T": 1_000_000_i64,
            "bids": [["10.0","2.5"],["11.0","1.25"],["12.0","0"],["NaN","4"],["9.0","-1"]],
            "asks": [["13.0","3.0"],["12.0","0.75"],["0","9"],["14.0","inf"]]
        });
        let (bid,ask,bid_size,ask_size,timestamp)=parse_depth_book(&book);
        assert_eq!(bid,Some(11.0));
        assert_eq!(ask,Some(12.0));
        assert_eq!(bid_size,Some(1.25));
        assert_eq!(ask_size,Some(0.75));
        assert_eq!(timestamp,1_000_000);
    }

    #[test]
    fn options_depth_adapter_rejects_missing_or_malformed_levels() {
        let book=serde_json::json!({"T":0,"bids":[["bad","1"]],"asks":[["12","bad"]]});
        assert_eq!(parse_depth_book(&book),(None,None,None,None,0));
    }

}

/// Public EAPI endpoints used by the global market-data scanner.
pub fn market_data_endpoints()->(&'static str,&'static str,&'static str){
    ("https://eapi.binance.com","/eapi/v1/trades","/eapi/v1/depth")
}

/// Convert one native EAPI option trade into the shared canonical event
/// model. EAPI encodes aggressor side as 1 (buy) or -1 (sell).
pub fn parse_trade(
    venue:&str,
    symbol:&str,
    trade:&serde_json::Value,
    now_ms:i64,
    max_age_ms:i64,
)->Option<crate::MarketEvent>{
    if venue!="binance_options" || !valid_native_symbol(symbol) || now_ms<=0 || max_age_ms<=0 {
        return None;
    }
    let trade_id=trade.get("id")?.as_i64().map(|value|value.to_string())
        .or_else(||trade.get("id")?.as_str().map(str::to_owned))?;
    let price=trade.get("price")?.as_str()?.parse::<f64>().ok()?;
    let size=trade.get("qty")?.as_str()?.parse::<f64>().ok()?;
    let timestamp=trade.get("time")?.as_i64()?;
    let side=match trade.get("side")?.as_i64()? {
        1=>"buy",-1=>"sell",_=>return None,
    };
    if trade_id.is_empty() || timestamp<=0 || timestamp>now_ms
        || now_ms.saturating_sub(timestamp)>max_age_ms
        || !price.is_finite() || price<=0.0 || !size.is_finite() || size<=0.0 {
        return None;
    }
    Some(crate::MarketEvent{
        event_id:format!("global_scan_00_trade:binance_options:{symbol}:{trade_id}"),
        venue:venue.to_owned(),symbol:symbol.to_owned(),event_type:"trade".to_owned(),
        ts_ms:timestamp,price:Some(price),size:Some(size),side:Some(side.to_owned()),
        bid:None,ask:None,bid_size:None,ask_size:None,funding_rate:None,
        open_interest:None,liquidation_side:None,
    })
}

#[cfg(test)]
mod trade_tests {
    use super::parse_trade;

    #[test]
    fn native_trade_parser_rejects_invalid_side_future_time_and_non_native_symbol() {
        let now=1_000_000_i64;
        let valid=serde_json::json!({
            "id":992,"price":"125.5","qty":"2","time":now-10,"side":1
        });
        let mut invalid_side=valid.clone();
        invalid_side["side"]=serde_json::json!(0);
        assert!(parse_trade("binance_options","BTC-260626-100000-C",&invalid_side,now,30_000).is_none());
        let mut future=valid.clone();
        future["time"]=serde_json::json!(now+1);
        assert!(parse_trade("binance_options","BTC-260626-100000-C",&future,now,30_000).is_none());
        assert!(parse_trade("binance_options","BTC/USDT",&valid,now,30_000).is_none());
        assert!(parse_trade("binance_spot","BTC-260626-100000-C",&valid,now,30_000).is_none());
        let mut invalid_price=valid.clone();
        invalid_price["price"]=serde_json::json!("NaN");
        assert!(parse_trade("binance_options","BTC-260626-100000-C",&invalid_price,now,30_000).is_none());
    }

    #[test]
    fn native_trade_parser_accepts_only_valid_fresh_option_trades() {
        let now=1_000_000_i64;
        let trade=serde_json::json!({
            "id": 991,
            "price": "125.5",
            "qty": "2",
            "time": now-250,
            "side": 1
        });
        let event=parse_trade(
            "binance_options","BTC-260626-100000-C",&trade,now,30_000
        ).expect("fresh Binance option trade should enter canonical ingestion");
        assert_eq!(event.venue,"binance_options");
        assert_eq!(event.symbol,"BTC-260626-100000-C");
        assert_eq!(event.price,Some(125.5));
        assert_eq!(event.size,Some(2.0));
        assert_eq!(event.side.as_deref(),Some("buy"));
        let mut seller=trade.clone();
        seller["side"]=serde_json::json!(-1);
        assert_eq!(parse_trade(
            "binance_options","BTC-260626-100000-C",&seller,now,30_000
        ).and_then(|event|event.side),Some("sell".to_owned()));
        let mut stale=trade.clone();
        stale["time"]=serde_json::json!(now-30_001);
        assert!(parse_trade(
            "binance_options","BTC-260626-100000-C",&stale,now,30_000
        ).is_none());
    }

}

/// Result of parsing one native EAPI option catalogue record.
#[derive(Debug)]
pub enum CatalogueEntry {
    Malformed,
    Expired,
    Active {
        symbol:String,
        instrument_id:String,
        extra:mongodb::bson::Document,
        definition:Option<crate::market_instrument::InstrumentDefinition>,
    },
}

/// Validate and normalize an EAPI option contract before it reaches the shared
/// MongoDB instrument master. Incomplete contracts remain discoverable but do
/// not receive a canonical engine-ready definition.
pub fn parse_catalogue_entry(
    item:&serde_json::Value,
    now_ms:i64,
)->CatalogueEntry{
    use mongodb::bson::doc;
    use rust_decimal::Decimal;
    let Some(symbol)=item.get("symbol").and_then(|value|value.as_str())
        .filter(|value|valid_native_symbol(value)) else {
        return CatalogueEntry::Malformed;
    };
    let underlying=item.get("underlying").and_then(|value|value.as_str()).unwrap_or_default();
    let quote=item.get("quoteAsset").and_then(|value|value.as_str()).unwrap_or_default();
    let Some(expiry)=item.get("expiryDate").and_then(|value|value.as_i64()).filter(|value|*value>0) else {
        return CatalogueEntry::Malformed;
    };
    if expiry<=now_ms { return CatalogueEntry::Expired; }
    let quote_valid=valid_asset_code(quote);
    let underlying_base=item.get("underlyingAsset").and_then(|value|value.as_str())
        .map(str::trim).filter(|value|valid_asset_code(value));
    let strike_decimal=positive_decimal_value(item.get("strikePrice"));
    let strike=strike_decimal.map(|value|value.to_string());
    let side=item.get("side").and_then(|value|value.as_str()).unwrap_or("UNKNOWN");
    let instrument_id=format!("binance_options:{symbol}");
    let mut extra=doc!{
        "underlying":underlying,"quote_currency":quote,"expiry_ts_ms":expiry,
        "option_right":side,"catalogue_status":"TRADING",
        "adaptive_mechanics_status":"option_contract_terms_incomplete_not_engine_ready"
    };
    if let Some(value)=&strike {extra.insert("strike_price",value.clone());}
    let contract_multiplier=positive_decimal_value(item.get("unit"));
    if let Some(value)=contract_multiplier {extra.insert("contract_unit",value.to_string());}
    let option_right=match side {
        "CALL"=>Some(crate::market_instrument::OptionRight::Call),
        "PUT"=>Some(crate::market_instrument::OptionRight::Put),
        _=>None,
    };
    let filters=item.get("filters").and_then(|value|value.as_array());
    let filter_increment=|kind:&str,field:&str|->Option<Decimal>{
        filters?.iter().find(|filter|filter.get("filterType").and_then(|value|value.as_str())==Some(kind))
            .and_then(|filter|positive_decimal_value(filter.get(field)))
    };
    let tick_size=filter_increment("PRICE_FILTER","tickSize");
    let quantity_step=filter_increment("LOT_SIZE","stepSize");
    let definition=if let (Some(right),Some(strike_price),Some(tick_size),Some(quantity_step),
        Some(contract_multiplier),Some(underlying_base),true)=
        (option_right,strike_decimal,tick_size,quantity_step,contract_multiplier,underlying_base,quote_valid) {
        Some(crate::market_instrument::InstrumentDefinition{
            instrument_id:instrument_id.clone(),
            market_class:crate::market_instrument::MarketClass::Option,
            venue_id:"binance_options".to_owned(),native_symbol:symbol.to_owned(),
            underlying_instrument_id:Some(format!("underlying:{underlying_base}")),
            base_currency:None,quote_currency:quote.to_owned(),settlement_currency:quote.to_owned(),
            contract_multiplier,tick_size,quantity_step,activity_threshold:None,expiry_ts_ms:Some(expiry),
            strike_price:Some(strike_price),option_right:Some(right),
            settlement_type:Some(crate::market_instrument::SettlementType::Cash),
            exercise_style:Some(crate::market_instrument::OptionExerciseStyle::European),
            margin_currency:Some(quote.to_owned()),inverse:false,contract_value:None,
            funding_interval_ms:None,last_trade_ts_ms:None,delivery_ts_ms:None,
        })
    } else { None };
    if definition.is_some() {
        extra.insert("adaptive_mechanics_status",
            "canonical_option_terms_validated_quote_pipeline_pending");
    }
    CatalogueEntry::Active{symbol:symbol.to_owned(),instrument_id,extra,definition}
}

#[cfg(test)]
mod catalogue_tests {
    use super::{parse_catalogue_entry,CatalogueEntry};

    fn valid_contract()->serde_json::Value{
        serde_json::json!({
            "symbol":"BTC-260626-100000-C",
            "underlying":"BTCUSDT",
            "underlyingAsset":"BTC",
            "quoteAsset":"USDT",
            "expiryDate":2_000_000_i64,
            "strikePrice":"100000.12500000001",
            "side":"CALL",
            "unit":"0.001250",
            "filters":[
                {"filterType":"PRICE_FILTER","tickSize":"0.1"},
                {"filterType":"LOT_SIZE","stepSize":"0.01"}
            ]
        })
    }

    #[test]
    fn native_catalogue_contract_is_normalized_with_exact_terms(){
        let parsed=parse_catalogue_entry(&valid_contract(),1_000_000);
        let CatalogueEntry::Active{symbol,instrument_id,extra,definition}=parsed else {
            panic!("valid native contract should be active");
        };
        assert_eq!(symbol,"BTC-260626-100000-C");
        assert_eq!(instrument_id,"binance_options:BTC-260626-100000-C");
        assert_eq!(extra.get_str("strike_price").unwrap(),"100000.12500000001");
        assert_eq!(extra.get_str("contract_unit").unwrap(),"0.001250");
        assert_eq!(extra.get_str("adaptive_mechanics_status").unwrap(),
            "canonical_option_terms_validated_quote_pipeline_pending");
        let definition=definition.expect("complete terms must produce canonical definition");
        assert_eq!(definition.strike_price.unwrap().to_string(),"100000.12500000001");
        assert_eq!(definition.contract_multiplier.to_string(),"0.001250");
    }

    #[test]
    fn incomplete_native_catalogue_contract_remains_discoverable_not_canonical(){
        let mut item=valid_contract();
        item["filters"]=serde_json::json!([]);
        let CatalogueEntry::Active{definition,..}=parse_catalogue_entry(&item,1_000_000) else {
            panic!("valid but incomplete contract should remain active");
        };
        assert!(definition.is_none());
    }

    #[test]
    fn incomplete_contract_carries_explicit_not_engine_ready_status(){
        let mut item=valid_contract();
        item["filters"]=serde_json::json!([]);
        let CatalogueEntry::Active{extra,..}=parse_catalogue_entry(&item,1_000_000) else {
            panic!("valid but incomplete contract should remain active");
        };
        assert_eq!(extra.get_str("adaptive_mechanics_status").unwrap(),
            "option_contract_terms_incomplete_not_engine_ready");
    }

    #[test]
    fn invalid_native_contract_terms_never_receive_a_canonical_definition(){
        for (field,value) in [
            ("quoteAsset",serde_json::json!("USDT/USD")),
            ("underlyingAsset",serde_json::json!("BTC/USD")),
            ("side",serde_json::json!("UNKNOWN")),
            ("strikePrice",serde_json::json!("0")),
            ("unit",serde_json::json!("0")),
        ] {
            let mut item=valid_contract();
            item[field]=value;
            let CatalogueEntry::Active{definition,..}=parse_catalogue_entry(&item,1_000_000) else {
                panic!("valid active symbol should remain discoverable");
            };
            assert!(definition.is_none(),"invalid {field} must not be canonical");
        }
    }

    #[test]
    fn expired_or_malformed_native_catalogue_entries_are_not_promoted(){
        let mut expired=valid_contract();
        expired["expiryDate"]=serde_json::json!(999_999_i64);
        assert!(matches!(parse_catalogue_entry(&expired,1_000_000),CatalogueEntry::Expired));
        let mut malformed=valid_contract();
        malformed["symbol"]=serde_json::json!("BTC/USDT");
        assert!(matches!(parse_catalogue_entry(&malformed,1_000_000),CatalogueEntry::Malformed));
        let mut missing_expiry=valid_contract();
        missing_expiry.as_object_mut().unwrap().remove("expiryDate");
        assert!(matches!(parse_catalogue_entry(&missing_expiry,1_000_000),CatalogueEntry::Malformed));
    }
}

pub fn positive_decimal_value(value:Option<&serde_json::Value>)->Option<rust_decimal::Decimal>{
    // EAPI decimal contract fields are native decimal strings. Reject JSON
    // numbers rather than round-tripping through f64 and silently changing scale.
    value.and_then(|raw|raw.as_str().map(str::to_owned))
        .and_then(|raw|<rust_decimal::Decimal as std::str::FromStr>::from_str(&raw).ok())
        .filter(|number|*number>rust_decimal::Decimal::ZERO)
}

#[cfg(test)]
mod decimal_tests {
    use super::positive_decimal_value;
    #[test]
    fn option_contract_decimal_fields_preserve_native_string_precision() {
        let strike=serde_json::json!("12345.67890123456789");
        let parsed=positive_decimal_value(Some(&strike)).expect("positive strike");
        assert_eq!(parsed.to_string(),"12345.67890123456789");
        let unit=serde_json::json!("0.001250");
        assert_eq!(positive_decimal_value(Some(&unit)).unwrap().to_string(),"0.001250");
        for invalid in [serde_json::json!("0"),serde_json::json!("-1"),serde_json::json!("NaN"),serde_json::json!(null),serde_json::json!(123.45)] {
            assert!(positive_decimal_value(Some(&invalid)).is_none());
        }
    }

}
