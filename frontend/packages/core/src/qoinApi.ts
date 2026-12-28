import type { QoinMarketVector } from "./marketVector";
import { getQoinSessionTokenAsync, getQoinAuthUserId } from "./qoinAuth";
import { qoinQueryClient, qoinRequestKey, cachePolicyForPath, invalidateQoinCachesForMutation } from "@qoin/cache";
declare const process: { env: { EXPO_PUBLIC_QOIN_API_URL?: string; EXPO_PUBLIC_QOIN_WS_URL?: string } };
declare const __QOIN_API_URL__: string | undefined;

export type MarketForceObservation = {
  ofi: number;
  liquidity: number;
  volatility: number;
  funding: number;
  open_interest_change: number;
  liquidation_pressure: number;
  basis: number;
  spread_bps?: number | null;
  spread_age_ms?: number | null;
};

export type QoinDecision = "BUY" | "SELL" | "CLOSE" | "WAIT";
export type QoinRejectReason = "SPREAD_MISSING_OR_WIDE" | "SPREAD_STALE" | "LOW_MAGNITUDE" | "MISALIGNED" | "BOTH" | "FLAT_VECTOR";

export type QoinSignal = {
  decision: QoinDecision;
  action: string;
  score: number;
  alignment: number;
  angle_radians: number;
  angle_degrees: number;
  active_force_count: number;
  strategy_version: string;
  config_fingerprint: string;
  reject_reason: QoinRejectReason | null;
  rationale: string;
  /** Row-normalized Attend matrix; "attention" remains the compatibility field. */
  attend?: number[][];
  attention?: number[][];
  attended_features?: number[];
  /** [positive pressure, negative pressure], before volatility damping. */
  pulse?: [number, number];
  decision_vector?: [number, number];
  magnitude?: number;
  interaction_contribution?: number;
  feature_trace?: QoinFeatureTrace[];
};


export type QoinFeatureTrace = {
  name: string;
  raw_value: number;
  transform: string;
  scale: number;
  normalized_value: number;
  clamped_value: number;
  bullish_weight: number;
  bearish_weight: number;
  bullish_weighted_term: number;
  bearish_weighted_term: number;
  selected?: boolean;
  attended_value?: number;
  directional_weight?: number;
  directional_contribution?: number;
  interaction_contribution?: number;
  spacing?: number;
};
export type QoinDecisionDiagnostics = {
  spread_present: boolean;
  spread_within_limit: boolean;
  spread_fresh: boolean;
  alignment_passed: boolean;
  magnitude_passed: boolean;
  angle_passed: boolean;
  active_force_count: number;
  spread_limit_bps: number;
  signal_threshold: number;
  alignment_threshold: number;
  angle_limit_radians: number;
  universe_count?: number;
  trade_count?: number;
  spread_bps?: number | null;
  spread_ok?: boolean;
  quote_age_ms?: number | null;
  quote_fresh?: boolean;
  sample_ready?: boolean;
  threshold?: number;
  observed_trade_sizes?: number;
  missing_trade_sizes?: number;
};
export type QoinStrategySnapshot = {
  strategy_key: string;
  version: string;
  status: string;
  bullish_weights: Record<string, number>;
  bearish_weights: Record<string, number>;
  angular_threshold_degrees: number;
  magnitude_threshold: number;
  max_spread_bps: number;
  attention_scale: number;
  feature_scales: Record<string, number>;
  updated_at_ms: number;
};
export type QoinDecisionInputEvent = {
  event_id: string;
  venue: string;
  event_type: string;
  event_ts_ms: number;
  state_event_count: number;
  state_last_event_ts_ms?: number | null;
};
export type QoinAdaptiveTemporalScale = {
  name: string; learning_horizon_windows: number; observation_horizon_windows: number;
  decision_horizon_windows: number; edge_validity_horizon_windows: number;
};
export type QoinAdaptiveTemporalEstimate = {
  learning_horizon_windows: number; observation_horizon_windows: number;
  decision_horizon_windows: number; edge_validity_horizon_windows: number;
  temporal_confidence: number; temporal_uncertainty: number; relationship_stability: number;
  opportunity_maturity: number; edge_decay_pressure: number; lifecycle_status: string;
  dominant_scale: string; decision_eligible: boolean; scales: QoinAdaptiveTemporalScale[];
};
export type QoinEdgeScaleLearner = {
  name: string; observations: number; effective_horizon_windows: number; strength_mean: number; strength_m2: number;
  relationship_stability: number; convergence: number; maturity: number; decay_pressure: number;
  confidence: number; uncertainty: number; completed_outcomes: number; successful_outcomes: number;
  last_event_time_ms?: number | null;
};
export type QoinEdgeLifecycleTransition = { from: string; to: string; event_time_ms: number; reason: string };
export type QoinEdgeLifecycleState = {
  instrument_id: string; venue_id: string; schema_fingerprint: string; edge_id: string;
  generation: number; relationship_fingerprint: string; direction: string; originating_scale: string; lifecycle_status: string;
  first_detectable_at_ms: number; relationship_formed_at_ms: number;
  first_mature_at_ms?: number | null; validated_at_ms?: number | null;
  decision_eligible_at_ms?: number | null; first_deterioration_at_ms?: number | null;
  expired_at_ms?: number | null; invalidated_at_ms?: number | null;
  strength: number; maximum_strength: number; maturity: number; decay_progression: number;
  estimated_remaining_validity_windows: number; last_event_time_ms: number;
  data_availability_status: string; missed_observation_windows: number;
  dominant_scale: string; conflicting_scales: boolean; scales: QoinEdgeScaleLearner[]; transitions: QoinEdgeLifecycleTransition[];
};

export type QoinVectorDecision = {
  symbol: string;
  venue?: string;
  decision_id?: string;
  session_id?: string;
  decision_label?: string;
  window_start_ms?: number;
  window_end_ms?: number;
  combined_state?: number[];
  windows_used?: Array<Record<string, unknown>>;
  entry_trace?: { entry_score?: number; learned_score?: number; live_score?: number; learned_weight?: number; live_weight?: number; angular_trigger_radians?: number; angular_trigger_threshold_radians?: number; angular_trigger_passed?: boolean; angular_trigger_source?: string };
  /** Market-specific adaptive feature gate attached by the live ingestion engine. */
  market_mechanics?: QoinMarketMechanicsDecision | null;
  temporal?: QoinAdaptiveTemporalEstimate | null;
  edge_lifecycle?: QoinEdgeLifecycleState | null;
  edge_execution_eligible?: boolean;
  market_mechanics_gate?: string;
  /** Exact backend vector-engine signal retained with the state-paced decision. */
  vector_trace?: Record<string, unknown> | null;
  risk_results?: Record<string, unknown>;
  size?: number;
  trigger_angle?: number | null;
  state_paced_authoritative?: boolean;
  decision_authority?: string;
  live_decision_authority?: boolean;
  execution_authorized?: boolean;
  orders_authorized?: boolean;
  input_event?: QoinDecisionInputEvent | null;
  liquidation_side?: string | null;
  strategy_key?: string;
  model_version?: string;
  decision?: QoinDecision;
  score?: number | null;
  alignment?: number;
  active_force_count?: number;
  data_coverage?: { spread_available: boolean; spread_age_ms: number | null; liquidity_available: boolean; order_flow_available: boolean; volatility_available: boolean; funding_available: boolean; open_interest_available: boolean; liquidation_available: boolean; basis_available: boolean };
  strategy_version?: string;
  raw_inputs?: Record<string, number | null>;
  feature_trace?: QoinFeatureTrace[];
  feature_names?: string[];
  variable_positions?: Record<string, { x: number; y: number }>;
  adaptive_v2?: {
    status?: string;
    mode?: string;
    live_score?: number;
    learned_score?: number;
    composition?: {
      live_weight?: number; learned_weight?: number; live_component?: number; learned_component?: number;
      candidate_composed_score?: number; effective_score?: number; learned_influence_enabled?: boolean; mode?: string;
      [key: string]: unknown;
    };
    variable_weights?: Record<string, number>;
    variable_positions?: Record<string, { x: number; y: number }>;
    matrix?: Array<{
      source?: string; target?: string; weight?: number; observation_count?: number;
      contemporaneous_association_mean?: number;
      source_leads_target_lagged_association_mean?: number;
      target_leads_source_lagged_association_mean?: number;
      [key: string]: unknown;
    }>;
    [key: string]: unknown;
  };
  strategy_parameters?: QoinStrategySnapshot | Record<string, unknown>;
  features?: Record<string, number>;
  attention?: number[][];
  attended_features?: number[];
  decision_vector?: [number, number];
  magnitude?: number;
  interaction_contribution?: number;
  angle_radians?: number;
  angle_degrees?: number;
  angular_threshold_radians?: number;
  diagnostics?: QoinDecisionDiagnostics;
  action?: "buy" | "sell" | "wait" | string;
  reason?: string;
  research_only?: boolean;
  selected_algorithm_id?: string;
  selected_algorithm_version?: string;
  measure_components?: Record<string, { value: number; weight: number; weighted_value: number }>;
  measure_weight_total?: number;
  ledger?: QoinSetLedger;
};

export const QOIN_FEATURE_NAMES = [
  "order_flow_imbalance",
  "liquidity_imbalance",
  "volatility",
  "funding_pressure",
  "open_interest_change",
  "liquidation_pressure",
  "basis",
] as const;

/** Fetches the latest persisted market-state snapshot for a symbol. */
export type QoinHistoricalCandle = {
  time: number; time_ms: number; open: number; high: number; low: number; close: number;
  volume: number; event_count: number;
};
export type QoinHistoricalCandles = {
  symbol: string; venue?: string | null; interval: string; source: string;
  event_count: number; bar_count: number; first_event_ts_ms?: number | null;
  last_event_ts_ms?: number | null; truncated: boolean; items: QoinHistoricalCandle[];
  volume_note?: string;
};
export function getQoinHistoricalCandles(
  symbol: string, venue?: string, interval = "5m", fromTsMs?: number, toTsMs?: number, limit = 50000,
): Promise<QoinHistoricalCandles> {
  const query = new URLSearchParams({symbol, interval, limit: String(limit)});
  if (venue) query.set("venue", venue);
  if (fromTsMs != null) query.set("from_ts_ms", String(fromTsMs));
  if (toTsMs != null) query.set("to_ts_ms", String(toTsMs));
  return request<QoinHistoricalCandles>("/api/v1/market-data/candles?" + query.toString());
}

export type QoinMarketDataCoverage = {
  symbol: string;
  venue?: string | null;
  historical_only: boolean;
  historical_event_count: number;
  live_event_count: number;
  live_event_archive_enabled: false;
  live_first_event_ts_ms?: number | null;
  live_last_event_ts_ms?: number | null;
  first_event_ts_ms?: number | null;
  last_event_ts_ms?: number | null;
  event_type_counts: Record<string, number>;
  boundary_venues?: string[];
  status: "available" | "empty" | string;
};
export function getQoinMarketDataCoverage(symbol: string, venue?: string): Promise<QoinMarketDataCoverage> {
  return request<QoinMarketDataCoverage>("/api/v1/market-data/coverage?symbol=" + encodeURIComponent(symbol) + (venue ? "&venue=" + encodeURIComponent(venue) : ""));
}

export type QoinMarketProviderHealth = {
  venue: string;
  symbol: string;
  live_event_count: number;
  last_event_id?: string | null;
  last_event_ts_ms?: number | null;
  last_received_at_ms?: number | null;
  ingest_age_ms?: number | null;
  source_event_lag_ms?: number | null;
  freshness_status: "no_observations" | "unmeasured_receipt_time" | string;
  source_timestamp_status?: "source_timestamp_recent" | "source_timestamp_stale" | string;
  source_event_age_ms?: number | null;
  max_source_event_age_ms?: number;
  max_ingest_age_ms?: number;
  provider_configuration_status?: "credentials_configured" | "not_configured" | "public_feed_no_api_key_required" | "provider_not_registered" | string;
  worker_key?: string | null;
  worker_lease_status?: "leased" | "not_leased" | "not_tracked" | string;
  worker_heartbeat_at_ms?: number | null;
  worker_lease_expires_at_ms?: number | null;
  observed_at_ms: number;
  coverage_note: string;
};
/** Server-side authenticated freshness diagnostic; no provider credentials are returned. */
export function getQoinMarketProviderHealth(symbol: string, venue: string, maxAgeMs = 5_000): Promise<QoinMarketProviderHealth> {
  return request<QoinMarketProviderHealth>(
    "/api/v1/market-data/providers/health?symbol=" + encodeURIComponent(symbol)
    + "&venue=" + encodeURIComponent(venue) + "&max_age_ms=" + encodeURIComponent(String(maxAgeMs))
  );
}

export type QoinMarketProfile = "forex" | "stocks" | "derivatives";
export type QoinMarketMechanicsVariable = {
  key: string;
  value: number | null;
  quality: number;
  source?: string | null;
  event_time_ms?: number | null;
  available_at_ms?: number | null;
};
export type QoinMarketMechanicsSnapshot = {
  profile: QoinMarketProfile;
  instrument_id: string;
  venue_id: string;
  event_time_cutoff_ms: number;
  variables: QoinMarketMechanicsVariable[];
  spread_bps?: number | null;
  spread_age_ms?: number | null;
};
export type QoinMarketMechanicsDecision = {
  profile: QoinMarketProfile;
  instrument_id: string;
  decision: "BUY" | "SELL" | "WAIT" | "NEUTRAL";
  score: number;
  alignment: number;
  coverage: number;
  feature_names: string[];
  feature_labels: string[];
  directional_contributions: number[];
  availability_statuses: string[];
  attended_features: number[];
  attention: number[][];
  unavailable_features: string[];
  rationale: string;
  temporal?: QoinAdaptiveTemporalEstimate | null;
  edge_lifecycle?: QoinEdgeLifecycleState | null;
};
export type QoinMarketMechanicsProfiles = {
  engine: string;
  schema_version: number;
  profiles: Array<{ profile: QoinMarketProfile; variable_count: 7; variables: Array<{
    key: string; label: string; feeders: string[];
  }> }>;
  attention: { rows: 7; columns: 7; fully_connected: boolean };
  missing_data_policy: string;
  execution_authorized: false;
};
export function getQoinMarketMechanicsProfiles(): Promise<QoinMarketMechanicsProfiles> {
  return request<QoinMarketMechanicsProfiles>("/api/v1/mechanics/profiles");
}

