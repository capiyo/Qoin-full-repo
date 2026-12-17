//! Public broker/exchange directory. Catalogue membership is not account connectivity.
use axum::{extract::State, response::IntoResponse, Json};
use crate::models::AppState;
use serde_json::{json, Value};

pub fn catalogue() -> Value {
    // Exchange and FX/CFD connection directory; market coverage is reported separately below.
    let providers = [
        ("binance_spot","Binance Spot","exchange","crypto_spot","REST historical aggregate trades","historical_backtest_available",true),
        ("binance_usdm","Binance USD-M","exchange","crypto_derivatives","REST historical trades, funding, mark price and recent open interest","historical_backtest_proxy_available",true),
        ("binance_coinm","Binance COIN-M","exchange","crypto_derivatives","DAPI historical trades and funding","inverse_execution_pending",false),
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
        ("ig","IG","forex_broker","forex_cfds","REST session-v3 OAuth tokens + account API","session_v3_adapter_available_execution_pending",true),
        ("fxcm","FXCM","forex_broker","forex_cfds","REST/streaming SDK; account eligibility required","adapter_scaffolded",true),
        ("capital_com","Capital.com","forex_broker","forex_cfds","REST + WebSocket","adapter_scaffolded",true),
        ("deriv","Deriv","forex_broker","forex_synthetics_options","WebSocket + REST","adapter_scaffolded",true),
        ("xtb","XTB","forex_broker","forex_cfds","xAPI socket/WebSocket","adapter_scaffolded",true),
        ("pepperstone","Pepperstone","forex_broker","forex_cfds","MT5 terminal Python bridge; cTrader Open API is a separate, unimplemented route","mt5_bridge_available",true),
        ("ic_markets","IC Markets","forex_broker","forex_cfds","MT5 terminal Python bridge; cTrader Open API is a separate, unimplemented route","mt5_bridge_available",true),
        ("ctrader","cTrader Open API","forex_broker","forex_cfds","OAuth 2.0 authorization + JSON WebSocket account discovery; execution adapter not yet implemented","oauth_account_discovery_available",true),
        ("forex_com","FOREX.com","forex_broker","forex_cfds","REST API; regional eligibility required","adapter_scaffolded",true),
        ("cmc_markets","CMC Markets","forex_broker","forex_cfds","REST API; account eligibility required","adapter_scaffolded",true),
        ("hfm","HFM","forex_broker","forex_cfds","MT5 terminal Python bridge; direct public retail REST API not verified","mt5_bridge_available",true),
        ("xm","XM","forex_broker","forex_cfds","MT5 terminal Python bridge; partner API is not trading API","mt5_bridge_available",true),
        ("exness","Exness","forex_broker","forex_cfds","Native signed Trader API; account/instrument/quotes and limited market execution","native_execution_adapter_available",true),
        ("fxpesa","FXPesa / EGM Securities","forex_broker","forex_cfds","MT5 terminal Python bridge; public trading API unverified","mt5_bridge_available",true),
        ("fxtm","FXTM","forex_broker","forex_cfds","MT5 terminal Python bridge; direct API access to confirm","mt5_bridge_available",true),
        ("windsor","Windsor Brokers","forex_broker","forex_cfds","MT5 terminal Python bridge; provider account and entity eligibility required","mt5_bridge_available",true),
        ("ingot_ke","INGOT Kenya","forex_broker","forex_cfds","MT5 terminal Python bridge; Kenya entity and account eligibility required","mt5_bridge_available",true),
        ("admirals","Admirals","forex_broker","forex_cfds","MT5 terminal Python bridge; account type and jurisdiction eligibility required","mt5_bridge_available",true),
        ("fp_markets","FP Markets","forex_broker","forex_cfds","MT5 terminal Python bridge; Kenya entity and account eligibility required","mt5_bridge_available",true),
        ("ava_trade_kenya","AvaTrade Kenya","forex_broker","forex_cfds","MT5 terminal Python bridge; Kenya entity and MT5 account eligibility required","mt5_bridge_available",true),
    ];
    let items: Vec<Value> = providers.iter().map(|(id,name,kind,assets,api,status,selectable)| json!({
        "id": id, "name": name, "provider_kind": kind, "asset_classes": assets,
        "api": api, "documentation_url": match *id {
            "binance_spot" => "https://developers.binance.com/docs/binance-spot-api-docs/rest-api/market-data-endpoints",
            "binance_usdm" => "https://developers.binance.com/docs/derivatives/usds-margined-futures/general-info",
            "binance_coinm" => "https://developers.binance.com/docs/derivatives/coin-margined-futures/market-data",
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
            "ctrader" => "https://help.ctrader.com/open-api/account-authentication/",
            "forex_com" => "https://www.forex.com/en-us/developer/",
            "cmc_markets" => "https://www.cmcmarkets.com/en/platforms/api",
            "hfm" => "https://www.hfm.com/int/en/platforms/trading-platforms-comparison",
            "xm" => "https://www.xm.com/platforms",
            "exness" => "https://www.exness-api.com/trading/get-started",
            "fxpesa" => "https://www.fxpesa.com/ke-en/platforms/",
            "fxtm" => "https://www.forextime.com/",
            "windsor" => "https://windsorbrokers.com/tools/trading-platforms/mt5-platforms/",
            "ingot_ke" => "https://www.ingot.io/KE/en-KE/trade-essentials/platforms/metatrader5",
            "admirals" => "https://admiralmarkets.com/faq/platforms-faq",
            "fp_markets" => "https://www.fpmarkets.co.ke/platforms/mt5/",
            "ava_trade_kenya" => "https://www.avatrade.com/trading-platforms/metatrader-5",
            _ => ""
        }, "execution_status": status, "selectable": selectable,
        "execution_ready": false,
        "adapter_registered": false,
        "published_minimum_deposit": match *id { "hfm" => "No account minimum stated for Cent/Premium; payment rail minimum unconfirmed", "xm" => "$5 (published estimate; confirm current account/payment method)", "exness" => "$10 (published estimate; confirm current account/payment method)", "fxpesa" => "Around $10 (published estimate; confirm current account/payment method)", "fxtm" => "$30 (published estimate; confirm current account/payment method)", _ => "Not verified" },
        "kes_200_funding_status": match *id { "hfm" => "payment_minimum_unconfirmed", "xm" | "exness" | "fxpesa" | "fxtm" => "above_kes_200_target", _ => "not_verified" },
        "note": if matches!(*id, "hfm" | "xm" | "fxpesa" | "fxtm" | "pepperstone" | "ic_markets" | "windsor" | "ingot_ke" | "admirals" | "fp_markets" | "ava_trade_kenya") {
            "Shared MT5 bridge adapter is implemented. It registers only with a configured HTTPS bridge, bearer token and account allowlist; provider/account conformance is still required."
        } else if *id == "ig" {
            "Official IG session-v3 token connection, encrypted token refresh, account discovery and owner-scoped authorization are implemented. Trading remains fail-closed pending native market, margin, protection and reconciliation conformance."
        } else if *id == "ctrader" {
            "Official cTrader OAuth authorization, token refresh, JSON WebSocket account discovery and owner-scoped trading-scope verification are implemented. Trading remains fail-closed pending native account, symbol, quote, margin, protection and reconciliation conformance."
        } else if *id == "exness" {
            "Native Exness adapter supports signed account/instrument reads, account-scoped live tick streaming, quote ingestion into the shared state-paced engine, and risk-checked market orders with native attached stops. Live dispatch remains locked behind operator release, wallet, account, risk and kill-switch gates."
        } else if *id == "binance_spot" {
            "Historical Spot aggregate trades stream on demand through the shared Qoin state-paced engine and fully funded long-only cash simulator. This is not a live order adapter."
        } else if *id == "binance_usdm" {
            "Historical USD-M trades, funding, mark-price and retained open-interest observations stream on demand through the shared Qoin state-paced engine. Execution is a 1x long/short cash-equivalent proxy; futures margin, liquidation and contract-specific collateral are not modeled."
        } else if *id == "binance_coinm" {
            "Historical DAPI ingestion exists, but backtests are disabled until inverse-contract P&L, base-asset fees/funding and verified contract metadata are integrated. Not selectable for execution."
        } else {
            "Provider-specific adapter remains fail-closed until its documented API is implemented and conformance-tested."
        }
    })).collect();
    json!({
        "version": 3,
        "count": items.len(),
        "max_selected": 20,
        "market_classes": [
            "forex", "equity", "etf", "index", "commodity", "fixed_income",
            "futures", "options", "forwards", "perpetual_swaps", "crypto_spot"
        ],
        "market_data_coverage": {
            "forex": {
                "implemented_sources": ["exness", "hfm", "xm", "fxpesa", "fxtm", "finnhub"],
                "limitations": "Broker/account entitlements apply; Finnhub coverage depends on plan and symbol."
            },
            "equities": {
                "implemented_sources": ["finnhub"],
                "candidate_sources": ["massive_polygon", "alpaca", "databento", "exchange_authorized_feeds"],
                "limitations": "Exchange and symbol entitlements depend on the Finnhub plan; no direct exchange feed is implied."
            },
            "etfs": {
                "implemented_sources": ["finnhub"],
                "limitations": "ETF coverage depends on Finnhub plan and symbol entitlement; corporate-action and fund metadata are not implied."
            },
            "indices_and_commodities": {
                "implemented_sources": ["finnhub"],
                "limitations": "Coverage and whether a value is an index, spot reference or broker CFD depend on the source instrument."
            },
            "fixed_income": {
                "implemented_sources": [],
                "candidate_sources": ["licensed_bond_market_data", "exchange_authorized_feeds"],
                "limitations": "No live bond price, yield-curve instrument or fixed-income execution feed is currently connected."
            },
            "futures": {
                "implemented_sources": ["binance_usdm"],
                "candidate_sources": ["databento", "cme_authorized_feeds", "ice_authorized_feeds"],
                "limitations": "The connected market-data feed is crypto USD-M only. Its backtest uses a 1x long/short cash-equivalent execution proxy; maintenance margin, liquidation, contract-specific collateral and other listed futures are not modeled."
            },
            "options": {
                "implemented_sources": [],
                "candidate_sources": ["deribit", "databento", "exchange_authorized_feeds"],
                "limitations": "Options valuation research primitives exist; live options chains, greeks feeds and historical options data are not connected."
            },
            "forwards": {
                "implemented_sources": [],
                "limitations": "Forward fair-value research calculation exists; no live forward quote or forward execution adapter is connected."
            },
            "perpetual_swaps": {
                "implemented_sources": ["binance_usdm"],
                "limitations": "The connected perpetual-swap market data is crypto USD-M only. Backtest execution is a 1x long/short cash-equivalent proxy, not a full exchange margin/liquidation model; no FX, equity or commodity perpetual market is implied."
            },
            "crypto_spot": {
                "implemented_sources": ["binance_spot", "coinbase_advanced_trade", "kraken_spot"],
                "limitations": "Binance Spot has an on-demand historical aggregate-trade backtest adapter. Coinbase and Kraken entries describe existing live trade feeds, not an equivalent historical import; full level-2 history is not available."
            },
            "crypto_derivatives": {
                "implemented_sources": ["binance_usdm"],
                "limitations": "Binance USD-M is the only connected crypto derivatives market-data feed. COIN-M backtests remain disabled pending inverse settlement accounting; historical liquidation observations are not currently supplied by the adapter."
            }
        },
        "derivatives_research": {
            "implemented_models": ["european_options_black_scholes", "futures_and_forward_fair_value", "interest_rate_swap_npv"],
            "market_data_connected": false,
            "execution_authorized": false
        },
        "live_execution_capability": true,
        "execution_enabled": false,
        "items": items,
        "warning": "Funspot supports full-money live trading as a product capability. Runtime adapter registration, account eligibility, broker funding, risk approval and release controls determine whether a specific live route is available. Paper sessions are optional research tools."
    })
}

