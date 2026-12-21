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
#[allow(dead_code)]
// Staged subsystems remain intentionally unmounted until their ordered integration steps.
#[allow(dead_code)]
mod adaptive_learning;
mod edge_lifecycle;
pub mod adaptive_mechanics;
mod adaptive_mechanics_api;
pub mod state_paced;
pub(crate) mod state_paced_backtest;
mod legacy_write_guards;
#[allow(dead_code)]
mod algorithm_catalogue;
#[allow(dead_code)]
mod algorithm_entitlements;
#[allow(dead_code)]
mod edge_strategy;
#[allow(dead_code)]
mod backtest;
#[allow(dead_code)]
mod backtest_execution;
#[allow(dead_code)]
mod backtest_validation;
mod backtest_diagnostics;
mod backtest_replay_api;
#[allow(dead_code)]
mod backtest_jobs;
mod backtest_sessions;
#[allow(dead_code)]
mod research_statistics;
#[allow(dead_code)]
mod set_ledger;
#[allow(dead_code)]
mod order_safety;
mod execution_lifecycle;
#[allow(dead_code)]
mod execution_accounting;
mod broker_contract;
mod providers;
#[allow(dead_code)]
mod broker_adapter_skeleton;
mod binance_spot_broker_adapter;
#[allow(dead_code)]
mod binance_futures_rest;
#[allow(dead_code)]
mod broker_mock;
mod broker_catalogue;
mod qoin_identity;
mod qoin_auth;
mod broker_env;
mod broker_credentials;
mod broker_oauth;
mod ig_broker_adapter;
mod ctrader_broker_adapter;
mod broker_env_api;
mod exness_api;
#[allow(dead_code)]
mod broker_allocation;
#[allow(dead_code)]
mod broker_allocation_policy;
#[allow(dead_code)]
mod broker_fanout;
#[allow(dead_code)]
mod market_data_quality;
#[allow(dead_code)]
mod market_data_backfill;
#[allow(dead_code)]
mod binance_coinm_contract;
#[allow(dead_code)]
mod binance_usdm_contract;
#[allow(dead_code)]
mod market_data_health;
#[allow(dead_code)]
mod v2_relationships;
#[allow(dead_code)]
mod v2_evaluation;
mod paper_session;
mod operating_cycle;
mod notifications;
#[allow(dead_code)]
mod payments;
mod broker_funding;
use operating_cycle::{CycleConfig, OperatingCycle};
use paper_session::PaperSession;
pub(crate) mod market_instrument;
mod market_vector;
#[allow(dead_code)]
mod market_vector_api;
mod derivatives_api;
mod mechanics_3d_api;
mod market_mechanics_api;
mod forex_routing;
use edge_strategy::{EdgeStrategy, STRATEGY_KEY};
use qoin_vector_engine::{aggregate_horizon, decide as decide_signal, evaluate_multi_horizon, EngineConfig, ForceObservation, Horizon, HorizonInput, MarketEvent as HorizonMarketEvent, Signal};
#[allow(dead_code)]

mod models;
mod handlers;
mod live_execution;
#[allow(dead_code)]
mod routes;
mod scanner_worker;
pub(crate) use models::*;

#[tokio::main]
async fn main() {
    routes::run().await;
}