export type QoinAdaptiveTemporalEvent = {
  instrument_id: string; venue_id: string; event_time_ms: number;
  temporal: QoinAdaptiveTemporalEstimate; edge_lifecycle?: QoinEdgeLifecycleState | null; action?: string; score?: number;
};
export type QoinEdgeLifecycleObservation = {
  edge_id: string | null; generation: number | null; instrument_id: string | null; venue_id: string | null;
  event_time_ms: number | null; data_availability_status?: string | null; missed_observation_windows?: number | null;
  direction: string | null; originating_scale?: string | null; lifecycle_status: string | null;
  strength: number | null; maximum_strength: number | null; maturity: number | null;
  decay_progression: number | null; estimated_remaining_validity_windows: number | null;
  dominant_scale: string | null; conflicting_scales?: boolean | null; scales: QoinEdgeScaleLearner[] | null;
  transitions: QoinEdgeLifecycleTransition[] | null; decision_eligible_at_ms?: number | null;
  first_deterioration_at_ms?: number | null; expired_at_ms?: number | null;
  invalidated_at_ms?: number | null; outcome?: string | null; outcome_available_at_ms?: number | null;
  calibration_version?: string | null;
};
export type QoinTemporalCalibration = {
  version: string; completed_edges: number; mean_maturity_windows: number;
  maturity_timing_observations?: number; mean_time_to_peak_windows: number; peak_timing_observations: number;
  mean_lifetime_windows: number; mean_peak_strength: number; mean_decay_at_completion: number;
  timely_decisions: number; late_decisions: number; unpromoted_expired_edges: number;
  scale_completed_outcomes: Record<string, number>; scale_timely_outcomes: Record<string, number>;
  last_outcome_available_at_ms?: number | null;
};
export type QoinAdaptiveTemporalHistory = {
  items: QoinAdaptiveTemporalEvent[]; edge_observations: QoinEdgeLifecycleObservation[];
  temporal_calibration?: QoinTemporalCalibration | null;
  next_before_ms?: number | null; has_more: boolean;
};
export function getQoinAdaptiveTemporalHistory(
  instrumentId: string, venueId: string, limit = 50,
): Promise<QoinAdaptiveTemporalHistory> {
  const query = new URLSearchParams({
    instrument_id: instrumentId, venue_id: venueId, limit: String(limit),
  });
  return request<QoinAdaptiveTemporalHistory>(`/api/v1/mechanics/adaptive/temporal?${query.toString()}`);
}

/** Evaluates a causally timestamped, profile-specific seven-variable snapshot; research only. */
export function evaluateQoinMarketMechanics(
  snapshot: QoinMarketMechanicsSnapshot,
  config?: { minimum_coverage?: number; signal_threshold?: number; maximum_spread_bps?: number; maximum_spread_age_ms?: number; interaction_strength?: number },
): Promise<{ engine: string; research_only: true; execution_authorized: false; decision: QoinMarketMechanicsDecision }> {
  return request("/api/v1/mechanics/evaluate", {
    method: "POST",
    body: JSON.stringify({ snapshot, config }),
  }, true);
}

export function getQoinMarketState(symbol: string, venue?: string): Promise<QoinMarketState> {
  return request<QoinMarketState>(`/api/v1/state?symbol=${encodeURIComponent(symbol)}${venue ? `&venue=${encodeURIComponent(venue)}` : ""}`);
}

/** Fetches the latest persisted engine vector for a symbol; never places orders. */
export function getInstrumentVector(symbol: string, venue?: string): Promise<QoinVectorDecision> {
  return request<QoinVectorDecision>(`/api/v1/vector?symbol=${encodeURIComponent(symbol)}${venue ? `&venue=${encodeURIComponent(venue)}` : ""}`);
}

export type QoinSignalRequest = {
  observation: MarketForceObservation;
  has_open_position: boolean;
};

export type QoinHealth = {
  service?: string;
  status: "ok" | "degraded" | string;
  mongodb?: boolean;
  strategy_version?: string;
  market_event_ingestion?: { ready: boolean; required_secret?: string; minimum_length?: number };
  market_streams?: { binance_usdm_enabled?: boolean; coinbase_advanced_trade_enabled?: boolean; kraken_spot_enabled?: boolean; finnhub_key_configured?: boolean };
  live_order_submission?: string;
  live_trading?: boolean | string;
};

function getBaseUrl(): string {
  // Android emulator and physical devices must use a gateway host reachable from that device.
  // A blank Expo URL falls back to loopback for local simulators only.
  const runtime = globalThis as typeof globalThis & {
    process?: { env?: Record<string, string | undefined> };
    __QOIN_API_URL?: string;
    __QOIN_WS_URL?: string;
  };
  const env = runtime.process?.env;
  const location = (globalThis as typeof globalThis & { location?: { protocol?: string; host?: string } }).location;
  const expoConfigured = typeof process !== "undefined" ? process.env.EXPO_PUBLIC_QOIN_API_URL : undefined;
  const viteConfigured = typeof __QOIN_API_URL__ !== "undefined" ? __QOIN_API_URL__ : undefined;
  const configured = expoConfigured || viteConfigured || runtime.__QOIN_API_URL || env?.EXPO_PUBLIC_QOIN_API_URL || env?.VITE_QOIN_API_URL || env?.NEXT_PUBLIC_QOIN_API_URL;
  if (configured) return configured.replace(/\/$/, "");
  if (location?.host) return (location.protocol === "https:" ? "https://" : "http://") + location.host;
  return "https://qoin-full-repo.onrender.com";
}

async function performRequest<T>(path: string, init?: RequestInit, authenticated = false): Promise<T> {
  const headers = new Headers(init?.headers);
  if (!headers.has("content-type")) headers.set("content-type", "application/json");
  if (authenticated) headers.set("authorization", "Bearer " + await getQoinSessionTokenAsync());
  const response = await fetch(getBaseUrl() + path, { ...init, headers });
  if (!response.ok) {
    const detail = await response.text().catch(() => "");
    try {
      const payload = JSON.parse(detail) as { status?: string; items?: unknown[] };
      if (typeof payload.status === "string" && Array.isArray(payload.items)) return payload as T;
    } catch { /* preserve the HTTP error below */ }
    throw new Error(`Qoin API ${response.status}: ${detail || response.statusText}`);
  }
  const method = (init?.method || "GET").toUpperCase();
  if (!/^(GET|HEAD|OPTIONS)$/.test(method)) invalidateQoinCachesForMutation(qoinQueryClient, path, method);
  if (response.status === 204) return undefined as T;
  return response.json() as Promise<T>;
}
async function request<T>(path: string, init?: RequestInit, authenticated = false): Promise<T> {
  const method = (init?.method || "GET").toUpperCase();
  if (!/^(GET|HEAD|OPTIONS)$/.test(method)) return performRequest<T>(path, init, authenticated);
  const key = qoinRequestKey(getQoinAuthUserId() ?? "public", path);
  const policy = cachePolicyForPath(path);
  if (!key || !policy) return performRequest<T>(path, init, authenticated);
  return qoinQueryClient.fetchQuery({ queryKey: key, queryFn: () => performRequest<T>(path, init, authenticated), staleTime: policy.staleTime, gcTime: 30 * 60 * 1000 });
}

export function getQoinHealth(): Promise<QoinHealth> {
  return request<QoinHealth>("/health");
}

/** Returns a research signal only. This client never submits exchange orders. */
export function evaluateQoinSignal(input: QoinSignalRequest): Promise<QoinSignal> {
  return request<QoinSignal>("/v1/signal", {
    method: "POST",
    body: JSON.stringify(input),
  });
}

export type QoinMarketState = {
  symbol: string; venue?: string; event_count: number; last_event_ts_ms?: number | null; last_price?: number | null;
  mark_price?: number | null; basis_bps?: number | null; spread_bps?: number | null; best_bid?: number | null; best_ask?: number | null; last_book_ts_ms?: number | null;
  liquidity_imbalance?: number; liquidity_available?: boolean; last_trade_ts_ms?: number | null; signed_flow: number; order_flow_imbalance: number; total_trade_size: number;
  event_intensity: number; ewma_abs_return: number; funding_rate?: number | null;
  total_trade_quote_volume?: number; signed_quote_flow?: number; trade_count?: number;
  bid_depth_size?: number | null; ask_depth_size?: number | null;
  open_interest?: number | null; open_interest_change?: number; liquidation_pressure?: number;
  liquidation_events: number; last_liquidation_side?: string | null; state_quality: number;
};
export type QoinStreamUpdate = {
  type: string; symbol?: string;
  event?: { event_id?: string; venue?: string; symbol?: string; ts_ms?: number; event_type?: string; price?: number | null; size?: number | null; side?: string | null;
    bid?: number | null; ask?: number | null; bid_size?: number | null; ask_size?: number | null; funding_rate?: number | null;
    open_interest?: number | null; liquidation_side?: string | null };
  state?: QoinMarketState; decision?: QoinVectorDecision; server_ts_ms?: number;
  market_vector?: QoinMarketVector | null; market_vector_persisted?: boolean;
  missed_updates?: number; note?: string; subscribed_symbols?: string[];
};
export type QoinNewsItem = {
  id: string | number; headline: string; summary: string; source: string; url: string;
  image?: string; published_at_ms: number; related?: string; category?: string;
};
export type QoinNewsResponse = { source: string; status: string; items: QoinNewsItem[]; message?: string };
export type QoinBrokerDirectoryItem = {
  id: string; name: string; provider_kind: "forex_broker" | "exchange"; asset_classes: string; api: string; documentation_url: string;
  execution_status: string;
  selectable: boolean; execution_ready: boolean; adapter_registered?: boolean; funding_confirmed?: boolean; note: string;
  published_minimum_deposit?: string;
  kes_200_funding_status?: "payment_minimum_unconfirmed" | "above_kes_200_target" | "not_verified" | string;
};
export type QoinMarketClass =
  | "forex" | "equity" | "etf" | "index" | "commodity" | "fixed_income"
  | "futures" | "options" | "forwards" | "perpetual_swaps" | "crypto_spot";
export type QoinMarketCoverage = {
  implemented_sources: string[];
  candidate_sources?: string[];
  limitations: string;
};
export type QoinBrokerCatalogue = {
  version: number; count: number; max_selected: number; execution_enabled: boolean; live_execution_capability?: boolean; configured_execution_adapters?: string[];
  market_classes: QoinMarketClass[];
  market_data_coverage: Record<string, QoinMarketCoverage>;
  derivatives_research: {
    implemented_models: string[];
    market_data_connected: boolean;
    execution_authorized: boolean;
  };
  items: QoinBrokerDirectoryItem[]; warning: string;
};
export type QoinBrokerCapabilities = {
  market_orders: boolean; limit_orders: boolean; stop_orders: boolean; stop_limit_orders: boolean;
  native_protective_orders: boolean; amend_orders: boolean; cancel_orders: boolean;
  fractional_quantity: boolean; streaming_execution_reports: boolean;
  position_inventory: boolean; close_positions: boolean; partial_close_positions: boolean;
  position_protection: boolean; execution_history: boolean; commission_schedule: boolean;
  order_reconciliation: boolean; position_reconciliation: boolean; financing_costs: boolean;
  account_discovery: boolean; account_snapshots: boolean; instrument_discovery: boolean; instrument_specifications: boolean;
  internal_account_transfers: boolean; wallet_to_broker_funding: boolean; broker_to_wallet_withdrawals: boolean;
};
export type QoinBrokerAccountSnapshot = {
  broker_id: string; account_id: string; account_currency: string; balance: string | null;
  equity: string; available_margin: string; gross_exposure: string;
  daily_realized_pnl: string; daily_unrealized_pnl: string;
  open_positions: number; pending_orders: number; observed_at_ms: number;
  account_healthy: boolean; trading_enabled: boolean;
};
export type QoinBrokerReadiness = {
  selected_count: number; execution_ready_count: number; connected_account_count: number; funding_confirmed_count?: number;
  configured_adapter_count?: number; configured_adapters?: string[];
  can_submit: boolean; dispatch_enabled: boolean;
  items: Array<QoinBrokerDirectoryItem | { id: string; known: false; execution_ready: false; reason: string }>;
  account_capabilities?: Array<{ broker_id: string; account_id: string; instrument_id: string; capabilities: QoinBrokerCapabilities | null }>;
  account_snapshots?: QoinBrokerAccountSnapshot[];
  blockers: string[]; message: string;
};
/** Checks selected provider eligibility. This endpoint never submits an order. */
export function getQoinBrokerReadiness(brokerIds: string[], accountId?: string, instrumentId?: string): Promise<QoinBrokerReadiness> {
  const params = new URLSearchParams();
  const brokers = [...new Set(brokerIds)].slice(0, 20).join(",");
  if (brokers) params.set("brokers", brokers);
  if (accountId) params.set("account_id", accountId);
  if (instrumentId) params.set("instrument_id", instrumentId);
  const query = params.toString();
  return authenticatedQoinRequest<QoinBrokerReadiness>("/api/v1/trading/readiness" + (query ? "?" + query : ""));
}
/** Public provider directory only; never creates credentials, links accounts or submits orders. */
export function getQoinBrokerCatalogue(): Promise<QoinBrokerCatalogue> {
  return request<QoinBrokerCatalogue>("/api/v1/brokers");
}

export type QoinGlobalScannerStatus = {
  service: string; root_id: string; status: string; managers: number; account_managers: number;
  workers_configured: number; lease_ms: number; scan_interval_ms: number;
  instruments_registered: number; account_instruments_registered: number;
  account_instruments_running: number; queued: number; running: number;
  with_failures: number; expired_leases: number;
  with_any_historical_market_data: number; with_fresh_market_data: number;
  with_stale_or_invalid_market_data: number; market_event_freshness_limit_ms: number;
  account_instruments_fresh: number; account_instruments_with_failures: number;
  coverage_ratio: number; account_coverage_ratio: number; observed_at_ms: number;
};
/** Global, account-independent scanner telemetry. Read-only; never starts user execution. */
export function getQoinGlobalScannerStatus(): Promise<QoinGlobalScannerStatus> {
  return authenticatedQoinRequest<QoinGlobalScannerStatus>("/api/v1/scanner/global");
}






/** Returns only providers with complete, valid deployment OAuth configuration. */
export function getQoinBrokerOAuthProviders():Promise<{items:string[]}> {
  return authenticatedQoinRequest("/api/v1/broker-oauth/providers");
}

