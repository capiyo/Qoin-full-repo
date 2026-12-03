//! Public broker/exchange directory. Catalogue membership is not account connectivity.
use axum::{response::IntoResponse, Json};
use serde_json::{json, Value};

pub fn catalogue() -> Value {
    // Ten crypto venues and fifteen FX/CFD brokers, including Kenya-first connector candidates.
    let providers = [
        ("binance_usdm","Binance USD-M","exchange","crypto","REST + WebSocket","adapter_scaffolded",true),
        ("coinbase_advanced_trade","Coinbase Advanced Trade","exchange","crypto","REST + WebSocket","adapter_scaffolded",true),
        ("kraken_spot","Kraken Spot","exchange","crypto","REST + WebSocket","adapter_scaffolded",true),
        ("bybit","Bybit","exchange","crypto","REST + WebSocket","adapter_scaffolded",true),
        ("okx","OKX","exchange","crypto","REST + WebSocket","adapter_scaffolded",true),
        ("bitget","Bitget","exchange","crypto","REST + WebSocket","adapter_scaffolded",true),
        ("gate_io","Gate.io","exchange","crypto","REST + WebSocket","adapter_scaffolded",true),
        ("kucoin","KuCoin","exchange","crypto","REST + WebSocket","adapter_scaffolded",true),
        ("deribit","Deribit","exchange","crypto_derivatives","REST + WebSocket","adapter_scaffolded",true),
        ("hyperliquid","Hyperliquid","exchange","crypto_perpetuals","JSON-RPC + WebSocket","adapter_scaffolded",true),
        ("oanda","OANDA","forex_broker","forex_cfds","REST v20 + streaming","adapter_scaffolded",true),
        ("ig","IG","forex_broker","forex_cfds","REST + streaming","adapter_scaffolded",true),
        ("fxcm","FXCM","forex_broker","forex_cfds","REST/streaming SDK; account eligibility required","adapter_scaffolded",true),
        ("capital_com","Capital.com","forex_broker","forex_cfds","REST + WebSocket","adapter_scaffolded",true),
        ("deriv","Deriv","forex_broker","forex_synthetics_options","WebSocket + REST","adapter_scaffolded",true),
        ("xtb","XTB","forex_broker","forex_cfds","xAPI socket/WebSocket","adapter_scaffolded",true),
        ("pepperstone","Pepperstone","forex_broker","forex_cfds","cTrader Open API / platform integration","adapter_scaffolded",true),
        ("ic_markets","IC Markets","forex_broker","forex_cfds","cTrader Open API / platform integration","adapter_scaffolded",true),
        ("forex_com","FOREX.com","forex_broker","forex_cfds","REST API; regional eligibility required","adapter_scaffolded",true),
        ("cmc_markets","CMC Markets","forex_broker","forex_cfds","REST API; account eligibility required","adapter_scaffolded",true),
        ("hfm","HFM","forex_broker","forex_cfds","MT5 terminal Python bridge; direct public retail REST API not verified","mt5_bridge_available",true),
        ("xm","XM","forex_broker","forex_cfds","MT5 terminal Python bridge; partner API is not trading API","mt5_bridge_available",true),
        ("exness","Exness","forex_broker","forex_cfds","Native REST + WebSocket Trader API; signed read-only account, candles and ticks","native_market_data_available",true),
        ("fxpesa","FXPesa / EGM Securities","forex_broker","forex_cfds","MT5 terminal Python bridge; public trading API unverified","mt5_bridge_available",true),
        ("fxtm","FXTM","forex_broker","forex_cfds","MT5 terminal Python bridge; direct API access to confirm","mt5_bridge_available",true),
    ];
    let items: Vec<Value> = providers.iter().map(|(id,name,kind,assets,api,status,selectable)| json!({
        "id": id, "name": name, "provider_kind": kind, "asset_classes": assets,
        "api": api, "documentation_url": match *id {
            "binance_usdm" => "https://developers.binance.com/docs/derivatives/usds-margined-futures/general-info",
            "coinbase_advanced_trade" => "https://docs.cdp.coinbase.com/advanced-trade/docs/welcome",
            "kraken_spot" => "https://docs.kraken.com/api/",
            "bybit" => "https://bybit-exchange.github.io/docs/v5/intro",
            "okx" => "https://www.okx.com/docs-v5/en/",
            "bitget" => "https://www.bitget.com/api-doc/common/intro",
            "gate_io" => "https://www.gate.com/docs/developers/apiv4/en/",
            "kucoin" => "https://www.kucoin.com/docs-new",
            "deribit" => "https://docs.deribit.com/",
            "hyperliquid" => "https://hyperliquid.gitbook.io/hyperliquid-docs/for-developers/api",
            "oanda" => "https://developer.oanda.com/rest-live-v20/introduction/",
            "ig" => "https://labs.ig.com/",
            "fxcm" => "https://fxcm-api.readthedocs.io/",
            "capital_com" => "https://open-api.capital.com/",
            "deriv" => "https://api.deriv.com/",
            "xtb" => "https://xopenhub.pro/api/xapi/",
            "pepperstone" => "https://openapi.ctrader.com/",
            "ic_markets" => "https://openapi.ctrader.com/",
            "forex_com" => "https://www.forex.com/en-us/developer/",
            "cmc_markets" => "https://www.cmcmarkets.com/en/platforms/api",
            "hfm" => "https://www.hfm.com/int/en/platforms/trading-platforms-comparison",
            "xm" => "https://www.xm.com/platforms",
            "exness" => "https://www.exness-api.com/trading/get-started",
            "fxpesa" => "https://www.fxpesa.com/ke-en/platforms/",
            "fxtm" => "https://www.forextime.com/",
            _ => ""
        }, "execution_status": status, "selectable": selectable,
        "execution_ready": false,
        "published_minimum_deposit": match *id { "hfm" => "No account minimum stated for Cent/Premium; payment rail minimum unconfirmed", "xm" => "$5 (published estimate; confirm current account/payment method)", "exness" => "$10 (published estimate; confirm current account/payment method)", "fxpesa" => "Around $10 (published estimate; confirm current account/payment method)", "fxtm" => "$30 (published estimate; confirm current account/payment method)", _ => "Not verified" },
        "kes_200_funding_status": match *id { "hfm" => "payment_minimum_unconfirmed", "xm" | "exness" | "fxpesa" | "fxtm" => "above_kes_200_target", _ => "not_verified" },
        "note": if matches!(*id, "hfm" | "xm" | "fxpesa" | "fxtm") {
            "Shared MT5 bridge adapter is implemented. It registers only with a configured HTTPS bridge, bearer token and account allowlist; provider/account conformance is still required."
        } else if *id == "exness" {
            "Native Exness API supports signed account reads, instrument conditions, candle history and opt-in live ticks. Order execution is not implemented."
        } else {
            "Provider-specific adapter remains fail-closed until its documented API is implemented and conformance-tested."
        }
    })).collect();
    json!({
        "version": 2,
        "count": items.len(),
        "max_selected": 20,
        "market_balance": {"crypto": 10, "forex": 15},
        "execution_enabled": true,
        "items": items,
        "warning": "Live order routing is implemented for configured HFM, XM, FXPesa and FXTM MT5 bridge accounts. Readiness remains account-scoped; other providers stay unavailable until their adapters are implemented."
    })
}

