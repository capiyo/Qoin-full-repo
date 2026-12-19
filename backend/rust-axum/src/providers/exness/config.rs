//! Exness historical rate-limit and instrument metadata parsing.
use serde_json::Value;
/// Bounded candle-page adapter for Exness Forex history. Candles are fetched
/// in short intervals on demand and converted to quote-proxy observations;
/// no synthetic aggressor side, traded volume or order-book depth is invented.
pub(crate) fn exness_candle_limits(limits: &Value) -> Option<(u32, u64)> {
    let payload = limits.get("data").unwrap_or(limits);
    let limits_payload = payload.get("limits").unwrap_or(payload);
    let rest_limits = limits_payload.get("rest").unwrap_or(limits_payload);
    let methods = rest_limits.get("methods")?.as_array()?;
    let method = methods.iter().find(|item| {
        item.get("api_operation_id").and_then(Value::as_str)
            .is_some_and(|id| id.to_ascii_lowercase().contains("candle"))
            || item.get("path").and_then(Value::as_str)
                .is_some_and(|path| path.ends_with("/candles"))
    })?;
    let count = method.get("limits")?.get("max_candles_per_request")?.as_u64()?;
    let count = u32::try_from(count).ok().filter(|value| *value >= 2 && *value <= 10_000)?;
    let interval_for = |rate: &Value| -> Option<u64> {
        let limit = rate.get("limit")?.as_u64()?;
        let window_seconds = rate.get("window_seconds")?.as_f64()?;
        if limit == 0 || !window_seconds.is_finite() || window_seconds <= 0.0 { return None; }
        let milliseconds = (window_seconds * 1_000.0 / limit as f64).ceil();
        (milliseconds.is_finite() && milliseconds >= 1.0 && milliseconds <= 60_000.0)
            .then_some(milliseconds as u64)
    };
    let method_interval = interval_for(method.get("rate_limit")?)?;
    let global_interval = rest_limits.get("global_account_rate").and_then(interval_for).unwrap_or(1);
    Some((count, method_interval.max(global_interval)))
}

pub(crate) fn extract_text_value(value: &Value, keys: &[&str]) -> Option<String> {
    fn visit(value: &Value, keys: &[&str], depth: u8) -> Option<String> {
        if depth == 0 {
            return None;
        }
        if let Some(object) = value.as_object() {
            for key in keys {
                if let Some(raw) = object.get(*key).and_then(Value::as_str) {
                    let value = raw.trim();
                    if !value.is_empty() {
                        return Some(value.to_owned());
                    }
                }
            }
            for child in object.values() {
                if let Some(value) = visit(child, keys, depth - 1) {
                    return Some(value);
                }
            }
        } else if let Some(array) = value.as_array() {
            for child in array {
                if let Some(value) = visit(child, keys, depth - 1) {
                    return Some(value);
                }
            }
        }
        None
    }
    visit(value, keys, 5)
}

pub(crate) fn extract_decimal_value(value: &Value, keys: &[&str]) -> Option<rust_decimal::Decimal> {
    fn visit(value: &Value, keys: &[&str], depth: u8) -> Option<rust_decimal::Decimal> {
        if depth == 0 {
            return None;
        }
        if let Some(object) = value.as_object() {
            for key in keys {
                let Some(raw) = object.get(*key) else { continue; };
                let text = raw
                    .as_str()
                    .map(str::to_owned)
                    .or_else(|| raw.as_number().map(ToString::to_string));
                if let Some(parsed) = text.and_then(|text| text.parse::<rust_decimal::Decimal>().ok())
                    .filter(|number| *number > rust_decimal::Decimal::ZERO)
                {
                    return Some(parsed);
                }
            }
            for child in object.values() {
                if let Some(number) = visit(child, keys, depth - 1) {
                    return Some(number);
                }
            }
        } else if let Some(array) = value.as_array() {
            for child in array {
                if let Some(number) = visit(child, keys, depth - 1) {
                    return Some(number);
                }
            }
        }
        None
    }
    visit(value, keys, 5)
}

pub(crate) fn extract_u32_value(value: &Value, keys: &[&str]) -> Option<u32> {
    fn visit(value: &Value, keys: &[&str], depth: u8) -> Option<u32> {
        if depth == 0 {
            return None;
        }
        if let Some(object) = value.as_object() {
            for key in keys {
                let Some(raw) = object.get(*key) else { continue; };
                let parsed = raw
                    .as_u64()
                    .and_then(|number| u32::try_from(number).ok())
                    .or_else(|| raw.as_str().and_then(|text| text.parse::<u32>().ok()));
                if let Some(number) = parsed {
                    return Some(number);
                }
            }
            for child in object.values() {
                if let Some(number) = visit(child, keys, depth - 1) {
                    return Some(number);
                }
            }
        } else if let Some(array) = value.as_array() {
            for child in array {
                if let Some(number) = visit(child, keys, depth - 1) {
                    return Some(number);
                }
            }
        }
        None
    }
    visit(value, keys, 5)
}

pub(crate) fn extract_currency_code(value: &Value, keys: &[&str]) -> Option<String> {
    fn visit(value: &Value, keys: &[&str], depth: u8) -> Option<String> {
        if depth == 0 { return None; }
        if let Some(object) = value.as_object() {
            for key in keys {
                if let Some(raw) = object.get(*key).and_then(Value::as_str) {
                    let code = raw.trim().to_ascii_uppercase();
                    if code.len() == 3 && code.bytes().all(|byte| byte.is_ascii_alphabetic()) {
                        return Some(code);
                    }
                }
            }
            for child in object.values() {
                if let Some(code) = visit(child, keys, depth - 1) { return Some(code); }
            }
        } else if let Some(array) = value.as_array() {
            for child in array {
                if let Some(code) = visit(child, keys, depth - 1) { return Some(code); }
            }
        }
        None
    }
    visit(value, keys, 5)
}



pub(crate) fn parse_requested_asset_class(value:&str)->Option<(crate::broker_contract::AssetClass,crate::market_instrument::MarketClass)> {
 match value.trim().to_ascii_lowercase().as_str() {
  "forex"=>Some((crate::broker_contract::AssetClass::Forex,crate::market_instrument::MarketClass::Forex)),
  "equity"|"equities"|"stock"|"stocks"=>Some((crate::broker_contract::AssetClass::Equity,crate::market_instrument::MarketClass::Equity)),
  "etf"|"etfs"=>Some((crate::broker_contract::AssetClass::Etf,crate::market_instrument::MarketClass::Etf)),
  "commodity"|"commodities"=>Some((crate::broker_contract::AssetClass::Commodity,crate::market_instrument::MarketClass::Commodity)),
  "index"|"indices"=>Some((crate::broker_contract::AssetClass::Index,crate::market_instrument::MarketClass::Index)),
  "fixed_income"=>Some((crate::broker_contract::AssetClass::FixedIncome,crate::market_instrument::MarketClass::FixedIncome)),
  "crypto"|"crypto_spot"=>Some((crate::broker_contract::AssetClass::Crypto,crate::market_instrument::MarketClass::CryptoSpot)),
  "derivative"|"future"|"futures"=>Some((crate::broker_contract::AssetClass::Derivative,crate::market_instrument::MarketClass::Future)),
  _=>None,
 }
}