/** Connects IG through its official session-v3 token flow; credentials are sent once and never retained by the client. */
export function connectIgSessionV3(input:{identifier:string;password:string;api_key:string;environment:"live"|"demo"}):Promise<{items:Array<{broker_id:string;account_id:string;name:string;account_type:string;currency:string;provider_dealing_enabled:boolean;status:string;trading_enabled:boolean}>;auth_method:string}> {
  return authenticatedQoinRequest("/api/v1/broker-oauth/ig/session",{method:"POST",body:JSON.stringify(input)});
}
/** Starts the configured official OAuth authorization-code + PKCE flow for a broker. */
export async function startQoinBrokerOAuth(brokerId: string): Promise<{authorization_url:string;state_expires_at_ms:number;broker_id:string}> {
  if (!/^[a-z0-9_-]{1,64}$/.test(brokerId)) throw new Error("Invalid broker identifier");
  return authenticatedQoinRequest("/api/v1/broker-oauth/start?broker_id="+encodeURIComponent(brokerId));
}
/** Lists broker OAuth grants without exposing access or refresh tokens. */
export function getQoinBrokerOAuthConnections(): Promise<{items:Array<{broker_id:string;status:string;expires_at_ms:number}>}> {
  return authenticatedQoinRequest("/api/v1/broker-oauth/connections");
}
/** Discovers accounts from the configured provider API using the server-held OAuth grant. */
export function discoverQoinBrokerOAuthAccounts(brokerId:string):Promise<{items:Array<{broker_id:string;account_id:string;name:string}>}> {
  if (!/^[a-z0-9_-]{1,64}$/.test(brokerId)) throw new Error("Invalid broker identifier");
  return authenticatedQoinRequest("/api/v1/broker-oauth/accounts?broker_id="+encodeURIComponent(brokerId));
}
/** Revokes the local grant and deletes its encrypted token material. */
export function revokeQoinBrokerOAuth(brokerId:string):Promise<{revoked:boolean;broker_id:string;provider_revocation?:"revoked"|"revocation_failed"|"not_supported"}> {
  return authenticatedQoinRequest("/api/v1/broker-oauth/revoke?broker_id="+encodeURIComponent(brokerId),{method:"POST",body:JSON.stringify({})});
}

export type QoinBrokerAccount = {
  account_id: string;
  broker_id: string;
  account_name: string;
  account_type: "live" | "demo" | "unknown" | string;
  base_currency: string;
  status: string;
  trading_enabled: boolean;
  account_verified?: boolean;
  account_verified_at_ms?: number;
  market_data_verified?: boolean;
  market_data_verified_at_ms?: number;
  market_data_instrument_count?: number;
  provider_account_healthy?: boolean;
  oauth_authorized?: boolean;
  selected_for_scanner?: boolean;
  environment?: "testnet" | "live" | "paper" | string;
};

export type QoinBrokerEnvironment = {
  authentication_model: "qoin_email_verified_session_and_server_environment_broker_credentials" | string;
  credential_storage: "deployment_environment_secrets" | string;
  user_supplied_broker_credentials: false;
  configured_provider_count: number;
  execution_enabled: boolean; live_execution_capability?: boolean; configured_adapters?: string[];
  items: Array<{
    broker_id: string;
    credentials_configured: boolean;
    subaccounts_allowlisted: boolean;
    adapter_registered: boolean;
    execution_ready: boolean;
  }>;
};

async function authenticatedQoinRequest<T>(path: string, init?: RequestInit): Promise<T> {
  // Resolve the token inside the request function, not in the queryFn closure.
  // It never becomes part of a query key, query result or persisted cache.
  return request<T>(path, init, true);
}

export type QoinDiscoveredBrokerAccount = {
  broker_id: string;
  account_id: string;
  display_name: string | null;
  account_currency: string | null;
  environment: string;
  verification_required: true;
};
export type QoinBrokerAccountDiscovery = {
  items: QoinDiscoveredBrokerAccount[];
  unsupported: Array<{ broker_id: string; reason: string }>;
  failed: Array<{ broker_id: string; reason: string }>;
  message: string;
};
/** Inventories only this owner's existing linked accounts; it never creates or verifies an account. */
export function discoverQoinBrokerAccounts(): Promise<QoinBrokerAccountDiscovery> {
  return authenticatedQoinRequest("/api/v1/broker-accounts/discover");
}

/** Lists only broker accounts explicitly mapped to the signed-in Qoin account. */
export function getQoinBrokerAccounts(): Promise<{ items: QoinBrokerAccount[] }> {
  return authenticatedQoinRequest("/api/v1/broker-accounts");
}

/** Verifies one owner-linked broker account against a fresh provider-native account snapshot. */
export function verifyQoinBrokerAccount(brokerId: string, accountId: string): Promise<{
  verified: boolean; verification_scope?: "full_account" | "market_data";
  account_verified?: boolean; broker_id: string; account_id: string; status: string;
  trading_enabled: boolean; account_currency?: string; balance?: string | null;
  equity?: string; available_margin?: string; gross_exposure?: string;
  open_positions?: number; pending_orders?: number; observed_at_ms?: number;
  market_data_instrument_count?: number; message: string;
}> {
  if (!/^[a-z0-9_-]{1,64}$/.test(brokerId) || !accountId.trim() || accountId.length > 256) {
    throw new Error("Invalid broker account identity");
  }
  return authenticatedQoinRequest("/api/v1/broker-accounts/" + encodeURIComponent(brokerId)
    + "/" + encodeURIComponent(accountId) + "/verify", { method: "POST", body: JSON.stringify({}) });
}

/** Discovers the native instrument inventory for any verified linked provider account. */
export function getQoinBrokerAccountInstruments(brokerId: string, accountId: string): Promise<{
  broker_id: string; account_id: string; instruments: string[]; count: number; message: string;
}> {
  if (!/^[a-z0-9_-]{1,64}$/.test(brokerId) || !accountId.trim() || accountId.length > 256) {
    throw new Error("Invalid broker instrument discovery identity");
  }
  return authenticatedQoinRequest("/api/v1/broker-accounts/" + encodeURIComponent(brokerId)
    + "/" + encodeURIComponent(accountId) + "/instruments");
}

/** Reads provider capabilities for a verified owner/account/instrument tuple. */
export function getQoinBrokerAccountCapabilities(brokerId: string, accountId: string, instrumentId: string): Promise<{
  broker_id: string; account_id: string; instrument_id: string; capabilities: QoinBrokerCapabilities; observed_at_ms: number; message: string;
}> {
  if (!/^[a-z0-9_-]{1,64}$/.test(brokerId) || !accountId.trim() || accountId.length > 256
      || !instrumentId.trim() || instrumentId.length > 128) {
    throw new Error("Invalid broker capability identity");
  }
  const query = new URLSearchParams({ instrument_id: instrumentId });
  return authenticatedQoinRequest("/api/v1/broker-accounts/" + encodeURIComponent(brokerId)
    + "/" + encodeURIComponent(accountId) + "/capabilities?" + query.toString());
}

export type QoinBrokerAccountPurpose =
  | "market_data" | "backtest_data" | "live_trading"
  | "funding" | "withdrawal" | "portfolio_reporting";
export type QoinBrokerPurposeAccount = {
  broker_id: string;
  account_id: string;
  account_name?: string;
  environment?: string;
};
export type QoinBrokerPurposeAccountSelection = {
  purpose: QoinBrokerAccountPurpose;
  accounts: QoinBrokerPurposeAccount[];
  configured: boolean;
  updated_at_ms?: number;
};
export type QoinBrokerPurposeAccountSelectionsResponse = {
  items: QoinBrokerPurposeAccountSelection[];
};
/** Reads independently persisted account selections; no purpose inherits another purpose's selection. */
export function getQoinBrokerAccountPurposeSelections(): Promise<QoinBrokerPurposeAccountSelectionsResponse> {
  return authenticatedQoinRequest("/api/v1/broker-account-selections");
}
/** Saves one purpose's selected accounts after backend ownership and eligibility checks. */
export function putQoinBrokerAccountPurposeSelection(
  purpose: QoinBrokerAccountPurpose,
  accounts: QoinBrokerPurposeAccount[]
): Promise<QoinBrokerPurposeAccountSelection & { message: string }> {
  if (!["market_data", "live_trading", "backtest_data", "funding", "withdrawal", "portfolio_reporting"].includes(purpose)
      || accounts.length > 50
      || accounts.some(account => !/^[a-z0-9_-]{1,64}$/i.test(account.broker_id)
        || !account.account_id.trim() || account.account_id.length > 256)) {
    throw new Error("Invalid purpose-specific broker account selection");
  }
  return authenticatedQoinRequest("/api/v1/broker-account-selections", {
    method: "PUT",
    body: JSON.stringify({ purpose, accounts })
  });
}

export type QoinBrokerFinancialMethod = {
  method_id: string;
  display_name: string;
  currency: string;
  minimum_amount?: string | number | null;
  maximum_amount?: string | number | null;
  requires_manual_completion: boolean;
};
export type QoinBrokerFinancialMethodsResponse = {
  broker_id: string;
  account_id: string;
  account_currency?: string | null;
  methods: QoinBrokerFinancialMethod[];
  wallet_settlement_supported: false;
  message: string;
};
function validateBrokerFinancialIdentity(brokerId: string, accountId: string): void {
  if (!/^[a-z0-9_-]{1,64}$/.test(brokerId) || !accountId.trim() || accountId.length > 256) {
    throw new Error("Invalid broker financial-method identity");
  }
}
/** Lists rails supported by the verified linked provider account; it never initiates a transfer. */
export function getQoinBrokerFundingMethods(brokerId: string, accountId: string): Promise<QoinBrokerFinancialMethodsResponse> {
  validateBrokerFinancialIdentity(brokerId, accountId);
  return authenticatedQoinRequest("/api/v1/broker-funding/methods/" + encodeURIComponent(brokerId)
    + "/" + encodeURIComponent(accountId));
}
/** Lists withdrawal rails; provider support does not authorize a Funspot wallet credit. */
export function getQoinBrokerWithdrawalMethods(brokerId: string, accountId: string): Promise<QoinBrokerFinancialMethodsResponse> {
  validateBrokerFinancialIdentity(brokerId, accountId);
  return authenticatedQoinRequest("/api/v1/broker-withdrawals/methods/" + encodeURIComponent(brokerId)
    + "/" + encodeURIComponent(accountId));
}

export type QoinBrokerFundingIntentInput = { broker_id: string; account_id: string; amount_kes: number };
export type QoinBrokerWithdrawalIntentInput = { broker_id: string; account_id: string; amount: string; currency: string };
export type QoinBrokerFinancialIntentResponse = {
  reused: boolean;
  funding_mode?: "manual_required" | string;
  withdrawal_mode?: "manual_required" | string;
  transfer?: Record<string, unknown>;
  withdrawal?: Record<string, unknown>;
  message: string;
};

function idempotencyHeaders(key: string): Headers {
  if (!/^[\\x21-\\x7e]{16,128}$/.test(key)) throw new Error("A unique idempotency key is required");
  return new Headers({ "Idempotency-Key": key, "Content-Type": "application/json" });
}

/** Creates a funding instruction; it does not itself prove broker settlement. */
export function createQoinBrokerFundingIntent(input: QoinBrokerFundingIntentInput, idempotencyKey: string): Promise<QoinBrokerFinancialIntentResponse> {
  return authenticatedQoinRequest("/api/v1/broker-funding/intents", {
    method: "POST", headers: idempotencyHeaders(idempotencyKey), body: JSON.stringify(input),
  });
}
export function listQoinBrokerFundingIntents(): Promise<{ items: Array<Record<string, unknown>> }> {
  return authenticatedQoinRequest("/api/v1/broker-funding/intents");
}

/** Creates a manual-required withdrawal instruction; wallet credit waits for settlement reconciliation. */
export function createQoinBrokerWithdrawalIntent(input: QoinBrokerWithdrawalIntentInput, idempotencyKey: string): Promise<QoinBrokerFinancialIntentResponse> {
  return authenticatedQoinRequest("/api/v1/broker-withdrawals/intents", {
    method: "POST", headers: idempotencyHeaders(idempotencyKey), body: JSON.stringify(input),
  });
}
export function listQoinBrokerWithdrawalIntents(): Promise<{ items: Array<Record<string, unknown>> }> {
  return authenticatedQoinRequest("/api/v1/broker-withdrawals/intents");
}

export type QoinExnessCredentialInput = {
  api_key: string;
  private_signing_key: string;
  account_id: string;
  trader_gateway: string;
  payments_api_host: string;
};

type QoinCredentialPublicKey = { algorithm: string; version: number; public_key_pem: string };
type QoinSealedCredentialEnvelope = { version: number; wrapped_key: string; nonce: string; ciphertext: string };

function credentialBase64(bytes: Uint8Array): string {
  let binary = "";
  for (let offset = 0; offset < bytes.length; offset += 0x8000) {
    binary += String.fromCharCode(...bytes.subarray(offset, offset + 0x8000));
  }
  return btoa(binary);
}

/** Encrypts broker credentials in the browser before they cross the network. */
export async function connectQoinExnessAccount(input: QoinExnessCredentialInput): Promise<{
  connected: boolean; broker_id: "exness"; account_id: string; account_name: string;
  account_type: string; base_currency: string; instrument_count: number; message: string;
}> {
  if (!globalThis.crypto?.subtle || !globalThis.crypto.getRandomValues) {
    throw new Error("This browser does not support secure broker credential encryption. Use an up-to-date browser.");
  }
  const publicKey = await authenticatedQoinRequest<QoinCredentialPublicKey>("/api/v1/broker-credentials/public-key");
  if (publicKey.version !== 1 || publicKey.algorithm !== "RSA-OAEP-256+A256GCM") {
    throw new Error("The secure broker connection protocol is not supported by this server.");
  }
  const pemBody = publicKey.public_key_pem.replace(/-----BEGIN PUBLIC KEY-----|-----END PUBLIC KEY-----|\\s/g, "");
  const binary = atob(pemBody);
  const spki = Uint8Array.from(binary, character => character.charCodeAt(0));
  const rsaKey = await crypto.subtle.importKey("spki", spki, { name: "RSA-OAEP", hash: "SHA-256" }, false, ["encrypt"]);
  const aesKey = await crypto.subtle.generateKey({ name: "AES-GCM", length: 256 }, true, ["encrypt"]);
  const rawAesKey = new Uint8Array(await crypto.subtle.exportKey("raw", aesKey));
  const nonce = crypto.getRandomValues(new Uint8Array(12));
  const plaintext = new TextEncoder().encode(JSON.stringify(input));
  let ciphertext: Uint8Array;
  let wrappedKey: Uint8Array;
  try {
    ciphertext = new Uint8Array(await crypto.subtle.encrypt({ name: "AES-GCM", iv: nonce }, aesKey, plaintext));
    wrappedKey = new Uint8Array(await crypto.subtle.encrypt({ name: "RSA-OAEP" }, rsaKey, rawAesKey));
  } finally {
    rawAesKey.fill(0);
    plaintext.fill(0);
  }
  const envelope: QoinSealedCredentialEnvelope = {
    version: 1,
    wrapped_key: credentialBase64(wrappedKey),
    nonce: credentialBase64(nonce),
    ciphertext: credentialBase64(ciphertext),
  };
  return authenticatedQoinRequest("/api/v1/broker-credentials/exness", {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ sealed_credentials: envelope }),
  });
}

