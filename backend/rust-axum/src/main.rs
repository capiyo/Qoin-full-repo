#![recursion_limit = "256"]

use axum::{
    extract::{ws::{Message, WebSocket, WebSocketUpgrade}, Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::IntoResponse,
    routing::{get, post},
    Json, Router,
};
use mongodb::{
    bson::{doc, Document},
    options::{FindOneOptions, FindOptions, IndexOptions, UpdateOptions},
    Client, Collection,
};
use serde::{Deserialize, Serialize};
use std::{collections::{BTreeMap, HashMap, HashSet, VecDeque}, env, sync::{Arc, RwLock}, time::Duration};
use futures_util::{SinkExt, StreamExt, TryStreamExt};
use tokio::sync::{broadcast, Mutex};
use tokio_tungstenite::connect_async;
use tower_http::trace::TraceLayer;

mod asset_universe;
#[allow(dead_code, unused_imports)] // Live checkpoint learning is invoked by handlers::ingest; append-only ledger replay remains opt-in.
mod adaptive_learning;
mod edge_lifecycle;
pub mod adaptive_mechanics;
mod adaptive_mechanics_api;
pub mod state_paced;
pub(crate) mod state_paced_backtest;
mod legacy_write_guards;
#[allow(dead_code)] // Preview/deprecated lifecycle states remain part of the public algorithm catalogue contract.
mod algorithm_catalogue;
// These isolated policy/model suites have no production call site. Keep them compiled in tests
// so their regression coverage remains active without shipping unused runtime code.
#[cfg(test)]
mod algorithm_entitlements;
mod edge_strategy;
#[allow(unused_imports)] // Replay fixtures and alternate vector models are imported only by the isolated backtest regression suite.
mod backtest;
#[allow(dead_code, unused_imports)] // Provider-neutral simulation primitives are retained until every backtest job uses the contract model.
mod backtest_execution;
#[allow(dead_code)] // Retained legacy validation implementation; its retired HTTP surface is intentionally unregistered.
mod backtest_validation;
mod backtest_diagnostics;
mod backtest_replay_api;

mod backtest_sessions;
mod research_statistics;
#[allow(dead_code)] // Legacy append-only relation-ledger writes remain opt-in; live adaptive state is checkpointed with the ingestion session.
mod set_ledger;
#[cfg(test)]
mod order_safety;
mod execution_lifecycle;
#[allow(dead_code)] // Verified-fill journal recovery remains retained while the live dispatcher integration is completed.
mod execution_accounting;
#[allow(dead_code)] // Unsupported provider financial lifecycle methods remain fail-closed until a real settlement adapter is certified.
mod broker_contract;
mod providers;
#[allow(dead_code)] // Fail-closed, non-registered provider placeholders keep unsupported catalogue entries explicitly non-ready.
#[cfg(test)]
mod broker_adapter_skeleton;
mod binance_spot_broker_adapter;
#[allow(dead_code, unused_imports)] // Native futures wallet/REST support remains available for the provider adapter conformance rollout.
mod binance_futures_rest;
#[cfg(test)]
mod broker_mock;
mod broker_catalogue;
mod qoin_identity;
mod qoin_auth;
mod broker_env;
#[allow(dead_code)] // Legacy Exness credential aliases remain for encrypted-record compatibility during provider-neutral migration.
mod broker_credentials;
mod broker_oauth;
mod ig_broker_adapter;
mod ctrader_broker_adapter;
mod broker_env_api;
mod exness_api;
#[allow(dead_code)] // Equal-allocation primitives remain retained until atomic multi-account dispatch and reconciliation are enabled.
mod broker_allocation;
#[allow(dead_code)] // Multi-account cost/risk planner remains retained until its all-child preflight is connected to live dispatch.
mod broker_allocation_policy;
#[allow(dead_code)] // Retained parent/child lifecycle and recovery model for the ordered live fan-out reconciliation work.
#[cfg(test)]
mod broker_fanout;
mod market_data_quality;
#[allow(dead_code, unused_imports)] // Bounded historical backfill controls remain retained for the scheduled backfill worker integration.
mod market_data_backfill;
#[cfg(test)]
mod binance_coinm_contract;
#[cfg(test)]
mod binance_usdm_contract;
mod market_data_health;

#[allow(dead_code)] // Research-only cross-instrument evaluation model reserved for Step 13; it has no order authority.
#[cfg(test)]
mod v2_evaluation;
mod paper_session;
mod operating_cycle;
mod notifications;
mod payments;
mod broker_funding;
mod broker_withdrawals;
mod broker_account_management;
use operating_cycle::{CycleConfig, OperatingCycle};
use paper_session::PaperSession;
pub(crate) mod market_instrument;
mod market_vector;

mod derivatives_api;
mod mechanics_3d_api;
mod market_mechanics_api;
mod forex_routing;
use edge_strategy::{EdgeStrategy, STRATEGY_KEY};
use qoin_vector_engine::{aggregate_horizon, decide as decide_signal, evaluate_multi_horizon, EngineConfig, ForceObservation, Horizon, HorizonInput, MarketEvent as HorizonMarketEvent, Signal};
#[allow(dead_code)] // Versioned DTOs include staged timing/replay contracts and persisted-response compatibility fields.
mod models;
mod handlers;
mod live_execution;
mod routes;
mod scanner_worker;
mod scanner_hierarchy;
mod scanner_catalogue;
mod trading_sessions;
pub(crate) use models::*;

#[tokio::main]
async fn main() {
    routes::run().await;
}
