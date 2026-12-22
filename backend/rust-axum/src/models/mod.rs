#![allow(unused_imports)]
use super::*;

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) struct MarketEvent {
    pub(crate) event_id: String,
    pub(crate) venue: String,
    pub(crate) symbol: String,
    pub(crate) event_type: String,
    pub(crate) ts_ms: i64,
    #[serde(default)] pub(crate) price: Option<f64>,
    #[serde(default)] pub(crate) size: Option<f64>,
    #[serde(default)] pub(crate) side: Option<String>,
    #[serde(default)] pub(crate) bid: Option<f64>,
    #[serde(default)] pub(crate) ask: Option<f64>,
    #[serde(default)] pub(crate) bid_size: Option<f64>,
    #[serde(default)] pub(crate) ask_size: Option<f64>,
    #[serde(default)] pub(crate) funding_rate: Option<f64>,
    #[serde(default)] pub(crate) open_interest: Option<f64>,
    #[serde(default)] pub(crate) liquidation_side: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub(crate) struct SymbolState {
    #[serde(default)] pub(crate) venue: String,
    pub(crate) symbol: String,
    pub(crate) event_count: usize,
    pub(crate) last_event_ts_ms: Option<i64>,
    #[serde(default)] pub(crate) last_event_id: Option<String>,
    #[serde(default)] pub(crate) last_event_venue: Option<String>,
    pub(crate) last_price: Option<f64>,
    #[serde(default)] pub(crate) mark_price: Option<f64>,
    #[serde(default)] pub(crate) basis_bps: Option<f64>,
    pub(crate) spread_bps: Option<f64>,
    #[serde(default)] pub(crate) best_bid: Option<f64>,
    #[serde(default)] pub(crate) best_ask: Option<f64>,
    #[serde(default)] pub(crate) last_book_ts_ms: Option<i64>,
    #[serde(default)] pub(crate) liquidity_imbalance: f64,
    #[serde(default)] pub(crate) liquidity_available: bool,
    #[serde(default)] pub(crate) last_trade_ts_ms: Option<i64>,
    #[serde(default)] pub(crate) last_price_ts_ms: Option<i64>,
    #[serde(skip)] pub(crate) recent_return_observations: VecDeque<(i64, f64)>,
    pub(crate) signed_flow: f64,
    #[serde(default)] pub(crate) classified_trade_size: f64,
    #[serde(default)] pub(crate) last_signed_trade_ts_ms: Option<i64>,
    pub(crate) total_trade_size: f64,
    #[serde(default)] pub(crate) total_trade_quote_volume: f64,
    #[serde(default)] pub(crate) signed_quote_flow: f64,
    #[serde(default)] pub(crate) trade_count: u64,
    #[serde(default)] pub(crate) bid_depth_size: Option<f64>,
    #[serde(default)] pub(crate) ask_depth_size: Option<f64>,
    pub(crate) order_flow_imbalance: f64,
    pub(crate) event_intensity: f64,
    pub(crate) ewma_abs_return: f64,
    pub(crate) funding_rate: Option<f64>,
    #[serde(default)] pub(crate) last_funding_ts_ms: Option<i64>,
    pub(crate) open_interest: Option<f64>,
    #[serde(default)] pub(crate) last_open_interest_change_ts_ms: Option<i64>,
    #[serde(default)] pub(crate) open_interest_change: f64,
    #[serde(default)] pub(crate) liquidation_pressure: f64,
    #[serde(default)] pub(crate) last_liquidation_ts_ms: Option<i64>,
    pub(crate) liquidation_events: usize,
    pub(crate) last_liquidation_side: Option<String>,
    pub(crate) state_quality: f64,
}