export type QoinProviderCredentialField = {
  key: string; label: string; input_type: "text" | "password" | "url";
  required: boolean; secret: boolean;
};
export type QoinProviderCredentialDescriptor = {
  provider_id: string; display_name: string; fields: QoinProviderCredentialField[];
  environments: string[];
};
export function getQoinProviderCredentialCatalogue(): Promise<{providers:QoinProviderCredentialDescriptor[]}> {
  return authenticatedQoinRequest("/api/v1/broker-credentials/catalogue");
}
export type QoinBrokerCredentialConnection = {
  broker_id: string; account_id: string; status: string; credential_version: number;
};
export function getQoinBrokerCredentialConnections(): Promise<{connections:QoinBrokerCredentialConnection[]}> {
  return authenticatedQoinRequest("/api/v1/broker-credentials");
}
export function disconnectQoinBrokerAccount(
  brokerId: string,
  accountId?: string,
): Promise<{connected:boolean;broker_id:string;revoked_connections:number;disabled_accounts:number}> {
  return authenticatedQoinRequest("/api/v1/broker-credentials/disconnect", {
    method:"POST", headers:{"content-type":"application/json"},
    body:JSON.stringify({broker_id:brokerId,account_id:accountId}),
  });
}


/** Browser-seals provider fields and posts only the encrypted envelope to the descriptor route. */
export async function connectQoinBrokerAccount(
  brokerId: string,
  input: Record<string, string>,
): Promise<{
  connected:boolean; broker_id:string; account_id:string; account_name:string;
  account_type:string; environment?:string; trading_enabled?:boolean;
  verification_scope?:"full_account"|"market_data"; message:string;
}> {
  if (!/^[a-z0-9_]{1,48}$/.test(brokerId)) throw new Error("Select a supported broker.");
  if (!globalThis.crypto?.subtle || !globalThis.crypto.getRandomValues) {
    throw new Error("This browser does not support secure broker credential encryption.");
  }
  const publicKey = await authenticatedQoinRequest<QoinCredentialPublicKey>("/api/v1/broker-credentials/public-key");
  if (publicKey.version !== 1 || publicKey.algorithm !== "RSA-OAEP-256+A256GCM") {
    throw new Error("The secure broker connection protocol is not supported by this server.");
  }
  const pemBody = publicKey.public_key_pem.replace(/-----BEGIN PUBLIC KEY-----|-----END PUBLIC KEY-----|\\s/g, "");
  const binary = atob(pemBody);
  const spki = Uint8Array.from(binary, character => character.charCodeAt(0));
  const rsaKey = await crypto.subtle.importKey("spki", spki, {name:"RSA-OAEP",hash:"SHA-256"}, false, ["encrypt"]);
  const aesKey = await crypto.subtle.generateKey({name:"AES-GCM",length:256}, true, ["encrypt"]);
  const rawAesKey = new Uint8Array(await crypto.subtle.exportKey("raw", aesKey));
  const nonce = crypto.getRandomValues(new Uint8Array(12));
  const plaintext = new TextEncoder().encode(JSON.stringify(input));
  let ciphertext: Uint8Array;
  let wrappedKey: Uint8Array;
  try {
    ciphertext = new Uint8Array(await crypto.subtle.encrypt({name:"AES-GCM",iv:nonce}, aesKey, plaintext));
    wrappedKey = new Uint8Array(await crypto.subtle.encrypt({name:"RSA-OAEP"}, rsaKey, rawAesKey));
  } finally {
    rawAesKey.fill(0);
    plaintext.fill(0);
  }
  return authenticatedQoinRequest("/api/v1/broker-credentials/" + encodeURIComponent(brokerId), {
    method:"POST", headers:{"content-type":"application/json"},
    body:JSON.stringify({sealed_credentials:{
      version:1, wrapped_key:credentialBase64(wrappedKey),
      nonce:credentialBase64(nonce), ciphertext:credentialBase64(ciphertext),
    }}),
  });
}

/**
 * Native mobile credential entry. The HTTPS API seals the request immediately
 * into the same encrypted envelope used by browser clients before persistence.
 * This avoids relying on incomplete WebCrypto support in React Native runtimes.
 */
export function connectQoinBrokerAccountNative(
  brokerId: string,
  input: Record<string, string>,
): Promise<{
  connected: boolean; broker_id: string; account_id: string; account_name: string;
  account_type: string; environment?: string; trading_enabled?: boolean;
  verification_scope?:"full_account"|"market_data"; message:string;
}> {
  if (!/^[a-z0-9_]{1,48}$/.test(brokerId)) throw new Error("Select a supported broker.");
  return authenticatedQoinRequest("/api/v1/broker-credentials/" + encodeURIComponent(brokerId) + "/native", {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ credentials: input }),
  });
}

export function disconnectQoinExnessAccount(): Promise<{ connected: boolean; broker_id: "exness" }> {
  return authenticatedQoinRequest("/api/v1/broker-credentials/exness/disconnect", { method: "POST" });
}

/** Returns secret-free status for broker credentials configured by the deployment operator. */
export function getQoinBrokerConfiguration(): Promise<QoinBrokerEnvironment> {
  return authenticatedQoinRequest("/api/v1/brokers/configuration");
}

export type QoinExnessConnection = {
  broker_id: "exness";
  connected: boolean;
  account_id: string;
  account_name?: string | null;
  account_currency?: string | null;
  trade_mode?: string | null;
  account_status?: string | null;
  instruments: string[];
  instrument_count: number;
  execution_adapter_available?: boolean;
  live_dispatch_enabled?: boolean;
};
export function getQoinExnessConnection(accountId: string): Promise<QoinExnessConnection> {
  return authenticatedQoinRequest(
    "/api/v1/brokers/exness/connection?account_id=" + encodeURIComponent(accountId)
  );
}

export type QoinExnessQuote = {
  broker_id: "exness";
  account_id: string;
  instrument: string;
  bid: number;
  ask: number;
  observed_at_ms: number;
};
export function getQoinExnessQuote(accountId: string, instrument: string): Promise<QoinExnessQuote> {
  return authenticatedQoinRequest(
    "/api/v1/brokers/exness/quote?account_id=" + encodeURIComponent(accountId) +
    "&instrument=" + encodeURIComponent(instrument)
  );
}

export type QoinBrokerQuoteResult = {
  quote_ready: boolean;
  state_paced_ingested?: boolean;
  quote_age_ms?: number;
  spread_bps?: string | number;
  quote?: {
    broker_id: string;
    account_id: string;
    instrument_id: string;
    bid: string | number;
    ask: string | number;
    observed_at_ms: number;
  };
};
/** Fresh account-specific quote through the selected broker-neutral execution adapter. */
export function getQoinBrokerQuote(
  brokerId: string,
  accountId: string,
  instrumentId: string,
): Promise<QoinBrokerQuoteResult> {
  return authenticatedQoinRequest(
    "/api/v1/brokers/" + encodeURIComponent(brokerId) + "/quote?account_id=" +
    encodeURIComponent(accountId) + "&instrument_id=" + encodeURIComponent(instrumentId)
  );
}

export type QoinStoredNotification = {
  id: string;
  symbol: string;
  title: string;
  body: string;
  kind: "signal" | "liquidation";
  createdAt: number;
  read: boolean;
  details: string;
};
export type QoinMarketVectorResponse = QoinMarketVector | {
  status: "warming_up";
  symbol: string;
  venue?: string;
  schema_version: 1;
  observed_dimensions: 0;
};
export function getQoinMarketVector(symbol: string, venue: string): Promise<QoinMarketVectorResponse> {
  return authenticatedQoinRequest("/api/v1/market-vector?symbol=" + encodeURIComponent(symbol) + "&venue=" + encodeURIComponent(venue));
}
export function getQoinMarketVectorHistory(symbol: string, venue: string, limit = 120): Promise<{ symbol: string; venue: string; items: QoinMarketVector[]; count: number; limit: number }> {
  return authenticatedQoinRequest("/api/v1/market-vector/history?symbol=" + encodeURIComponent(symbol) + "&venue=" + encodeURIComponent(venue) + "&limit=" + limit);
}

export type QoinNotificationPreferences = {
  market_alerts: boolean;
  security_alerts: boolean;
  system_alerts: boolean;
};
export type QoinClientNotificationInput = {
  event_id: string;
  symbol: string;
  title: string;
  body: string;
  kind: "signal" | "liquidation";
  details: string;
};

export async function getQoinNotifications(): Promise<{ notifications: QoinStoredNotification[] }> {
  const result = await authenticatedQoinRequest<{ notifications: Array<Record<string, unknown>> }>("/api/v1/notifications");
  return { notifications: result.notifications.map((item) => ({
    id: String(item.id ?? ""),
    symbol: String(item.symbol ?? ""),
    title: String(item.title ?? ""),
    body: String(item.body ?? ""),
    kind: item.notification_type === "liquidation" ? "liquidation" : "signal",
    createdAt: Date.parse(String(item.created_at ?? "")) || Date.now(),
    read: Boolean(item.is_read),
    details: String(item.details ?? JSON.stringify(item.data ?? {})),
  })) };
}
export function recordQoinNotification(input: QoinClientNotificationInput): Promise<{ success: boolean; id: string; event_id: string }> {
  return authenticatedQoinRequest("/api/v1/notifications/record", { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify(input) });
}
export function markQoinNotificationsRead(notificationIds?: string[]): Promise<{ success: boolean; modified_count: number }> {
  return authenticatedQoinRequest("/api/v1/notifications/mark-read", { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ notification_ids: notificationIds }) });
}
export function getQoinNotificationPreferences(): Promise<QoinNotificationPreferences> {
  return authenticatedQoinRequest("/api/v1/notifications/preferences");
}
export function updateQoinNotificationPreferences(preferences: QoinNotificationPreferences): Promise<{ success: boolean }> {
  return authenticatedQoinRequest("/api/v1/notifications/preferences", { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify(preferences) });
}


/** Returns the backend user record associated with the verified Qoin account. */
export function getQoinMe(): Promise<{ uid: string; status: string; created_at?: string | null }> {
  return authenticatedQoinRequest("/api/v1/me");
}

export type QoinNormalizedOrder = {
  client_order_id: string;
  account_id: string;
  instrument_id: string;
  side: "buy" | "sell";
  order_type: "market" | "limit" | "stop" | "stop_limit";
  quantity: string;
  limit_price?: string | null;
  stop_price?: string | null;
  time_in_force?: string | null;
  reduce_only: boolean;
};
export type QoinOrderSubmission = {
  /** Exact persisted state-paced vector decision authorizing this live order. */
  decision_id: string;
  broker_id: string;
  order: QoinNormalizedOrder;
  preflight: {
    /** Attached atomically by the provider adapter; quote and clock are server-sourced. */
    protective_stop_price?: string | null;
  };
};
export type QoinBrokerOrderReceipt = {
  risk: {
    notional_account_currency: string;
    maximum_loss_account_currency: string;
    remaining_daily_loss_budget: string;
    projected_gross_exposure: string;
  };
  broker_receipt: {
    broker_id: string;
    account_id: string;
    client_order_id: string;
    broker_order_id: string;
    status: string;
    accepted_at_ms: number;
    raw_status?: string | null;
  };
};
export type QoinReconciledOrderReceipt = QoinBrokerOrderReceipt["broker_receipt"] & {
  reconciliation_required?: boolean;
  execution_reports_complete?: boolean;
};
export type QoinOrderHistoryItem = {
  client_order_id: string;
  broker_id: string;
  account_id: string;
  status: string;
  broker_status?: string;
  broker_receipt?: {
    broker_id: string;
    account_id: string;
    client_order_id: string;
    broker_order_id: string;
    status: string;
    accepted_at_ms: number;
    raw_status?: string | null;
  } | null;
  dispatch_started?: boolean;
  reconciliation_required?: boolean;
  request?: QoinOrderSubmission;
  execution_lifecycle?: {
    status: string;
    requested_quantity: string;
    filled_quantity: string;
    average_fill_price?: string | null;
    total_fees?: string;
    fee_currency?: string | null;
  };
  risk_approval?: Record<string, unknown>;
  created_at?: unknown;
  updated_at?: unknown;
};
export async function getQoinOrderHistory(): Promise<{ items: QoinOrderHistoryItem[]; limit: number }> {
  const idToken = await getQoinSessionTokenAsync();
  return request<{ items: QoinOrderHistoryItem[]; limit: number }>("/api/v1/orders", {
    headers: { authorization: `Bearer ${idToken}` },
  });
}

/** Submit through the shared broker-neutral adapter route using the signed-in Qoin session. */
export async function submitQoinOrder(submission: QoinOrderSubmission): Promise<QoinBrokerOrderReceipt> {
  const idToken = await getQoinSessionTokenAsync();
  return request<QoinBrokerOrderReceipt>("/api/v1/orders", {
    method: "POST",
    headers: { authorization: `Bearer ${idToken}` },
    body: JSON.stringify(submission),
  });
}

/** Reconciliation is owner-scoped on the server and uses the original broker adapter. */
export async function reconcileQoinOrder(clientOrderId: string): Promise<QoinReconciledOrderReceipt> {
  const idToken = await getQoinSessionTokenAsync();
  return request<QoinReconciledOrderReceipt>(
    "/api/v1/orders/" + encodeURIComponent(clientOrderId) + "/reconcile",
    { headers: { authorization: `Bearer ${idToken}` } },
  );
}

export type QoinBrokerPosition = {
  broker_id: string;
  account_id: string;
  position_id: string;
  instrument_id: string;
  side: "Buy" | "Sell" | string;
  quantity: string;
  entry_price: string;
  mark_price: string;
  unrealized_pnl: string;
  stop_loss?: string | null;
  take_profit?: string | null;
  observed_at_ms: number;
};

export type QoinBrokerOperationStatus = {
  operation: string;
  broker_id: string;
  account_id: string;
  broker_order_id?: string;
  position_id?: string;
  status: string;
  error?: string | null;
  reconciliation_status?: string | null;
  reconciliation_error?: string | null;
  reconciliation_required?: boolean;
  execution_reconciliation?: {
    broker_order_id: string;
    fill_count: number;
    filled_quantity: string;
    requested_quantity: string;
    execution_ids: string[];
  } | null;
  receipt?: QoinReconciledOrderReceipt | null;
};

function brokerOperationHeaders(idempotencyKey: string): HeadersInit {
  const key = idempotencyKey.trim();
  if (key.length < 12 || key.length > 128 || !/^[A-Za-z0-9._~-]+$/.test(key)) {
    throw new Error("A unique Idempotency-Key of 12–128 valid characters is required.");
  }
  return { "content-type": "application/json", "idempotency-key": key };
}

/** Returns the authenticated account's broker-confirmed open-position inventory. */
export function getQoinBrokerPositions(brokerId: string, accountId: string): Promise<{ items: QoinBrokerPosition[] }> {
  const params = new URLSearchParams({ broker_id: brokerId, account_id: accountId });
  return authenticatedQoinRequest("/api/v1/positions?" + params.toString());
}

/** Closes all or part of a broker position; partial volume is expressed in broker quantity units. */
export function closeQoinBrokerPosition(
  positionId: string,
  input: { broker_id: string; account_id: string; volume?: string },
  idempotencyKey: string,
): Promise<QoinReconciledOrderReceipt> {
  return authenticatedQoinRequest(
    "/api/v1/positions/" + encodeURIComponent(positionId) + "/close",
    { method: "POST", headers: brokerOperationHeaders(idempotencyKey), body: JSON.stringify(input) },
  );
}

