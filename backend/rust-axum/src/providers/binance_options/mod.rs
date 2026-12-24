//! Binance European options public market-data capability contract.
//!
//! The catalogue and live child scanner currently provide contract metadata,
//! signed trades and top-of-book snapshots. Do not advertise implied volatility,
//! put/call pressure or other chain-derived features until those calculations
//! have a validated underlying/chain data feeder.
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
    use super::{valid_asset_code,valid_native_symbol};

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
    if venue.trim().is_empty() || !valid_native_symbol(symbol) || now_ms<=0 || max_age_ms<=0 {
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

pub fn positive_decimal_value(value:Option<&serde_json::Value>)->Option<rust_decimal::Decimal>{
    value.and_then(|raw|raw.as_str().map(str::to_owned)
        .or_else(||raw.as_f64().map(|number|number.to_string())))
        .and_then(|raw|rust_decimal::Decimal::from_str(&raw).ok())
        .filter(|number|*number>rust_decimal::Decimal::ZERO)
}

#[cfg(test)]
mod decimal_tests {
    use super::positive_decimal_value;
    #[test]
    fn option_contract_decimal_fields_preserve_native_string_precision() {
        let strike=serde_json::json!("12345.67890123456789");
        let parsed=crate::providers::binance_options::positive_decimal_value(Some(&strike)).expect("positive strike");
        assert_eq!(parsed.to_string(),"12345.67890123456789");
        let unit=serde_json::json!("0.001250");
        assert_eq!(crate::providers::binance_options::positive_decimal_value(Some(&unit)).unwrap().to_string(),"0.001250");
        for invalid in [serde_json::json!("0"),serde_json::json!("-1"),serde_json::json!("NaN"),serde_json::json!(null)] {
            assert!(crate::providers::binance_options::positive_decimal_value(Some(&invalid)).is_none());
        }
    }

}