/// Explicit, bounded request for the production Mongo-backed state-paced replay.
#[derive(Clone)]
pub(crate) struct AppState {
    pub(crate) stream: broadcast::Sender<serde_json::Value>,
    pub(crate) database: mongodb::Database,
    pub(crate) events: Collection<Document>,
    pub(crate) dataset_manifests: Collection<Document>,
    pub(crate) backtest_sessions: Collection<Document>,
    pub(crate) backtest_jobs: Collection<Document>,
    pub(crate) state_paced_decisions: Collection<Document>,
    pub(crate) session_checkpoints: Collection<Document>,
    pub(crate) positions: Collection<Document>,
    pub(crate) backtest_runs: Collection<Document>,
    pub(crate) backtest_fills: Collection<Document>,
    pub(crate) state_paced_sessions: Arc<RwLock<HashMap<String, state_paced::V1SessionState>>>,
    pub(crate) state_paced_config: state_paced::StatePacedConfig,
    pub(crate) strategies: Collection<Document>,
    pub(crate) orders: Collection<Document>,
    pub(crate) trading_controls: Collection<Document>,
    pub(crate) users: Collection<Document>,
    pub(crate) notifications: Collection<Document>,
    pub(crate) market_vectors: Collection<Document>,
    pub(crate) instrument_weight_states: Collection<Document>,
    pub(crate) market_instrument_definitions: Collection<Document>,
    pub(crate) weight_book: crate::asset_universe::ConcurrentWeightBook,
    pub(crate) algorithm_selections: Collection<Document>,
    pub(crate) broker_accounts: Collection<Document>,
    pub(crate) broker_registry: broker_contract::BrokerRegistry,
    pub(crate) broker_environment: Arc<broker_env::BrokerEnvironment>,
    pub(crate) identity_verifier: Option<qoin_identity::IdentityVerifier>,
    pub(crate) auth_secret: String,
    pub(crate) auth_email_api_key: String,
    pub(crate) auth_email_from: String,
    pub(crate) http_client: reqwest::Client,
    pub(crate) memory: Arc<RwLock<HashMap<String, SymbolState>>>,
    pub(crate) symbol_ingest_locks: Arc<Vec<tokio::sync::Mutex<()>>>,
    pub(crate) active_strategy: Arc<RwLock<EdgeStrategy>>,
    pub(crate) signal_config: EngineConfig,
    pub(crate) signal_strategy_version: String,
    pub(crate) recovery_replayed_events: u64,
    pub(crate) recovery_skipped_events: u64,
    pub(crate) operating_cycles: Collection<Document>,
    pub(crate) paper_sessions: Collection<Document>,
    pub(crate) paper_session_runs: Collection<Document>,
    pub(crate) paper_session_decisions: Collection<Document>,
    pub(crate) paper_session_trades: Collection<Document>,
    pub(crate) investment_plans: Collection<Document>,
    pub(crate) active_cycles: Arc<Mutex<HashMap<String, OperatingCycle>>>,
    pub(crate) active_paper_sessions: Arc<Mutex<HashMap<String, PaperSession>>>,
}

#[derive(Deserialize)]
pub(crate) struct MarketHorizonQuery { pub(crate) symbol: Option<String>, pub(crate) venue_id: Option<String>, pub(crate) min_events: Option<usize> }

#[derive(Deserialize)]
pub(crate) struct PaperHistoryQuery { pub(crate) symbol: Option<String>, pub(crate) cycle_id: Option<String>, pub(crate) limit: Option<i64> }

#[derive(Deserialize)]
pub(crate) struct PaperRunsQuery { pub(crate) limit: Option<i64> }

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct InvestmentPlan { pub(crate) goal: String, pub(crate) currency: String, pub(crate) monthly_contribution_minor: u64, pub(crate) target_amount_minor: Option<u64>, pub(crate) horizon_months: u16, pub(crate) updated_at: Option<String> }

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct InvestmentPlanRequest { pub(crate) goal: String, pub(crate) currency: String, pub(crate) monthly_contribution_minor: u64, pub(crate) target_amount_minor: Option<u64>, pub(crate) horizon_months: u16 }

#[derive(Deserialize)]
pub(crate) struct SignalRequest { pub(crate) observation: ForceObservation, pub(crate) has_open_position: bool }

#[derive(Deserialize)]
pub(crate) struct SymbolQuery { pub(crate) symbol: Option<String>, pub(crate) venue: Option<String> }

#[derive(Deserialize)]
pub(crate) struct StreamQuery { pub(crate) symbol: Option<String>, pub(crate) symbols: Option<String> }

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct AlgorithmSelectionRequest { pub(crate) symbol: String, pub(crate) algorithm_id: String, pub(crate) version: String }

#[derive(Deserialize)]
pub(crate) struct TradingControlRequest { pub(crate) enabled: bool }

#[derive(Debug, Clone, Serialize)]
pub(crate) struct StoredAlgorithmSelection { pub(crate) symbol: String, pub(crate) algorithm_id: String, pub(crate) version: String, pub(crate) selected_at_ms: i64 }

#[derive(Deserialize)]
pub(crate) struct HistoryQuery { pub(crate) symbol: Option<String>, pub(crate) venue: Option<String>, pub(crate) limit: Option<i64>, pub(crate) at_ms: Option<i64> }

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct ProviderHealthQuery {
    pub(crate) venue: Option<String>,
    pub(crate) symbol: Option<String>,
    pub(crate) max_age_ms: Option<i64>,
}

#[derive(Deserialize)]
pub(crate) struct MarketDataCoverageQuery {
    pub(crate) symbol: Option<String>,
    pub(crate) venue: Option<String>,
}

#[derive(Deserialize)]
pub(crate) struct DatasetManifestQuery { pub(crate) symbol: Option<String>, pub(crate) venue: Option<String>, pub(crate) limit: Option<i64> }

#[derive(Deserialize)]
pub(crate) struct NewsQuery { pub(crate) category: Option<String> }