pub async fn get_brokers() -> impl IntoResponse {
    Json(catalogue())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn directory_is_balanced_and_keeps_readiness_account_scoped() {
        let value = catalogue();
        let items = value["items"].as_array().unwrap();
        assert_eq!(items.len(), 25);
        let mut ids = std::collections::HashSet::new();
        let mut crypto = 0;
        let mut forex = 0;
        for item in items {
            assert!(ids.insert(item["id"].as_str().unwrap()));
            assert_eq!(item["selectable"], true);
            assert_eq!(item["execution_ready"], false);
            assert!(!item["documentation_url"].as_str().unwrap_or("").is_empty());
            match item["provider_kind"].as_str().unwrap() {
                "exchange" => crypto += 1,
                "forex_broker" => forex += 1,
                other => panic!("unexpected provider category: {other}"),
            }
        }
        assert_eq!(crypto, 10);
        assert_eq!(forex, 15);
        assert_eq!(value["market_balance"]["crypto"], 10);
        assert_eq!(value["market_balance"]["forex"], 15);
        assert_eq!(value["max_selected"], 20);
        assert_eq!(value["execution_enabled"], true);
        for id in ["hfm", "xm", "exness", "fxpesa", "fxtm"] {
            assert!(items.iter().any(|item| item["id"] == id));
        }
        let exness = items.iter().find(|item| item["id"] == "exness").unwrap();
        assert_eq!(exness["execution_status"], "native_market_data_available");
        assert_eq!(exness["execution_ready"], false);
        assert_eq!(exness["kes_200_funding_status"], "above_kes_200_target");
        let hfm = items.iter().find(|item| item["id"] == "hfm").unwrap();
        assert_eq!(hfm["execution_status"], "mt5_bridge_available");
        assert_eq!(hfm["kes_200_funding_status"], "payment_minimum_unconfirmed");
    }
}
