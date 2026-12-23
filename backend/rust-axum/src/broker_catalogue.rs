//! Public broker/exchange directory. Catalogue membership is not account connectivity.
use axum::{extract::State, response::IntoResponse, Json};
use crate::models::AppState;
use serde_json::{json, Value};

pub fn catalogue() -> Value {
    // Exchange and FX/CFD connection directory; market coverage is reported separately below.
    let providers = [
        ("binance_spot","Binance Spot","exchange","crypto_spot","REST historical aggregate trades","historical_backtest_available",true),
        ("binance_usdm","Binance USD-M","exchange","crypto_derivatives","REST historical trades, funding, mark price and recent open interest","historical_backtest_proxy_available",true),
        ("binance_coinm","Binance COIN-M","exchange","crypto_derivatives","DAPI historical trades, funding, mark prices and retained open interest","historical_inverse_backtest_available_execution_disabled",false),
        ("coinbase_advanced_trade","Coinbase Advanced Trade","exchange","crypto","REST + WebSocket","adapter_scaffolded",true),
        ("kraken_spot","Kraken Spot","exchange","crypto","REST + WebSocket","adapter_scaffolded",true),
        ("bybit","Bybit","exchange","crypto","REST + WebSocket","adapter_scaffolded",true),
        ("okx","OKX","exchange","crypto","REST + WebSocket","adapter_scaffolded",true),
        ("bitget","Bitget","exchange","crypto","REST + WebSocket","adapter_scaffolded",true),
        ("gate_io","Gate.io","exchange","crypto","REST + WebSocket","adapter_scaffolded",true),
        ("kucoin","KuCoin","exchange","crypto","REST + WebSocket","adapter_scaffolded",true),
        ("deribit","Deribit","exchange","crypto_derivatives","REST + WebSocket","adapter_scaffolded",true),
        ("hyperliquid","Hyperliquid","exchange","crypto_perpetuals","JSON-RPC + WebSocket","adapter_scaffolded",true),
        ("oanda","OANDA","forex_broker","forex_cfds","REST v20 + streaming","read_only_market_data_available_execution_pending",true),
        ("alpaca","Alpaca","stock_broker","equities","REST account API + historical OHLCV bars","historical_bars_available_execution_pending",true),
        ("ig","IG","forex_broker","forex_cfds","REST session-v3 OAuth tokens + account API","session_v3_adapter_available_execution_pending",true),
        ("fxcm","FXCM","forex_broker","forex_cfds","REST/streaming SDK; account eligibility required","adapter_scaffolded",true),
        ("capital_com","Capital.com","forex_broker","forex_cfds","REST + WebSocket","adapter_scaffolded",true),
        ("deriv","Deriv","forex_broker","forex_synthetics_options","WebSocket + REST","adapter_scaffolded",true),
        ("xtb","XTB","forex_broker","forex_cfds","xAPI socket/WebSocket","adapter_scaffolded",true),
        ("ctrader","cTrader Open API","forex_broker","forex_cfds","OAuth 2.0 authorization + JSON WebSocket account discovery; execution adapter not yet implemented","oauth_account_discovery_available",true),
        ("forex_com","FOREX.com","forex_broker","forex_cfds","REST API; regional eligibility required","adapter_scaffolded",true),
        ("cmc_markets","CMC Markets","forex_broker","forex_cfds","REST API; account eligibility required","adapter_scaffolded",true),
        ("exness","Exness","forex_broker","forex_cfds","Native signed Exness Trader API; eligible Exness Terminal accounts only; execution capability remains limited and is not yet registered in the generic broker runtime","native_api_limited",true),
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
            "alpaca" => "https://docs.alpaca.markets/docs/getting-started",
            "ig" => "https://labs.ig.com/",
            "fxcm" => "https://fxcm-api.readthedocs.io/",
            "capital_com" => "https://open-api.capital.com/",
            "deriv" => "https://api.deriv.com/",
            "xtb" => "https://xopenhub.pro/api/xapi/",
            "ctrader" => "https://help.ctrader.com/open-api/account-authentication/",
            "forex_com" => "https://www.forex.com/en-us/developer/",
            "cmc_markets" => "https://www.cmcmarkets.com/en/platforms/api",
            "exness" => "https://www.exness-api.com/trading/get-started",
            _ => ""
        }, "execution_status": status, "selectable": selectable,
        "execution_ready": false,
        "adapter_registered": false,
        "connection_note": if *id == "exness" {
            "Owner-scoped Trader API credentials, account validation and instrument discovery are implemented. Native market-data access is available; generic live execution remains fail-closed pending full conformance."
        } else if *id == "oanda" {
            "Owner-scoped personal-token connection, account validation, instrument discovery and read-only v20 pricing are implemented. Live execution is not enabled."
        } else if *id == "alpaca" {
            "Owner-scoped API-key connection, account verification and historical OHLCV bars are implemented. Live execution remains fail-closed pending native execution conformance."
        } else if *id == "ig" {
            "Official IG session-v3 token connection, encrypted token refresh, account discovery and owner-scoped authorization are implemented. Trading remains fail-closed pending native market, margin, protection and reconciliation conformance."
        } else if *id == "ctrader" {
            "Official cTrader OAuth authorization, token refresh, JSON WebSocket account discovery and owner-scoped trading-scope verification are implemented. Trading remains fail-closed pending native account, symbol, quote, margin, protection and reconciliation conformance."
        } else if *id == "binance_spot" {
            "Historical Spot aggregate trades stream on demand through the shared Qoin state-paced engine and fully funded long-only cash simulator. This is not a live order adapter."
        } else if *id == "binance_usdm" {
            "Historical USD-M trades, funding, mark-price and retained open-interest observations stream on demand through the shared Qoin state-paced engine. Execution is a 1x long/short cash-equivalent proxy; futures margin, liquidation and contract-specific collateral are not modeled."
        } else if *id == "binance_coinm" {
            "Historical COIN-M DAPI replay uses verified contract face value and inverse-price accounting. P&L, fees and funding settle in the verified margin coin; live execution remains disabled."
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
                "implemented_sources": ["binance_options"],
                "candidate_sources": ["deribit", "databento", "exchange_authorized_feeds"],
                "limitations": "Public Binance Options catalogue, trade, ticker and book streams are available when a Binance market-data account is selected. Full historical options coverage, complete Greeks/volatility surfaces and live options execution are not implied."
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
                "implemented_sources": ["binance_spot"],
                "candidate_sources": ["coinbase_advanced_trade", "kraken_spot"],
                "limitations": "Binance Spot is the only provider with a connected native live scanner snapshot and historical aggregate-trade adapter. Coinbase Advanced Trade and Kraken remain catalogue/scaffold entries without connected canonical ingestion; they are not counted as live market-data coverage."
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
        "warning": "Qoin exposes live-trading workflows, but runtime adapter registration is not execution approval. No provider is live-eligible until account-scoped persistent conformance evidence, risk, funding and release controls have all passed. Unsupported provider operations remain unavailable. Paper sessions are optional research tools."
    })
}