pub async fn get_brokers(State(state): State<AppState>) -> impl IntoResponse {
    let configured = state.broker_registry.configured_brokers().unwrap_or_default();
    let mut payload = catalogue();
    let configured_set: std::collections::HashSet<String> =
        configured.iter().map(|id| id.to_ascii_lowercase()).collect();
    if let Some(items) = payload.get_mut("items").and_then(Value::as_array_mut) {
        for item in items {
            let Some(id) = item.get("id").and_then(Value::as_str).map(str::to_owned) else { continue; };
            let registered = configured_set.contains(&id.to_ascii_lowercase());
            item["adapter_registered"] = json!(registered);
            if registered {
                item["execution_status"] = json!(match id.as_str() {
                    "exness" => "native_execution_adapter_registered",
                    "hfm" | "xm" | "fxpesa" | "fxtm" | "pepperstone" | "ic_markets" | "windsor" | "ingot_ke" | "admirals" | "fp_markets" | "ava_trade_kenya" => "mt5_bridge_adapter_registered",
                    _ => "execution_adapter_registered",
                });
            } else if matches!(id.as_str(), "hfm" | "xm" | "fxpesa" | "fxtm" | "pepperstone" | "ic_markets") {
                item["execution_status"] = json!("mt5_bridge_not_configured");
            }
        }
    }
    let release_approved = std::env::var("QOIN_LIVE_EXECUTION_APPROVED")
        .map(|value| matches!(value.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on"))
        .unwrap_or(false);
    let operator_enabled = state.trading_controls.find_one(
        mongodb::bson::doc! { "_id": "execution" }, None
    ).await.ok().flatten().and_then(|control| control.get_bool("enabled").ok()).unwrap_or(false);
    let execution_enabled = release_approved && operator_enabled && !configured.is_empty();
    payload["configured_execution_adapters"] = json!(configured);
    payload["live_execution_capability"] = json!(true);
    payload["execution_enabled"] = json!(execution_enabled);
    payload["warning"] = json!(
        "Funspot supports full-money live trading as a product capability. Runtime adapter registration, account eligibility, broker funding, risk approval and release controls determine whether a specific live route is available. Paper sessions are optional research tools."
    );
    Json(payload)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn directory_exposes_multi_market_scope_without_false_readiness() {
        let value = catalogue();
        let items = value["items"].as_array().unwrap();
        assert_eq!(items.len(), 32);
        let mut ids = std::collections::HashSet::new();
        for item in items {
            assert!(ids.insert(item["id"].as_str().unwrap()));
            assert_eq!(item["selectable"], item["id"].as_str() != Some("binance_coinm"));
            assert_eq!(item["execution_ready"], false);
            assert!(!item["documentation_url"].as_str().unwrap_or("").is_empty());
        }
        let classes = value["market_classes"].as_array().unwrap();
        for class in ["forex", "equity", "etf", "index", "commodity", "fixed_income", "futures", "options", "forwards", "perpetual_swaps", "crypto_spot"] {
            assert!(classes.iter().any(|item| item == class), "missing market class {class}");
        }
        assert_eq!(value["market_data_coverage"]["forex"]["implemented_sources"][0], "exness");
        assert_eq!(value["market_data_coverage"]["equities"]["implemented_sources"][0], "finnhub");
        assert_eq!(value["market_data_coverage"]["futures"]["implemented_sources"][0], "binance_usdm");
        let spot = items.iter().find(|item| item["id"] == "binance_spot").unwrap();
        assert_eq!(spot["execution_status"], "historical_backtest_available");
        assert_eq!(spot["selectable"], true);
        let usdm = items.iter().find(|item| item["id"] == "binance_usdm").unwrap();
        assert_eq!(usdm["execution_status"], "historical_backtest_proxy_available");
        let coinm = items.iter().find(|item| item["id"] == "binance_coinm").unwrap();
        assert_eq!(coinm["execution_status"], "inverse_execution_pending");
        assert_eq!(coinm["selectable"], false);
        assert_eq!(value["market_data_coverage"]["perpetual_swaps"]["implemented_sources"][0], "binance_usdm");
        assert_eq!(value["market_data_coverage"]["fixed_income"]["implemented_sources"].as_array().unwrap().len(), 0);
        assert_eq!(value["market_data_coverage"]["options"]["implemented_sources"].as_array().unwrap().len(), 0);
        assert_eq!(value["market_data_coverage"]["crypto_derivatives"]["implemented_sources"][0], "binance_usdm");
        assert_eq!(value["derivatives_research"]["market_data_connected"], false);
        assert_eq!(value["derivatives_research"]["execution_authorized"], false);
        assert_eq!(value["max_selected"], 20);
        assert_eq!(value["live_execution_capability"], true);
        assert_eq!(value["execution_enabled"], false);
        for id in ["hfm", "xm", "exness", "fxpesa", "fxtm", "pepperstone", "ic_markets", "windsor", "ingot_ke", "admirals", "fp_markets", "ava_trade_kenya"] {
            assert!(items.iter().any(|item| item["id"] == id));
        }
        let exness = items.iter().find(|item| item["id"] == "exness").unwrap();
        assert_eq!(exness["execution_status"], "native_execution_adapter_available");
        assert_eq!(exness["execution_ready"], false);
        assert_eq!(exness["kes_200_funding_status"], "above_kes_200_target");
        for id in ["pepperstone", "ic_markets"] {
            let provider = items.iter().find(|item| item["id"] == id).unwrap();
            // The MT5 bridge transport exists, but broker-specific account
            // connectivity and trading authorization remain unverified.
            assert_eq!(provider["execution_status"], "mt5_bridge_available");
            assert_eq!(provider["execution_ready"], false);
        }
        let hfm = items.iter().find(|item| item["id"] == "hfm").unwrap();
        assert_eq!(hfm["execution_status"], "mt5_bridge_available");
        assert_eq!(hfm["kes_200_funding_status"], "payment_minimum_unconfirmed");
    }
}