/** Tightens or otherwise amends native broker SL/TP; server policy rejects loosening an existing stop. */
export function modifyQoinBrokerPositionProtection(
  positionId: string,
  input: { broker_id: string; account_id: string; stop_loss?: string | null; take_profit?: string | null },
  idempotencyKey: string,
): Promise<QoinReconciledOrderReceipt> {
  return authenticatedQoinRequest(
    "/api/v1/positions/" + encodeURIComponent(positionId) + "/protection",
    { method: "POST", headers: brokerOperationHeaders(idempotencyKey), body: JSON.stringify(input) },
  );
}

/** Cancels an active pending order through its mapped broker account. */
export function cancelQoinBrokerOrder(
  brokerOrderId: string,
  input: { broker_id: string; account_id: string },
  idempotencyKey: string,
): Promise<QoinReconciledOrderReceipt> {
  return authenticatedQoinRequest(
    "/api/v1/orders/" + encodeURIComponent(brokerOrderId) + "/cancel",
    { method: "POST", headers: brokerOperationHeaders(idempotencyKey), body: JSON.stringify(input) },
  );
}

/** Amends a pending order's entry price and/or native protective levels; quantity changes are not implied. */
export function modifyQoinBrokerOrder(
  brokerOrderId: string,
  input: { broker_id: string; account_id: string; price?: string | null; stop_loss?: string | null; take_profit?: string | null },
  idempotencyKey: string,
): Promise<QoinReconciledOrderReceipt> {
  return authenticatedQoinRequest(
    "/api/v1/orders/" + encodeURIComponent(brokerOrderId) + "/modify",
    { method: "POST", headers: brokerOperationHeaders(idempotencyKey), body: JSON.stringify(input) },
  );
}

/** Reads durable order-operation state after an ambiguous broker acknowledgement. */
export function getQoinOrderOperation(idempotencyKey: string): Promise<QoinBrokerOperationStatus> {
  return authenticatedQoinRequest("/api/v1/order-operations/" + encodeURIComponent(idempotencyKey));
}

/** Reads durable close/protection operation state, including partial-close fill reconciliation. */
export function getQoinPositionOperation(idempotencyKey: string): Promise<QoinBrokerOperationStatus> {
  return authenticatedQoinRequest("/api/v1/position-operations/" + encodeURIComponent(idempotencyKey));
}

/** Order submission is server-orchestrated; browser/mobile clients never receive the operator execution token. */

export type QoinInstrument = {
  symbol: string; engine_symbol: string; name: string;
  asset_class: "Crypto" | "Equities" | "FX" | "Indices" | "Commodities" | "Derivatives";
  venue: string; venue_id: string; provider: string; provider_status?: string; description: string; quote_currency?: string;
  underlying?: string; expiry_ts_ms?: number; strike_price?: string; option_right?: "CALL" | "PUT"; contract_type?: string;
};
export type QoinVectorHistory = {
  symbol: string; strategy_version?: string; decision_vector: [number, number];
  magnitude: number; angle_radians: number; action: string; stored_at?: string;
};
function getWebSocketBaseUrl(): string {
  const runtime = globalThis as typeof globalThis & { process?: { env?: Record<string, string | undefined> }; __QOIN_WS_URL?: string };
  const env = runtime.process?.env;
  const expoConfigured = typeof process !== "undefined" ? process.env.EXPO_PUBLIC_QOIN_WS_URL : undefined;
  const configured = expoConfigured || runtime.__QOIN_WS_URL || env?.EXPO_PUBLIC_QOIN_WS_URL || env?.VITE_QOIN_WS_URL;
  if (configured) return configured.replace(/\/$/, "");
  return getBaseUrl().replace(/^https:/, "wss:").replace(/^http:/, "ws:");
}
/** Reconnecting read-only stream through the Drogon gateway. Returns an unsubscribe function. */
export function subscribeQoinStream(
  symbols: string[],
  onUpdate: (update: QoinStreamUpdate) => void,
  onStatus?: (status: "connecting" | "connected" | "reconnecting" | "disconnected" | "error") => void,
): () => void {
  let stopped = false;
  let socket: WebSocket | null = null;
  let retryTimer: ReturnType<typeof setTimeout> | null = null;
  let retryMs = 1000;
  const normalized = [...new Set(symbols.map((value) => value.trim().toUpperCase()).filter(Boolean))];
  const scheduleReconnect = () => {
    if (stopped || retryTimer) return;
    retryTimer = setTimeout(() => { retryTimer = null; connect(); }, retryMs);
    retryMs = Math.min(30000, retryMs * 2);
  };
  const connect = () => {
    if (stopped) return;
    onStatus?.(retryMs === 1000 ? "connecting" : "reconnecting");
    const base = getWebSocketBaseUrl() + "/api/v1/stream";
    const url = base + (normalized.length ? "?symbols=" + encodeURIComponent(normalized.join(",")) : "");
    try { socket = new WebSocket(url); }
    catch { onStatus?.("error"); scheduleReconnect(); return; }
    socket.onopen = () => {
      retryMs = 1000;
      onStatus?.("connected");
      if (normalized.length) socket?.send(JSON.stringify({ type: "subscribe", symbols: normalized }));
    };
    socket.onmessage = (message) => {
      try { onUpdate(JSON.parse(String(message.data)) as QoinStreamUpdate); }
      catch { onStatus?.("error"); }
    };
    socket.onerror = () => onStatus?.("error");
    socket.onclose = () => {
      if (!stopped) { onStatus?.("reconnecting"); scheduleReconnect(); }
    };
  };
  connect();
  return () => {
    stopped = true;
    if (retryTimer) clearTimeout(retryTimer);
    socket?.close();
    socket = null;
    onStatus?.("disconnected");
  };
}
export function getQoinNews(category = "general"): Promise<QoinNewsResponse> {
  return request<QoinNewsResponse>("/api/v1/news?category=" + encodeURIComponent(category));
}
export function getQoinInstruments(): Promise<{ items: QoinInstrument[]; source: string }> {
  return request<{ items: QoinInstrument[]; source: string }>("/api/v1/instruments");
}
/** Returns only canonical equity instruments from the Axum registry. */
export function getQoinStocksInstruments(): Promise<{ items: QoinInstrument[]; source: string; count?: number }> {
  return request<{ items: QoinInstrument[]; source: string; count?: number }>("/api/v1/stocks/instruments");
}

export type QoinForexRouteCandidate = {
  broker_id: string; account_id: string; instrument_id: string; broker_symbol: string;
  asset_class: "forex"; base_currency: string; quote_currency: string;
  bid: string; ask: string; spread_bps: string; quote_age_ms: number;
  quote_observed_at_ms: number; quote_ready: boolean; account_healthy: boolean;
  market_order_supported: boolean; native_protective_orders: boolean; execution_authorized: false;
};
export type QoinForexRoutePreview = {
  instrument_id: string; symbol: string; routing_policy: string; quote_max_age_ms: number;
  checked_accounts: number; unavailable_accounts: number; candidate_count: number;
  best_route: QoinForexRouteCandidate | null; routes: QoinForexRouteCandidate[];
  dispatch_started: false; execution_authorized: false; note: string;
};
/** Ranks fresh FX quotes from the signed-in user's connected broker accounts; never places an order. */
export function getQoinForexRoutePreview(symbol: string): Promise<QoinForexRoutePreview> {
  return authenticatedQoinRequest("/api/v1/forex/route-preview?symbol=" + encodeURIComponent(symbol));
}

export type QoinDerivativePricingRequest =
  | { instrument_type: "option"; kind: "call" | "put"; spot: number; strike: number; time_years: number; risk_free_rate: number; dividend_yield: number; volatility: number; multiplier: number }
  | { instrument_type: "forward"; spot: number; risk_free_rate: number; dividend_yield: number; time_years: number }
  | { instrument_type: "future"; spot: number; risk_free_rate: number; dividend_yield: number; time_years: number; storage_cost_rate: number }
  | { instrument_type: "interest_rate_swap"; notional: number; fixed_rate: number; discount_factors: number[]; accrual_fractions: number[]; periods: number };
export type QoinDerivativePricingResult = {
  asset_class: "derivative"; instrument_type: string; model: "qoin-derivatives-v1";
  classification: "research_estimate"; execution_authorized: false; result: Record<string, number>;
};
/** Authenticated theoretical valuation only; never submits or authorizes a derivative order. */
export function priceQoinDerivative(input: QoinDerivativePricingRequest): Promise<QoinDerivativePricingResult> {
  return authenticatedQoinRequest("/api/v1/derivatives/price", {
    method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify(input),
  });
}

export type QoinParticle3D = { id: number; x: number; y: number; z: number; vx?: number; vy?: number; vz?: number; weight?: number };
export type QoinMotion3DConfig = { bullish: number; bearish: number; structural: number; iterations: number; repulsion: number; damping: number };
export type QoinParticle3DOutput = { id: number; x: number; y: number; z: number; vx: number; vy: number; vz: number };
export type QoinMechanics3DResult = {
  engine: "qoin-vector-motion-3d-v1"; schema_version: number; simulation_only: true;
  execution_authorized: false; iterations: number; particle_count: number; particles: QoinParticle3DOutput[];
};
/** Runs deterministic 3D mechanics on the authenticated backend; output is visualization-only. */
export function simulateQoinMechanics3D(
  particles: QoinParticle3D[], config?: QoinMotion3DConfig,
): Promise<QoinMechanics3DResult> {
  return authenticatedQoinRequest("/api/v1/mechanics/3d/simulate", {
    method: "POST", headers: { "content-type": "application/json" },
    body: JSON.stringify({ particles, ...(config ? { config } : {}) }),
  });
}

export function getInstrumentVectorHistory(symbol: string, limit = 120, venue?: string): Promise<{ symbol: string; items: QoinVectorHistory[] }> {
  return request<{ symbol: string; items: QoinVectorHistory[] }>("/api/v1/vector/history?symbol=" + encodeURIComponent(symbol) + "&limit=" + limit + (venue ? "&venue=" + encodeURIComponent(venue) : ""));
}

export type QoinMacroEvent = {
  country: string; event: string; impact: string; actual: number | string | null;
  previous: number | string | null; estimate: number | string | null; time: string; unit: string;
};
export type QoinCalendarResponse = { source: string; status: string; from?: string; to?: string; items: QoinMacroEvent[]; message?: string };
export function getQoinCalendar(): Promise<QoinCalendarResponse> {
  return request<QoinCalendarResponse>("/api/v1/calendar");
}

export type QoinMarketEvent = {
  event_id: string; venue: string; symbol: string; event_type: string; ts_ms: number;
  price?: number | null; size?: number | null; side?: string | null;
  bid?: number | null; ask?: number | null; bid_size?: number | null; ask_size?: number | null;
  funding_rate?: number | null; open_interest?: number | null; liquidation_side?: string | null;
};
export type QoinSetMeasure = {
  counting_measure: number;
  trade_size_measure: number;
  trade_size_unit: string;
  trade_size_observed_count: number;
  trade_size_missing_count: number;
};
export type QoinEventSet = {
  set_id: string;
  label: string;
  member_event_ids: string[];
  measure: QoinSetMeasure;
};
export type QoinRelationEdge = {
  from_event_id: string;
  to_event_id: string;
  lag_ms: number;
};
export type QoinEventRelation = {
  relation_id: string;
  label: string;
  relation_type: string;
  source_set: string;
  target_set: string;
  window_ms: number;
  edge_count: number;
  mean_lag_ms: number | null;
  edges: QoinRelationEdge[];
  edges_truncated: boolean;
  interpretation: string;
};
export type QoinSetLedger = {
  schema_version: string;
  status: "derived_read_only" | string;
  persistence: string;
  symbol: string;
  universe_count: number;
  requested_limit: number;
  universe_truncated: boolean;
  skipped_invalid_events: number;
  window_start_ts_ms: number | null;
  window_end_ts_ms: number | null;
  sets: QoinEventSet[];
  relations: QoinEventRelation[];
  limitations: string[];
  source_event_count?: number;
  durable_record_count?: number;
  durable_relation_count?: number;
  durable_observation_count?: number;
  truncated_relation_scans?: number;
  relation_coverage_complete?: boolean;
  durable_history_complete?: boolean;
  durable_history_note?: string;
};
export function getQoinSetLedger(symbol: string, limit = 500, venue?: string): Promise<QoinSetLedger> {
  return request<QoinSetLedger>("/api/v1/set-ledger?symbol=" + encodeURIComponent(symbol) + "&limit=" + limit + (venue ? "&venue=" + encodeURIComponent(venue) : ""));
}

export function getQoinEvents(symbol: string, limit = 200, venue?: string): Promise<{ symbol: string; items: QoinMarketEvent[]; count: number }> {
  return request<{ symbol: string; items: QoinMarketEvent[]; count: number }>("/api/v1/events?symbol=" + encodeURIComponent(symbol) + "&limit=" + limit + (venue ? "&venue=" + encodeURIComponent(venue) : ""));
}


/** Public metadata for independently versioned research algorithms.
 * User selection is authenticated and persisted per instrument; paid entitlements
 * remain a separate, currently disabled capability. */
export type QoinAlgorithmStatus = "active" | "preview" | "deprecated" | "disabled";
export type QoinAlgorithmManifest = {
  algorithm_id: string;
  display_name: string;
  description: string;
  version: string;
  status: QoinAlgorithmStatus;
  supported_asset_classes: string[];
  supported_market_data_providers: string[];
  supported_venues: string[];
  supported_instrument_groups: string[];
  supported_timeframes: string[];
  required_features: string[];
  optional_features: string[];
  risk_profile: string;
  execution_mode: "research_only";
  evaluation_status: "not_independently_validated" | "in_sample" | "out_of_sample" | "walk_forward" | "independently_validated";
};

export type QoinMarketAccessTier = {
  tier_id: string;
  display_name: string;
  status: "preview" | "active" | "disabled";
  market_data_providers: string[];
  venues: string[];
  asset_classes: string[];
  instrument_groups: string[];
  max_active_instruments: number;
  historical_depth_days: number;
  supported_timeframes: string[];
  max_stream_subscriptions: number;
  execution_brokers: string[];
  notes: string;
};

export type QoinAlgorithmCatalogue = {
  catalogue_version: number;
  market_access_tiers: QoinMarketAccessTier[];
  market_access_tiers_enabled: boolean;
  algorithms: QoinAlgorithmManifest[];
  selection_enabled: boolean;
  entitlements_enabled: boolean;
  note?: string;
};
export type QoinAlgorithmEntitlement = {
  algorithm_id: string;
  allowed: boolean;
  grant_status: "pending" | "active" | "expired" | "refunded" | "revoked" | "chargeback" | "none";
  allowed_capabilities: string[];
  missing_capabilities: string[];
  effective_at_ms?: number;
  expires_at_ms?: number | null;
};
export type QoinAlgorithmSelection = {
  symbol: string;
  algorithm_id: string;
  version: string;
  selected_at_ms: number;
  config_fingerprint: string;
};