fn annotate_runtime_adapter_status(item: &mut Value, registered: bool) {
    item["adapter_registered"] = json!(registered);
    // Registration proves only that a runtime adapter can be resolved. It does
    // not certify account-scoped execution, native protection, idempotency,
    // fills, cancellation or reconciliation. Keep it separate from readiness.
    item["runtime_adapter_status"] = json!(
        if registered { "registered_unverified" } else { "not_registered" }
    );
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
            annotate_runtime_adapter_status(item, registered);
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
        "Qoin exposes live-trading workflows, but runtime adapter registration is not execution approval. No provider is live-eligible until account-scoped persistent conformance evidence, risk, funding and release controls have all passed. Unsupported provider operations remain unavailable. Paper sessions are optional research tools."
    );
    Json(payload)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn runtime_registration_is_not_execution_conformance() {
        let mut item = serde_json::json!({
            "execution_status":"session_v3_adapter_available_execution_pending",
            "execution_ready":false,
            "adapter_registered":false
        });
        annotate_runtime_adapter_status(&mut item, true);
        assert_eq!(item["execution_status"], "session_v3_adapter_available_execution_pending");
        assert_eq!(item["execution_ready"], false);
        assert_eq!(item["runtime_adapter_status"], "registered_unverified");
    }

    #[test]
    fn directory_exposes_multi_market_scope_without_false_readiness() {
        let value = catalogue();
        let items = value["items"].as_array().unwrap();
        assert_eq!(items.len(), 22);
        let mut ids = std::collections::HashSet::new();
        for item in items {
            assert!(ids.insert(item["id"].as_str().unwrap()));
            assert_eq!(item["selectable"], !matches!(item["id"].as_str(), Some("binance_coinm" | "exness")));
            assert_eq!(item["execution_ready"], false);
            assert!(!item["documentation_url"].as_str().unwrap_or("").is_empty());
        }
        let classes = value["market_classes"].as_array().unwrap();
        for class in ["forex", "equity", "etf", "index", "commodity", "fixed_income", "futures", "options", "forwards", "perpetual_swaps", "crypto_spot"] {
            assert!(classes.iter().any(|item| item == class), "missing market class {class}");
        }
        assert_eq!(value["market_data_coverage"]["forex"]["limitations"], "Broker/account entitlements apply; Finnhub coverage depends on plan and symbol.");
        assert_eq!(value["market_data_coverage"]["equities"]["implemented_sources"][0], "finnhub");
        assert_eq!(value["market_data_coverage"]["futures"]["implemented_sources"][0], "binance_usdm");
        let spot = items.iter().find(|item| item["id"] == "binance_spot").unwrap();
        assert_eq!(spot["execution_status"], "historical_backtest_available");
        assert_eq!(spot["selectable"], true);
        let usdm = items.iter().find(|item| item["id"] == "binance_usdm").unwrap();
        assert_eq!(usdm["execution_status"], "historical_backtest_proxy_available");
        let coinm = items.iter().find(|item| item["id"] == "binance_coinm").unwrap();
        assert_eq!(coinm["execution_status"], "historical_inverse_backtest_available_execution_disabled");
        assert_eq!(coinm["selectable"], false);
        assert_eq!(value["market_data_coverage"]["perpetual_swaps"]["implemented_sources"][0], "binance_usdm");
        assert_eq!(value["market_data_coverage"]["fixed_income"]["implemented_sources"].as_array().unwrap().len(), 0);
        assert_eq!(value["market_data_coverage"]["options"]["implemented_sources"], serde_json::json!(["binance_options"]));
        assert_eq!(value["market_data_coverage"]["crypto_derivatives"]["implemented_sources"][0], "binance_usdm");
        assert_eq!(value["market_data_coverage"]["crypto_spot"]["implemented_sources"], serde_json::json!(["binance_spot"]));
        for candidate in ["coinbase_advanced_trade", "kraken_spot"] {
            assert!(value["market_data_coverage"]["crypto_spot"]["candidate_sources"]
                .as_array().unwrap().iter().any(|source| source == candidate));
        }
        assert_eq!(value["derivatives_research"]["market_data_connected"], false);
        assert_eq!(value["derivatives_research"]["execution_authorized"], false);
        assert_eq!(value["max_selected"], 20);
        assert_eq!(value["live_execution_capability"], true);
        assert_eq!(value["execution_enabled"], false);
        let exness = items.iter().find(|item| item["id"] == "exness").unwrap();
        assert_eq!(exness["execution_status"], "native_api_limited");
        assert_eq!(exness["execution_ready"], false);
    }
}