export type QoinStrategy = {
  strategy_key: string; version: string; status: string;
  bullish_weights: Record<string, number>; bearish_weights: Record<string, number>;
  angular_threshold_degrees: number; magnitude_threshold: number; max_spread_bps: number;
  attention_scale: number; feature_scales: Record<string, number>; updated_at_ms: number;
};
export function getQoinStrategy(): Promise<QoinStrategy> {
  return request<QoinStrategy>("/api/v1/strategy");
}


export type QoinReplayDecision = {
  decision_id?: string;
  action: string; reason: string;
  /** Provider replay API output; UI renders these values without recomputing fills or PnL. */
  execution?: { status?: string; decision_action?: string; skip_reason?: string | null; fill_price?: number | string | null; fill_quantity?: number | string | null; realized_pnl?: number | string | null; fees?: number | string | null; fees_currency?: string | null; fills?: Array<{ decision_id?: string; ts_ms?: number; side?: string; quantity?: number | string; price?: number | string; fee?: number | string; realized_pnl?: number | string; forced_liquidation?: boolean; fees_currency?: string }> } | null; score?: number | null; alignment?: number | null;
  angle_radians?: number | null; feature_trace?: QoinFeatureTrace[] | null;
  market_mechanics?: QoinMarketMechanicsDecision | null;
  measure_trace?: Record<string, unknown> | null;
  engine_mechanics?: {
    input_event?: QoinDecisionInputEvent | null;
    feature_names?: string[];
    raw_inputs?: Record<string, number>;
    features?: Record<string, number>;
    attention?: number[][];
    attend?: number[][];
    attended_features?: number[];
    feature_values?: Array<number | null>;
    availability?: boolean[];
    learned_relationships?: number[][];
    directional_contributions?: number[];
    action?: string;
    reason?: string;
    score?: number;
    coverage?: number;
    schema_fingerprint?: string;
    instrument_id?: string;
    venue_id?: string;
    decision_vector?: [number, number];
    magnitude?: number;
    interaction_contribution?: number;
    active_force_count?: number;
    diagnostics?: QoinDecisionDiagnostics;
    strategy_version?: string;
    config_fingerprint?: string;
  } | null;
};
export type QoinReplayFrameState = {
  last_price: number | null; last_mark_price: number | null; spread_bps: number | null;
  ofi: number; liquidity_imbalance: number; ewma_abs_return: number;
  funding_rate: number | null; open_interest_change: number; liquidation_pressure: number;
  basis_bps: number | null; event_count: number;
};
/** Bounded mechanics animation frame used by the 3D explainer, not a trading backtest result. */
export type QoinReplayFrame = {
  event_ts_ms: number; event_id: string; event_type: string; price: number | null;
  equity: number; state: QoinReplayFrameState; decision: QoinReplayDecision;
  mechanics_3d: Array<{ id: number; x: number; y: number; z: number; vx: number; vy: number; vz: number }>;
};
export type QoinStatePacedBacktestDecision = {
  decision_at_ms: number; decision_event_id: string; window_start_ms: number; window_end_ms: number;
  valid_windows: number; action: string; score: number | null;
  reason: string | null; entry_trace: {
    entry_score: number; learned_score: number; live_score: number;
    learned_weight: number; live_weight: number;
    angular_trigger_radians: number; angular_trigger_threshold_radians: number;
    angular_trigger_passed: boolean; angular_trigger_source: string;
  } | null;
  /** Exact adaptive Mechanics/Vector trace used by this historical decision. */
  vector_trace?: Record<string, unknown> | null;
  adaptive_mechanics?: Record<string, unknown> | null;
  vector_state?: Record<string, unknown> | null;
  interaction_state?: Record<string, unknown> | null;
  learned_live_contribution?: Record<string, unknown> | null;
  warmup_complete?: boolean | null;
  buy_probability?: number | null;
  sell_probability?: number | null;
  decision_size?: number | null;
  realized_next_window_direction?: "up" | "down" | "flat" | null;
  market_mechanics?: QoinMarketMechanicsDecision | null;
};
export type QoinStatePacedBacktestResult = {
  run: {
    run_id: string; config: Record<string, unknown>; model_version: string;
    symbol: string; range_start_ms: number; range_end_ms: number;
    dataset_hash: string; data_mode: "trade_level" | "proxy" | "synthetic";
    aggregate_metrics: Record<string, unknown>; created_at_ms: number;
  };
  events_processed: number; windows_processed: number; valid_windows: number;
  decisions: QoinStatePacedBacktestDecision[];
  decisions_total_count?: number; decisions_truncated?: boolean;
};
/** Legacy generic replay request retained for older mobile screens. The generic
 * Mongo replay endpoint is disabled; callers must migrate to a provider-stream API
 * with its required account and contract context before replay can run.
 */
export type QoinLegacyStatePacedBacktestRequest = {
  provider: string; dataset_id?: string; symbol: string; venue: string;
  range_start_ms: number; range_end_ms: number;
  data_mode: "trade_level" | "proxy"; max_events?: number;
};
export function runQoinStatePacedBacktest(_input: QoinLegacyStatePacedBacktestRequest): Promise<QoinStatePacedBacktestResult> {
  return Promise.reject(new Error("This generic historical replay path has been retired. Select a supported provider-specific stream and its account/contract before backtesting."));
}

export type QoinStatePacedExecutionSummary = {
  mode: "simulated_only"; orders_submitted: false; fills: unknown[]; fills_total: number; fills_truncated: boolean;
  equity_curve: Array<{ ts_ms: number; equity: number; mark_price: number; exposure_pct: number }>;
  final_equity: number; net_pnl: number; net_return_pct: number;
  max_drawdown_pct: number; trade_count: number; win_rate_pct: number | null;
  profit_factor: number | null; fees_paid: number; slippage_paid: number;
  market_impact_paid?: number; net_funding_cashflow?: number;
  funding_settlements?: number; funding_settlements_skipped_missing_mark?: number;
  settlement_currency?: string; initial_capital_currency?: string;
  contract_size_quote?: number | string; position_quantity_unit?: string;
  assumptions: string[];
};
export type QoinHistoricalBacktestProvider = {
  id: string; name: string; asset_classes: string[]; requires_account: boolean;
  max_events: number | null; data_mode: string | null; historical: boolean;
};
export async function getQoinHistoricalBacktestProviders(): Promise<{providers: QoinHistoricalBacktestProvider[]; count: number}> {
  return authenticatedQoinRequest("/api/v1/backtest/providers");
}

export type QoinExnessStatePacedBacktestRequest = {
  account_id: string; instrument: string; asset_class: "forex";
  timeframe?: "M1" | "M5" | "M15" | "M30" | "H1" | "H4" | "D1";
  from_ms: number; to_ms: number; max_events?: number; window_minutes?: number;
  initial_capital?: number; fee_bps?: number; slippage_bps?: number;
  latency_ms?: number; max_participation_rate?: number; market_impact_bps?: number;
};
/** Submit a provider-neutral historical replay request. The backend owns provider dispatch. */
export function runQoinProviderStatePacedBacktest(
  provider: string,
  request: Record<string, unknown>,
): Promise<QoinStatePacedBacktestResult & { execution: QoinStatePacedExecutionSummary }> {
  const normalizedProvider = provider.trim().toLowerCase();
  if (!normalizedProvider) return Promise.reject(new Error("A historical provider is required."));
  return authenticatedQoinRequest("/api/v1/backtest/run", {
    method: "POST", body: JSON.stringify({ ...request, provider: normalizedProvider }),
  });
}

export type QoinBinanceUsdMStatePacedBacktestRequest = {
  symbol: string; from_ms: number; to_ms: number; max_events?: number; window_minutes?: number;
  initial_capital?: number; fee_bps?: number; slippage_bps?: number;
  latency_ms?: number; max_participation_rate?: number; market_impact_bps?: number;
};
/** Binance Spot uses the same state-paced decisions with fully funded long-only cash execution. */
export type QoinBinanceSpotStatePacedBacktestRequest = QoinBinanceUsdMStatePacedBacktestRequest;
/**
 * COIN-M initial_capital is denominated in the contract's verified margin /
 * settlement asset (for example BTC for BTCUSD_PERP), not in quote currency.
 */
export type QoinBinanceCoinMStatePacedBacktestRequest = {
  symbol: string; from_ms: number; to_ms: number; max_events?: number; window_minutes?: number;
  initial_capital?: number; fee_bps?: number; slippage_bps?: number;
  latency_ms?: number; max_participation_rate?: number; market_impact_bps?: number;
};
export type QoinBacktestSession = {
  session_id: string; provider: string; status: "queued" | "running" | "recovering" | "completed" | "failed" | "cancelled"; cancel_requested?: boolean;
  duration_minutes?: number; duration_ms: number; checkpoint_interval_ms: number; checkpoint_count: number;
  checkpoint_index: number; started_at_ms: number; next_checkpoint_at_ms: number;
  checkpoints: Array<{index:number;at_ms:number;historical_to_ms:number;status:string;run_id?:string;events_processed?:number;windows_processed?:number;simulated_fills?:number;net_pnl?:number;error?:string}>;
  latest_result: (QoinStatePacedBacktestResult & {execution:QoinStatePacedExecutionSummary}) | null;
  request?: Record<string, unknown>;
  error?: string | null;
};
export async function startQoinBacktestSession(provider:string, request:Record<string,unknown>, durationMinutes = 60):Promise<{session_id:string;status:string;duration_minutes:number;duration_ms:number;checkpoint_interval_ms:number;checkpoint_count:number}> {
  return authenticatedQoinRequest("/api/v1/backtest/sessions",{method:"POST",body:JSON.stringify({provider,request,duration_minutes:durationMinutes})});
}
export async function getActiveQoinBacktestSession():Promise<QoinBacktestSession|null> {
  return authenticatedQoinRequest("/api/v1/backtest/sessions/active");
}
export async function getQoinBacktestSessions():Promise<{items:QoinBacktestSession[];count:number}> {
  return authenticatedQoinRequest("/api/v1/backtest/sessions");
}
export async function getQoinBacktestSession(sessionId:string):Promise<QoinBacktestSession> {
  return authenticatedQoinRequest("/api/v1/backtest/sessions/"+encodeURIComponent(sessionId));
}
export async function cancelQoinBacktestSession(sessionId:string):Promise<{session_id:string;status:string;cancel_requested:boolean}> {
  return authenticatedQoinRequest("/api/v1/backtest/sessions/cancel",{method:"POST",body:JSON.stringify({session_id:sessionId})});
}

export type QoinBacktestRunHistory = {
  runs: Array<Record<string, unknown>>;
  count: number;
};
export async function getQoinBacktestRuns(input: {symbol?: string; limit?: number} = {}): Promise<QoinBacktestRunHistory> {
  const query = new URLSearchParams();
  if (input.symbol) query.set("symbol", input.symbol);
  if (input.limit !== undefined) query.set("limit", String(input.limit));
  const suffix = query.toString();
  return authenticatedQoinRequest("/api/v1/backtest/runs" + (suffix ? "?" + suffix : ""));
}


export type QoinWalkForwardConfig = {
 from_ms:number;to_ms:number;train_ms:number;evaluate_ms:number;step_ms:number;holdout_ms:number;folds:number;carry_state:boolean;
};
export type QoinWalkForwardStatus = {
 run_id:string;status:"queued"|"running"|"completed"|"failed"|string;
 progress?:{completed_folds?:number;total_folds?:number;phase?:string};
 result?:Record<string,unknown>;error?:string;
};
export async function startQoinBacktestWalkForward(input:{
 run_id:string;provider:string;request:Record<string,unknown>;config:QoinWalkForwardConfig;session_id?:string;
}):Promise<{run_id:string;result:Record<string,unknown>;mode:string;live_promotion_allowed:false}>{
 return authenticatedQoinRequest("/api/v1/backtest/walk-forward",{method:"POST",body:JSON.stringify(input)});
}
export async function getQoinBacktestWalkForwardStatus(runId:string):Promise<QoinWalkForwardStatus>{
 if(!runId.trim())throw new Error("A walk-forward run ID is required.");
 return authenticatedQoinRequest("/api/v1/backtest/walk-forward/"+encodeURIComponent(runId));
}
export type QoinBacktestReplayPage<T> = { run_id:string; next_cursor:string|null; has_more:boolean; items?:T[] } & Record<string,unknown>;
export async function getQoinBacktestEquity(runId:string,input:{cursor?:string;limit?:number;from_ms?:number;to_ms?:number}={}):Promise<QoinBacktestReplayPage<{ts_ms:number;equity:number;exposure_pct?:number}>>{
 const query=new URLSearchParams();for(const [key,value] of Object.entries(input))if(value!==undefined)query.set(key,String(value));
 return authenticatedQoinRequest("/api/v1/backtest/runs/"+encodeURIComponent(runId)+"/equity"+(query.size?"?"+query.toString():""));
}
export async function getQoinBacktestTrades(runId:string,input:{cursor?:string;limit?:number;from_ms?:number;to_ms?:number}={}):Promise<QoinBacktestReplayPage<Record<string,unknown>>>{
 const query=new URLSearchParams();for(const [key,value] of Object.entries(input))if(value!==undefined)query.set(key,String(value));
 return authenticatedQoinRequest("/api/v1/backtest/runs/"+encodeURIComponent(runId)+"/trades"+(query.size?"?"+query.toString():""));
}
export async function getQoinBacktestDecisions(runId:string,input:{cursor?:string;limit?:number;from_ms?:number;to_ms?:number}={}):Promise<QoinBacktestReplayPage<QoinStatePacedBacktestDecision>>{
 const query=new URLSearchParams();for(const [key,value] of Object.entries(input))if(value!==undefined)query.set(key,String(value));
 return authenticatedQoinRequest("/api/v1/backtest/runs/"+encodeURIComponent(runId)+"/decisions"+(query.size?"?"+query.toString():""));
}
export async function getQoinBacktestDecision(runId:string,decisionId:string):Promise<{run_id:string;decision:QoinStatePacedBacktestDecision}>{
 if(!runId.trim()||!decisionId.trim())throw new Error("A run ID and decision ID are required.");
 return authenticatedQoinRequest("/api/v1/backtest/runs/"+encodeURIComponent(runId)+"/decisions/"+encodeURIComponent(decisionId));
}
export async function getQoinBacktestRun(runId: string, fillLimit = 1_000): Promise<Record<string, unknown>> {
  if (!runId.trim()) throw new Error("A backtest run ID is required.");
  const query = new URLSearchParams({fill_limit: String(fillLimit)});
  return authenticatedQoinRequest("/api/v1/backtest/runs/" + encodeURIComponent(runId) + "?" + query.toString());
}

export type QoinDatasetManifest = {
  dataset_version: string; symbol: string; venue: string;
  from_ts_ms: number; to_ts_ms: number; event_count: number; invalid_event_count: number;
  event_type_counts: Record<string, number>; max_observed_gap_ms: number | null;
  gap_count: number; gap_detection_enabled: boolean; quality_status: string;
  coverage_claim: string; created_at?: string;
};
export async function getQoinDatasetManifests(input: {
  symbol?: string; venue?: string; limit?: number;
} = {}): Promise<{ items: QoinDatasetManifest[]; count: number; limit: number }> {
  const query = new URLSearchParams();
  if (input.symbol) query.set("symbol", input.symbol);
  if (input.venue) query.set("venue", input.venue);
  if (input.limit !== undefined) query.set("limit", String(input.limit));
  const encoded = query.toString();
  return request<{ items: QoinDatasetManifest[]; count: number; limit: number }>(
    "/api/v1/datasets" + (encoded ? "?" + encoded : "")
  );
}

export type QoinPortfolioInstrument = {
  instrument_id: string; asset_class: string; quote_currency: string; contract_multiplier: number;
};
export type QoinPortfolioLedgerEvent =
  | { kind: "deposit" | "withdrawal"; ts_ms: number; currency: string; amount: number }
  | { kind: "trade"; ts_ms: number; instrument_id: string; quantity_delta: number; price: number; fee: number; fee_currency: string }
  | { kind: "funding"; ts_ms: number; instrument_id: string; amount: number; currency: string }
  | { kind: "borrow" | "interest"; ts_ms: number; currency: string; amount: number };
export type QoinPortfolioResearchInput = {
  base_currency: string; instruments: QoinPortfolioInstrument[]; events: QoinPortfolioLedgerEvent[];
  fx_rates: Array<{ currency: string; base_per_unit: number; ts_ms: number }>;
  marks: Array<{ ts_ms: number; instrument_id: string; price: number }>;
  equity_curve: Array<{ ts_ms: number; equity_base: number; regime?: string | null }>;
  correlations: Array<{ left: string; right: string; correlation: number }>;
  risk_limits: {
    max_instrument_exposure_pct: number; max_asset_class_exposure_pct: number;
    max_correlated_cluster_exposure_pct: number; max_drawdown_pct: number;
    max_gross_leverage: number; max_single_trade_pct: number;
  };
};
export type QoinPortfolioResearchReport = {
  run_fingerprint: string; base_currency: string; cash_balances: Record<string, number>;
  cash_base_value: number; positions: Array<Record<string, unknown>>;
  gross_exposure_base: number; net_exposure_base: number; equity_base: number;
  realized_pnl_base: number; fees_base: number; funding_base: number; borrow_base: number;
  risk_violations: Array<{ code: string; subject: string; observed: number; limit: number }>;
  metrics: { total_return_pct: number; annualized_volatility_pct: number | null; sharpe_ratio: number | null;
    sortino_ratio: number | null; calmar_ratio: number | null; max_drawdown_pct: number;
    turnover_pct: number; average_holding_hours: number | null; observations: number };
  regime_metrics: Record<string, unknown>; assumptions: string[];
};
export function runQoinPortfolioResearch(input: QoinPortfolioResearchInput): Promise<QoinPortfolioResearchReport> {
  return request<QoinPortfolioResearchReport>("/api/v1/research/portfolio", {
    method: "POST", body: JSON.stringify(input),
  });
}

export type QoinResearchExperiment = {
  experiment_id: string;
  experiment_fingerprint: string;
  owner_uid: string;
  schema_version: number;
  manifest: Record<string, unknown>;
  result: Record<string, unknown>;
  created_at_ms?: number;
};
export function getQoinResearchExperiments(limit = 50): Promise<{ items: QoinResearchExperiment[]; count: number }> {
  return authenticatedQoinRequest("/api/v1/research/experiments?limit=" + encodeURIComponent(String(limit)));
}
export function saveQoinResearchExperiment(input: {
  experiment_id: string; experiment_fingerprint: string;
  manifest: Record<string, unknown>; result: Record<string, unknown>;
}): Promise<{ persisted: boolean; idempotent: boolean; experiment_id: string; experiment_fingerprint: string }> {
  return authenticatedQoinRequest("/api/v1/research/experiments", {
    method: "POST", body: JSON.stringify(input),
  });
}

/** Read-only algorithm catalogue. */
export function getQoinAlgorithmCatalogue(): Promise<QoinAlgorithmCatalogue> {
  return request<QoinAlgorithmCatalogue>("/api/v1/algorithms");
}
export function getQoinAlgorithmSelections(): Promise<{ items: QoinAlgorithmSelection[] }> {
  return authenticatedQoinRequest("/api/v1/me/algorithm-selections");
}
export function saveQoinAlgorithmSelection(input: { symbol: string; algorithm_id: string; version: string }): Promise<QoinAlgorithmSelection & { persisted: boolean }> {
  return authenticatedQoinRequest("/api/v1/me/algorithm-selections", { method: "POST", body: JSON.stringify(input) });
}
export type QoinDecisionExecutionAttempt = {
  account_id: string | null;
  provider: string | null;
  status: string | null;
  skip_reason: string | null;
  client_order_id: string | null;
  broker_order_id: string | null;
  fill_price: string | null;
  fill_quantity: string | null;
  fees: string | null;
  fees_currency: string | null;
  realized_pnl: string | null;
  dispatched_at_ms: number | null;
  acknowledged_at_ms: number | null;
  fill_time_ms: number | null;
  updated_at_ms: number | null;
};
export type QoinDecisionExecutionAttempts = {
  decision_id: string;
  items: QoinDecisionExecutionAttempt[];
  count: number;
};
export function getQoinAlgorithmDecision(symbol: string, venue?: string, decisionId?: string): Promise<QoinVectorDecision> {
  const params = new URLSearchParams({ symbol });
  if (venue) params.set("venue", venue);
  if (decisionId) params.set("decision_id", decisionId);
  return authenticatedQoinRequest("/api/v1/me/algorithm-decision?" + params.toString());
}
export function getQoinDecisionExecutionAttempts(decisionId: string): Promise<QoinDecisionExecutionAttempts> {
  return authenticatedQoinRequest("/api/v1/me/algorithm-decision/executions?decision_id=" + encodeURIComponent(decisionId));
}


/** Authenticated per-user operating cycle and paper-only execution ledger. */
export type QoinPaperAccountConfig = {
  symbol: string; venue: string; quote_currency: string;
  initial_cash: number; notional_per_trade: number; contract_multiplier: number;
  quantity_step: number; reinvest_profits: boolean; fee_bps: number; slippage_bps: number;
  stop_loss_bps?: number | null; take_profit_bps?: number | null; trailing_stop_bps?: number | null;
};
export type QoinOperatingCycleConfig = {
  observation_minutes: number; weight_evaluation_minutes: number; session_minutes: number;
  mode: "research" | "paper"; paper_accounts: QoinPaperAccountConfig[];
};
export type QoinOperatingCycleSnapshot = {
  config: QoinOperatingCycleConfig;
  phase: string; active: boolean; paused: boolean; started_at_ms: number | null;
  elapsed_seconds: number; phase_seconds_remaining: number; observations: number; signal_evaluations: number;
  mean_absolute_score: number | null; mean_alignment: number | null;
  mean_feature_values: Record<string, number>; mean_weight_contributions: Record<string, [number, number]>;
  mean_attention: number[][]; buy_signals: number; sell_signals: number; close_signals: number; wait_signals: number;
  live_execution_enabled: false; weight_policy: string; note: string;
};
export type QoinPaperAccountSnapshot = {
  symbol: string; venue: string; quote_currency: string; contract_multiplier: number; quantity_step: number;
  initial_cash: number; cash: number; equity: number; net_pnl: number; realized_pnl: number; unrealized_pnl: number;
  fees_paid: number; max_drawdown_pct: number; events: number; decisions: number;
  buy_signals: number; sell_signals: number; wait_signals: number; entries: number; exits: number;
  wins: number; losses: number; win_rate_pct: number; net_winning_pnl: number; net_losing_pnl: number;
  profit_factor: number | null; skipped_entries: number; has_open_position: boolean;
  open_position: Record<string, unknown> | null; pending_action: string | null;
};
export type QoinPaperSessionSnapshot = {
  cycle_id: string | null; active: boolean; paused: boolean; accounts: QoinPaperAccountSnapshot[];
  live_execution_enabled: false; note: string;
};
export type QoinScannerSnapshot = {
  desired_state: "running" | "stopped";
  status: "requested" | "scanning" | "running" | "stop_requested" | "stopped" | "stale";
  active_opportunities: number;
  broker_accounts_discovered?: number;
  fresh_market_checks?: number;
  commission_schedules_discovered?: number;
  pending_validation_checks?: number;
  instruments_observed?: number;
  directional_signals_observed?: number;
  scanner_worker?: string;
  worker_instance?: string;
  execution_enabled: boolean;
  execution_mode: "disabled" | "live" | string;
  live_session_state?: "inactive" | "active" | "paused" | "stopped" | string;
  live_session_status?: string;
  last_cycle_at_ms?: number;
  last_decision_id?: string;
  last_order_result?: string;
  last_order_at_ms?: number;
  last_opportunity_skip_reason?: string;
  kill_switch?: QoinKillSwitchState;
  generation?: number;
  lease_owner?: string | null;
  lease_expires_at_ms?: number;
  heartbeat_at_ms?: number;
  lease_expired?: boolean;
  message?: string;
};
export type QoinValidatedOpportunity = {
  instrument_id: string;
  /** Exact immutable seven-variable decision and 7×7 attention trace saved with the source signal. */
  saved_decision?: QoinVectorDecision;
  /** Immutable Mongo source signal identity retained by the Archive record. */
  signal_snapshot_id?: string;
  /** Owner-scoped verified evidence record used for promotion. */
  validation_evidence_id?: string;
  validation_evidence_observed_at_ms?: number;
  validation_evidence_expires_at_ms?: number;
  portfolio_risk_snapshot_id?: string;
  venue_id: string;
  native_symbol: string;
  market_class: string | null;
  decision: "BUY" | "SELL";
  strategy_version: string;
  signal_ts_ms: number;
  gross_edge_bps: number;
  spread_cost_bps: number;
  commission_cost_bps: number;
  slippage_cost_bps: number;
  net_edge_bps: number;
  /** Engine temporal estimate; not itself an executable entry/exit instruction. */
  adaptive_temporal_estimate?: Record<string, unknown> | null;
  entry_timing_state?: string;
  exit_timing_state?: string;
  live_timing_eligible?: boolean;
  validated_at_ms: number;
  expires_at_ms: number;
  validation_state: "validated";
};
export type QoinValidatedOpportunityResponse = {
  items: QoinValidatedOpportunity[];
  count: number;
  as_of_ms: number;
};
export type QoinTradingPreferences = {
  selected_broker_ids: string[];
  /** Exact broker_id:account_id keys selected for scanner account isolation. */
  selected_account_ids?: string[];
  selected_instruments: string[];
  phase_durations_minutes: number[];
  phase_count?: number;
  total_duration_minutes?: number;
  scanner_enabled: boolean;
  scanner_instrument_scope: "selected_only" | "discover_more";
  configured?: boolean;
  updated_at_ms?: number;
};
export function getQoinTradingPreferences(): Promise<QoinTradingPreferences> {
  return authenticatedQoinRequest("/api/v1/trading/preferences");
}
export function saveQoinTradingPreferences(input: QoinTradingPreferences): Promise<QoinTradingPreferences> {
  return authenticatedQoinRequest("/api/v1/trading/preferences", {
    method: "PUT",
    body: JSON.stringify(input),
  });
}
export function getQoinScannerState(): Promise<QoinScannerSnapshot> {
  return authenticatedQoinRequest("/api/v1/scanner");
}
export function getQoinValidatedOpportunities(): Promise<QoinValidatedOpportunityResponse> {
  return authenticatedQoinRequest("/api/v1/scanner/opportunities");
}
export function startQoinScanner(): Promise<QoinScannerSnapshot> {
  return authenticatedQoinRequest("/api/v1/scanner/start", { method: "POST", body: JSON.stringify({}) });
}
export function stopQoinScanner(): Promise<QoinScannerSnapshot> {
  return authenticatedQoinRequest("/api/v1/scanner/stop", { method: "POST", body: JSON.stringify({}) });
}
export type QoinKillSwitchState = {
  engaged: boolean;
  global: { enabled: boolean; engaged: boolean };
  owner: { enabled: boolean; engaged: boolean };
  environment_override_engaged: boolean;
};
export type QoinGlobalKillSwitchState = { enabled: boolean; engaged: boolean; environment_override_engaged: boolean };
export function getQoinKillSwitch(): Promise<QoinKillSwitchState> {
  return authenticatedQoinRequest("/api/v1/trading/kill-switch");
}
export function engageQoinKillSwitch(): Promise<QoinKillSwitchState> {
  return authenticatedQoinRequest("/api/v1/trading/kill-switch/engage", { method: "POST", body: JSON.stringify({}) });
}
export function releaseQoinKillSwitch(): Promise<QoinKillSwitchState> {
  return authenticatedQoinRequest("/api/v1/trading/kill-switch/release", { method: "POST", body: JSON.stringify({}) });
}
export function getQoinGlobalKillSwitch(): Promise<QoinGlobalKillSwitchState> {
  return authenticatedQoinRequest("/api/v1/trading/global-kill-switch");
}
export function engageQoinGlobalKillSwitch(): Promise<QoinGlobalKillSwitchState> {
  return authenticatedQoinRequest("/api/v1/trading/global-kill-switch/engage", { method: "POST", body: JSON.stringify({}) });
}
export function releaseQoinGlobalKillSwitch(): Promise<QoinGlobalKillSwitchState> {
  return authenticatedQoinRequest("/api/v1/trading/global-kill-switch/release", { method: "POST", body: JSON.stringify({}) });
}
export function getQoinOperatingCycle(): Promise<QoinOperatingCycleSnapshot> {
  return authenticatedQoinRequest("/api/v1/operating-cycle");
}
export function configureQoinOperatingCycle(config: QoinOperatingCycleConfig): Promise<QoinOperatingCycleSnapshot> {
  return authenticatedQoinRequest("/api/v1/operating-cycle", { method: "PUT", body: JSON.stringify(config) });
}
export function startQoinOperatingCycle(): Promise<QoinOperatingCycleSnapshot> {
  return authenticatedQoinRequest("/api/v1/operating-cycle/start", { method: "POST", body: JSON.stringify({}) });
}
export function stopQoinOperatingCycle(): Promise<QoinOperatingCycleSnapshot> {
  return authenticatedQoinRequest("/api/v1/operating-cycle/stop", { method: "POST", body: JSON.stringify({}) });
}
export function getQoinPaperSession(): Promise<QoinPaperSessionSnapshot> {
  return authenticatedQoinRequest("/api/v1/paper-session");
}
export function getQoinPaperSessionHistory(input: { symbol?: string; cycle_id?: string; limit?: number } = {}): Promise<{ decisions: Record<string, unknown>[]; trades: Record<string, unknown>[] }> {
  const query = new URLSearchParams();
  for (const [key, value] of Object.entries(input)) if (value !== undefined) query.set(key, String(value));
  return authenticatedQoinRequest("/api/v1/paper-session/history" + (query.size ? "?" + query.toString() : ""));
}
export function getQoinPaperSessionRuns(limit = 20): Promise<{ runs: QoinPaperSessionSnapshot[] }> {
  return authenticatedQoinRequest("/api/v1/paper-session/runs?limit=" + encodeURIComponent(String(limit)));
}

/**
 * Poke is Qoin's live-data, simulated-execution mode. These names expose the
 * existing paper ledger through Poke terminology without introducing a second
 * execution engine. Session lifecycle and scanner/engine orchestration remain
 * owned by their dedicated server-side APIs.
 */
export type QoinPokeSessionSnapshot = QoinPaperSessionSnapshot;
export type QoinPokeAccountSnapshot = QoinPaperAccountSnapshot;
export function getQoinPokeSession(): Promise<QoinPokeSessionSnapshot> {
  return authenticatedQoinRequest("/api/v1/poke");
}
export function getQoinPokeConfig(): Promise<QoinOperatingCycleSnapshot> {
  return authenticatedQoinRequest("/api/v1/poke/config");
}
export function saveQoinPokeConfig(config: QoinOperatingCycleConfig): Promise<QoinOperatingCycleSnapshot> {
  return authenticatedQoinRequest("/api/v1/poke/config", { method: "PUT", body: JSON.stringify(config) });
}
export function startQoinPoke(): Promise<QoinOperatingCycleSnapshot> {
  return authenticatedQoinRequest("/api/v1/poke/start", { method: "POST", body: JSON.stringify({}) });
}
export function pauseQoinPoke(): Promise<QoinOperatingCycleSnapshot> {
  return authenticatedQoinRequest("/api/v1/poke/pause", { method: "POST", body: JSON.stringify({}) });
}
export function resumeQoinPoke(): Promise<QoinOperatingCycleSnapshot> {
  return authenticatedQoinRequest("/api/v1/poke/resume", { method: "POST", body: JSON.stringify({}) });
}
export function stopQoinPoke(): Promise<QoinOperatingCycleSnapshot> {
  return authenticatedQoinRequest("/api/v1/poke/stop", { method: "POST", body: JSON.stringify({}) });
}
export function getQoinPokeSessionHistory(input: { symbol?: string; cycle_id?: string; limit?: number } = {}): Promise<{ decisions: Record<string, unknown>[]; trades: Record<string, unknown>[] }> {
  const query = new URLSearchParams();
  for (const [key, value] of Object.entries(input)) if (value !== undefined) query.set(key, String(value));
  return authenticatedQoinRequest("/api/v1/poke/history" + (query.size ? "?" + query.toString() : ""));
}
export function getQoinPokeSessionRuns(limit = 20): Promise<{ runs: QoinPokeSessionSnapshot[] }> {
  return authenticatedQoinRequest("/api/v1/poke/runs?limit=" + encodeURIComponent(String(limit)));
}


/** User-authored investment intention; never an allocation or order instruction. */
export type QoinInvestmentPlanInput = {
  goal: string;
  currency: "KES" | "USD" | "EUR" | "GBP";
  monthly_contribution_minor: number;
  target_amount_minor: number | null;
  horizon_months: number;
};
export type QoinInvestmentPlan = QoinInvestmentPlanInput & { updated_at: string | null };
export function getQoinInvestmentPlan(): Promise<QoinInvestmentPlan | null> {
  return authenticatedQoinRequest("/api/v1/investment-plan");
}
export function saveQoinInvestmentPlan(plan: QoinInvestmentPlanInput): Promise<QoinInvestmentPlan> {
  return authenticatedQoinRequest("/api/v1/investment-plan", { method: "PUT", body: JSON.stringify(plan) });
}


export type QoinResearchHorizon =
  | "one_minute" | "five_minutes" | "fifteen_minutes" | "thirty_minutes"
  | "one_hour" | "four_hours" | "one_day" | "one_week";
export type QoinHorizonObservation = {
  horizon: QoinResearchHorizon;
  observation: {
    ofi: number; liquidity: number; volatility: number; funding: number;
    open_interest_change: number; liquidation_pressure: number; basis: number;
    spread_bps: number | null; spread_age_ms: number | null;
  };
  event_count: number; trade_count: number; book_count: number;
  first_event_ts_ms: number | null; last_event_ts_ms: number | null;
  data_quality: number; coverage_ratio: number; ready: boolean; reasons: string[];
};
export type QoinEngineConfig = {
  signal_threshold: number; input_clip: number; score_clip: number; top_k: number;
  min_alignment: number; max_angle_radians: number; volatility_dampener: number;
  interaction_coefficient: number; max_spread_bps: number; max_spread_age_ms: number;
};
export type QoinHorizonInput = {
  horizon: QoinResearchHorizon;
  observation: MarketForceObservation;
  config: QoinEngineConfig;
  strategy_version: string;
  has_open_position: boolean;
};
export type QoinHorizonSignal = {
  horizon: QoinResearchHorizon; duration_seconds: number;
  signal: QoinSignal;
};
export type QoinHorizonConsensus = {
  relationship: "aligned_buy" | "aligned_sell" | "divergent" | "no_directional_consensus";
  buy_count: number; sell_count: number; wait_count: number; close_count: number;
  directional_count: number; unanimous_direction: string | null;
};
export type QoinMultiHorizonSignal = { mode?: "research_only"; live_decision_authority?: false; orders_authorized?: false; horizons: QoinHorizonSignal[]; consensus: QoinHorizonConsensus };
/** Evaluate up to eight separately constructed causal horizon observations; research only. */
export function evaluateQoinMultiHorizon(inputs: QoinHorizonInput[]): Promise<QoinMultiHorizonSignal> {
  if (!inputs.length || inputs.length > 8) return Promise.reject(new Error("between 1 and 8 horizon inputs are required"));
  return request<QoinMultiHorizonSignal>("/api/v1/multi-horizon", { method: "POST", body: JSON.stringify(inputs) });
}
export type QoinMarketHorizonsResponse = {
  symbol: string; venue_id: string; decision_ts_ms: number; events_loaded: number;
  event_documents: number; invalid_event_documents: number; event_limit_reached: boolean;
  mode: "research_only"; observations: QoinHorizonObservation[];
  signals: QoinMultiHorizonSignal | null; note: string;
};
/** Causal multi-horizon research from stored events for one exact venue and symbol. */
export function getQoinMarketHorizons(symbol: string, venueId: string, minEvents = 20): Promise<QoinMarketHorizonsResponse> {
  if (!symbol.trim() || symbol.length > 64) return Promise.reject(new Error("symbol must contain 1 to 64 characters"));
  if (!venueId.trim() || venueId.length > 64) return Promise.reject(new Error("canonical venue ID is required"));
  if (!Number.isInteger(minEvents) || minEvents < 5 || minEvents > 10_000) return Promise.reject(new Error("minEvents must be an integer between 5 and 10000"));
  const query = "symbol=" + encodeURIComponent(symbol) + "&venue_id=" + encodeURIComponent(venueId) + "&min_events=" + String(minEvents);
  return request<QoinMarketHorizonsResponse>("/api/v1/market-horizons?" + query);
}


export type QoinBinanceSpotCredentialInput = {
  api_key: string;
  api_secret: string;
  account_id: string;
};

/** Encrypts Binance Spot credentials in-browser and links them to the signed-in user. */
export async function connectQoinBinanceSpotAccount(input: QoinBinanceSpotCredentialInput): Promise<{
  connected: boolean;
  broker_id: "binance_spot";
  account_id: string;
  account_type: string;
  base_currency: string;
  trading_enabled: boolean;
}> {
  if (!globalThis.crypto?.subtle || !globalThis.crypto.getRandomValues) {
    throw new Error("This browser does not support secure broker credential encryption. Use an up-to-date browser.");
  }
  const publicKey = await authenticatedQoinRequest<QoinCredentialPublicKey>("/api/v1/broker-credentials/public-key");
  if (publicKey.version !== 1 || publicKey.algorithm !== "RSA-OAEP-256+A256GCM") {
    throw new Error("The secure broker connection protocol is not supported by this server.");
  }
  const pemBody = publicKey.public_key_pem.replace(/-----BEGIN PUBLIC KEY-----|-----END PUBLIC KEY-----|\\s/g, "");
  const binary = atob(pemBody);
  const spki = Uint8Array.from(binary, character => character.charCodeAt(0));
  const rsaKey = await crypto.subtle.importKey("spki", spki, { name: "RSA-OAEP", hash: "SHA-256" }, false, ["encrypt"]);
  const aesKey = await crypto.subtle.generateKey({ name: "AES-GCM", length: 256 }, true, ["encrypt"]);
  const rawAesKey = new Uint8Array(await crypto.subtle.exportKey("raw", aesKey));
  const nonce = crypto.getRandomValues(new Uint8Array(12));
  const plaintext = new TextEncoder().encode(JSON.stringify(input));
  let ciphertext: Uint8Array;
  let wrappedKey: Uint8Array;
  try {
    ciphertext = new Uint8Array(await crypto.subtle.encrypt({ name: "AES-GCM", iv: nonce }, aesKey, plaintext));
    wrappedKey = new Uint8Array(await crypto.subtle.encrypt({ name: "RSA-OAEP" }, rsaKey, rawAesKey));
  } finally {
    rawAesKey.fill(0);
    plaintext.fill(0);
  }
  const envelope: QoinSealedCredentialEnvelope = {
    version: 1,
    wrapped_key: credentialBase64(wrappedKey),
    nonce: credentialBase64(nonce),
    ciphertext: credentialBase64(ciphertext),
  };
  return authenticatedQoinRequest("/api/v1/broker-credentials/binance-spot", {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ sealed_credentials: envelope }),
  });
}

export async function getQoinBacktestRunSummary(runId:string):Promise<Record<string,unknown>>{
 if(!runId.trim())throw new Error("A backtest run ID is required.");
 return authenticatedQoinRequest("/api/v1/backtest/runs/"+encodeURIComponent(runId)+"/summary");
}

export async function runQoinBacktestFeeSweep(input:{
 run_id:string;provider:string;request:Record<string,unknown>;config:{thresholds:number[];max_trials:number};
 holdout_start_ms:number;session_id?:string;
}):Promise<{run_id:string;parameter:"fee_bps";score:"net_return_pct";result:Record<string,unknown>;trial_runs:unknown[];holdout_read:false;label:"in_sample_only"}>{
 return authenticatedQoinRequest("/api/v1/backtest/parameter-sweep",{method:"POST",body:JSON.stringify(input)});
}

export type QoinFeeSweepStatus = {
 run_id:string;status:"queued"|"running"|"completed"|"failed"|string;
 progress?:{completed_trials?:number;total_trials?:number;phase?:string};
 trials?:unknown[];chosen_threshold?:number;
};
export async function getQoinBacktestFeeSweepStatus(runId:string):Promise<QoinFeeSweepStatus>{
 if(!runId.trim())throw new Error("A fee sweep run ID is required.");
 return authenticatedQoinRequest("/api/v1/backtest/parameter-sweep/"+encodeURIComponent(runId));
}


// Durable server-owned live trading session controls. Client connectivity is
// deliberately unrelated to the backend session lifecycle.
export type QoinTradingSession = {
  owner_uid: string;
  generation: number;
  status: string;
  desired_state: "running" | "paused" | "stopped" | string;
  requested_at_ms?: number;
  updated_at_ms?: number;
  heartbeat_at_ms?: number;
  lease_expires_at_ms?: number;
  selected_broker_ids?: string[];
  selected_instruments?: string[];
  selected_account_ids?: string[];
  last_error?: string | null;
};

export type QoinTradingSessionsResponse = {
  items: QoinTradingSession[];
  server_authoritative: true;
};

export type StartQoinTradingSessionInput = {
  selected_broker_ids: string[];
  selected_instruments: string[];
  selected_account_ids?: string[];
  scanner_instrument_scope?: "selected_only" | "discover_more";
};

export async function getQoinTradingSessions(): Promise<QoinTradingSessionsResponse> {
  return request<QoinTradingSessionsResponse>("/trading/sessions", undefined, true);
}

export async function startQoinTradingSession(
  input: StartQoinTradingSessionInput,
): Promise<{ accepted: boolean; session: QoinTradingSession; message: string }> {
  return request<{ accepted: boolean; session: QoinTradingSession; message: string }>("/trading/sessions", {
    method: "POST",
    body: JSON.stringify(input),
  }, true);
}

export async function commandQoinTradingSession(
  command: "pause" | "resume" | "stop" | "emergency_stop",
): Promise<{ accepted: boolean; session: Partial<QoinTradingSession> }> {
  return request<{ accepted: boolean; session: Partial<QoinTradingSession> }>("/trading/sessions/command", {
    method: "POST",
    body: JSON.stringify({ command }),
  }, true);
}

export type QoinAutonomousBacktestChild = {
  child_id: string; provider: string; account_id: string; instrument: string;
  status: "queued" | "running" | "completed" | "failed" | "cancelled" | string;
  http_status?: number; error?: string | null; duration_ms?: number; result_ref?: string | null;
};
export type QoinAutonomousBacktestJob = {
  job_id: string; status: string; total: number; queued?: number; running?: number;
  completed?: number; failed?: number; cancelled?: number; cancel_requested?: boolean;
  live_orders_submitted: false; real_account_mutations?: false;
  children: QoinAutonomousBacktestChild[];
};
export async function startQoinAutonomousBacktest(input: {from_ms:number;to_ms:number;duration_minutes?:number}):Promise<{job_id:string;status:string;total:number}> {
  return authenticatedQoinRequest("/api/v1/backtest/autonomous",{method:"POST",body:JSON.stringify(input)});
}
export async function listQoinAutonomousBacktests():Promise<{items:Array<Record<string,unknown>>;count:number}> {
  return authenticatedQoinRequest("/api/v1/backtest/autonomous");
}
export async function getQoinAutonomousBacktest(jobId:string):Promise<{job:Record<string,unknown>;children:QoinAutonomousBacktestChild[]}> {
  return authenticatedQoinRequest("/api/v1/backtest/autonomous/"+encodeURIComponent(jobId));
}
export async function getQoinAutonomousBacktestChild(jobId:string,childId:string):Promise<QoinAutonomousBacktestChild & Record<string,unknown>> {
  return authenticatedQoinRequest("/api/v1/backtest/autonomous/"+encodeURIComponent(jobId)+"/children/"+encodeURIComponent(childId));
}
export async function cancelQoinAutonomousBacktest(jobId:string):Promise<{job_id:string;status:string}> {
  return authenticatedQoinRequest("/api/v1/backtest/autonomous/"+encodeURIComponent(jobId),{method:"DELETE"});
}
