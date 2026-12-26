import "./firebase";
import { signInWithGoogle } from "./firebase";
import { DemoMechanicsChats, DemoProfileSummary } from "./components/DemoContent";
import MechanicsScreen from "./components/MechanicsScreen";
import DerivativesResearchPanel from "./components/DerivativesResearchPanel";
import MarketCoveragePanel from "./components/MarketCoveragePanel";
import BacktestDiagnosticsPanel from "./backtest/BacktestDiagnosticsPanel";
import BacktestWalkForwardControls from "./backtest/BacktestWalkForwardControls";
import { buildWalkForwardConfig, parseFeeSensitivityValues } from "./backtest/backtestUiModel.mjs";
import { buildBacktestSymbolUniverse } from "./backtest/backtestUniverse.mjs";
import { BACKTEST_HOLD_DURATION_MS, LIVE_HOLD_DURATION_MS, backtestHoldReleaseAction, liveHoldReleaseAction } from "./liveControlGesture";
import PaymentsPage from "./components/PaymentsPage";
import TradingChart from "./components/TradingChart";
import BinanceSpotCredentialConnect from "./components/BinanceSpotCredentialConnect";
import BrokerCredentialConnect from "./components/BrokerCredentialConnect";
import { Fragment, useEffect, useMemo, useRef, useState, type PointerEvent as ReactPointerEvent } from "react";
import type { CSSProperties } from "react";
import { createPortal } from "react-dom";
import { clearQoinPrivateCache } from "@qoin/cache";
import { normalizeHistoricalAssetClass, resolveHistoricalBacktestAdapter, historicalProviderSupportsAssetClass, type HistoricalBacktestInput, type HistoricalBacktestTimeframe, type QoinHistoricalBacktestProvider } from "./backtest/providers";

import { type QoinUser, requestQoinEmailCode, verifyQoinEmailCode, signOutQoinUser, subscribeQoinAuth, getQoinBrokerSelections, saveQoinBrokerSelections } from "@qoin/core";
import { qoinBacktestSessionSymbol, getQoinAlgorithmDecision, replayExecutionForDecision, getQoinAlgorithmSelections, saveQoinAlgorithmSelection, getQoinMarketState, getInstrumentVector, getInstrumentVectorHistory, getQoinInstruments, getQoinStocksInstruments, getQoinAlgorithmCatalogue, getQoinBrokerCatalogue, getQoinBrokerReadiness, getQoinBrokerAccounts, getQoinBrokerAccountInstruments, getQoinBrokerAccountPurposeSelections, putQoinBrokerAccountPurposeSelection, getQoinHistoricalBacktestProviders, getQoinTradingPreferences, saveQoinTradingPreferences, getQoinNotifications, getQoinNotificationPreferences, updateQoinNotificationPreferences, recordQoinNotification, markQoinNotificationsRead, startQoinBacktestSession, cancelQoinBacktestSession, getQoinBacktestSession, getActiveQoinBacktestSession, getQoinBacktestDecisions, getQoinBacktestDecision, startQoinBacktestWalkForward, getQoinBacktestWalkForwardStatus, runQoinBacktestFeeSweep, getQoinBacktestFeeSweepStatus, type QoinFeeSweepStatus, type QoinWalkForwardStatus, type QoinBacktestSession, getQoinOperatingCycle, configureQoinOperatingCycle, startQoinOperatingCycle, stopQoinOperatingCycle, getQoinPaperSession, getQoinScannerState, startQoinScanner, stopQoinScanner, getQoinValidatedOpportunities, getQoinTradingSessions, startQoinTradingSession, commandQoinTradingSession, getQoinBacktestSessions, type QoinScannerSnapshot, type QoinTradingSession, type QoinValidatedOpportunity, type QoinOperatingCycleConfig, type QoinOperatingCycleSnapshot, type QoinPaperSessionSnapshot, subscribeQoinStream, QOIN_FEATURE_NAMES, type QoinAlgorithmCatalogue, type QoinVectorDecision, type QoinVectorHistory, type QoinMarketState, type QoinInstrument, type QoinStreamUpdate, type QoinMarketEvent, type QoinStatePacedBacktestResult, type QoinStatePacedBacktestDecision, type QoinStatePacedExecutionSummary, type QoinReplayFrame, type ReplayExecutionFill, type QoinResearchExperiment, type QoinNotificationPreferences, type QoinBrokerAccount, type QoinTradingPreferences, type QoinBrokerAccountPurpose } from "@qoin/core";

function getModalOwnerStyle(zone: "archive" | "mechanics"): Record<string, string> {
  if (typeof window === "undefined" || window.innerWidth < 1100) return {};
  const selector = zone === "archive" ? ".desktop-archive-column" : ".desktop-mechanics-dock";
  const owner = document.querySelector<HTMLElement>(selector);
  if (!owner) return {};
  const rect = owner.getBoundingClientRect();
  if (rect.width <= 0 || rect.height <= 0) return {};
  return {
    "--fs-modal-owner-left": `${Math.round(rect.left)}px`,
    "--fs-modal-owner-width": `${Math.round(rect.width)}px`,
  };
}

const FOREX_CURRENCY_CODES = new Set([
  "USD", "EUR", "GBP", "JPY", "CHF", "CAD", "AUD", "NZD", "SGD", "HKD",
  "NOK", "SEK", "DKK", "PLN", "CZK", "HUF", "TRY", "ZAR", "MXN", "CNH",
  "CNY", "THB", "ILS", "AED", "SAR",
]);

function classifyInstrument(rawSymbol: string): QoinInstrument["asset_class"] | null {
  const symbol = rawSymbol.trim().toUpperCase();
  if (/^(BTC|ETH|SOL|XRP|LTC|ADA|DOGE|BCH|DOT|AVAX|BNB|LINK|UNI|TRX|TON|MATIC|SHIB)/.test(symbol)
      || /^[A-Z0-9]{3,20}(USDT|USDC|BUSD|USD)$/.test(symbol)) return "Crypto";
  if (/^(XAU|XAG|USOIL|UKOIL|XNG|XPT|XPD|NATGAS|WTI|BRENT)/.test(symbol)) return "Commodities";
  if (/^(US30|US500|SPX500|NAS100|USTEC|DE30|GER40|UK100|JP225|AUS200|EU50|FR40|HK50|CH20|ES35)/.test(symbol)) return "Indices";
  if (/^[A-Z]{6}$/.test(symbol) &&
      FOREX_CURRENCY_CODES.has(symbol.slice(0, 3)) &&
      FOREX_CURRENCY_CODES.has(symbol.slice(3, 6))) return "FX";
  // Remaining short native tickers are equities, regardless of the provider
  // that supplied the account-scoped instrument inventory.
  if (/^[A-Z][A-Z0-9.-]{0,11}$/.test(symbol)) return "Equities";
  return null;
}

type Instrument = {
  symbol: string;
  name: string;
  market: QoinInstrument["asset_class"];
  engineSymbol: string;
  description: string;
  venue: string;
  engineVenue: string;
  provider: string;
  providerStatus?: string;
  quoteCurrency?: string;
  underlying?: string;
  expiryTsMs?: number;
  strikePrice?: string;
  optionRight?: "CALL" | "PUT";
  contractType?: string;
  archived: boolean;
  color: string;
  demo?: boolean;
  demoPrice?: number;
  validatedDecision?: "BUY" | "SELL";
  validatedNetEdgeBps?: number;
  signalSnapshotId?: string;
  savedDecision?: QoinVectorDecision;
  validationEvidenceId?: string;
  validationEvidenceObservedAtMs?: number;
  validationEvidenceExpiresAtMs?: number;
  portfolioRiskSnapshotId?: string;
};



type Tab = "Archive" | "Explore";
type InstrumentMode = "live" | "backtest";
type ExploreComment = { id:string; author:string; body:string; createdAt:number };
type ExploreSocialState = { liked:boolean; likes:number; comments:ExploreComment[] };

function loadExploreSocialState():Record<string,ExploreSocialState>{try{const raw=window.localStorage.getItem("qoin:explore-social:v1");if(!raw)return {};const parsed:unknown=JSON.parse(raw);if(!parsed||typeof parsed!=="object"||Array.isArray(parsed))return {};return Object.fromEntries(Object.entries(parsed).map(([key,value])=>{const item=value as Partial<ExploreSocialState>;return [key,{liked:Boolean(item?.liked),likes:Math.max(0,Number(item?.likes)|| (item?.liked?1:0)),comments:Array.isArray(item?.comments)?item.comments.filter((c):c is ExploreComment=>Boolean(c&&typeof c.id==="string"&&typeof c.author==="string"&&typeof c.body==="string"&&typeof c.createdAt==="number")):[]}]}))}catch{return {}}}

function buildExploreStockItems(registry: Instrument[]): Instrument[] {
  // The caller has already intersected the public stock registry and asset-class catalogue.
  return registry;
}

function instrumentSlug(symbol: string): string { return symbol.replace(/[^a-zA-Z0-9]+/g, "-").replace(/^-|-$/g, "").toUpperCase(); }
function instrumentRoute(item: Instrument, mode: InstrumentMode): string { return `/app/instrument/${encodeURIComponent(instrumentSlug(item.symbol))}/${mode === "backtest" ? "backtest" : "vector"}`; }
function loadCardModes(): Record<string, InstrumentMode> {
  try {
    const raw = window.localStorage.getItem("qoin:archive-card-modes");
    if (!raw) return {};
    const parsed: unknown = JSON.parse(raw);
    if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) return {};
    return Object.fromEntries(Object.entries(parsed).filter((entry): entry is [string, InstrumentMode] => entry[1] === "live" || entry[1] === "backtest"));
  } catch { return {}; }
}

type QoinNotification = { id: string; symbol: string; title: string; body: string; kind: "signal" | "liquidation"; createdAt: number; read: boolean; details: string };

const QOIN_FEATURE_SHORT_NAMES: Record<string, string> = {
  order_flow_imbalance: "OFI", liquidity_imbalance: "LQTY", volatility: "VOL",
  funding_pressure: "FUND", open_interest_change: "OIΔ", liquidation_pressure: "LIQ", basis: "BASIS",
  liquidity_spread: "SPREAD", realized_volatility: "RVOL", rate_differential: "RATE",
  macro_divergence: "MACRO", session_momentum: "SESSION", currency_risk_pressure: "FX RISK",
  equity_order_flow: "EQ FLOW", market_depth_liquidity: "DEPTH", earnings_revisions: "EARN",
  valuation_pressure: "VALUE", sector_relative_strength: "SECTOR", institutional_short_flow: "SHORT",
  options_implied_volatility: "IV", put_call_pressure: "P/C", futures_basis_carry: "CARRY",
  derivative_order_flow: "DERIV",
};
function shortFeatureName(name: string): string {
  return QOIN_FEATURE_SHORT_NAMES[name] || name.replaceAll("_", " ").slice(0, 8).toUpperCase();
}
function featureNamesForDecision(decision: QoinVectorDecision | null): string[] {
  const declared = decision?.feature_names?.filter(name => typeof name === "string" && name.trim().length > 0) || [];
  if (declared.length) return declared;
  const observed = Object.keys(decision?.features || {});
  return observed.length ? observed : [...QOIN_FEATURE_NAMES];
}
const QOIN_FEATURE_EXPLANATIONS: Record<string, string> = {
  order_flow_imbalance: "Whether recent trades show more aggressive buying or selling.",
  liquidity_imbalance: "Whether more visible orders are waiting on the buy side or sell side.",
  volatility: "How widely the instrument's price has been moving.",
  funding_pressure: "The recurring funding payment that can influence leveraged positions.",
  open_interest_change: "Whether the number of outstanding derivatives contracts is rising or falling.",
  liquidation_pressure: "Forced position closures observed in the market data.",
  basis: "The price difference between related spot and derivatives markets.",
};
function explainQoinFeature(name: string): string {
  return QOIN_FEATURE_EXPLANATIONS[name] || name.replaceAll("_", " ");
}

type NativeMotionPoint = { id: number; x: number; y: number; vx: number; vy: number };

function VectorMap({ decision, history }: { decision: QoinVectorDecision | null; history: QoinVectorHistory[] }) {
  const bullish = decision?.decision_vector?.[0] ?? 0;
  const bearish = decision?.decision_vector?.[1] ?? 0;
  const points = [...history, ...(decision?.decision_vector ? [{ decision_vector: decision.decision_vector } as QoinVectorHistory] : [])];
  const max = Math.max(0.35, ...points.flatMap((item) => item.decision_vector || [0, 0]));
  const project = (item: QoinVectorHistory) => [10 + (item.decision_vector[0] / max) * 80, 90 - (item.decision_vector[1] / max) * 80] as const;
  const x = 10 + (bullish / max) * 80;
  const y = 90 - (bearish / max) * 80;
  const trajectory = points.map((item) => project(item).join(",")).join(" ");
  const [nativeMotion, setNativeMotion] = useState<NativeMotionPoint[]>([]);
  const nativeMotionRef = useRef<NativeMotionPoint[]>([]);
  const pendingMotionRef = useRef<{ particles: Array<{ id: number; x: number; y: number; vx: number; vy: number; weight: number }>; config: { bullish: number; bearish: number; iterations: number; repulsion: number; damping: number } } | null>(null);
  const motionTimerRef = useRef<number | null>(null);
  const motionInFlightRef = useRef(false);
  const motionDisposedRef = useRef(false);
  useEffect(() => {
    motionDisposedRef.current = false;
    return () => {
      motionDisposedRef.current = true;
      if (motionTimerRef.current !== null) window.clearTimeout(motionTimerRef.current);
    };
  }, []);
  const scheduleNativeMotion = () => {
    if (motionTimerRef.current !== null || motionInFlightRef.current) return;
    motionTimerRef.current = window.setTimeout(() => {
      motionTimerRef.current = null;
      const request = pendingMotionRef.current;
      pendingMotionRef.current = null;
      if (!request || motionDisposedRef.current) return;
      motionInFlightRef.current = true;
      void import("@tauri-apps/api/core").then(({ invoke }) =>
        invoke<NativeMotionPoint[]>("simulate_vector_motion", request)
      ).then((result) => {
        if (!motionDisposedRef.current) {
          nativeMotionRef.current = result;
          setNativeMotion(result);
        }
      }).catch((error: unknown) => {
        if (!motionDisposedRef.current) console.error("Native vector motion unavailable; retaining SVG fallback.", error);
      }).finally(() => {
        motionInFlightRef.current = false;
        if (pendingMotionRef.current && !motionDisposedRef.current) scheduleNativeMotion();
      });
    }, 80);
  };
  useEffect(() => {
    const runtime = globalThis as typeof globalThis & { __TAURI_INTERNALS__?: unknown };
    if (!runtime.__TAURI_INTERNALS__ || !points.length) {
      pendingMotionRef.current = null;
      nativeMotionRef.current = [];
      setNativeMotion([]);
      return;
    }
    const particles = points.slice(-300).map((item, index) => {
      const previous = nativeMotionRef.current[index];
      return {
        id: index,
        x: previous?.x ?? Math.max(-1, Math.min(1, item.decision_vector[0] / max)),
        y: previous?.y ?? Math.max(-1, Math.min(1, item.decision_vector[1] / max)),
        vx: previous?.vx ?? 0,
        vy: previous?.vy ?? 0,
        weight: 1,
      };
    });
    pendingMotionRef.current = {
      particles,
      config: { bullish: Math.max(-1, Math.min(1, bullish)), bearish: Math.max(-1, Math.min(1, bearish)), iterations: 64, repulsion: 0.012, damping: 0.88 },
    };
    // True trailing throttle: market bursts replace pending inputs but cannot starve the renderer.
    scheduleNativeMotion();
  }, [decision?.decision_vector?.[0], decision?.decision_vector?.[1], history, max, bullish, bearish]);
  return (
    <div className="vector-map">
      <svg viewBox="0 0 100 100" role="img" aria-label="Qoin engine bullish and bearish vector space with native Rust motion on desktop">
        <defs><pattern id="grid" width="10" height="10" patternUnits="userSpaceOnUse"><path d="M 10 0 L 0 0 0 10" fill="none" stroke="rgba(255,255,255,.08)" strokeWidth=".45" /></pattern></defs>
        <rect width="100" height="100" fill="url(#grid)" />
        <path d="M10 8V90H94" fill="none" stroke="#F0B90B" strokeWidth=".8" />
        <path d="M10 90L94 90 M10 90L10 8" stroke="#F0B90B" strokeWidth=".5" strokeDasharray="2 2" />
        {points.length > 1 && <polyline points={trajectory} fill="none" stroke="#F0B90B" strokeWidth="1.1" strokeLinejoin="round" />}
        {nativeMotion.length ? nativeMotion.map((item) => <circle key={item.id} cx={10 + (item.x + 1) * 40} cy={90 - (item.y + 1) * 40} r="1.25" fill="#F0B90B" opacity=".78" style={{ transition: "cx 420ms ease, cy 420ms ease" }} />) : history.map((item, index) => { const [px, py] = project(item); return <circle key={item.stored_at || index} cx={px} cy={py} r="1.5" fill="#F0B90B" />; })}
        {decision?.decision_vector ? <><line x1="10" y1="90" x2={x} y2={y} stroke="#F0B90B" strokeWidth="1.8" /><circle cx={x} cy={y} r="3.8" fill="#F0B90B" stroke="white" strokeWidth="1.2" /><circle cx="10" cy="90" r="2" fill="#848E9C" /></> : <text x="50" y="48" textAnchor="middle" fill="#848E9C" fontSize="5">NO VECTOR YET</text>}
      </svg>
      <div className="axis-label axis-top">BEARISH COMPONENT ↑</div>
      <div className="axis-label axis-bottom">BULLISH COMPONENT →</div>
    </div>
  );
}

function FeatureSpace({ decision }: { decision: QoinVectorDecision | null }) {
  const names = featureNamesForDecision(decision);
  const labels = names.map(shortFeatureName);
  const rawValues = names.map((name) => decision?.features?.[name]);
  const values = rawValues.map((value) => value == null ? null : Math.max(-1, Math.min(1, value / 3)));
  const coordinates = values.map((value, index) => {
    if (value == null) return null;
    const angle = (-Math.PI / 2) + index * (Math.PI * 2 / Math.max(1, labels.length));
    const radius = 18 + value * 14;
    return [50 + Math.cos(angle) * radius, 50 + Math.sin(angle) * radius] as const;
  });
  const completeProfile = coordinates.length > 0 && coordinates.every((point) => point !== null);
  const polygon = coordinates.filter((point): point is readonly [number, number] => point !== null).map((point) => point.join(",")).join(" ");
  return <section className="feature-space-panel">
    <div className="attention-heading"><strong>Adaptive feature space</strong><span>{names.length} provider-supported inputs · not a learned embedding</span></div>
    <svg viewBox="0 0 100 100" role="img" aria-label={"Adaptive normalized feature profile with " + names.length + " dimensions"}>
      {[14, 24, 34].map((radius) => <polygon key={radius} points={labels.map((_, i) => {
        const angle = -Math.PI / 2 + i * (Math.PI * 2 / Math.max(1, labels.length));
        return (50 + Math.cos(angle) * radius) + "," + (50 + Math.sin(angle) * radius);
      }).join(" ")} fill="none" stroke="rgba(132,142,156,.14)" strokeWidth=".5" />)}
      {labels.map((label, i) => {
        const angle = -Math.PI / 2 + i * (Math.PI * 2 / Math.max(1, labels.length));
        return <g key={names[i]}><line x1="50" y1="50" x2={50 + Math.cos(angle) * 35} y2={50 + Math.sin(angle) * 35} stroke="rgba(132,142,156,.14)" strokeWidth=".5" /><text x={50 + Math.cos(angle) * 43} y={50 + Math.sin(angle) * 43} textAnchor="middle" dominantBaseline="middle" fill="#848E9C" fontSize="4.5">{label}</text></g>;
      })}
      {completeProfile && <><polygon points={polygon} fill="#F0B90B" fillOpacity=".16" stroke="#F0B90B" strokeWidth="1.2" />{coordinates.map((point,i) => point ? <circle key={names[i]} cx={point[0]} cy={point[1]} r="1.8" fill="#F0B90B" /> : null)}</>}
      {!completeProfile && <text x="50" y="52" textAnchor="middle" fill="#848E9C" fontSize="5">{decision ? "INCOMPLETE INPUTS" : "NO FEATURE VECTOR"}</text>}
    </svg>
    <div className="feature-space-values">{labels.map((label,index) => <span key={names[index]} title={explainQoinFeature(names[index])}>{label} <strong>{rawValues[index]?.toFixed(3) ?? "—"}</strong></span>)}</div>
    <p className="disclaimer">The feature catalogue is discovered from each provider and market. Only available observations are shown; missing inputs remain blank and are never fabricated.</p>
  </section>;
}


function DecisionTracePanel({ decision }: { decision: QoinVectorDecision }) {
  const gates = decision.diagnostics;
  const yesNo = (value?: boolean) => value == null ? "Not reported" : value ? "PASS" : "FAIL";
  return <section className="decision-trace-panel">
    <div className="attention-heading"><strong>Decision trace · nothing hidden</strong><span>{decision.strategy_version || "Unversioned"}</span></div>
    <p className="disclaimer">This is the exact calculation record returned by the engine for this decision, including the source event and parameter snapshot.</p>
    {decision.input_event && <div className="trace-source">
      <strong>Triggering source event</strong>
      <span>{decision.input_event.event_type} · {decision.input_event.venue} · {decision.input_event.event_id}</span>
      <small>{new Date(decision.input_event.event_ts_ms).toLocaleString()} · {decision.input_event.state_event_count} accumulated events · state through {decision.input_event.state_last_event_ts_ms ? new Date(decision.input_event.state_last_event_ts_ms).toLocaleString() : "unknown"}</small>
    </div>}
    <div className="trace-table-wrap"><table className="trace-table">
      <thead><tr><th>Feature</th><th>Raw</th><th>Transform</th><th>Scale</th><th>Normalized</th><th>Clamped</th><th>Bull term</th><th>Bear term</th><th>OI interaction</th></tr></thead>
      <tbody>{(decision.feature_trace || []).map((item) => <tr key={item.name}>
        <td>{item.name.replaceAll("_", " ")}</td><td>{item.raw_value.toPrecision(5)}</td><td>{item.transform}</td><td>{item.scale}</td>
        <td>{item.normalized_value.toFixed(5)}</td><td>{item.clamped_value.toFixed(5)}</td>
        <td>{item.bullish_weighted_term.toFixed(5)}</td><td>{item.bearish_weighted_term.toFixed(5)}</td><td>{item.interaction_contribution?.toFixed(5) ?? "—"}</td>
      </tr>)}</tbody>
    </table></div>
    <div className="trace-gates">
      {gates && [
        ["Spread supplied", yesNo(gates.spread_present)], ["Spread within limit", yesNo(gates.spread_within_limit)], ["Quote fresh", yesNo(gates.spread_fresh)],
        ["Alignment threshold", yesNo(gates.alignment_passed)], ["Magnitude threshold", yesNo(gates.magnitude_passed)],
        ["Angular threshold", yesNo(gates.angle_passed)],
      ].map(([label, value]) => <div key={label}><span>{label}</span><strong>{value}</strong></div>)}
    </div>
    <p className="disclaimer">Angle: {decision.angle_degrees?.toFixed(4) ?? "—"}° ({decision.angle_radians?.toFixed(6) ?? "—"} rad) · angular gate: {gates?.angle_limit_radians?.toFixed(4) ?? "—"} rad · score gate: {gates?.signal_threshold ?? "—"} · spread gate: {gates?.spread_limit_bps ?? "—"} bps. Final action: {decision.action?.toUpperCase() || "WAIT"} — {decision.reason || "No reason supplied"}.</p>
    <details className="trace-details"><summary>Inspect exact raw inputs, parameters and full serialized calculation</summary>
      <h4>Engine inputs (zero may represent unavailable data; consult the coverage flags)</h4><pre>{JSON.stringify({ ...decision.raw_inputs, liquidation_side: decision.liquidation_side }, null, 2)}</pre>
      <h4>Exact strategy parameters used for this decision</h4><pre>{JSON.stringify(decision.strategy_parameters || null, null, 2)}</pre>
      <h4>Complete decision object</h4><pre>{JSON.stringify(decision, null, 2)}</pre>
    </details>
  </section>;
}

function DecisionInsightPanel({ decision }: { decision: QoinVectorDecision | null }) {
  const trace = (decision?.feature_trace || []).slice().filter((item) => item.directional_contribution != null).sort((a, b) => Math.abs(b.directional_contribution ?? 0) - Math.abs(a.directional_contribution ?? 0));
  const supporting = trace.filter((item) => (item.directional_contribution ?? 0) > 0).slice(0, 3);
  const conflicting = trace.filter((item) => (item.directional_contribution ?? 0) < 0).slice(0, 3);
  const missing = Object.entries(decision?.data_coverage || {}).filter(([, available]) => available === false).map(([name]) => name.replaceAll("_", " "));
  const hasCoverage = Boolean(decision?.data_coverage && Object.keys(decision.data_coverage).length);
  const gates = decision?.diagnostics;
  const gateRows: Array<[string, boolean | undefined]> = [
    ["Spread within limit", gates?.spread_within_limit],
    ["Spread data fresh", gates?.spread_fresh],
    ["Alignment threshold", gates?.alignment_passed],
    ["Magnitude threshold", gates?.magnitude_passed],
    ["Angle threshold", gates?.angle_passed],
  ];
  const failedGates = gateRows.filter(([, passed]) => passed === false).map(([label]) => label.toLowerCase());
  const renderFeature = (item: NonNullable<QoinVectorDecision["feature_trace"]>[number]) => <div className="decision-insight-feature" key={item.name}><span>{explainQoinFeature(item.name)}</span><strong>{item.directional_contribution?.toFixed(4) ?? "Not reported"}</strong><small>{item.name.replaceAll("_", " ")} · observed {item.raw_value.toFixed(4)} · normalized {item.normalized_value.toFixed(4)}</small></div>;
  return <section className="decision-insight-panel" aria-label="Decision insight">
    <div className="attention-heading"><strong>Decision insight · plain-language reading</strong><span>{decision?.input_event?.event_ts_ms || decision?.window_end_ms ? new Date(decision.input_event?.event_ts_ms ?? decision.window_end_ms!).toLocaleString() : "No source timestamp"}</span></div>
    {decision ? <>
      <div className="decision-insight-summary"><span>Stored engine assessment</span><strong>{decision.action?.toUpperCase() || "WAITING"}</strong><small>{decision.state_paced_authoritative ? "State-paced decision · no order submitted" : "Research only · no order submitted"}</small></div>
      <p className="decision-insight-reason">{decision.reason || "The engine has not supplied a plain-language explanation for this state."}</p>
      <div className="decision-insight-columns">
        <div><h4>What supports this assessment?</h4><p className="decision-insight-caveat">Positive recorded contributions helped move the engine output in its positive direction. They are inputs to the calculation, not independent predictions.</p>{supporting.length ? supporting.map(renderFeature) : <p>No positive feature contributions were returned.</p>}</div>
        <div><h4>What conflicts with it?</h4><p className="decision-insight-caveat">Negative recorded contributions pulled against the positive direction. Their presence does not by itself predict a reversal.</p>{conflicting.length ? conflicting.map(renderFeature) : <p>No negative feature contributions were returned.</p>}</div>
      </div>
      <div className="decision-insight-columns">
        <div><h4>Risk and data quality</h4>{missing.length ? <p>Unavailable inputs: {missing.join(", ")}.</p> : hasCoverage ? <p>No unavailable inputs were flagged in the returned coverage record.</p> : <p>Input coverage was not reported, so data completeness cannot be confirmed.</p>}{gateRows.map(([label, passed]) => <div className="decision-insight-gate" key={label}><span>{label}</span><strong>{passed == null ? "Not reported" : passed ? "Passed" : "Not passed"}</strong></div>)}</div>
        <div><h4>What could change this view?</h4>{failedGates.length ? <p>These engine checks are currently not passing and should be reviewed before relying on this assessment: {failedGates.join(", ")}.</p> : <p>No failed checks were reported in the available diagnostics. This does not remove market risk or confirm that all possible invalidation conditions are covered.</p>}{!hasCoverage ? <p>Because input coverage was not reported, missing source data may not be visible in this view.</p> : null}</div>
      </div>
      <p className="decision-insight-caveat">These are the engine’s recorded observations and checks, not proof of future direction or a personal recommendation. Review source freshness, missing inputs, conflicting contributions and the full decision trace before any protected action.</p>
    </> : <p className="decision-insight-reason">No persisted decision is available. Qoin will not invent an assessment or fill missing values.</p>}
  </section>;
}

type LedgerRecord = { id: string; timestamp: number | null; kind: "decision" | "observation" | "history"; title: string; summary: string; reference: string };
function ResearchLedger({ decision, history, events }: { decision: QoinVectorDecision | null; history: QoinVectorHistory[]; events: QoinMarketEvent[] }) {
  const records: LedgerRecord[] = [
    ...events.map((event) => ({
      id: "event:" + event.event_id,
      timestamp: event.ts_ms,
      kind: "observation" as const,
      title: event.event_type.replaceAll("_", " "),
      summary: [event.price != null ? "Price " + event.price : null, event.size != null ? "Size " + event.size : null, event.side ? "Side " + event.side : null, event.funding_rate != null ? "Funding " + event.funding_rate : null].filter(Boolean).join(" · ") || "Provider observation recorded",
      reference: event.event_id,
    })),
    ...history.map((item, index) => ({
      id: "history:" + (item.stored_at || index),
      timestamp: item.stored_at ? Date.parse(item.stored_at) : null,
      kind: "history" as const,
      title: "Historical engine decision · " + item.action.toUpperCase(),
      summary: "Magnitude " + item.magnitude.toFixed(4) + " · " + (item.strategy_version || "strategy version unavailable"),
      reference: item.stored_at || "Historical vector record",
    })),
    ...(decision ? [{
      id: "decision:" + (decision.decision_id || decision.input_event?.event_id || decision.strategy_version || decision.symbol),
      timestamp: decision.input_event?.event_ts_ms ?? decision.window_end_ms ?? null,
      kind: "decision" as const,
      title: "Latest engine evaluation · " + (decision.action || "wait").toUpperCase(),
      summary: decision.reason || "No rationale was supplied by the engine.",
      reference: decision.input_event?.event_id || decision.decision_id || "Source decision reference unavailable",
    }] : []),
  ].sort((left, right) => (right.timestamp ?? -1) - (left.timestamp ?? -1)).slice(0, 40);
  const formatTime = (value: number | null) => value != null && Number.isFinite(value) ? new Date(value).toLocaleString() : "Timestamp unavailable";
  return <section aria-label="Research decision and evidence ledger" style={{ display: "grid", gap: 12, padding: 16, border: 0, borderRadius: 0, background: "transparent" }}>
    <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 12, flexWrap: "wrap" }}>
      <div><strong style={{ color: "#EAECEF", fontSize: 14 }}>Decision &amp; evidence ledger</strong><p style={{ margin: "4px 0 0", color: "#848E9C", fontSize: 10 }}>A readable history of state-paced decisions and recent in-memory stream observations.</p></div>
      <span style={{ color: "#F0B90B", fontSize: 10, fontWeight: 800 }}>{records.length} RECORDS</span>
    </div>
    {records.length ? <div style={{ display: "grid", gap: 8 }}>
      {records.map((record) => <details key={record.id} style={{ padding: "11px 12px", border: 0, borderRadius: 0, background: "transparent" }}>
        <summary style={{ display: "flex", alignItems: "center", gap: 9, cursor: "pointer", listStyle: "none", flexWrap: "wrap" }}>
          <span style={{ minWidth: 76, color: record.kind === "decision" ? "#F0B90B" : "#848E9C", fontSize: 9, fontWeight: 800, textTransform: "uppercase" }}>{record.kind}</span>
          <strong style={{ flex: "1 1 180px", color: "#B7BDC6", fontSize: 11, textTransform: "capitalize" }}>{record.title}</strong>
          <small style={{ color: "#848E9C", fontSize: 9 }}>{formatTime(record.timestamp)}</small>
        </summary>
        <p style={{ margin: "9px 0 5px", color: "#B7BDC6", fontSize: 10, lineHeight: 1.5 }}>{record.summary}</p>
        <small style={{ color: "#848E9C", fontSize: 9 }}>Source reference · {record.reference}</small>
      </details>)}
    </div> : <div style={{ padding: 16, borderRadius: 0, background: "transparent", color: "#848E9C", fontSize: 11 }}>No persisted evidence or decision records are available for this instrument yet.</div>}
    <p style={{ margin: 0, color: "#848E9C", fontSize: 9, lineHeight: 1.5 }}>Read-only state-paced decision history. Recent observations are held in a bounded client-side stream buffer.</p>
  </section>;
}


function CardContributionGraph({decision,algorithmId}:{decision?:QoinVectorDecision;algorithmId:string}){
 void algorithmId;
 const values=(decision?.feature_trace||[]).filter(x=>x.directional_contribution!=null).map(x=>({name:x.name,value:x.directional_contribution??0}));
 const rows=values.filter(x=>Number.isFinite(x.value)).slice(0,7),max=Math.max(.000001,...rows.map(x=>Math.abs(x.value)));
 return <section className="qoin-card-graph"><div className="qoin-card-graph-heading"><strong>{"Force contributions"}</strong><span>{rows.length?"ENGINE OUTPUT":"AWAITING DATA"}</span></div>{rows.length?<svg viewBox="0 0 280 92" role="img" aria-label="Signed engine contribution graph"><line x1="114" y1="5" x2="114" y2="78" stroke="currentColor" opacity=".28" strokeDasharray="2 3"/>{rows.map((item,i)=>{const y=7+i*10,w=Math.min(76,Math.abs(item.value)/max*76),positive=item.value>=0;return <g key={item.name}><text x="108" y={y+6} textAnchor="end" fontSize="6.5" fill="currentColor">{item.name.replaceAll("_"," ").slice(0,15)}</text><rect x={positive?114:114-w} y={y} width={w} height="6" rx="2" fill={positive?"#F0B90B":"#848E9C"}/><text x="197" y={y+6} fontSize="6.5" fill="currentColor">{item.value.toFixed(3)}</text></g>})}<text x="114" y="89" textAnchor="middle" fontSize="5.5" fill="currentColor">ZERO</text></svg>:<p>Graph appears when the selected engine returns measured inputs.</p>}</section>
}
function historicalProviderId(provider: string, _venue: string): string {
  const id=provider.trim().toLowerCase();
  if(id.includes("exness")) return "exness";
  if(id.includes("binance") && id.includes("spot")) return "binance_spot";
  if(id.includes("binance")) return "binance_usdm";
  return id;
}

function localDateTimeValue(date:Date):string {
  return new Date(date.getTime()-date.getTimezoneOffset()*60_000).toISOString().slice(0,16);
}
function buildBacktestMechanicsFrames(result: QoinStatePacedBacktestResult & { execution?: QoinStatePacedExecutionSummary }): QoinReplayFrame[] {
  const fills = (result.execution?.fills ?? []) as ReplayExecutionFill[];
  return result.decisions.filter(item => Boolean(item.adaptive_mechanics || item.vector_trace)).map(item => ({
    event_ts_ms: item.decision_at_ms, event_id: item.decision_event_id,
    event_type: "adaptive_backtest_decision", price: null, equity: 0,
    state: { last_price:null,last_mark_price:null,spread_bps:null,ofi:0,liquidity_imbalance:0,ewma_abs_return:0,funding_rate:null,open_interest_change:0,liquidation_pressure:0,basis_bps:null,event_count:0 },
    decision: {
      action:item.action, reason:item.reason || "Recorded adaptive backtest decision",
      decision_id:item.decision_event_id,
      execution:replayExecutionForDecision(item.decision_event_id,fills,result.execution?.settlement_currency,item.action),
      score:item.score, market_mechanics:item.market_mechanics,
      engine_mechanics:(item.adaptive_mechanics || item.vector_trace || null) as QoinReplayFrame["decision"]["engine_mechanics"],
    },
    mechanics_3d: [],
  }));
}

function BacktestPanel({symbol,venue,provider,assetClass,contractType,authenticated,onRequireAuth,onOpenMechanics,onBusyChange,onSessionStatus}:{
  onBusyChange?:(busy:boolean)=>void;
  onSessionStatus?:(status:QoinBacktestSession["status"])=>void;
  symbol:string;venue:string;provider:string;algorithmId:string;algorithmVersion:string;algorithmName:string;
  assetClass:string;contractType?:string;quoteCurrency:string;authenticated:boolean;onRequireAuth:()=>void;
   onOpenMechanics?:(result:QoinStatePacedBacktestResult & {execution?:QoinStatePacedExecutionSummary})=>void;
 
}) {
  const [from,setFrom]=useState(()=>localDateTimeValue(new Date(Date.now()-30*24*60*60_000)));
  const [to,setTo]=useState(()=>localDateTimeValue(new Date(Date.now()-5*60_000)));
  const [sourceProvider,setSourceProvider]=useState(historicalProviderId(provider,venue));
  const [busy,setBusy]=useState(false);
  useEffect(()=>{onBusyChange?.(busy);return()=>onBusyChange?.(false);},[busy,onBusyChange]);
  const [status,setStatus]=useState("");
  const [result,setResult]=useState<(QoinStatePacedBacktestResult & {execution?:QoinStatePacedExecutionSummary})|null>(null);
  const [replayDecisions,setReplayDecisions]=useState<QoinStatePacedBacktestDecision[]>([]);
  const [decisionCursor,setDecisionCursor]=useState<string|null>(null);
  const [decisionLoading,setDecisionLoading]=useState(false);
  const [walkForwardRunId,setWalkForwardRunId]=useState<string|null>(null);
  const [walkForwardStatus,setWalkForwardStatus]=useState<QoinWalkForwardStatus|null>(null);
  const [walkForwardBusy,setWalkForwardBusy]=useState(false);
  const [walkForwardError,setWalkForwardError]=useState("");
  const executionCurrency=result?.execution?.settlement_currency||result?.execution?.initial_capital_currency||"";
  const executionQuantityLabel=result?.execution?.position_quantity_unit==="native_contracts"?"Contracts":"Quantity";
  const [session,setSession]=useState<QoinBacktestSession|null>(null);
  const [sessionError,setSessionError]=useState("");
  const [sessionClockNow,setSessionClockNow]=useState(()=>Date.now());
  useEffect(()=>{const timer=window.setInterval(()=>setSessionClockNow(Date.now()),1000);return()=>window.clearInterval(timer);},[]);
  const [historicalProviders,setHistoricalProviders]=useState<QoinHistoricalBacktestProvider[]>([]);
  const [historicalProvidersLoading,setHistoricalProvidersLoading]=useState(true);
  const [historicalProvidersError,setHistoricalProvidersError]=useState("");
  const selectedHistoricalProvider=historicalProviders.find(item=>item.id===sourceProvider);
  const selectedBacktestAdapter=resolveHistoricalBacktestAdapter(sourceProvider);
  useEffect(()=>{let active=true;setHistoricalProvidersLoading(true);getQoinHistoricalBacktestProviders().then(value=>{if(!active)return;setHistoricalProviders(value.providers||[]);setHistoricalProvidersError("");}).catch(error=>{if(active){setHistoricalProviders([]);setHistoricalProvidersError(error instanceof Error?error.message:"Historical provider catalogue unavailable.");}}).finally(()=>{if(active)setHistoricalProvidersLoading(false);});return()=>{active=false;};},[]);
  const [brokerAccounts,setBrokerAccounts]=useState<QoinBrokerAccount[]>([]);
  const [brokerAccountsError,setBrokerAccountsError]=useState("");
  const [accountId,setAccountId]=useState("");
  const [backtestDataAccountKeys,setBacktestDataAccountKeys]=useState<string[]>([]);
  const [windowMinutes,setWindowMinutes]=useState(5);
  const [durationMinutes,setDurationMinutes]=useState(60);
  const [timeframe,setTimeframe]=useState<HistoricalBacktestTimeframe>("M1");
  const [walkTrainDays,setWalkTrainDays]=useState(14);
  const [walkEvaluateDays,setWalkEvaluateDays]=useState(7);
  const [walkStepDays,setWalkStepDays]=useState(7);
  const [walkHoldoutDays,setWalkHoldoutDays]=useState(7);
  const [walkFoldCount,setWalkFoldCount]=useState(4);
  const [walkCarryState,setWalkCarryState]=useState(false);
  const [feeSweepValues,setFeeSweepValues]=useState("5,10,15,20");
  const [feeSweepBusy,setFeeSweepBusy]=useState(false);
  const [feeSweepResult,setFeeSweepResult]=useState<Record<string,unknown>|null>(null);
  const [feeSweepRunId,setFeeSweepRunId]=useState<string|null>(null);
  const [feeSweepStatus,setFeeSweepStatus]=useState<QoinFeeSweepStatus|null>(null);
  useEffect(()=>{setSourceProvider(historicalProviderId(provider,venue));setResult(null);setReplayDecisions([]);setDecisionCursor(null);setStatus("");},[provider,symbol,venue]);
  useEffect(()=>{
    if(!result?.run?.run_id){setReplayDecisions([]);setDecisionCursor(null);return}
    let active=true;setDecisionLoading(true);
    getQoinBacktestDecisions(result.run.run_id,{limit:250}).then(page=>{
      if(!active)return;setReplayDecisions((page.decisions||[]) as QoinStatePacedBacktestDecision[]);setDecisionCursor(page.next_cursor||null);
    }).catch(()=>{if(active){setReplayDecisions(result.decisions||[]);setDecisionCursor(null);}})
      .finally(()=>{if(active)setDecisionLoading(false)});
    return()=>{active=false};
  },[result?.run?.run_id]);
  useEffect(()=>{
    let active=true;
    getActiveQoinBacktestSession().then(value=>{if(active&&value){setSession(value);setBusy(true);if(value.latest_result)setResult(value.latest_result);}}).catch(()=>{});
    return()=>{active=false;};
  },[]);
  useEffect(()=>{
    if(!session || !["queued","running","recovering"].includes(session.status))return;
    let active=true;
    const poll=async()=>{try{const next=await getQoinBacktestSession(session.session_id);if(!active)return;setSession(next);onSessionStatus?.(next.status);if(next.latest_result)setResult(next.latest_result);if(next.status==="completed"){setBusy(false);setStatus("Backtest session completed. All configured historical checkpoints have been evaluated.");}else if(next.status==="cancelled"){setBusy(false);setStatus("Backtest cancelled. Completed checkpoints are retained; no live orders were submitted.");}else if(next.status==="failed"){setBusy(false);setSessionError(next.error||"Backtest session failed.");}}catch(error){if(active)setSessionError(error instanceof Error?error.message:"Backtest session status unavailable.");}};
    void poll();const timer=window.setInterval(()=>void poll(),1500);
    return()=>{active=false;window.clearInterval(timer);};
  },[session?.session_id,session?.status]);
  const sessionElapsedMs=session?Math.max(0,Math.min(session.duration_ms,sessionClockNow-session.started_at_ms)):0;
  const sessionRemainingMs=session?Math.max(0,session.duration_ms-sessionElapsedMs):0;
  const formatSessionTime=(value:number)=>{const seconds=Math.floor(value/1000);return `${Math.floor(seconds/60)}m ${String(seconds%60).padStart(2,"0")}s`;};
  const minimumProviderWindow=selectedBacktestAdapter?.minimumWindowMinutes?.(timeframe)??selectedBacktestAdapter?.defaultWindowMinutes??5;
  const decisionWindowOptions=selectedBacktestAdapter?.minimumWindowMinutes
    ? [minimumProviderWindow,minimumProviderWindow*2,minimumProviderWindow*4,minimumProviderWindow*8].filter(value=>value<=43200)
    : [1,5,15,30,60,120,240,480,1440];
  useEffect(()=>{
    const adapter=resolveHistoricalBacktestAdapter(sourceProvider);
    const nextTimeframe=adapter?.defaultTimeframe??"M1";
    setTimeframe(nextTimeframe);
    setWindowMinutes(adapter?.minimumWindowMinutes?.(nextTimeframe)??adapter?.defaultWindowMinutes??5);
  },[sourceProvider]);
  useEffect(()=>{
    const minimum=selectedBacktestAdapter?.minimumWindowMinutes?.(timeframe);
    if(minimum)setWindowMinutes(minimum);
  },[timeframe,sourceProvider]);
  useEffect(()=>{
    const days=selectedBacktestAdapter?.defaultRangeDays??30;
    setFrom(localDateTimeValue(new Date(Date.now()-days*24*60*60_000)));
    setTo(localDateTimeValue(new Date(Date.now()-5*60_000)));
  },[sourceProvider]);
  useEffect(()=>{let active=true;getQoinBrokerAccounts().then(value=>{if(active)setBrokerAccounts(value.items.filter(account=>account.status==="active"));}).catch(error=>{if(active)setBrokerAccountsError(error instanceof Error?error.message:"Linked broker accounts unavailable.");});return()=>{active=false;};},[]);
  useEffect(()=>{
    if(!authenticated){setBacktestDataAccountKeys([]);return;}
    let active=true;
    const refresh=async()=>{try{
      const result=await getQoinBrokerAccountPurposeSelections();
      const backtestKeys=(result.items.find(item=>item.purpose==="backtest_data")?.accounts??[])
        .map(account=>account.broker_id+":"+account.account_id);
      if(active){
        setBacktestDataAccountKeys(previous=>previous.join("|")===backtestKeys.join("|")?previous:backtestKeys);
      }
    }catch{if(active)setBacktestDataAccountKeys([]);}};
    void refresh();const timer=window.setInterval(()=>void refresh(),15000);
    return()=>{active=false;window.clearInterval(timer);};
  },[authenticated]);
  useEffect(()=>{
    const eligible=brokerAccounts.filter(account=>account.broker_id===sourceProvider
      && account.status==="active" && account.account_verified===true
      && account.provider_account_healthy===true
      && backtestDataAccountKeys.includes(account.broker_id+":"+account.account_id));
    setAccountId(current=>eligible.some(account=>account.account_id===current)?current:(eligible[0]?.account_id??""));
  },[sourceProvider,brokerAccounts,backtestDataAccountKeys]);
  const run=async()=>{
    if(!authenticated){onRequireAuth();return;}
    const start=Date.parse(from),end=Date.parse(to);
    if(!Number.isFinite(start)||!Number.isFinite(end)||start<=0||end<=start){
      setStatus("Enter a valid bounded start and end date for the historical replay.");return;
    }
    if(!Number.isInteger(durationMinutes)||durationMinutes<1||durationMinutes>720){
      setStatus("Choose a whole-number backtest duration between 1 and 720 minutes.");return;
    }
    if(!sourceProvider.trim()){
      setStatus("A supported provider identifier is required for on-demand historical streaming.");return;
    }
    const providerSuffix="_"+sourceProvider.trim().toUpperCase();
    const selectedBacktestInstrument=symbol.trim().toUpperCase().endsWith(providerSuffix)
      ? symbol.trim().slice(0,-providerSuffix.length) : symbol.trim();
    if(!selectedBacktestInstrument){
      setStatus("Select one instrument from the market list before starting a backtest. No all-market or all-instrument run is allowed.");return;
    }
    if(historicalProvidersLoading||historicalProvidersError||!selectedHistoricalProvider?.historical){
      setStatus(historicalProvidersError||"Historical provider capabilities are still loading or unavailable. Retry provider discovery before starting.");return;
    }
    setBusy(true);setStatus("");setResult(null);
    let sessionStarted=false;
    try{
      const normalizedAssetClass=normalizeHistoricalAssetClass(assetClass,sourceProvider);
      const adapter=resolveHistoricalBacktestAdapter(sourceProvider);
      if(!adapter){
        setStatus("No historical stream adapter is registered for this provider. Select a supported provider for the chosen asset class; stored Mongo history is not used as a fallback.");
        return;
      }
      if(!normalizedAssetClass){
        setStatus("The selected instrument has no supported backtest asset-class mapping. Choose Forex, derivatives or stocks explicitly.");
        return;
      }
      if (!historicalProviderSupportsAssetClass(selectedHistoricalProvider,assetClass,contractType)) {
        setStatus("The selected provider does not support the selected asset class. Choose a provider compatible with "+normalizedAssetClass+".");
        return;
      }
      const brokerId=sourceProvider;
      const linkedAccount=selectedHistoricalProvider?.requires_account
        ? brokerAccounts.find(account=>account.broker_id===brokerId&&account.account_id===accountId&&account.status==="active"
            &&account.account_verified===true&&account.provider_account_healthy===true
            &&backtestDataAccountKeys.includes(account.broker_id+":"+account.account_id))
        : undefined;
      if(selectedHistoricalProvider?.requires_account&&!linkedAccount){
        setStatus(brokerAccountsError||"Link an active account for the selected provider before streaming historical data.");
        return;
      }
      const input:HistoricalBacktestInput={
        providerId:sourceProvider,assetClass:normalizedAssetClass,instrument:selectedBacktestInstrument,
        accountId:linkedAccount?.account_id,fromMs:start,toMs:end,
        maxEvents:selectedHistoricalProvider?.max_events ?? 0,windowMinutes,timeframe,
      };
      const sessionRequest=adapter.sessionRequest(input);
      const startedSession=await startQoinBacktestSession(sessionRequest.provider,sessionRequest.request,durationMinutes);
      sessionStarted=true;
      setSessionError("");setSession(null);setResult(null);
      onSessionStatus?.("queued");
      setSession({
        session_id:startedSession.session_id,provider:sessionRequest.provider,status:"queued",
        duration_minutes:startedSession.duration_minutes,duration_ms:startedSession.duration_ms,checkpoint_interval_ms:startedSession.checkpoint_interval_ms,
        checkpoint_count:startedSession.checkpoint_count,checkpoint_index:0,
        started_at_ms:Date.now(),next_checkpoint_at_ms:Date.now()+startedSession.checkpoint_interval_ms,
        checkpoints:[],latest_result:null,
      });
      setStatus("Autonomous "+durationMinutes+"-minute backtest started. Historical replay checkpoints run every "+formatSessionTime(startedSession.checkpoint_interval_ms)+".");
    }catch(error){setStatus(error instanceof Error?error.message:"State-paced historical replay failed.");}
    finally{if(!sessionStarted)setBusy(false);}
  };
  const runWalkForward=async()=>{
    if(!authenticated){onRequireAuth();return}
    const start=Date.parse(from),end=Date.parse(to),duration=end-start;
    if(!Number.isFinite(start)||!Number.isFinite(end)||start<=0||duration<=0){setWalkForwardError("Enter a valid bounded range before walk-forward validation.");return}
    const adapter=resolveHistoricalBacktestAdapter(sourceProvider);
    if(!adapter||!selectedHistoricalProvider?.historical){setWalkForwardError("The selected provider has no registered historical replay adapter.");return}
    const normalizedAssetClass=normalizeHistoricalAssetClass(assetClass,sourceProvider);
    if(!normalizedAssetClass||!historicalProviderSupportsAssetClass(selectedHistoricalProvider,assetClass,contractType)){setWalkForwardError("The provider does not support this instrument's market class.");return}
    const linkedAccount=selectedHistoricalProvider.requires_account?brokerAccounts.find(account=>account.broker_id===sourceProvider&&account.account_id===accountId&&account.status==="active"
      &&account.account_verified===true&&account.provider_account_healthy===true
      &&backtestDataAccountKeys.includes(account.broker_id+":"+account.account_id)):undefined;
    if(selectedHistoricalProvider.requires_account&&!linkedAccount){setWalkForwardError("Select an active linked provider account first.");return}
    const instrument=symbol.replace(/_(?:EXNESS|HFM|XM|FXPESA|FXTM|PEPPERSTONE|IC_MARKETS|WINDSOR|INGOT_KE|ADMIRALS|FP_MARKETS|AVA_TRADE_KENYA|BINANCE(?:_(?:SPOT|USDM))?|PERP|FUTURE)$/i,"");
    const input:HistoricalBacktestInput={providerId:sourceProvider,assetClass:normalizedAssetClass,instrument,accountId:linkedAccount?.account_id,fromMs:start,toMs:end,maxEvents:selectedHistoricalProvider.max_events??0,windowMinutes,timeframe};
    const sessionRequest=adapter.sessionRequest(input);
    const walkConfig=buildWalkForwardConfig({
      start,end,trainDays:walkTrainDays,evaluateDays:walkEvaluateDays,stepDays:walkStepDays,
      holdoutDays:walkHoldoutDays,folds:walkFoldCount,carryState:walkCarryState,
    });
    if(!walkConfig){setWalkForwardError("The selected range cannot contain the configured training, evaluation, folds and separate hold-out windows.");return}
    const runId=globalThis.crypto?.randomUUID?.()||("wf-"+Date.now().toString(36)+"-"+Math.random().toString(36).slice(2));
    setWalkForwardRunId(runId);setWalkForwardStatus({run_id:runId,status:"running",progress:{completed_folds:0,total_folds:walkConfig.folds,phase:"in_sample"}});
    setWalkForwardError("");setWalkForwardBusy(true);
    void startQoinBacktestWalkForward({run_id:runId,provider:sessionRequest.provider,request:sessionRequest.request,
      config:walkConfig,
      session_id:session?.session_id}).then(value=>{
        setWalkForwardStatus({run_id:value.run_id,status:"completed",progress:{completed_folds:walkConfig.folds,total_folds:walkConfig.folds,phase:"completed"},result:value.result});
      }).catch(error=>setWalkForwardError(error instanceof Error?error.message:"Walk-forward validation failed."))
      .finally(()=>setWalkForwardBusy(false));
  };
  useEffect(()=>{
    if(!walkForwardRunId||!walkForwardBusy)return;
    let active=true;
    const poll=async()=>{try{const value=await getQoinBacktestWalkForwardStatus(walkForwardRunId);if(active)setWalkForwardStatus(value);}catch{/* the POST request remains authoritative */}};
    void poll();const timer=window.setInterval(()=>void poll(),1000);
    return()=>{active=false;window.clearInterval(timer)};
  },[walkForwardRunId,walkForwardBusy]);
  useEffect(()=>{
    if(!feeSweepRunId||!feeSweepBusy)return;
    let active=true;
    const poll=async()=>{try{const value=await getQoinBacktestFeeSweepStatus(feeSweepRunId);if(active)setFeeSweepStatus(value);}catch{/* final POST response remains authoritative */}};
    void poll();const timer=window.setInterval(()=>void poll(),1000);
    return()=>{active=false;window.clearInterval(timer)};
  },[feeSweepRunId,feeSweepBusy]);
  const runFeeSweep=async()=>{
    if(!authenticated){onRequireAuth();return;}
    const start=Date.parse(from),end=Date.parse(to);
    if(!Number.isFinite(start)||!Number.isFinite(end)||start<=0||end<=start){setStatus("Enter a valid historical range before the in-sample fee sweep.");return;}
    if(!selectedHistoricalProvider?.historical||historicalProvidersLoading||historicalProvidersError){setStatus(historicalProvidersError||"Select a supported historical provider.");return;}
    const normalizedAssetClass=normalizeHistoricalAssetClass(assetClass,sourceProvider);
    const adapter=resolveHistoricalBacktestAdapter(sourceProvider);
    if(!normalizedAssetClass||!adapter||!historicalProviderSupportsAssetClass(selectedHistoricalProvider,assetClass,contractType)){setStatus("The selected provider does not support this instrument's asset class.");return;}
    const linkedAccount=selectedHistoricalProvider.requires_account?brokerAccounts.find(account=>account.broker_id===sourceProvider&&account.account_id===accountId&&account.status==="active"
      &&account.account_verified===true&&account.provider_account_healthy===true
      &&backtestDataAccountKeys.includes(account.broker_id+":"+account.account_id)):undefined;
    if(selectedHistoricalProvider.requires_account&&!linkedAccount){setStatus(brokerAccountsError||"An active linked provider account is required.");return;}
    const thresholds=parseFeeSensitivityValues(feeSweepValues);
    if(!thresholds){setStatus("Enter 1–256 comma-separated fee values between 0 and 1000 basis points.");return;}
    const instrument=symbol.replace(/_(?:EXNESS|HFM|XM|FXPESA|FXTM|PEPPERSTONE|IC_MARKETS|WINDSOR|INGOT_KE|ADMIRALS|FP_MARKETS|AVA_TRADE_KENYA|BINANCE(?:_(?:SPOT|USDM))?|PERP|FUTURE)$/i,"");
    const input:HistoricalBacktestInput={providerId:sourceProvider,assetClass:normalizedAssetClass,instrument,accountId:linkedAccount?.account_id,fromMs:start,toMs:end,maxEvents:selectedHistoricalProvider.max_events??0,windowMinutes,timeframe};
    const providerRequest=adapter.sessionRequest(input);
    const holdoutStart=end-walkHoldoutDays*24*60*60_000;
    if(holdoutStart<=start){setStatus("Hold-out days must leave a non-empty in-sample range.");return;}
    const runId=globalThis.crypto?.randomUUID?.()||("fee-"+Date.now().toString(36)+"-"+Math.random().toString(36).slice(2));
    setFeeSweepRunId(runId);setFeeSweepStatus({run_id:runId,status:"queued",progress:{completed_trials:0,total_trials:thresholds.length,phase:"in_sample"}});
    setFeeSweepBusy(true);setFeeSweepResult(null);setStatus("Running in-sample-only provider fee sensitivity trials…");
    try{
      const response=await runQoinBacktestFeeSweep({run_id:runId,provider:providerRequest.provider,request:providerRequest.request,config:{thresholds,max_trials:Math.max(thresholds.length,1)},holdout_start_ms:holdoutStart,session_id:session?.session_id});
      setFeeSweepResult(response as unknown as Record<string,unknown>);
      setFeeSweepStatus(current=>current?{...current,status:"completed",progress:{completed_trials:thresholds.length,total_trials:thresholds.length,phase:"completed"}}:current);
      setStatus("Fee sensitivity sweep completed. Trials used in-sample data only; the hold-out was not read.");
    }catch(error){setStatus(error instanceof Error?error.message:"Fee sensitivity sweep failed.");}
    finally{setFeeSweepBusy(false);}
  };
  const cancel=async()=>{
    if(!session || !["queued","running","recovering"].includes(session.status) || session.cancel_requested)return;
    try{
      await cancelQoinBacktestSession(session.session_id);
      setSession(current=>current?{...current,cancel_requested:true}:current);
      setStatus("Cancellation requested. The historical replay will stop at its next safe checkpoint.");
    }catch(error){
      setSessionError(error instanceof Error?error.message:"Backtest cancellation could not be confirmed.");
    }
  };
  const equityCurve=result?.execution?.equity_curve??[];
  const equityValues=equityCurve.map(point=>point.equity).filter(Number.isFinite);
  const equityMin=equityValues.length?Math.min(...equityValues):0;
  const equityMax=equityValues.length?Math.max(...equityValues):1;
  const equitySpan=Math.max(equityMax-equityMin,Number.EPSILON);
  const equityPoints=equityCurve.map((point,index)=>`${equityCurve.length<2?50:index/(equityCurve.length-1)*100},${38-(point.equity-equityMin)/equitySpan*34}`).join(" ");
  const executionFills=(result?.execution?.fills??[]).filter((fill):fill is Record<string,unknown>=>Boolean(fill&&typeof fill==="object"&&!Array.isArray(fill)));
  const loadMoreDecisions=async()=>{if(!result?.run?.run_id||!decisionCursor||decisionLoading)return;setDecisionLoading(true);try{const page=await getQoinBacktestDecisions(result.run.run_id,{limit:250,cursor:decisionCursor});setReplayDecisions(current=>[...current,...page.decisions as QoinStatePacedBacktestDecision[]]);setDecisionCursor(page.next_cursor||null);}catch(error){setStatus(error instanceof Error?error.message:"Could not load the next decision page.");}finally{setDecisionLoading(false)}};
  const openReplayDecision=async(decisionId:string)=>{if(!result||!onOpenMechanics||!decisionId)return;try{const response=await getQoinBacktestDecision(result.run.run_id,decisionId);onOpenMechanics({...result,decisions:[response.decision]});}catch(error){setStatus(error instanceof Error?error.message:"Could not retrieve the selected replay decision.");}};
  return <section className="backtest-state-paced">
    <h3>State-paced historical replay</h3>
    <p className="disclaimer">Runs the same bounded rolling-window engine used by live ingestion. Historical source data is read-only; only compact run metadata is retained in MongoDB.</p>
    {!busy ? <div className="backtest-fields">
      <label>Start <input type="datetime-local" value={from} onChange={event=>setFrom(event.target.value)}/></label>
      <label>End <input type="datetime-local" value={to} onChange={event=>setTo(event.target.value)}/></label>
      <label>Broker / historical data source
        <select value={sourceProvider} disabled={historicalProvidersLoading||Boolean(historicalProvidersError)} onChange={event=>{setSourceProvider(event.target.value);setAccountId("");setResult(null);setStatus("");}}>
          {historicalProviders.filter(item=>item.historical&&resolveHistoricalBacktestAdapter(item.id)).map(item=><option key={item.id} value={item.id} disabled={!historicalProviderSupportsAssetClass(item,assetClass,contractType)||(item.requires_account&&!backtestDataAccountKeys.some(key=>key.startsWith(item.id+":")))}>{item.name}</option>)}

      </select></label>
      {selectedHistoricalProvider?.requires_account?<label>Backtest data account <select value={accountId} onChange={event=>setAccountId(event.target.value)}><option value="">Choose selected backtest account</option>{brokerAccounts.filter(account=>account.broker_id===sourceProvider&&account.status==="active"
        &&account.account_verified===true&&account.provider_account_healthy===true
        &&backtestDataAccountKeys.includes(account.broker_id+":"+account.account_id)).map(account=><option key={account.account_id} value={account.account_id}>{account.account_name||account.account_id} · {account.account_type}</option>)}</select></label>:null}
      <label>Provider data mode <input readOnly value={selectedHistoricalProvider?.data_mode||"Provider not registered"}/></label>
      <small>Maximum historical events: {selectedHistoricalProvider?.max_events?.toLocaleString()??"Unavailable"}</small>
      {historicalProvidersLoading?<p role="status">Loading historical data providers…</p>:null}
      {historicalProvidersError?<p role="alert">Historical provider discovery failed: {historicalProvidersError}. No hardcoded provider fallback is used.</p>:null}
       <p className="disclaimer">Live-parity gate: all seven market-profile variables and valid spread evidence must be observed. Missing sources stay unavailable and force WAIT; the backtest does not infer or zero-fill them.</p>
      {sourceProvider==="binance_usdm"?<p className="disclaimer">USD-M market data is streamed from Binance Futures. Backtests use an explicitly conservative 1x Decimal margin profile; account-specific leverage tiers are not inferred from public history.</p>:null}
      {selectedBacktestAdapter?.timeframeOptions?.length?<label>Provider candle interval <select value={timeframe} onChange={event=>setTimeframe(event.target.value as HistoricalBacktestTimeframe)}>{selectedBacktestAdapter.timeframeOptions.map(value=><option key={value} value={value}>{value}</option>)}</select></label>:null}
      <label>Backtest duration (minutes) <input type="number" inputMode="numeric" min={1} max={720} step={1} required value={durationMinutes} onChange={event=>setDurationMinutes(Math.max(0,Math.min(720,Math.trunc(Number(event.target.value)||0))))} disabled={busy} aria-describedby="backtest-duration-help"/><small id="backtest-duration-help">Choose any whole number from 1 to 720 minutes (12 hours).</small></label>
      <label>Decision window (minutes) <select value={windowMinutes} onChange={event=>setWindowMinutes(Number(event.target.value))}>{decisionWindowOptions.map(value=><option key={value} value={value}>{value} min</option>)}</select></label>
      <BacktestWalkForwardControls
        trainDays={walkTrainDays} evaluateDays={walkEvaluateDays} stepDays={walkStepDays}
        holdoutDays={walkHoldoutDays} foldCount={walkFoldCount} carryState={walkCarryState}
        feeSweepValues={feeSweepValues} busy={busy} feeSweepBusy={feeSweepBusy}
        walkForwardBusy={walkForwardBusy} historicalProvidersLoading={historicalProvidersLoading}
        providerAvailable={Boolean(selectedHistoricalProvider?.historical)}
        walkForwardError={walkForwardError} walkForwardStatus={walkForwardStatus}
        onTrainDays={setWalkTrainDays} onEvaluateDays={setWalkEvaluateDays} onStepDays={setWalkStepDays}
        onHoldoutDays={setWalkHoldoutDays} onFoldCount={setWalkFoldCount} onCarryState={setWalkCarryState}
        onFeeSweepValues={setFeeSweepValues} onRunFeeSweep={()=>void runFeeSweep()}
        onRunWalkForward={()=>void runWalkForward()}
      />

    </div> : <div className="backtest-running-summary" aria-live="polite">
      <strong>Historical simulation {session?.cancel_requested?"cancelling":"running"}</strong>
      <p>{symbol} · {sourceProvider} · {new Date(from).toLocaleString()} — {new Date(to).toLocaleString()}</p>
      <small>Historical replay only. No broker orders or live account changes are submitted.</small>
    </div>}
    {busy && session ? <button type="button" className="secondary-button" onClick={()=>void cancel()} disabled={Boolean(session.cancel_requested)||!["queued","running","recovering"].includes(session.status)}>{session.cancel_requested?"Cancelling…":"Cancel backtest"}</button> : <button className="primary-button" onClick={()=>void run()} disabled={busy||!symbol.trim()||historicalProvidersLoading||Boolean(historicalProvidersError)||!selectedHistoricalProvider?.historical}>{busy?"Starting backtest…":"Start "+(durationMinutes>=60?(durationMinutes/60)+"-hour":durationMinutes+"-minute")+" autonomous backtest"}</button>}
    {session?<div className="backtest-session-progress" aria-live="polite">
      <div className="backtest-metrics">
        <div><span>Session</span><strong>{session.cancel_requested?"cancelling":session.status}</strong></div>
        <div><span>Phase</span><strong>{Math.min(session.checkpoint_index+1,session.checkpoint_count)}/{session.checkpoint_count}</strong></div>
        <div><span>Elapsed</span><strong>{formatSessionTime(sessionElapsedMs)}</strong></div>
        <div><span>Remaining</span><strong>{formatSessionTime(sessionRemainingMs)}</strong></div>
        <div><span>Next review</span><strong>{session.status==="completed"?"Complete":new Date(session.next_checkpoint_at_ms).toLocaleTimeString()}</strong></div>
        <div><span>Latest simulated fills</span><strong>{session.checkpoints.at(-1)?.simulated_fills??0}</strong></div>
      </div>
      <div className="backtest-progress-heading"><span>Verified checkpoint progress</span><strong>{Math.round(session.checkpoint_index/Math.max(1,session.checkpoint_count)*100)}%</strong></div><progress aria-label="Backtest session progress" value={session.checkpoint_index} max={session.checkpoint_count}/>
      <ol className="backtest-checkpoint-list">{Array.from({length:session.checkpoint_count},(_,index)=>{
        const item=session.checkpoints.find(checkpoint=>checkpoint.index===index+1);
        return <li key={index} data-state={item?.status|| (session.checkpoint_index>index?"evaluated":"pending")}>
          <span>{formatSessionTime(session.duration_ms*(index+1)/session.checkpoint_count)}</span>
          <strong>{item?.status==="evaluated"?"Evaluated":item?.status||"Pending"}</strong>
          {item?<small>{item.events_processed??0} events · {item.simulated_fills??0} simulated fills{item.net_pnl===undefined?"":` · P/L ${item.net_pnl.toFixed(2)}${executionCurrency?` ${executionCurrency}`:""}`}</small>:null}
          {item?.error?<small>{item.error}</small>:null}
        </li>;
      })}</ol>
    </div>:null}
    {sessionError?<p className="disclaimer" role="alert">{sessionError}</p>:null}
    {feeSweepBusy?<div className="backtest-session-progress" aria-live="polite"><strong>In-sample fee sweep running</strong><p>Provider simulations are being evaluated at each fee assumption. Hold-out data is excluded.</p><div className="backtest-progress-heading"><span>Trials</span><strong>{feeSweepStatus?.progress?.completed_trials??0}/{feeSweepStatus?.progress?.total_trials??0}</strong></div><progress aria-label="Fee sweep progress" value={feeSweepStatus?.progress?.completed_trials??0} max={Math.max(1,feeSweepStatus?.progress?.total_trials??1)}/></div>:null}
    {feeSweepResult?<section className="backtest-fill-report" aria-label="Execution fee sensitivity sweep">
      <div className="backtest-progress-heading"><strong>Fee sensitivity results</strong><span>In-sample only · hold-out not read</span></div>
      <p>Chosen fee: {String((feeSweepResult.result as Record<string,unknown>)?.chosen_threshold??"—")} bps</p>
      {Array.isArray((feeSweepResult.result as Record<string,unknown>)?.trials)?<div className="backtest-results-scroll"><table><thead><tr><th>Fee (bps)</th><th>Net return (%)</th></tr></thead><tbody>{((feeSweepResult.result as Record<string,unknown>).trials as Array<Record<string,unknown>>).map((trial,index)=><tr key={index}><td>{String(trial.threshold)}</td><td>{String(trial.score)}</td></tr>)}</tbody></table></div>:null}
    </section>:null}

    {status?<p className="disclaimer" role="status">{status}</p>:null}
    {result?<>
      <div className="backtest-metrics">
        <div><span>Events</span><strong>{result.events_processed.toLocaleString()}</strong></div>
        <div><span>Windows</span><strong>{result.windows_processed.toLocaleString()}</strong></div>
        <div><span>Valid windows</span><strong>{result.valid_windows.toLocaleString()}</strong></div>
        <div><span>BUY / SELL / CLOSE / WAIT</span><strong>{String(result.run.aggregate_metrics.buy_count??0)} / {String(result.run.aggregate_metrics.sell_count??0)} / {String(result.run.aggregate_metrics.close_count??0)} / {String(result.run.aggregate_metrics.wait_count??0)}</strong></div>
      </div>
      <div className="backtest-results-scroll"><table><thead><tr><th>Decision time</th><th>Window</th><th>Valid</th><th>Action</th><th>Mechanics gate</th><th>Coverage</th><th>Unavailable inputs</th><th>Score</th><th>Reason</th></tr></thead><tbody>
        {result.decisions.slice(-100).map((item,index)=><tr key={item.decision_at_ms+"-"+index}><td>{new Date(item.decision_at_ms).toLocaleString()}</td><td>{new Date(item.window_start_ms).toLocaleTimeString()}–{new Date(item.window_end_ms).toLocaleTimeString()}</td><td>{item.valid_windows}</td><td>{item.action.toUpperCase()}</td><td>{item.market_mechanics?.decision||"WAIT"}</td><td>{item.market_mechanics?Math.round(item.market_mechanics.coverage*100)+"%":"0%"}</td><td>{item.market_mechanics?.unavailable_features.length?item.market_mechanics.unavailable_features.join(", "):item.market_mechanics?"—":"No canonical profile"}</td><td>{item.score==null?"—":item.score.toFixed(5)}</td><td>{item.reason||"—"}</td></tr>)}
      </tbody></table></div>
      {result.execution?<div className="backtest-metrics">
        <div><span>Simulated fills</span><strong>{result.execution.fills_total.toLocaleString()}</strong></div>
        <div><span>Final equity{executionCurrency?` (${executionCurrency})`:""}</span><strong>{result.execution.final_equity.toLocaleString(undefined,{maximumFractionDigits:2})}</strong></div>
        <div><span>Net P/L{executionCurrency?` (${executionCurrency})`:""}</span><strong>{result.execution.net_pnl.toLocaleString(undefined,{maximumFractionDigits:2})}</strong></div>
        <div><span>Net return</span><strong>{result.execution.net_return_pct.toFixed(2)}%</strong></div>
        <div><span>Maximum drawdown</span><strong>{result.execution.max_drawdown_pct.toFixed(2)}%</strong></div>
        <div><span>Completed trades</span><strong>{result.execution.trade_count}</strong></div>
        <div><span>Win rate</span><strong>{result.execution.win_rate_pct==null?"—":result.execution.win_rate_pct.toFixed(2)+"%"}</strong></div>
        <div><span>Profit factor</span><strong>{result.execution.profit_factor==null?"—":result.execution.profit_factor.toFixed(3)}</strong></div>
        <div><span>Fees paid{executionCurrency?` (${executionCurrency})`:""}</span><strong>{result.execution.fees_paid.toFixed(2)}</strong></div>
        <div><span>Slippage cost{executionCurrency?` (${executionCurrency})`:""}</span><strong>{result.execution.slippage_paid.toFixed(2)}</strong></div>
      </div>:null}
      {result.execution && equityCurve.length>1 ? <section className="backtest-equity-report" aria-label="Simulated equity curve">
        <div className="backtest-progress-heading"><strong>Equity curve{executionCurrency?` (${executionCurrency})`:""}</strong><span>{equityCurve.length.toLocaleString()} observed points · virtual account</span></div>
        <svg viewBox="0 0 100 42" role="img" aria-label={`Equity from ${equityCurve[0].equity.toFixed(2)} to ${equityCurve[equityCurve.length-1].equity.toFixed(2)}`} preserveAspectRatio="none">
          <line x1="0" y1="38" x2="100" y2="38" stroke="currentColor" opacity=".18" strokeWidth=".5"/>
          <polyline points={equityPoints} fill="none" stroke="#F0B90B" strokeWidth="1.35" vectorEffect="non-scaling-stroke" strokeLinejoin="round" strokeLinecap="round"/>
        </svg>
        <div><span>Low {equityMin.toLocaleString(undefined,{maximumFractionDigits:2})}</span><span>High {equityMax.toLocaleString(undefined,{maximumFractionDigits:2})}</span><strong>Latest {equityCurve[equityCurve.length-1].equity.toLocaleString(undefined,{maximumFractionDigits:2})}</strong></div>
      </section>:null}
      {result.execution ? <BacktestDiagnosticsPanel
        diagnostics={result.run.aggregate_metrics.diagnostics}
        fills={executionFills}
        decisions={replayDecisions as unknown as Array<Record<string,unknown>>}
        onOpenDecision={openReplayDecision}
        currency={executionCurrency || ""}
        quantityLabel={executionQuantityLabel}
      /> : null}
      {replayDecisions.length>0&&decisionCursor?<button type="button" className="secondary-button" onClick={()=>void loadMoreDecisions()} disabled={decisionLoading}>{decisionLoading?"Loading decisions…":"Load more decisions"}</button>:null}
      <p className="disclaimer">Run {result.run.run_id} · {result.run.data_mode} · {result.run.dataset_hash.slice(0,20)}… · simulated only; no live orders. {result.execution?.assumptions?.[0]||""}</p>
      {onOpenMechanics && result.decisions.some(item => Boolean(item.adaptive_mechanics || item.vector_trace))
        ? <button type="button" className="secondary-button" onClick={()=>onOpenMechanics(result)}>Open Mechanics</button>
        : <p className="disclaimer">Adaptive Mechanics replay is unavailable for this result; no live data will be substituted.</p>}
    </>:null}
  </section>;
}

function InstrumentCard({ backtesting = false, backtestHistory = false, onBacktestStatus, item, onOpen, live, onDiscuss, social, onLike, sector, archiveFeatures = false, algorithmId = "qoin-vector-baseline", algorithmVersion = "edge-map-v1", algorithmName = algorithmId, authenticated = false, onRequireAuth = () => {}, onSwitchMode, onOpenMechanics, showValidatedOpportunity = false }: { backtesting?: boolean; backtestHistory?: boolean; onBacktestStatus?:(status:QoinBacktestSession["status"])=>void; item: Instrument; onOpen: () => void; live?: { state?: QoinMarketState; decision?: QoinVectorDecision; event?: QoinStreamUpdate["event"] }; onDiscuss?: () => void; social?: ExploreSocialState; onLike?: () => void; sector?: string; archiveFeatures?: boolean; showValidatedOpportunity?: boolean; algorithmId?: string; algorithmVersion?: string; algorithmName?: string; authenticated?: boolean; onRequireAuth?: () => void; onOpenMechanics?: (result:QoinStatePacedBacktestResult & {execution?:QoinStatePacedExecutionSummary})=>void; mode?: InstrumentMode; onSwitchMode?: (mode: InstrumentMode) => void }) {
  const price = live?.state?.last_price ?? live?.state?.mark_price ?? (item.demo ? item.demoPrice : undefined);
  const priceMetricLabel = live?.state?.last_price != null ? "Last price" : live?.state?.mark_price != null ? "Mark price" : "Last price";
  const action = live?.decision?.action;
  const spread = live?.state?.spread_bps;
  const bid = live?.state?.best_bid;
  const ask = live?.state?.best_ask;
  const comments = social?.comments || [];
  const latestComment = comments[comments.length - 1];
  const [historyOpen, setHistoryOpen] = useState(false);
  const [panelBusy, setPanelBusy] = useState(false);
  const [chartOpen, setChartOpen] = useState(false);

  useEffect(() => {
    if (!chartOpen) return;
    const previousOverflow = document.body.style.overflow;
    const previousOverscroll = document.body.style.overscrollBehavior;
    document.body.style.overflow = "hidden";
    document.body.style.overscrollBehavior = "none";
    const closeOnEscape = (event: KeyboardEvent) => {
      if (event.key === "Escape") setChartOpen(false);
    };
    window.addEventListener("keydown", closeOnEscape);
    return () => {
      document.body.style.overflow = previousOverflow;
      document.body.style.overscrollBehavior = previousOverscroll;
      window.removeEventListener("keydown", closeOnEscape);
    };
  }, [chartOpen]);

  useEffect(() => {
    if (!historyOpen) return;
    const previousOverflow = document.body.style.overflow;
    const previousOverscroll = document.body.style.overscrollBehavior;
    document.body.style.overflow = "hidden";
    document.body.style.overscrollBehavior = "none";
    const closeOnEscape = (event: KeyboardEvent) => {
      if (event.key === "Escape") setHistoryOpen(false);
    };
    window.addEventListener("keydown", closeOnEscape);
    return () => {
      document.body.style.overflow = previousOverflow;
      document.body.style.overscrollBehavior = previousOverscroll;
      window.removeEventListener("keydown", closeOnEscape);
    };
  }, [historyOpen]);

  const eventAgeMs = live?.event?.ts_ms != null ? Date.now() - live.event.ts_ms : null;
  const statusLabel = item.demo ? "Sample"
    : eventAgeMs != null ? (eventAgeMs >= 0 && eventAgeMs <= 15_000 ? "Live" : "Stale")
    : live?.state ? "Market data" : (action || item.validatedDecision) ? "Signal" : "Waiting";
  const priceLabel = item.demo
    ? "—"
    : showValidatedOpportunity
      ? (item.validatedNetEdgeBps == null ? "—" : item.validatedNetEdgeBps.toFixed(2) + " bps")
      : price == null
        ? "—"
        : price.toLocaleString(undefined, { maximumFractionDigits: 8 });
  const formatCardAction = (value?: string) => value ? value.slice(0, 1).toUpperCase() + value.slice(1).toLowerCase() : "No signal";
  const actionLabel = item.demo
    ? "Sample only"
    : showValidatedOpportunity
      ? (item.validatedDecision ? formatCardAction(item.validatedDecision) : "Not validated")
      : formatCardAction(action);

  return <>
    <article
      className="instrument-card qoin-instrument-card qoin-market-chat-card"
      data-card-context={archiveFeatures ? "archive" : "market"}
      tabIndex={0}
      role="group"
      aria-label={"Open " + item.name + " mechanics"}
      onClick={(event) => {
        const target = event.target;
        if (target instanceof Element && target.closest("button, input, textarea, select, a, [role='button'], [contenteditable='true']")) return;
        onOpen();
      }}
      onKeyDown={(event) => {
        if (event.target !== event.currentTarget) return;
        if (event.key === "Enter" || event.key === " ") {
          event.preventDefault();
          onOpen();
        }
      }}
    >
      <div className="market-card-content">
        <header className="market-card-meta">
          <div className="market-card-identity">
            <span className="market-card-avatar" aria-hidden="true">{item.symbol.slice(0, 1)}</span>
            <span className="market-card-name">
              <strong>{item.name}</strong>
              <small>{item.symbol}</small>
            </span>
          </div>
          <span className={"market-card-status" + (item.demo ? " is-sample" : statusLabel === "Live" ? " is-live" : "")}>{statusLabel}</span>
        </header>

        <div className="market-card-secondary" aria-label="Market and provider">
          <span>{sector || item.market}</span>
          <span>{item.provider || "Provider unavailable"}</span>
          <span>{item.venue || "Venue unavailable"}</span>
        </div>

        <div className="market-card-preview" aria-label={item.name + " market brief"}>
          <span className="market-card-preview-mark" aria-hidden="true">●</span>
          <div className="market-card-preview-copy">
            <span className="market-card-preview-label">Market brief</span>
            <p>{item.demo ? "Sample instrument; no live market feed is connected." : (item.description || item.name + " is listed in the " + item.market + " market.")}</p>
          </div>
        </div>

        <div className="market-card-result" aria-label="Latest market snapshot">
          <div>
            <span className="market-card-data-label">{showValidatedOpportunity ? "Validated net edge" : priceMetricLabel}</span>
            <strong>{priceLabel}</strong>
          </div>
          <div>
            <span className="market-card-data-label">{showValidatedOpportunity ? "Validated action" : "Engine assessment"}</span>
            <strong className={action || item.validatedDecision ? "market-card-action-value" : "market-card-muted"}>{actionLabel}</strong>
          </div>
          <div>
            <span className="market-card-data-label">Spread</span>
            <strong>{spread == null ? "—" : spread.toFixed(2) + " bps"}</strong>
            {bid != null || ask != null ? <small className="market-card-data-label">Bid {bid == null ? "—" : bid.toLocaleString(undefined,{maximumFractionDigits:8})} · Ask {ask == null ? "—" : ask.toLocaleString(undefined,{maximumFractionDigits:8})}</small> : null}
            {live?.state?.funding_rate != null ? <small className="market-card-data-label">Funding {live.state.funding_rate.toFixed(5)}</small> : null}
            {live?.state?.open_interest != null ? <small className="market-card-data-label">Open interest {live.state.open_interest.toLocaleString(undefined,{maximumFractionDigits:2})}</small> : null}
            {live?.state?.basis_bps != null ? <small className="market-card-data-label">Basis {live.state.basis_bps.toFixed(2)} bps</small> : null}
          </div>
        </div>

        <div className="market-card-activity">
          <span>{live?.decision?.feature_names?.length || Object.keys(live?.decision?.features || {}).length || "Adaptive"} adaptive features · {live?.decision?.attention?.length || "—"} × {live?.decision?.attention?.length || "—"} attention</span>
          <span>{comments.length ? comments.length + (comments.length === 1 ? " comment" : " comments") : "Market discussion"}</span>
        </div>

        <div className="market-card-comment-preview">
          <span className="market-card-comment-mark" aria-hidden="true">◦</span>
          <span className="market-card-comment-text">
            {latestComment ? <><strong>{latestComment.author}:</strong> {latestComment.body}</> : "Be the first to comment on this instrument"}
          </span>
        </div>
      </div>

      <footer className="market-card-footer">
        <div className="market-card-footer-top">
          <button type="button" className="market-card-comment-prompt" onClick={(event) => { event.stopPropagation(); onDiscuss?.(); }} disabled={!onDiscuss}>
            {comments.length ? "Join the discussion" : "Add a market comment…"}
          </button>
          <span className="market-card-footer-symbol">{item.symbol} · {item.market}</span>
        </div>
        <div className="market-card-actions" aria-label="Instrument actions">
          <button type="button" className="market-card-action" onClick={(event) => { event.stopPropagation(); onSwitchMode ? onSwitchMode("live") : onOpen(); }}>
            <span aria-hidden="true">↗</span><small>Open Mechanics</small>
          </button>
          <button type="button" className={"market-card-action" + (backtesting || panelBusy ? " is-backtesting" : "")} style={(backtesting || panelBusy) ? { color: "var(--fs-yellow, #f0b90b)" } : undefined} aria-label={backtesting || panelBusy ? "Backtest running for " + item.name : backtestHistory ? "View backtest history for " + item.name : "Start backtest for " + item.name} onClick={(event) => { event.stopPropagation(); setHistoryOpen(true); }}>
            <span aria-hidden="true">◷</span><small>{backtestHistory ? "History" : "Backtest"}</small>
          </button>
          <button type="button" className="market-card-action" onClick={(event) => { event.stopPropagation(); setChartOpen(true); }} title="Open market chart" aria-label={"Open chart for " + item.name}>
            <span aria-hidden="true">▥</span><small>Chart</small>
          </button>
          <button type="button" className={social?.liked ? "market-card-action is-liked" : "market-card-action"} aria-label={"Like instrument; " + (social?.likes ?? 0) + " likes"} aria-pressed={Boolean(social?.liked)} onClick={(event) => { event.stopPropagation(); onLike?.(); }} disabled={!onLike}>
            <span aria-hidden="true">{social?.liked ? "♥" : "♡"}</span><small>{social?.likes ?? 0}</small>
          </button>
          <button type="button" className="market-card-action" aria-label={"Open comments; " + comments.length + " comments"} onClick={(event) => { event.stopPropagation(); onDiscuss?.(); }} disabled={!onDiscuss}>
            <span aria-hidden="true">☰</span><small>{comments.length}</small>
          </button>
        </div>
      </footer>
    </article>
    {chartOpen ? createPortal(<div className="qoin-chart-sheet-backdrop" data-modal-zone={archiveFeatures ? "archive" : "market"} style={archiveFeatures ? getModalOwnerStyle("archive") as CSSProperties : undefined} role="presentation" onMouseDown={(event) => { if (event.target === event.currentTarget) setChartOpen(false); }}>
      <section className="qoin-chart-sheet" role="dialog" aria-modal="true" aria-label={item.name + " price chart"}>
        <header className="qoin-chart-sheet-header"><div><span>MARKET CHART</span><strong>{item.name}</strong></div><button type="button" onClick={() => setChartOpen(false)} aria-label="Close chart">×</button></header>
        <div className="qoin-chart-sheet-content"><TradingChart symbol={item.engineSymbol} market={item.market} name={item.name} venue={item.engineVenue} mode="live" /></div>
      </section>
    </div>, document.body) : null}
    {historyOpen ? createPortal(<div className="qoin-history-backdrop" data-modal-zone={archiveFeatures ? "archive" : "market"} style={archiveFeatures ? getModalOwnerStyle("archive") as CSSProperties : undefined} role="presentation" onMouseDown={(event) => { if (event.target === event.currentTarget) setHistoryOpen(false); }}>
      <section className="qoin-history-sheet" role="dialog" aria-modal="true" aria-label={item.name + " backtest"}>
        <div className="qoin-history-sheet-handle" aria-hidden="true" />
        <header className="qoin-history-sheet-header">
          <div><span>BACKTEST</span><strong>{item.symbol} · Backtest</strong></div>
          <button type="button" className="qoin-history-sheet-close" aria-label="Close backtest" onClick={() => setHistoryOpen(false)}>×</button>
        </header>
        <div className="qoin-history-sheet-content">
          <BacktestPanel onBusyChange={setPanelBusy} onSessionStatus={onBacktestStatus} symbol={item.engineSymbol} venue={item.engineVenue} provider={item.provider} assetClass={item.market} contractType={item.contractType} quoteCurrency={item.quoteCurrency || ""} algorithmId={algorithmId} algorithmVersion={algorithmVersion} algorithmName={algorithmName} authenticated={authenticated} onRequireAuth={onRequireAuth} onOpenMechanics={onOpenMechanics ? (result)=>{onOpenMechanics(result);setHistoryOpen(false);} : undefined} />
        </div>
      </section>
    </div>, document.body) : null}
  </>;
}
const BROKER_DIRECTORY_PREVIEW = [
  { id:"binance_spot", name:"Binance Spot", category:"Crypto exchange", status:"user_credentials_available", detail:"Connect an owner-scoped API key for spot market data. Provider-native historical cash-spot replay is available; live execution remains disabled until conformance is verified.", selectable:true },
  { id:"binance_usdm", name:"Binance USD-M", category:"Crypto exchange", status:"user_credentials_available", detail:"Connect an owner-scoped API key for perpetual derivatives. Live dispatch remains separately release-gated.", selectable:true },
  { id:"exness", name:"Exness", category:"Forex broker", status:"user_credentials_available", detail:"Connect your Trader API credentials. Provider verification, account purpose and live release gates remain independent.", selectable:true },
  { id:"alpaca", name:"Alpaca", category:"Stock broker", status:"user_credentials_available", detail:"Connect your Alpaca API key and account ID. Paper and live environments are selected explicitly.", selectable:true },
  { id:"oanda", name:"OANDA", category:"Forex broker", status:"user_credentials_available", detail:"Connect an OANDA personal token for the selected practice or live environment. Read-only access does not grant trading.", selectable:true },
] as const;
export function BrokerCollectionPanel() {
  const [directory,setDirectory]=useState<Array<{id:string;name:string;category:string;status:string;detail:string;selectable:boolean;minimumDeposit?:string;fundingStatus?:string}>>([...BROKER_DIRECTORY_PREVIEW]);
  const [selected,setSelected]=useState<string[]>([]);
  const [capital,setCapital]=useState("200");
  const [currency,setCurrency]=useState("KES");
  const [ready,setReady]=useState(false);
  const [readiness,setReadiness]=useState<{selected_count:number;execution_ready_count:number;connected_account_count:number;configured_environment_provider_count?:number;can_submit:boolean;dispatch_enabled:boolean;message:string;blockers:string[]}|null>(null);
  const [accounts,setAccounts]=useState<QoinBrokerAccount[]>([]);
  const [accountsError,setAccountsError]=useState("");
  useEffect(()=>{
    let active=true;
    void getQoinBrokerCatalogue().then((catalogue)=>{if(active)setDirectory(catalogue.items.map((broker)=>({id:broker.id,name:broker.name,category:broker.provider_kind==="exchange"?"Crypto exchange":broker.id==="alpaca"?"Stock broker":"Forex broker",status:broker.execution_status,detail:broker.note,selectable:broker.selectable,minimumDeposit:broker.published_minimum_deposit,fundingStatus:broker.kes_200_funding_status})));}).catch(()=>undefined);
    void getQoinBrokerAccounts().then((result)=>{if(active)setAccounts(result.items);}).catch((error)=>{if(active)setAccountsError(error instanceof Error?error.message:"Connected broker accounts could not be loaded.");});
    try {
      const raw=window.localStorage.getItem("qoin:broker-routing-preferences");
      if(raw){const parsed:unknown=JSON.parse(raw);if(Array.isArray(parsed))setSelected(parsed.filter((id):id is string=>typeof id==="string"&&BROKER_DIRECTORY_PREVIEW.some((broker)=>broker.id===id&&broker.selectable)).slice(0,20));}
    } catch { /* local preferences are optional */ }
    void getQoinBrokerSelections().then((remote)=>{if(active&&remote.length)setSelected(remote);}).catch(()=>undefined).finally(()=>{if(active)setReady(true);});
    return ()=>{active=false;};
  },[]);
  useEffect(()=>{if(ready){try{window.localStorage.setItem("qoin:broker-routing-preferences",JSON.stringify(selected));}catch{/* storage may be unavailable */}void saveQoinBrokerSelections(selected).catch(()=>undefined);}},[selected,ready]);
  useEffect(()=>{
    let active=true;
    void getQoinBrokerReadiness(selected).then((result)=>{if(active)setReadiness(result);}).catch(()=>{if(active)setReadiness(null);});
    return()=>{active=false;};
  },[selected]);
  const toggle=(id:string)=>{
    setSelected((current)=>current.includes(id)?current.filter((value)=>value!==id):current.length>=20?current:[...current,id]);
  };
  const amount=Number(capital);
  const valid=Number.isFinite(amount)&&amount>0;
  const perAccount=valid&&selected.length?amount/selected.length:null;
  return <section className="broker-collection" aria-label="Broker collection and routing preferences">
    <div className="coverage-heading"><div><p className="eyebrow">EXECUTION VENUES</p><h3>Broker collection</h3><p>Select providers for Qoin’s execution-readiness check. Supported account connections encrypt credentials in your browser before upload.</p></div><span className="coverage-status">{selected.length} SELECTED · MAX 20</span></div>
    <MarketCoveragePanel />
    <section className="account-page-card qoin-connected-broker-accounts" aria-label="Broker accounts connected to this Qoin user">
      <div className="coverage-heading"><div><p className="eyebrow">YOUR CONNECTED ACCOUNTS</p><h3>Broker accounts</h3><p>Only accounts explicitly mapped to your signed-in Qoin identity appear here.</p></div><span className="coverage-status">{accounts.length} MAPPED</span></div>
      {accountsError?<p className="account-page-status">{accountsError}</p>:accounts.length?<div className="qoin-connected-broker-list">{accounts.map((account)=><article key={account.broker_id+":"+account.account_id}>
        <div><strong>{account.account_name}</strong><small>{account.broker_id.toUpperCase()} · {account.account_type.toUpperCase()} · {account.base_currency}</small></div>
        <span className={account.trading_enabled?"is-enabled":"is-locked"}>{account.trading_enabled?"Trading enabled":"Trading locked"}</span>
      </article>)}</div>:<p className="account-page-status">No broker accounts are linked yet. Connect a supported provider below; each connection is verified server-side and remains trading-disabled until separately authorized.</p>}
    </section>
    <BinanceSpotCredentialConnect onConnected={() => { void getQoinBrokerAccounts().then(result => setAccounts(result.items)).catch(error => setAccountsError(error instanceof Error ? error.message : "Connected broker accounts could not be refreshed.")); }} />
    <div className="broker-directory-grid">{directory.map((broker)=><article className="broker-directory-card" key={broker.id}>
      <div className="broker-directory-top"><span className="broker-logo-mark">{broker.name.split(" ").map((part)=>part[0]).join("").slice(0,3)}</span><span className={"broker-status "+broker.status}>{broker.status.replaceAll("_"," ")}</span></div>
      <h3>{broker.name}</h3><p className="broker-market-label">{broker.category}</p><p className="broker-detail">{broker.detail}</p>
      {broker.minimumDeposit?<small className="broker-detail">Published minimum: {broker.minimumDeposit}</small>:null}
      {broker.fundingStatus?<small className="broker-detail">KSh 200 target: {broker.fundingStatus.replaceAll("_"," ")}</small>:null}
      <div className="broker-card-footer"><span>{broker.selectable?"Preference can be selected":"Not execution eligible"}</span>
        {broker.selectable?<button type="button" className={selected.includes(broker.id)?"broker-select selected":"broker-select"} aria-pressed={selected.includes(broker.id)} onClick={()=>toggle(broker.id)}>{selected.includes(broker.id)?"Selected":"Select"}</button>:<span aria-label="Unavailable for execution">—</span>}
      </div>
    </article>)}</div>
    <div className="broker-allocation-panel">
      <div role="status" aria-live="polite"><strong>Trade connection status:</strong> {readiness?`${readiness.connected_account_count} user accounts mapped · ${readiness.configured_environment_provider_count??0} broker providers configured by operator · ${readiness.execution_ready_count}/${readiness.selected_count} execution-ready · ${readiness.dispatch_enabled?"dispatch enabled":"dispatch blocked"}`:"Checking selected providers…"}<p>{readiness?.message||"Waiting for broker readiness API."}</p>{readiness?.blockers?.map((item)=><small key={item}>{item} </small>)}</div>
      <div className="broker-allocation-copy"><p className="eyebrow">ROUTING POLICY</p><h3>Equal shares across every selected account</h3><p>Each of the N selected accounts receives a target of exactly 1/N of the parent notional. The complete multi-account plan is blocked if any selected account is not execution-ready, healthy, above its instrument minimums, within margin, or approved by aggregate risk checks. Quantity-step rounding residual remains unallocated. Qoin never silently consolidates, skips a selected account, or redistributes another account’s share. This is a planning preview; an account must be mapped, verified and explicitly enabled before live dispatch. KSh 200 is Qoin’s target onboarding balance, not a promise that a broker accepts that deposit or can execute an order at that size.</p></div>
      <div className="broker-allocation-controls"><label htmlFor="qoin-allocation-currency">Portfolio currency</label><select id="qoin-allocation-currency" value={currency} onChange={(event)=>setCurrency(event.target.value)}><option>USD</option><option>EUR</option><option>GBP</option><option>KES</option><option>USDT</option></select><label htmlFor="qoin-allocation-capital">Portfolio notional · {currency}</label><input id="qoin-allocation-capital" inputMode="decimal" value={capital} onChange={(event)=>setCapital(event.target.value)} aria-invalid={!valid}/><div className="broker-allocation-result"><span>Selected venue preferences</span><strong>{selected.length}</strong><span>Illustrative equal-split target per selected venue · {currency}</span><strong>{perAccount==null?"—":perAccount.toLocaleString(undefined,{maximumFractionDigits:2})}</strong></div></div>
      <p className="broker-allocation-footnote">{selected.length===0?"Select a provider to save a connection preference. No broker accounts are connected yet.":selected.length===1?"One venue preference selected. Account linking and backend eligibility checks are still required.":"Equal target is calculated before broker quantity-step rounding. The backend must reject the complete plan if any selected account fails minimums, margin, risk or readiness checks."} Every selected account must pass the same readiness, sizing, margin and aggregate-risk checks before a complete equal-share plan can proceed; a failed target blocks the whole plan and its share is never reassigned. Signed-in broker preferences are saved to the user profile; the selected provider IDs are also sent to the backend readiness API. This is not an order submission.</p>
    </div>
  </section>;
}

export function OperatingCyclePanel({ authenticated, accountKey, onRequireAuth }: { authenticated: boolean; accountKey: string; onRequireAuth: () => void }) {
  const [observation, setObservation] = useState("5");
  const [evaluation, setEvaluation] = useState("60");
  const [session, setSession] = useState("480");
  const [symbol, setSymbol] = useState("BTCUSDT");
  const [venue, setVenue] = useState("binance_usdm");
  const [currency, setCurrency] = useState("USDT");
  const [capital, setCapital] = useState("100");
  const [notional, setNotional] = useState("25");
  const [fee, setFee] = useState("10");
  const [slippage, setSlippage] = useState("5");
  const [cycle, setCycle] = useState<QoinOperatingCycleSnapshot | null>(null);
  const [paper, setPaper] = useState<QoinPaperSessionSnapshot | null>(null);
  const [status, setStatus] = useState("");
  const [busy, setBusy] = useState(false);
  const loadedForUser = useRef<string | null>(null);

  const refresh = async () => {
    const [nextCycle, nextPaper] = await Promise.all([getQoinOperatingCycle(), getQoinPaperSession()]);
    setCycle(nextCycle); setPaper(nextPaper);
    setObservation(String(nextCycle.config.observation_minutes));
    setEvaluation(String(nextCycle.config.weight_evaluation_minutes));
    setSession(String(nextCycle.config.session_minutes));
    const savedAccount = nextCycle.config.paper_accounts[0];
    if (savedAccount) {
      setSymbol(savedAccount.symbol); setVenue(savedAccount.venue); setCurrency(savedAccount.quote_currency);
      setCapital(String(savedAccount.initial_cash)); setNotional(String(savedAccount.notional_per_trade));
      setFee(String(savedAccount.fee_bps)); setSlippage(String(savedAccount.slippage_bps));
    } else {
      setSymbol("BTCUSDT"); setVenue("binance_usdm"); setCurrency("USDT");
      setCapital("100"); setNotional("25"); setFee("10"); setSlippage("5");
    }
    loadedForUser.current = accountKey;
  };
  useEffect(() => {
    if (!authenticated) return;
    let active = true;
    const load = () => Promise.all([getQoinOperatingCycle(), getQoinPaperSession()]).then(([c,p]) => {
      if (!active) return; setCycle(c); setPaper(p);
      if (loadedForUser.current !== accountKey) {
        setObservation(String(c.config.observation_minutes)); setEvaluation(String(c.config.weight_evaluation_minutes)); setSession(String(c.config.session_minutes));
        const savedAccount = c.config.paper_accounts[0];
        if (savedAccount) {
          setSymbol(savedAccount.symbol); setVenue(savedAccount.venue); setCurrency(savedAccount.quote_currency);
          setCapital(String(savedAccount.initial_cash)); setNotional(String(savedAccount.notional_per_trade));
          setFee(String(savedAccount.fee_bps)); setSlippage(String(savedAccount.slippage_bps));
        } else {
          setSymbol("BTCUSDT"); setVenue("binance_usdm"); setCurrency("USDT");
          setCapital("100"); setNotional("25"); setFee("10"); setSlippage("5");
        }
        loadedForUser.current = accountKey;
      }
    }).catch(error => { if (active) setStatus(error instanceof Error ? error.message : "Operating cycle unavailable."); });
    void load();
    const timer = window.setInterval(() => { void load(); }, 5000);
    return () => { active = false; window.clearInterval(timer); };
  }, [authenticated, accountKey]);

  const account: QoinOperatingCycleConfig["paper_accounts"][number] = {
    symbol: symbol.trim().toUpperCase(), venue: venue.trim(), quote_currency: currency.trim().toUpperCase(),
    initial_cash: Number(capital), notional_per_trade: Number(notional), contract_multiplier: 1,
    quantity_step: 0.000001, reinvest_profits: true, fee_bps: Number(fee), slippage_bps: Number(slippage),
  };
  const durations = [Number(observation), Number(evaluation), Number(session)];
  const valid = durations.every(Number.isInteger) && durations[0] >= 1 && durations[0] <= 120 &&
    durations[1] >= 1 && durations[1] <= 720 && durations[2] >= 1 && durations[2] <= 1440 &&
    account.symbol.length > 0 && account.venue.length > 0 && account.quote_currency.length > 0 &&
    [account.initial_cash,account.notional_per_trade,account.fee_bps,account.slippage_bps].every(Number.isFinite) &&
    account.initial_cash > 0 && account.notional_per_trade > 0 && account.notional_per_trade <= account.initial_cash &&
    account.fee_bps >= 0 && account.fee_bps <= 100 && account.slippage_bps >= 0 && account.slippage_bps <= 100;
  const act = async (action: "configure" | "start" | "stop") => {
    if (!authenticated) { onRequireAuth(); return; }
    if (action === "configure" && !valid) { setStatus("Check the instrument, venue, currency, capital, notional and cost assumptions."); return; }
    setBusy(true); setStatus("");
    try {
      if (action === "configure") await configureQoinOperatingCycle({
        observation_minutes: Number(observation), weight_evaluation_minutes: Number(evaluation),
        session_minutes: Number(session), mode: "paper", paper_accounts: [account],
      });
      else if (action === "start") await startQoinOperatingCycle();
      else await stopQoinOperatingCycle();
      await refresh(); setStatus(action === "stop" ? "Cycle stopped." : action === "start" ? "Paper cycle started." : "Configuration saved.");
    } catch (error) { setStatus(error instanceof Error ? error.message : "Operating cycle action failed."); }
    finally { setBusy(false); }
  };
  const money = (value: number, code: string) => code + " " + value.toFixed(2);
  return <section className="algorithm-catalogue operating-cycle-panel" aria-label="Operating cycle and paper session">
    <div className="coverage-heading"><div><p className="eyebrow">RESEARCH OPERATIONS</p><h3>Operating cycle</h3><p>Observe → evaluate weights → run a bounded paper session.</p></div><span className="coverage-status">{cycle?.phase?.replaceAll("_"," ").toUpperCase() || "NOT LOADED"}</span></div>
    {!authenticated ? <div className="empty-state"><p>Sign in to configure and monitor your private paper cycle.</p><button className="primary-button" onClick={onRequireAuth}>Sign in</button></div> : <>
      <div className="backtest-controls">
        <label>Observation (minutes)<input type="number" min="1" max="120" value={observation} onChange={e=>setObservation(e.target.value)} disabled={Boolean(cycle?.active)} /></label>
        <label>Weight evaluation (minutes)<input type="number" min="1" max="720" value={evaluation} onChange={e=>setEvaluation(e.target.value)} disabled={Boolean(cycle?.active)} /></label>
        <label>Paper session (minutes)<input type="number" min="1" max="1440" value={session} onChange={e=>setSession(e.target.value)} disabled={Boolean(cycle?.active)} /></label>
        <label>Engine symbol<input value={symbol} onChange={e=>setSymbol(e.target.value)} disabled={Boolean(cycle?.active)} /></label>
        <label>Venue ID<input value={venue} onChange={e=>setVenue(e.target.value)} disabled={Boolean(cycle?.active)} /></label>
        <label>Quote currency<input value={currency} onChange={e=>setCurrency(e.target.value)} disabled={Boolean(cycle?.active)} /></label>
        <label>Starting capital<input type="number" min="0.01" value={capital} onChange={e=>setCapital(e.target.value)} disabled={Boolean(cycle?.active)} /></label>
        <label>Entry notional<input type="number" min="0.01" value={notional} onChange={e=>setNotional(e.target.value)} disabled={Boolean(cycle?.active)} /></label>
        <label>Fee (bps)<input type="number" min="0" max="100" value={fee} onChange={e=>setFee(e.target.value)} disabled={Boolean(cycle?.active)} /></label>
        <label>Slippage (bps)<input type="number" min="0" max="100" value={slippage} onChange={e=>setSlippage(e.target.value)} disabled={Boolean(cycle?.active)} /></label>
      </div>
      <div className="coverage-actions">
        <button className="secondary-button" disabled={busy || cycle?.active} onClick={()=>void act("configure")}>Save configuration</button>
        <button className="primary-button" disabled={busy || Boolean(cycle?.active)} onClick={()=>void act("start")}>Start paper cycle</button>
        <button className="secondary-button" disabled={busy || !cycle?.active} onClick={()=>void act("stop")}>Stop cycle</button>
      </div>
      <p className="disclaimer">Research and paper only. Live execution is disabled by the server contract. No broker orders are sent. Venue, contract multiplier and quantity step must match the provider instrument.</p>
      {cycle ? <div className="live-state-grid">
        <div><span>Phase remaining</span><strong>{Math.max(0,Math.ceil(cycle.phase_seconds_remaining/60))} min</strong></div>
        <div><span>Elapsed</span><strong>{Math.floor(cycle.elapsed_seconds/60)} min</strong></div>
        <div><span>Observations</span><strong>{cycle.observations}</strong></div>
        <div><span>Evaluations</span><strong>{cycle.signal_evaluations}</strong></div>
        <div><span>BUY / SELL / WAIT</span><strong>{cycle.buy_signals} / {cycle.sell_signals} / {cycle.wait_signals}</strong></div>
        <div><span>Mean alignment</span><strong>{cycle.mean_alignment?.toFixed(4) ?? "—"}</strong></div>
      </div> : null}
      {paper?.accounts?.length ? <><h4>Paper account ledger</h4><div className="instrument-grid">{paper.accounts.map((a)=><article className="instrument-card" key={a.venue+":"+a.symbol}><div className="card-topline"><span>{a.symbol}</span><span>{a.venue}</span></div><h3>{money(a.equity,a.quote_currency)}</h3><p>Net P/L {money(a.net_pnl,a.quote_currency)} · realized {money(a.realized_pnl,a.quote_currency)} · unrealized {money(a.unrealized_pnl,a.quote_currency)}</p><div className="live-state-grid"><div><span>Cash</span><strong>{money(a.cash,a.quote_currency)}</strong></div><div><span>Fees</span><strong>{money(a.fees_paid,a.quote_currency)}</strong></div><div><span>Drawdown</span><strong>{a.max_drawdown_pct.toFixed(2)}%</strong></div><div><span>Win rate</span><strong>{a.win_rate_pct.toFixed(1)}%</strong></div><div><span>Entries / exits</span><strong>{a.entries} / {a.exits}</strong></div><div><span>Open position</span><strong>{a.has_open_position ? "Yes" : "No"}</strong></div></div></article>)}</div></> : <p className="disclaimer">No paper-session account snapshot is available yet.</p>}
      {status ? <p className="disclaimer" role="status">{status}</p> : null}
    </>}
  </section>;
}


export default function App() {
  const [tab, setTab] = useState<Tab>("Archive");
  const [mobileMarketTab, setMobileMarketTab] = useState<"Forex" | "Stocks" | "Derivatives">("Forex");
  const [stockRegistrySymbols, setStockRegistrySymbols] = useState<string[]>([]);
  const [registryError, setRegistryError] = useState("");
  const [registryLoading, setRegistryLoading] = useState(true);
  const [homeChromeVisible, setHomeChromeVisible] = useState(true);
  const homeScrollStateRef = useRef(new WeakMap<HTMLElement, { lastOffset: number }>());
  const homeChromeTimerRef = useRef<number | null>(null);
  const homeCarouselRef = useRef<HTMLDivElement>(null);
  useEffect(() => () => {
    if (homeChromeTimerRef.current !== null) window.clearTimeout(homeChromeTimerRef.current);
  }, []);
  function reportHomeScroll(source: HTMLElement) {
    // Keep the homepage chrome fixed. Hiding it on every scroll event caused
    // the header/workspace heights to alternate and made the home screen flash.
    if (homeChromeTimerRef.current !== null) {
      window.clearTimeout(homeChromeTimerRef.current);
      homeChromeTimerRef.current = null;
    }
    setHomeChromeVisible(true);
    homeScrollStateRef.current.set(source, { lastOffset: Math.max(0, source.scrollTop) });
  }
  function goToHomeSlide(nextTab: Tab) {
    setTab(nextTab);
    setHomeChromeVisible(true);
    homeScrollStateRef.current = new WeakMap();
    const track = homeCarouselRef.current;
    if (track) track.scrollTo({ left: nextTab === "Archive" ? 0 : track.clientWidth, behavior: "smooth" });
  }
  function syncHomeSlide() {
    const track = homeCarouselRef.current;
    if (!track) return;
    const nextTab = track.scrollLeft >= track.clientWidth * 0.5 ? "Explore" : "Archive";
    if (tab !== nextTab) {
      setTab(nextTab);
      setHomeChromeVisible(true);
      homeScrollStateRef.current = new WeakMap();
    }
  }
  const [qoinUser, setQoinUser] = useState<QoinUser | null>(null);
  const [headerBrokerAccounts, setHeaderBrokerAccounts] = useState<QoinBrokerAccount[]>([]);
  const [expandedHeaderBrokerId, setExpandedHeaderBrokerId] = useState<string | null>(null);
  const [researchExperiments] = useState<QoinResearchExperiment[]>([]);
  const [accountOpen, setAccountOpen] = useState(false);
  const [instrumentSearch, setInstrumentSearch] = useState("");
  const [profileOpen, setProfileOpen] = useState(false);
  const [accountPage, setAccountPage] = useState<"profile" | "notifications" | "payments" | "settings" | null>(null);
  const [paymentInitialMode, setPaymentInitialMode] = useState<"deposit" | "withdraw">("deposit");
  const [authError, setAuthError] = useState("");
  useEffect(() => {
    if (!authError) return;
    const timeout = window.setTimeout(() => setAuthError(""), 6000);
    return () => window.clearTimeout(timeout);
  }, [authError]);
  const [authBusy, setAuthBusy] = useState(false);
  const [authPromptOpen, setAuthPromptOpen] = useState(false);
  const [authPromptReason, setAuthPromptReason] = useState("Sign in to continue to your Qoin account.");
  const [authEmail, setAuthEmail] = useState("");
  const [authCode, setAuthCode] = useState("");
  const [authCodeSent, setAuthCodeSent] = useState(false);
  const pendingAlgorithmRef = useRef<{ symbol: string; algorithmId: string } | null>(null);
  const pendingAccountPageRef = useRef<"profile" | "notifications" | "payments" | "settings" | null>(null);
  const pendingPaymentModeRef = useRef<"deposit" | "withdraw">("deposit");
  const [instruments, setInstruments] = useState<Instrument[]>([]);
  const [selected, setSelected] = useState<Instrument | null>(null);
   const [historicalMechanicsFrames,setHistoricalMechanicsFrames] = useState<QoinReplayFrame[] | null>(null);
  const [mechanicsTab, setMechanicsTab] = useState<"vector" | "history" | "insight">("vector");
  const [routePath, setRoutePath] = useState(() => window.location.pathname);
  const [cardModeBySymbol, setCardModeBySymbol] = useState<Record<string, InstrumentMode>>(loadCardModes);
  const [exploreSocial,setExploreSocial]=useState<Record<string,ExploreSocialState>>(loadExploreSocialState);
  const [commentsTarget,setCommentsTarget]=useState<{id:string;symbol:string;name:string}|null>(null);
  const [commentDraft,setCommentDraft]=useState("");
  useEffect(() => {
    if (!accountOpen && !profileOpen) return;
    const closeMenus = (event: PointerEvent) => {
      const target = event.target;
      if (!(target instanceof Element)) return;
      if (target.closest(".account-menu") || target.closest(".avatar")) return;
      setAccountOpen(false);
      setProfileOpen(false);
    };
    const closeOnEscape = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        setAccountOpen(false);
        setProfileOpen(false);
      }
    };
    document.addEventListener("pointerdown", closeMenus, true);
    window.addEventListener("keydown", closeOnEscape);
    return () => {
      document.removeEventListener("pointerdown", closeMenus, true);
      window.removeEventListener("keydown", closeOnEscape);
    };
  }, [accountOpen, profileOpen]);
  useEffect(() => {
    if (!commentsTarget) return;
    const previousOverflow = document.body.style.overflow;
    const previousOverscroll = document.body.style.overscrollBehavior;
    document.body.style.overflow = "hidden";
    document.body.style.overscrollBehavior = "none";
    const closeOnEscape = (event: KeyboardEvent) => { if (event.key === "Escape") setCommentsTarget(null); };
    window.addEventListener("keydown", closeOnEscape);
    return () => {
      document.body.style.overflow = previousOverflow;
      document.body.style.overscrollBehavior = previousOverscroll;
      window.removeEventListener("keydown", closeOnEscape);
    };
  }, [commentsTarget]);
  const cardModesRef = useRef(cardModeBySymbol);
  useEffect(()=>{try{window.localStorage.setItem("qoin:explore-social:v1",JSON.stringify(exploreSocial))}catch{/* optional */}},[exploreSocial]);
  const selectedMode: InstrumentMode = selected ? (selected.demo ? "live" : cardModeBySymbol[selected.symbol] || "live") : "live";
  const exploreStocks = useMemo(() => buildExploreStockItems(instruments.filter(item => stockRegistrySymbols.includes(item.engineSymbol.toUpperCase()) || /equity|equities|stock|etf/i.test(String(item.market)))), [instruments, stockRegistrySymbols]);
  const forexInstruments = useMemo(() => instruments.filter((item) => /forex|foreign.?exchange|currency|\bfx\b/i.test(String(item.market) + " " + item.symbol)), [instruments]);
  const derivativeInstruments = useMemo(() => instruments.filter((item) => /derivative|future|option|perpetual|swap|index|indices|commodity/i.test([item.market, item.symbol, item.description, item.venue, item.engineVenue].join(" "))), [instruments]);
  const mobileMarketInstruments = mobileMarketTab === "Forex" ? forexInstruments : mobileMarketTab === "Stocks" ? exploreStocks : derivativeInstruments;
  const searchMatches = (item: Instrument) => `${item.name} ${item.symbol} ${item.market} ${item.venue}`.toLowerCase().includes(instrumentSearch.trim().toLowerCase());
  const filteredMobileMarketInstruments = useMemo(() => instrumentSearch.trim() ? mobileMarketInstruments.filter(searchMatches) : mobileMarketInstruments, [mobileMarketInstruments, instrumentSearch]);
  const [catalogue, setCatalogue] = useState<QoinAlgorithmCatalogue | null>(null);
  const [catalogueStatus, setCatalogueStatus] = useState("loading");
  const [algorithmBySymbol, setAlgorithmBySymbol] = useState<Record<string,string>>({});
  const [algorithmDecisions, setAlgorithmDecisions] = useState<Record<string,QoinVectorDecision>>({});
  const [backtestStatusBySymbol, setBacktestStatusBySymbol] = useState<Record<string,"running"|"history">>({});
  const updateBacktestStatus = (item: Instrument, status: QoinBacktestSession["status"]) => {
    const keys = [item.symbol, item.engineSymbol].map(value => value.toUpperCase());
    setBacktestStatusBySymbol(previous => {
      const next = { ...previous };
      for (const key of keys) {
        if (["queued","running","recovering"].includes(status)) next[key] = "running";
        else if (status === "completed") next[key] = "history";
        else if (status === "cancelled" || status === "failed") delete next[key];
      }
      return next;
    });
  };
  useEffect(() => {
    if (!qoinUser) { setBacktestStatusBySymbol({}); return; }
    let active = true;
    const poll = async () => {
      try {
        const session = await getActiveQoinBacktestSession();
        const symbol = session ? qoinBacktestSessionSymbol(session) : null;
        if (active && session && symbol) {
          const status = session.status;
          const normalized = symbol.toUpperCase();
          setBacktestStatusBySymbol(previous => {
            const next = { ...previous };
            if (["queued","running","recovering"].includes(status)) next[normalized] = "running";
            else if (status === "completed") next[normalized] = "history";
            else if (status === "cancelled" || status === "failed") delete next[normalized];
            return next;
          });
        }
      } catch { /* Preserve last confirmed state on transient polling errors. */ }
    };
    void poll();
    const timer = window.setInterval(() => void poll(), 5000);
    return () => { active = false; window.clearInterval(timer); };
  }, [qoinUser]);
  const isBacktesting = (item: { symbol: string; engineSymbol: string }) => [item.symbol,item.engineSymbol].some(value => backtestStatusBySymbol[value.toUpperCase()] === "running");
  const hasBacktestHistory = (item: { symbol: string; engineSymbol: string }) => [item.symbol,item.engineSymbol].some(value => backtestStatusBySymbol[value.toUpperCase()] === "history");
  const selectedAlgorithmId = selected ? (algorithmBySymbol[selected.engineSymbol] === "qoin-measure-ledger-v2" ? "qoin-vector-baseline" : algorithmBySymbol[selected.engineSymbol] || "qoin-vector-baseline") : "qoin-vector-baseline";
  const selectedAlgorithm = catalogue?.algorithms.find((item)=>item.algorithm_id===selectedAlgorithmId);
  const [vector, setVector] = useState<QoinVectorDecision | null>(null);
  const [vectorLoading, setVectorLoading] = useState(false);
  const [vectorError, setVectorError] = useState("");
  const [vectorHistory, setVectorHistory] = useState<QoinVectorHistory[]>([]);
  const [rawEvents, setRawEvents] = useState<QoinMarketEvent[]>([]);
  const [showRawEvents, setShowRawEvents] = useState(true);
  const [liveBySymbol, setLiveBySymbol] = useState<Record<string, { state?: QoinMarketState; decision?: QoinVectorDecision; event?: QoinStreamUpdate["event"]; updatedAtMs?: number }>>({});
  const [scannerSnapshot, setScannerSnapshot] = useState<QoinScannerSnapshot | null>(null);
  const [liveSessions, setLiveSessions] = useState<QoinTradingSession[]>([]);
  const [headerBacktestSessions, setHeaderBacktestSessions] = useState<QoinBacktestSession[]>([]);
  const [headerControlMessage, setHeaderControlMessage] = useState("");
  const [backtestDetailsOpen, setBacktestDetailsOpen] = useState(false);
  const [liveHoldProgress, setLiveHoldProgress] = useState(0);
  const liveHoldTimerRef = useRef<number | null>(null);
  const liveHoldProgressTimerRef = useRef<number | null>(null);
  const liveHoldStartedAtRef = useRef(0);
  const liveHoldTriggeredRef = useRef(false);
  const liveHoldWasStopRef = useRef(false);
  const backtestHoldTimerRef = useRef<number | null>(null);
  const backtestHoldTriggeredRef = useRef(false);
  const backtestHoldWasRunningRef = useRef(false);
  useEffect(() => () => {
    if (liveHoldTimerRef.current !== null) window.clearTimeout(liveHoldTimerRef.current);
    if (liveHoldProgressTimerRef.current !== null) window.clearInterval(liveHoldProgressTimerRef.current);
    if (backtestHoldTimerRef.current !== null) window.clearTimeout(backtestHoldTimerRef.current);
  }, []);
  const [validatedOpportunities, setValidatedOpportunities] = useState<QoinValidatedOpportunity[]>([]);
  const marketScanning = scannerSnapshot?.desired_state === "running" && scannerSnapshot?.status === "scanning";
  const [marketState, setMarketState] = useState<QoinMarketState | null>(null);
  const [streamStatus, setStreamStatus] = useState("disconnected");
  const [lastEvent, setLastEvent] = useState<QoinStreamUpdate["event"] | null>(null);
  const [notifications, setNotifications] = useState<QoinNotification[]>([]);
  const [notificationPreferences, setNotificationPreferences] = useState<QoinNotificationPreferences | null>(null);
  const [notificationPreferencesStatus, setNotificationPreferencesStatus] = useState("loading");
  const [tradingPreferences, setTradingPreferences] = useState<QoinTradingPreferences | null>(null);
  const [tradingPreferencesStatus, setTradingPreferencesStatus] = useState("Open Settings to load your saved trading configuration.");
  const [tradingPreferencesSaving, setTradingPreferencesSaving] = useState(false);
  const [purposeSelections, setPurposeSelections] = useState<Record<QoinBrokerAccountPurpose, string[]>>({
    market_data: [], backtest_data: [], live_trading: [], funding: [], withdrawal: [], portfolio_reporting: [],
  });
  const [purposeSelectionStatus, setPurposeSelectionStatus] = useState<Record<string, string>>({});
  const marketDataAccountKeys = purposeSelections.market_data;
  const [, setNotificationsOpen] = useState(false);
  const previousActionRef = useRef<Record<string, string>>({});
  const notifiedEventIdsRef = useRef<Set<string>>(new Set());
  useEffect(() => {
    let generation = 0;
    try {
      let previousUserId: string | null | undefined;
      return subscribeQoinAuth(async (user) => {
        const requestGeneration = ++generation;
        const nextUserId = user?.uid ?? null;
        const accountChanged = previousUserId !== undefined && previousUserId !== nextUserId;
        previousUserId = nextUserId;
        if (accountChanged) {
          setQoinUser(null);
          setScannerSnapshot(null);
          setValidatedOpportunities([]);
          await clearQoinPrivateCache();
        }
        if (requestGeneration !== generation) return;
        setQoinUser(user);
        if (!user) {
          setScannerSnapshot(null);
          setValidatedOpportunities([]);
          setInstruments((items) => items.map((item) => ({ ...item, archived: false })));
          setSelected((current) => current ? { ...current, archived: false } : current);
          return;
        }
        setAuthPromptOpen(false);
        const pendingPage = pendingAccountPageRef.current;
        if (pendingPage) {
          pendingAccountPageRef.current = null;
          setAccountPage(pendingPage);
          if (pendingPage === "payments") setPaymentInitialMode(pendingPaymentModeRef.current);
        }
      });
    } catch {
      setQoinUser(null);
      setAuthError("");
      return undefined;
    }
  }, []);
  useEffect(() => {
    if (!qoinUser) { setHeaderBrokerAccounts([]); return; }
    let active = true;
    const refreshBrokerAccounts = async () => {
      try {
        const [result, purposeResult] = await Promise.all([
          getQoinBrokerAccounts(),
          getQoinBrokerAccountPurposeSelections(),
        ]);
        if (!active) return;
        setHeaderBrokerAccounts(result.items);
        setPurposeSelections(current => {
          const next = { ...current };
          for (const item of purposeResult.items) next[item.purpose] = item.accounts.map(account => account.broker_id + ":" + account.account_id);
          return next;
        });
      } catch {
        if (active) setHeaderBrokerAccounts([]);
      }
    };
    void refreshBrokerAccounts();
    const poll = window.setInterval(() => { void refreshBrokerAccounts(); }, 30_000);
    return () => { active = false; window.clearInterval(poll); };
  }, [qoinUser?.uid]);
  const authenticatedHeaderBrokerIds = useMemo(
    () => new Set(headerBrokerAccounts
      .filter(account => account.status === "active" && account.trading_enabled)
      .map(account => account.broker_id.trim().toLowerCase())),
    [headerBrokerAccounts],
  );
  useEffect(() => {
    if (!qoinUser) { setScannerSnapshot(null); return; }
    let active = true;
    const refreshScanner = async () => {
      try {
        const snapshot = await getQoinScannerState();
        if (active) setScannerSnapshot(snapshot);
      } catch {
        // Keep the last confirmed server state visible during a temporary API outage.
      }
    };
    void refreshScanner();
    const poll = window.setInterval(() => { void refreshScanner(); }, 5_000);
    return () => { active = false; window.clearInterval(poll); };
  }, [qoinUser?.uid]);
  useEffect(() => {
    if (!qoinUser) {
      setLiveSessions([]);
      setHeaderBacktestSessions([]);
      return;
    }
    let active = true;
    const refresh = async () => {
      const [liveResult, backtestResult] = await Promise.allSettled([
        getQoinTradingSessions(),
        getQoinBacktestSessions(),
      ]);
      if (!active) return;
      if (liveResult.status === "fulfilled") setLiveSessions(liveResult.value.items || []);
      if (backtestResult.status === "fulfilled") setHeaderBacktestSessions(backtestResult.value.items || []);
    };
    void refresh();
    const poll = window.setInterval(() => { void refresh(); }, 5_000);
    return () => { active = false; window.clearInterval(poll); };
  }, [qoinUser?.uid]);
  const liveSession = liveSessions[0] ?? null;
  const liveIsActive = liveSession?.desired_state === "running"
    && liveSession?.status !== "error" && liveSession?.status !== "failed";
  const liveStatusColor = liveSession?.status === "error" || liveSession?.status === "emergency_stopped" || liveSession?.last_error
    ? "#ef4444"
    : ["starting", "stopping", "pausing"].includes(liveSession?.status || "")
      ? "#f59e0b"
      : liveIsActive && liveSession?.status === "running" ? "#22c55e" : "#737b86";
  const activeHeaderBacktests = headerBacktestSessions.filter(session =>
    ["queued", "running", "recovering"].includes(session.status));
  const latestHeaderBacktest = headerBacktestSessions[0] ?? null;
  const backtestStatusColor = activeHeaderBacktests.some(session => session.status === "running")
    ? "#3b82f6"
    : activeHeaderBacktests.length ? "#f59e0b"
      : latestHeaderBacktest?.status === "failed" ? "#ef4444" : "#737b86";
  const scannerStatusColor = scannerSnapshot?.status === "stale" || (scannerSnapshot?.status as string | undefined) === "error"
    ? "#ef4444"
    : ["requested", "stop_requested"].includes(scannerSnapshot?.status || "")
      ? "#f59e0b"
      : scannerSnapshot?.desired_state === "running"
        && ["scanning", "running"].includes(scannerSnapshot?.status || "") ? "#22c55e" : "#737b86";
  const liveConnectedAccountCount = headerBrokerAccounts.filter(account =>
    purposeSelections.live_trading.includes(account.broker_id + ":" + account.account_id)
      && account.status === "active" && account.account_verified === true
      && account.provider_account_healthy === true && account.trading_enabled === true
  ).length;
  const scannerInstrumentCount = scannerSnapshot?.instruments_observed ?? 0;
  const scannerConnectedBrokerCount = headerBrokerAccounts.filter(account =>
    account.status === "active" && account.account_verified === true && account.provider_account_healthy === true
  ).length;
  const backtestSessionCount = activeHeaderBacktests.length;
  const backtestDetailSession = (activeHeaderBacktests[0] ?? latestHeaderBacktest) as unknown as Record<string, unknown> | null;
  const backtestDetailResult = backtestDetailSession?.latest_result && typeof backtestDetailSession.latest_result === "object"
    ? backtestDetailSession.latest_result as Record<string, unknown> : null;
  const backtestDetailInstruments = Array.isArray(backtestDetailResult?.instrument_results)
    ? backtestDetailResult.instrument_results.filter((item): item is Record<string, unknown> => Boolean(item && typeof item === "object"))
    : [];
  const backtestSelectedSymbols = Array.isArray(backtestDetailSession?.selected_instruments)
    ? backtestDetailSession.selected_instruments.filter((item): item is string => typeof item === "string") : [];
  const backtestCheckpointIndex = typeof backtestDetailSession?.checkpoint_index === "number" ? backtestDetailSession.checkpoint_index : 0;
  const backtestCheckpointCount = typeof backtestDetailSession?.checkpoint_count === "number" ? backtestDetailSession.checkpoint_count : 0;
  const backtestProgress = backtestCheckpointCount > 0 ? Math.min(100, backtestCheckpointIndex / backtestCheckpointCount * 100) : 0;
  const backtestPassedCount = backtestDetailInstruments.filter(item => item.status === "evaluated").length;
  const backtestFailedCount = backtestDetailInstruments.filter(item => item.status === "failed").length;
  const backtestTestedCount = backtestPassedCount + backtestFailedCount;
  const backtestCurrentInstrument = typeof backtestDetailSession?.current_instrument === "string"
    ? backtestDetailSession.current_instrument
    : String(backtestDetailInstruments.at(-1)?.symbol ?? backtestSelectedSymbols[0] ?? "—");
  const backtestStartedAt = typeof backtestDetailSession?.started_at_ms === "number" ? backtestDetailSession.started_at_ms : 0;
  const backtestElapsed = backtestStartedAt > 0 ? Math.max(0, Date.now() - backtestStartedAt) : 0;
  const formatBacktestTime = (value: unknown) => typeof value === "number" && Number.isFinite(value)
    ? new Date(value).toLocaleString() : "—";
  const formatBacktestMetric = (value: unknown, suffix = "") => typeof value === "number" && Number.isFinite(value)
    ? value.toFixed(2) + suffix : "—";
  useEffect(() => {
    setValidatedOpportunities([]);
    if (!qoinUser) return;
    let active = true;
    const refresh = async () => {
      try {
        const result = await getQoinValidatedOpportunities();
        if (active) setValidatedOpportunities(result.items);
      } catch {
        if (active) setValidatedOpportunities([]);
      }
    };
    void refresh();
    const poll = window.setInterval(() => { void refresh(); }, 15_000);
    return () => { active = false; window.clearInterval(poll); };
  }, [qoinUser?.uid]);
  useEffect(() => {
    if (!qoinUser) { setNotifications([]); return; }
    let active = true;
    void getQoinNotifications().then((result) => {
      if (active) setNotifications(result.notifications);
    }).catch(() => { /* Keep the live local notification stream available during API outages. */ });
    return () => { active = false; };
  }, [qoinUser?.uid]);
  useEffect(() => {
    if (!qoinUser) { setNotificationPreferences(null); setNotificationPreferencesStatus("Sign in to manage alert preferences."); return; }
    let active = true;
    setNotificationPreferencesStatus("Loading preferences…");
    void getQoinNotificationPreferences().then((preferences) => {
      if (!active) return;
      setNotificationPreferences(preferences);
      setNotificationPreferencesStatus("Preferences synced to your Qoin account.");
    }).catch(() => {
      if (active) setNotificationPreferencesStatus("Notification preferences are unavailable right now.");
    });
    return () => { active = false; };
  }, [qoinUser?.uid]);
  async function changeNotificationPreference(key: keyof QoinNotificationPreferences, checked: boolean) {
    if (!notificationPreferences) return;
    const previous = notificationPreferences;
    const next = { ...previous, [key]: checked };
    setNotificationPreferences(next);
    setNotificationPreferencesStatus("Saving preferences…");
    try {
      await updateQoinNotificationPreferences(next);
      setNotificationPreferencesStatus("Preferences saved to your Qoin account.");
    } catch (error) {
      setNotificationPreferences(previous);
      setNotificationPreferencesStatus(error instanceof Error ? error.message : "Could not save preferences. Try again.");
    }
  }

  function cancelAuthenticationPrompt() { if (authBusy) return; setAuthPromptOpen(false); pendingAlgorithmRef.current = null; pendingAccountPageRef.current = null; pendingPaymentModeRef.current = "deposit"; }
  function requireAuthentication(reason = "Sign in to access this private Qoin feature.") { setAccountOpen(false); setAuthError(""); setAuthPromptReason(reason); setAuthPromptOpen(true); }
  function openAccountPage(page: "profile" | "notifications" | "payments" | "settings", paymentMode: "deposit" | "withdraw" = "deposit") {
    if (!qoinUser && page !== "profile") { pendingAccountPageRef.current = page; pendingPaymentModeRef.current = paymentMode; requireAuthentication(page === "payments" ? "Sign in to manage your Qoin wallet." : page === "settings" ? "Sign in to manage your trading settings." : "Sign in to view private research notifications."); return; }
    if (page === "payments") setPaymentInitialMode(paymentMode);
    setAccountPage(page); setAccountOpen(false); setProfileOpen(false); setNotificationsOpen(false);
    if (page === "settings") {
      setTradingPreferencesStatus("Loading your saved trading settings and authorized subaccounts…");
      void Promise.all([
        getQoinTradingPreferences(),
        getQoinBrokerAccounts(),
        getQoinBrokerAccountPurposeSelections(),
      ]).then(([saved, brokerResult, purposeResult]) => {
        const eligibleAccounts = brokerResult.items.filter(account =>
          account.account_type === "live" && account.status === "active"
          && account.trading_enabled === true && account.account_verified === true
          && account.provider_account_healthy === true
        );
        setHeaderBrokerAccounts(brokerResult.items);
        setPurposeSelections(current => {
          const next = { ...current };
          for (const item of purposeResult.items) next[item.purpose] = item.accounts.map(account => account.broker_id + ":" + account.account_id);
          return next;
        });
        const eligibleKeys = new Set(eligibleAccounts.map(account => account.broker_id + ":" + account.account_id));
        const liveSelection = purposeResult.items.find(item => item.purpose === "live_trading");
        const selectedAccounts = (liveSelection?.accounts ?? [])
          .map(account => account.broker_id + ":" + account.account_id)
          .filter(key => eligibleKeys.has(key));
        setTradingPreferences({
          ...saved,
          selected_broker_ids: Array.from(new Set(selectedAccounts.map(key => key.split(":", 1)[0]))),
          selected_account_ids: selectedAccounts,
        });
        setTradingPreferencesStatus("Settings loaded from the dedicated live_trading account selection. No account is selected by default.");
      }).catch((error: unknown) => setTradingPreferencesStatus(error instanceof Error ? error.message : "Trading settings could not be loaded."));
    }
  }
  function rememberCardMode(symbol: string, mode: InstrumentMode) {
    const next = { ...cardModesRef.current, [symbol]: mode };
    cardModesRef.current = next;
    setCardModeBySymbol(next);
    try { window.localStorage.setItem("qoin:archive-card-modes", JSON.stringify(next)); } catch { /* storage may be unavailable */ }
  }
  function navigateToInstrument(item: Instrument, mode: InstrumentMode) {
    const path = instrumentRoute(item, mode);
    window.history.pushState({ qoinInstrument: item.symbol, mode }, "", path);
    setRoutePath(path);
    setSelected(item);
    setMechanicsTab("vector");
    rememberCardMode(item.symbol, mode);
  }
  function closeInstrument() {
    setHistoricalMechanicsFrames(null);
    if (window.location.pathname.startsWith("/app/instrument/")) {
      window.history.replaceState({}, "", "/app");
      setRoutePath("/app");
    }
    setSelected(null);
  }
  async function selectCardAlgorithm(item: Instrument, algorithmId: string) {
    if(!qoinUser){pendingAlgorithmRef.current={symbol:item.symbol,algorithmId};requireAuthentication("Sign in to save this research approach as your personal default.");return;}
    const manifest=catalogue?.algorithms.find((candidate)=>candidate.algorithm_id===algorithmId&&candidate.status==="active");
    if(!manifest)return;
    const previous=algorithmBySymbol[item.engineSymbol]||"qoin-vector-baseline";
    setAlgorithmBySymbol((current)=>({...current,[item.engineSymbol]:algorithmId}));
    try{
      await saveQoinAlgorithmSelection({symbol:item.engineSymbol,algorithm_id:manifest.algorithm_id,version:manifest.version});
      const decision=await getQoinAlgorithmDecision(item.engineSymbol);
      setAlgorithmDecisions((current)=>({...current,[item.engineSymbol.toUpperCase()]:decision}));
      if(selected?.symbol===item.symbol&&!selected.signalSnapshotId){setVector(decision);setMechanicsTab("vector");}
    }catch(error){
      setAlgorithmBySymbol((current)=>({...current,[item.engineSymbol]:previous}));
      setAuthError(error instanceof Error?error.message:"Algorithm selection could not be saved.");
    }
  }
  useEffect(() => {
    if (!qoinUser || !pendingAlgorithmRef.current) return;
    const pending = pendingAlgorithmRef.current;
    const item = instruments.find((candidate) => candidate.symbol === pending.symbol);
    const algorithmReady = catalogue?.algorithms.some((candidate) => candidate.algorithm_id === pending.algorithmId && candidate.status === "active");
    if (!item || !algorithmReady) return;
    pendingAlgorithmRef.current = null;
    void selectCardAlgorithm(item, pending.algorithmId);
  }, [qoinUser?.uid, instruments, catalogue?.algorithms]);

  function openInstrument(item: Instrument) {
    setHistoricalMechanicsFrames(null);
    setMechanicsTab("vector");
    // Desktop web and Tauri keep Archive and Mechanics side-by-side; selecting a
    // card updates the dock instead of navigating to a separate mechanics page.
    if (window.matchMedia("(min-width: 1100px)").matches) {
      setSelected(item);
      rememberCardMode(item.symbol, "live");
      return;
    }
    navigateToInstrument(item, "live");
  }

  function switchInstrumentMode(item: Instrument, mode: InstrumentMode) {
    rememberCardMode(item.symbol, mode);
    if (window.matchMedia("(min-width: 1100px)").matches) {
      setSelected(item);
      if (mode === "live") setHistoricalMechanicsFrames(null);
      return;
    }
    const path = instrumentRoute(item, mode);
    window.history.pushState({ qoinInstrument: item.symbol, mode }, "", path);
    setRoutePath(path);
  }
  useEffect(() => {
    const onPopState = () => setRoutePath(window.location.pathname);
    window.addEventListener("popstate", onPopState);
    return () => window.removeEventListener("popstate", onPopState);
  }, []);
  useEffect(() => {
    const match = routePath.match(/^\/app\/instrument\/([^/]+)\/(vector|backtest)\/?$/);
    if (!match) {
      if (!routePath.startsWith("/app/instrument/")) setSelected(null);
      return;
    }
    const slug = decodeURIComponent(match[1]).toUpperCase();
    const item = instruments.find((candidate) => instrumentSlug(candidate.symbol) === slug) || exploreStocks.find((candidate) => instrumentSlug(candidate.symbol) === slug);
    if (!item) return;
    const mode: InstrumentMode = match[2] === "backtest" ? "backtest" : "live";
    rememberCardMode(item.symbol, mode);
    setSelected((current) => current?.symbol === item.symbol ? current : item);
  }, [routePath, instruments, exploreStocks, qoinUser]);
  async function requestEmailVerificationCode() {
    setAuthError("");
    setAuthBusy(true);
    try {
      await requestQoinEmailCode(authEmail);
      setAuthCodeSent(true);
      setAuthCode("");
    } catch (error) {
      setAuthError(error instanceof Error ? error.message : "Could not send the verification code.");
    } finally {
      setAuthBusy(false);
    }
  }
  async function verifyEmailCode() {
    setAuthError("");
    setAuthBusy(true);
    try {
      await verifyQoinEmailCode(authEmail, authCode);
      setAccountOpen(false);
      setAuthPromptOpen(false);
      setAuthCodeSent(false);
      setAuthCode("");
    } catch (error) {
      setAuthError(error instanceof Error ? error.message : "Email verification failed.");
    } finally {
      setAuthBusy(false);
    }
  }
  async function continueWithGoogle() {
    setAuthError("");
    setAuthBusy(true);
    try {
      await signInWithGoogle();
      setAccountOpen(false);
      setAuthPromptOpen(false);
    } catch (error) {
      setAuthError(error instanceof Error ? error.message : "Google sign-in could not be completed.");
    } finally {
      setAuthBusy(false);
    }
  }
  const unreadNotifications = notifications.filter((item) => !item.read).length;

  function addNotification(notification: QoinNotification) {
    setNotifications((current) => current.some((item) => item.id === notification.id) ? current : [notification, ...current].slice(0, 100));
    void recordQoinNotification({
      event_id: notification.id,
      symbol: notification.symbol,
      title: notification.title,
      body: notification.body,
      kind: notification.kind,
      details: notification.details,
    }).then((stored) => {
      setNotifications((current) => current.map((item) => item.id === notification.id ? { ...item, id: stored.id } : item));
    }).catch(() => { /* Local alert remains visible if the notification service is unavailable. */ });
    if (typeof window !== "undefined" && "Notification" in window && Notification.permission === "granted") {
      try { new Notification(notification.title, { body: notification.body, tag: notification.id }); } catch { /* browser policy */ }
    }
  }

  useEffect(() => { let active = true; getQoinAlgorithmCatalogue().then((data) => { if (active) { setCatalogue(data); setCatalogueStatus("loaded"); } }).catch(() => { if (active) setCatalogueStatus("unavailable"); }); return () => { active = false; }; }, []);
  useEffect(() => {
    let active=true;
    if(!qoinUser){setAlgorithmBySymbol({});setAlgorithmDecisions({});return;}
    setAlgorithmBySymbol({});setAlgorithmDecisions({});
    getQoinAlgorithmSelections().then(({items})=>{if(active)setAlgorithmBySymbol(Object.fromEntries(items.map((item)=>[item.symbol,item.algorithm_id==="qoin-flow-momentum"||item.algorithm_id==="qoin-measure-ledger-v2"?"qoin-vector-baseline":item.algorithm_id])));})
      .catch((error:unknown)=>{if(active)setAuthError(error instanceof Error?error.message:"Could not load algorithm selections.");});
    return()=>{active=false;};
  },[qoinUser?.uid]);
  useEffect(()=>{
    if(!qoinUser||!instruments.length){setAlgorithmDecisions({});return;}
    let active=true;
    const load=()=>{void Promise.all(instruments.map(async(item)=>{
      try{return [item.engineSymbol.toUpperCase(),await getQoinAlgorithmDecision(item.engineSymbol)] as const;}
      catch{return null;}
    })).then((results)=>{if(active)setAlgorithmDecisions((current)=>({...current,...Object.fromEntries(results.filter((entry):entry is NonNullable<typeof entry>=>entry!==null))}));});};
    load();const timer=window.setInterval(load,10000);
    return()=>{active=false;window.clearInterval(timer);};
  },[qoinUser?.uid,instruments,algorithmBySymbol]);
  useEffect(() => {
    let active = true;
    let loading = false;
    const loadPublicRegistries = async () => {
      if (loading) return;
      loading = true;
      setRegistryLoading(true);
      const [allResult, stocksResult] = await Promise.allSettled([
        getQoinInstruments(),
        getQoinStocksInstruments(),
      ]);
      if (!active) { loading = false; return; }
      const errors: string[] = [];
      const colors = ["#848E9C", "#F0B90B", "#F0B90B", "#848E9C", "#F0B90B", "#B7BDC6"];
      const canonicalItems = allResult.status === "fulfilled" && Array.isArray(allResult.value.items)
        ? allResult.value.items.filter((item) => typeof item.venue_id === "string" && item.venue_id.trim().length > 0)
        : [];
      if (allResult.status === "rejected") errors.push("All-market registry: " + (allResult.reason instanceof Error ? allResult.reason.message : "request failed"));
      const canonical: Instrument[] = canonicalItems.map((item, index) => ({
        symbol: item.symbol, engineSymbol: item.engine_symbol, name: item.name,
        market: item.asset_class, description: item.description, venue: item.venue, engineVenue: item.venue_id,
        provider: item.provider, providerStatus: item.provider_status, quoteCurrency: item.quote_currency || undefined,
        underlying: item.underlying, expiryTsMs: item.expiry_ts_ms, strikePrice: item.strike_price,
        optionRight: item.option_right, contractType: item.contract_type,
        archived: false, color: colors[index % colors.length], demo: false,
      }));
      let equities: Instrument[] = [];
      if (stocksResult.status === "fulfilled" && Array.isArray(stocksResult.value.items)) {
        equities = stocksResult.value.items
          .filter((item) => item.asset_class === "Equities" && typeof item.venue_id === "string" && item.venue_id.trim().length > 0)
          .map((item, index): Instrument => ({
            symbol: item.symbol, engineSymbol: item.engine_symbol, name: item.name, market: item.asset_class,
            description: item.description || "Canonical stock exchange instrument.", venue: item.venue,
            engineVenue: item.venue_id, provider: item.provider, providerStatus: item.provider_status,
            quoteCurrency: item.quote_currency, archived: false,
            color: ["#F0B90B", "#848E9C", "#F8D12F", "#B7BDC6"][index % 4], demo: false,
          }));
      } else {
        errors.push("Stocks registry: " + (stocksResult.status === "rejected" ? (stocksResult.reason instanceof Error ? stocksResult.reason.message : "request failed") : "invalid response"));
        equities = canonical.filter((item) => item.market === "Equities");
      }
      if (allResult.status === "fulfilled" || stocksResult.status === "fulfilled") {
        const merged = new Map<string, Instrument>();
        [...canonical, ...equities].forEach((item) => merged.set(item.engineVenue + ":" + item.engineSymbol, item));
        setInstruments((current) => [
          ...current.filter((item) => item.engineVenue === "exness"),
          ...merged.values(),
        ]);
      }
      setStockRegistrySymbols(equities.map((item) => item.engineSymbol.toUpperCase()));
      setRegistryError(errors.join(" · "));
      setRegistryLoading(false);
      loading = false;
    };
    void loadPublicRegistries();
    const timer = window.setInterval(() => { void loadPublicRegistries(); }, 60000);
    return () => { active = false; window.clearInterval(timer); };
  }, []);
  useEffect(() => {
    if (!qoinUser) {
      setInstruments((current) => current.filter((item) => item.providerStatus !== "Connected account instrument"));
      return;
    }
    let active = true;
    void (async () => {
      try {
        const { items } = await getQoinBrokerAccounts();
        const accounts = items.filter(account => account.status === "active"
          && account.account_verified === true && account.provider_account_healthy === true
          && marketDataAccountKeys.includes(account.broker_id+":"+account.account_id)).slice(0, 12);
        const inventories = await Promise.all(accounts.map(async account => {
          try {
            const result = await getQoinBrokerAccountInstruments(account.broker_id, account.account_id);
            return { account, instruments: result.instruments };
          } catch {
            // Unsupported providers fail independently; one adapter cannot hide another provider's inventory.
            return { account, instruments: [] as string[] };
          }
        }));
        if (!active) return;
        const colors = ["#F0B90B", "#F8D12F", "#F0B90B", "#848E9C", "#B7BDC6"];
        const mapped: Instrument[] = [];
        const seen = new Set<string>();
        for (const inventory of inventories) {
          const providerLabel = inventory.account.broker_id.replaceAll("_", " ").toUpperCase();
          for (const rawInstrument of [...new Set(inventory.instruments)].slice(0, 120)) {
            const normalized = rawInstrument.trim().toUpperCase();
            const market = classifyInstrument(normalized);
            if (!market) continue;
            const identity = inventory.account.broker_id + ":" + normalized;
            if (seen.has(identity)) continue;
            seen.add(identity);
            const engineSymbol = normalized + "_" + inventory.account.broker_id.toUpperCase();
            const quoteCurrency = market === "FX" || market === "Crypto"
              ? (normalized.endsWith("USDT") ? "USDT" : normalized.slice(-3))
              : market === "Equities" ? "USD" : undefined;
            mapped.push({
              symbol: engineSymbol,
              engineSymbol,
              name: normalized,
              market,
              description: providerLabel + " account instrument · provider-discovered market",
              venue: providerLabel,
              engineVenue: inventory.account.broker_id,
              provider: inventory.account.broker_id,
              providerStatus: "Connected account instrument",
              quoteCurrency,
              archived: false,
              color: colors[mapped.length % colors.length],
              demo: inventory.account.account_type !== "live",
            });
          }
        }
        setInstruments((current) => [
          ...current.filter((item) => item.providerStatus !== "Connected account instrument"),
          ...mapped,
        ]);
      } catch {
        // Keep canonical instruments available if provider inventory discovery is unavailable.
      }
    })();
    return () => { active = false; };
  }, [qoinUser?.uid, marketDataAccountKeys]);

  useEffect(() => {
    if(selected) setMechanicsTab("vector");
  },[selected?.engineSymbol,selectedAlgorithmId]);

  useEffect(() => {
    if (!selected) {
      setVector(null);
      setVectorError("");
      return;
    }
    if (selected.savedDecision) {
      setVector(selected.savedDecision);
      setVectorError("");
      setVectorLoading(false);
      return;
    }
    let current = true;
    setVector(null);
    setVectorError("");
    setVectorLoading(true);
    (qoinUser ? getQoinAlgorithmDecision(selected.engineSymbol, selected.engineVenue) : getInstrumentVector(selected.engineSymbol, selected.engineVenue)).then((result) => {
      if (!current) return;
      if (result.action || result.decision_vector) {
        setVector(result);
        setLiveBySymbol((current) => ({ ...current, [selected.engineSymbol.toUpperCase()]: { ...current[selected.engineSymbol.toUpperCase()], decision: result } }));
      } else {
        setVectorError(result.reason || "No persisted engine vector exists for this instrument yet.");
      }
    }).catch(() => {
      if (current) setVectorError("Research data is temporarily unavailable. Please try again.");
    }).finally(() => {
      if (current) setVectorLoading(false);
    });
    return () => { current = false; };
  }, [selected?.engineSymbol, selected?.signalSnapshotId, selectedAlgorithmId, qoinUser?.uid]);


  useEffect(() => {
    if (!selected) { setVectorHistory([]); setRawEvents([]); setMarketState(null); setLastEvent(null); return; }
    let active = true;
    setVectorHistory([]);
    setRawEvents([]);
    getQoinMarketState(selected.engineSymbol, selected.engineVenue)
      .then(state => { if(active)setMarketState(state); })
      .catch(() => undefined);
    getInstrumentVectorHistory(selected.engineSymbol, 500, selected.engineVenue)
      .then(result => { if(active)setVectorHistory(result.items); })
      .catch(() => undefined);
    return () => { active = false; };
  }, [selected?.engineSymbol, selectedAlgorithmId]);

  useEffect(() => {
    if (!marketScanning) { setStreamStatus("stopped"); return; }
    const symbols = Array.from(new Set([...instruments.map(item => item.engineSymbol), ...(selected?.engineSymbol ? [selected.engineSymbol] : [])]));
    if (!symbols.length) return;
    let active = true;
    const unsubscribe = subscribeQoinStream(symbols, (update) => {
      if (!active) return;
      if (update.type === "market.update" && update.symbol) {
        const symbol = update.symbol.toUpperCase();
        if (update.decision?.action) {
          const action = update.decision.action.toUpperCase();
          const previous = previousActionRef.current[symbol];
          if ((action === "BUY" || action === "SELL") && previous !== action) {
            addNotification({ id: "decision-" + symbol + "-" + action + "-" + (update.server_ts_ms || Date.now()), symbol, title: symbol + " state-paced decision: " + action, body: (update.decision.reason || "The state-paced decision changed.") + " Magnitude " + (update.decision.magnitude ?? 0).toFixed(3) + ". No broker order was submitted; execution remains separately gated.", kind: "signal", createdAt: update.server_ts_ms || Date.now(), read: false, details: JSON.stringify(update.decision, null, 2) });
          }
          previousActionRef.current[symbol] = action;
        }
        if (update.event && (update.event.event_type === "liquidation" || update.event.liquidation_side)) {
          const eventId = update.event.event_id || symbol + "-" + (update.event.ts_ms || update.server_ts_ms || Date.now());
          if (!notifiedEventIdsRef.current.has(eventId)) {
            notifiedEventIdsRef.current.add(eventId);
            addNotification({ id: "liquidation-" + eventId, symbol, title: symbol + " liquidation event", body: "Liquidation side: " + (update.event.liquidation_side || update.event.side || "not supplied") + ". Price: " + (update.event.price ?? "not supplied") + ".", kind: "liquidation", createdAt: update.event.ts_ms || update.server_ts_ms || Date.now(), read: false, details: JSON.stringify(update.event, null, 2) });
          }
        }
        setLiveBySymbol(current => ({ ...current, [symbol]: { state: update.state, decision: update.decision, event: update.event, updatedAtMs: update.server_ts_ms || Date.now() } }));
        if (selected?.engineSymbol.toUpperCase() === symbol) {
          if (update.state) setMarketState(update.state);
          if (update.event) {
            setLastEvent(update.event);
            setRawEvents(current => [{
              ...update.event,
              event_id: update.event?.event_id || String(update.server_ts_ms || Date.now()),
              venue: update.event?.venue || "stream", symbol,
              event_type: update.event?.event_type || "unknown",
              ts_ms: update.event?.ts_ms || update.server_ts_ms || Date.now(),
            } as QoinMarketEvent, ...current].slice(0, 1000));
          }
          if (update.decision && selectedAlgorithmId === "qoin-vector-baseline" && !selected.signalSnapshotId) {
            setVector(update.decision);
            setVectorHistory(current => [...current.slice(-499), {
              symbol: update.decision!.symbol, decision_vector: update.decision!.decision_vector || [0, 0],
              magnitude: update.decision!.magnitude || 0, angle_radians: update.decision!.angle_radians || 0,
              action: update.decision!.action || "wait", strategy_version: update.decision!.strategy_version,
              stored_at: new Date(update.server_ts_ms || Date.now()).toISOString(),
            }]);
          }
        }
      }
      if (update.type === "stream.gap") {
        setStreamStatus("gap — resynchronizing state-paced snapshots");
        if (selected) {
          void Promise.all([
            getQoinAlgorithmDecision(selected.engineSymbol, selected.engineVenue),
            getInstrumentVectorHistory(selected.engineSymbol, 500, selected.engineVenue),
            getQoinMarketState(selected.engineSymbol, selected.engineVenue),
          ]).then(([decision, history, state]) => {
            if (!active) return;
            if (!selected.signalSnapshotId && (decision.action || decision.decision_vector)) setVector(decision);
            setVectorHistory(history.items);
            setMarketState(state);
          }).catch(() => {
            if (active) setVectorError("State-paced snapshot resynchronization failed. Please retry.");
          });
        }
      }
    }, setStreamStatus);
    return () => { active = false; unsubscribe(); };
  }, [marketScanning, instruments, selected?.engineSymbol, selectedAlgorithmId]);

  useEffect(() => {
    const current = selected ? liveBySymbol[selected.engineSymbol.toUpperCase()] : undefined;
    setMarketState(current?.state || null);
    setLastEvent(current?.event || null);
  }, [selected?.engineSymbol, liveBySymbol]);

  const archived = useMemo(() => {
    const validated = validatedOpportunities.map((opportunity) => {
      const instrument = instruments.find((item) =>
        item.engineVenue === opportunity.venue_id
        && item.engineSymbol.toUpperCase() === opportunity.native_symbol.toUpperCase()
      );
      const detail = `Validated ${opportunity.decision} · gross ${opportunity.gross_edge_bps.toFixed(2)} bps · spread ${opportunity.spread_cost_bps.toFixed(2)} · commission ${opportunity.commission_cost_bps.toFixed(2)} · slippage ${opportunity.slippage_cost_bps.toFixed(2)} · net ${opportunity.net_edge_bps.toFixed(2)} bps.`;
      if (instrument) return {
        ...instrument,
        archived: true,
        description: detail,
        validatedDecision: opportunity.decision,
        validatedNetEdgeBps: opportunity.net_edge_bps,
        signalSnapshotId: opportunity.signal_snapshot_id,
        savedDecision: opportunity.saved_decision,
        validationEvidenceId: opportunity.validation_evidence_id,
        validationEvidenceObservedAtMs: opportunity.validation_evidence_observed_at_ms,
        validationEvidenceExpiresAtMs: opportunity.validation_evidence_expires_at_ms,
        portfolioRiskSnapshotId: opportunity.portfolio_risk_snapshot_id,
      };
      return {
        symbol: opportunity.native_symbol,
        name: opportunity.native_symbol,
        market: (opportunity.market_class || "Unknown") as QoinInstrument["asset_class"],
        engineSymbol: opportunity.native_symbol,
        description: detail,
        venue: opportunity.venue_id,
        engineVenue: opportunity.venue_id,
        provider: opportunity.venue_id,
        providerStatus: "Validated scanner opportunity",
        archived: true,
        color: "#F0B90B",
        demo: false,
        validatedDecision: opportunity.decision,
        validatedNetEdgeBps: opportunity.net_edge_bps,
        signalSnapshotId: opportunity.signal_snapshot_id,
        savedDecision: opportunity.saved_decision,
        validationEvidenceId: opportunity.validation_evidence_id,
        validationEvidenceObservedAtMs: opportunity.validation_evidence_observed_at_ms,
        validationEvidenceExpiresAtMs: opportunity.validation_evidence_expires_at_ms,
        portfolioRiskSnapshotId: opportunity.portfolio_risk_snapshot_id,
      } satisfies Instrument;
    });
    // The guest Archive is the public instrument catalogue, never a fabricated
    // sample watchlist. Overlay validated opportunities when they are available.
    const publicArchive = instruments
      .filter((item) => !item.demo)
      .map((item) => ({ ...item, archived: true }));
    const merged = new Map<string, Instrument>();
    publicArchive.forEach((item) => merged.set(item.engineVenue + ":" + item.engineSymbol.toUpperCase(), item));
    validated.forEach((item) => merged.set(item.engineVenue + ":" + item.engineSymbol.toUpperCase(), item));
    return Array.from(merged.values());
  }, [instruments, validatedOpportunities]);
  const filteredArchived = useMemo(() => instrumentSearch.trim() ? archived.filter(searchMatches) : archived, [archived, instrumentSearch]);

  // Desktop always keeps the first visible Archive instrument loaded in Mechanics.
  // Preserve the user's selection while it remains in the filtered Archive list.
  useEffect(() => {
    if (!window.matchMedia("(min-width: 1100px)").matches) return;
    if (!filteredArchived.length) {
      setSelected(null);
      return;
    }
    if (!selected || !filteredArchived.some((item) => item.symbol === selected.symbol && item.engineVenue === selected.engineVenue)) {
      setHistoricalMechanicsFrames(null);
      setMechanicsTab("vector");
      setSelected(filteredArchived[0]);
    }
  }, [filteredArchived, selected?.symbol, selected?.engineVenue]);


  void CardContributionGraph;

  function openExploreComments(id:string,symbol:string,name:string){setCommentsTarget({id,symbol,name});setCommentDraft("")}
  function submitExploreComment(){if(!commentsTarget||!commentDraft.trim())return;const comment:ExploreComment={id:"comment-"+Date.now(),author:qoinUser?.displayName||qoinUser?.email?.split("@")[0]||"Guest",body:commentDraft.trim(),createdAt:Date.now()};setExploreSocial(current=>({...current,[commentsTarget.id]:{liked:current[commentsTarget.id]?.liked||false,likes:current[commentsTarget.id]?.likes||0,comments:[...(current[commentsTarget.id]?.comments||[]),comment]}}));setCommentDraft("")}
  function toggleExploreLike(id:string){setExploreSocial(current=>{const previous=current[id]||{liked:false,likes:0,comments:[]};const liked=!previous.liked;return {...current,[id]:{...previous,liked,likes:Math.max(0,previous.likes+(liked?1:-1))}}})}


  const isTauriDesktop = typeof window !== "undefined" && Boolean((window as Window & { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__);
  async function minimizeDesktopWindow() {
    const { getCurrentWindow } = await import("@tauri-apps/api/window");
    await getCurrentWindow().minimize();
  }
  async function toggleDesktopWindowSize() {
    const { getCurrentWindow } = await import("@tauri-apps/api/window");
    await getCurrentWindow().toggleMaximize();
  }
  async function closeDesktopWindow() {
    const { getCurrentWindow } = await import("@tauri-apps/api/window");
    await getCurrentWindow().close();
  }

  const startLiveFromHeader = async () => {
    if (!qoinUser) { requireAuthentication("Sign in before starting Live."); return; }
    setHeaderControlMessage("Checking connected broker accounts…");
    try {
      const [preferences, purposeResult, brokerResult] = await Promise.all([
        getQoinTradingPreferences(),
        getQoinBrokerAccountPurposeSelections(),
        getQoinBrokerAccounts(),
      ]);
      setHeaderBrokerAccounts(brokerResult.items);
      setPurposeSelections(current => {
        const next = { ...current };
        for (const item of purposeResult.items) next[item.purpose] = item.accounts.map(account => account.broker_id + ":" + account.account_id);
        return next;
      });
      const liveSelection = purposeResult.items.find(item => item.purpose === "live_trading");
      const healthyAccounts = (liveSelection?.accounts ?? []).filter(selectedAccount =>
        brokerResult.items.some(account =>
          account.broker_id === selectedAccount.broker_id
          && account.account_id === selectedAccount.account_id
          && account.account_type === "live" && account.status === "active"
          && account.account_verified === true && account.provider_account_healthy === true
          && account.trading_enabled === true
        )
      );
      if (!healthyAccounts.length) {
        setHeaderControlMessage("Connect a broker");
        return;
      }
      if (!preferences.selected_broker_ids.length || !preferences.selected_instruments.length) {
        setHeaderControlMessage("Choose brokers and instruments in Settings first.");
        return;
      }
      const response = await startQoinTradingSession({
        selected_broker_ids: preferences.selected_broker_ids,
        selected_instruments: preferences.selected_instruments,
        selected_account_ids: healthyAccounts.map(account => account.broker_id + ":" + account.account_id),
        scanner_instrument_scope: preferences.scanner_instrument_scope,
      });
      setLiveSessions([response.session]);
      setHeaderControlMessage("");
      void getQoinTradingSessions().then(value => setLiveSessions(value.items || [])).catch(() => undefined);
    } catch (error) {
      setHeaderControlMessage(error instanceof Error ? error.message : "Live could not be started.");
    }
  };

  const stopLiveFromHeader = async () => {
    try {
      await commandQoinTradingSession("stop");
      setHeaderControlMessage("");
      void getQoinTradingSessions().then(value => setLiveSessions(value.items || [])).catch(() => undefined);
    } catch (error) {
      setHeaderControlMessage(error instanceof Error ? error.message : "Live could not be stopped.");
    }
  };

  const clearLiveHoldTimers = () => {
    if (liveHoldTimerRef.current !== null) window.clearTimeout(liveHoldTimerRef.current);
    if (liveHoldProgressTimerRef.current !== null) window.clearInterval(liveHoldProgressTimerRef.current);
    liveHoldTimerRef.current = null;
    liveHoldProgressTimerRef.current = null;
    setLiveHoldProgress(0);
  };

  const handleLivePointerDown = (event: ReactPointerEvent<HTMLButtonElement>) => {
    event.preventDefault();
    setHeaderControlMessage("");
    liveHoldTriggeredRef.current = false;
    liveHoldWasStopRef.current = liveIsActive;
    if (liveIsActive) return;
    if (!qoinUser) { requireAuthentication("Sign in before starting Live."); return; }
    if (liveConnectedAccountCount === 0) {
      setHeaderControlMessage("Connect a broker");
      return;
    }
    liveHoldStartedAtRef.current = Date.now();
    liveHoldTimerRef.current = window.setTimeout(() => {
      liveHoldTriggeredRef.current = true;
      setLiveHoldProgress(1);
      void startLiveFromHeader();
    }, LIVE_HOLD_DURATION_MS);
    liveHoldProgressTimerRef.current = window.setInterval(() => {
      setLiveHoldProgress(Math.min(1, (Date.now() - liveHoldStartedAtRef.current) / LIVE_HOLD_DURATION_MS));
    }, 24);
  };

  const handleLivePointerUp = () => {
    const action = liveHoldReleaseAction(
      liveHoldWasStopRef.current,
      liveHoldTriggeredRef.current,
    );
    clearLiveHoldTimers();
    liveHoldWasStopRef.current = false;
    if (action === "stop") {
      void stopLiveFromHeader();
      return;
    }
    if (action === "cancel" && qoinUser && liveConnectedAccountCount > 0) {
      setHeaderControlMessage("Hold Live for 1.5 seconds to start.");
    }
  };

  const cancelLivePointerHold = () => {
    clearLiveHoldTimers();
    liveHoldWasStopRef.current = false;
    liveHoldTriggeredRef.current = false;
  };

  const toggleScannerFromHeader = async () => {
    if (!qoinUser) { requireAuthentication("Sign in before starting Scanner."); return; }
    setHeaderControlMessage("");
    if (scannerSnapshot?.desired_state !== "running" && scannerConnectedBrokerCount === 0) {
      setHeaderControlMessage("Connect a broker");
      return;
    }
    try {
      const next = scannerSnapshot?.desired_state === "running"
        ? await stopQoinScanner()
        : await startQoinScanner();
      setScannerSnapshot(next);
    } catch (error) {
      setHeaderControlMessage(error instanceof Error ? error.message : "Scanner could not be changed.");
    }
  };

  const handleBacktestPointerDown = (event: ReactPointerEvent<HTMLButtonElement>) => {
    backtestHoldTriggeredRef.current = false;
    backtestHoldWasRunningRef.current = activeHeaderBacktests.length > 0;
    if (!backtestHoldWasRunningRef.current) return;
    event.preventDefault();
    if (backtestHoldTimerRef.current !== null) window.clearTimeout(backtestHoldTimerRef.current);
    backtestHoldTimerRef.current = window.setTimeout(() => {
      backtestHoldTriggeredRef.current = true;
      setBacktestDetailsOpen(true);
    }, BACKTEST_HOLD_DURATION_MS);
  };

  const handleBacktestPointerUp = () => {
    if (backtestHoldTimerRef.current !== null) window.clearTimeout(backtestHoldTimerRef.current);
    backtestHoldTimerRef.current = null;
    const action = backtestHoldReleaseAction(backtestHoldWasRunningRef.current, backtestHoldTriggeredRef.current);
    if (action === "open") setBacktestDetailsOpen(true);
    backtestHoldWasRunningRef.current = false;
  };

  const cancelBacktestPointerHold = () => {
    if (backtestHoldTimerRef.current !== null) window.clearTimeout(backtestHoldTimerRef.current);
    backtestHoldTimerRef.current = null;
    backtestHoldWasRunningRef.current = false;
  };

  const toggleBacktestFromHeader = async () => {
    if (!qoinUser) { requireAuthentication("Sign in before starting Backtest."); return; }
    setHeaderControlMessage("");
    const activeSession = activeHeaderBacktests[0];
    if (activeSession) {
      try {
        await cancelQoinBacktestSession(activeSession.session_id);
        setHeaderControlMessage("Backtest stopping…");
      } catch (error) {
        setHeaderControlMessage(error instanceof Error ? error.message : "Backtest could not be stopped.");
      }
      return;
    }
    const item = selected;
    if (!item) {
      setHeaderControlMessage("Select an instrument before starting Backtest.");
      return;
    }
    try {
      const sourceProvider = historicalProviderId(item.provider, item.engineVenue);
      const [catalogue, brokerResult, purposeResult] = await Promise.all([
        getQoinHistoricalBacktestProviders(),
        getQoinBrokerAccounts(),
        getQoinBrokerAccountPurposeSelections(),
      ]);
      const providerInfo = catalogue.providers.find(candidate => candidate.id === sourceProvider);
      const adapter = resolveHistoricalBacktestAdapter(sourceProvider);
      const normalizedAssetClass = normalizeHistoricalAssetClass(item.market, sourceProvider);
      if (!providerInfo?.historical || !adapter || !normalizedAssetClass
        || !historicalProviderSupportsAssetClass(providerInfo, item.market, item.contractType)) {
        setHeaderControlMessage("This instrument has no verified historical backtest adapter.");
        return;
      }
      const providerSuffix = "_" + sourceProvider.toUpperCase();
      const instrument = item.engineSymbol.trim().toUpperCase().endsWith(providerSuffix)
        ? item.engineSymbol.trim().slice(0, -providerSuffix.length)
        : item.engineSymbol.trim();
      // Autonomous Backtest requires a connected, verified broker even when
      // the provider's historical endpoint is public. Account-backed providers
      // additionally require the explicit backtest_data purpose selection.
      const healthyProviderAccounts = brokerResult.items.filter(linked =>
        linked.broker_id === sourceProvider && linked.status === "active"
        && linked.account_verified === true && linked.provider_account_healthy === true
      );
      if (healthyProviderAccounts.length === 0) {
        setHeaderControlMessage("Connect a broker");
        return;
      }
      let accountId: string | undefined;
      if (providerInfo.requires_account) {
        const selection = purposeResult.items.find(candidate => candidate.purpose === "backtest_data");
        const chosen = selection?.accounts.find(account => account.broker_id === sourceProvider
          && healthyProviderAccounts.some(linked => linked.account_id === account.account_id));
        if (!chosen) {
          setHeaderControlMessage("Connect and select a backtest data account in Settings.");
          return;
        }
        accountId = chosen.account_id;
      } else {
        accountId = healthyProviderAccounts[0].account_id;
      }
      const brokerCatalogue = await getQoinBrokerAccountInstruments(sourceProvider, accountId);
      if (!Array.isArray(brokerCatalogue.instruments) || brokerCatalogue.instruments.length === 0) {
        setHeaderControlMessage("The connected broker returned no instruments for autonomous Backtest.");
        return;
      }
      const endMs = Date.now() - 5 * 60_000;
      const input: HistoricalBacktestInput = {
        providerId: sourceProvider,
        assetClass: normalizedAssetClass,
        instrument,
        accountId,
        fromMs: endMs - 30 * 24 * 60 * 60_000,
        toMs: endMs,
        maxEvents: providerInfo.max_events ?? 0,
        windowMinutes: 5,
        timeframe: "M1" as HistoricalBacktestTimeframe,
      };
      const sessionRequest = adapter.sessionRequest(input);
      // Run a bounded same-provider, same-asset-class universe as one autonomous
      // session. The backend serializes these symbols so every replay window has
      // an independent causal learner and no concurrent provider fan-out.
      // Use the broker's owner-scoped native instrument catalogue as the
      // source universe. The selected symbol remains first; provider replay
      // then validates historical availability symbol by symbol.
      const symbols = buildBacktestSymbolUniverse(instrument, brokerCatalogue.instruments);
      const multiSymbolRequest = { ...sessionRequest.request, symbols };
      delete (multiSymbolRequest as Record<string, unknown>).symbol;
      delete (multiSymbolRequest as Record<string, unknown>).instrument;
      const started = await startQoinBacktestSession(sessionRequest.provider, multiSymbolRequest, 60);
      setHeaderControlMessage("");
      const result = await getQoinBacktestSessions();
      setHeaderBacktestSessions(result.items || []);
      if (!result.items.some(session => session.session_id === started.session_id)) {
        setHeaderControlMessage("Backtest queued.");
      }
    } catch (error) {
      setHeaderControlMessage(error instanceof Error ? error.message : "Backtest could not be started.");
    }
  };

  return (
    <div
      className={"qoin-shell " + (selected ? "qoin-mechanics-active" : "") + (isTauriDesktop ? " qoin-tauri-shell" : "")}
      onClickCapture={(event) => {
        if (qoinUser || event.defaultPrevented) return;
        const target = event.target;
        if (!(target instanceof Element)) return;
        const button = target.closest("button");
        if (!button || button.disabled || button.closest(".auth-overlay")) return;
        event.preventDefault();
        event.stopPropagation();
        requireAuthentication("Sign in to continue with this Qoin action.");
      }}
    >
      {(isTauriDesktop || (typeof window !== "undefined" && window.matchMedia("(min-width: 651px)").matches) || (!selected && !accountPage)) && (
      <header className={"topbar " + (homeChromeVisible ? "home-chrome-visible" : "home-chrome-hidden")}>
        <div className="topbar-main-row">
          <a className="brand" href="/" aria-label="Qoin home">Qoin</a>
        <nav className="header-broker-access" aria-label={`Broker directory, ${BROKER_DIRECTORY_PREVIEW.length} providers`} style={{ position: "relative" }}>
          <span className="header-broker-count">BROKERS {BROKER_DIRECTORY_PREVIEW.length}</span>
          <div className="header-broker-names" role="list">
            {BROKER_DIRECTORY_PREVIEW.map((broker) => {
              const authenticated = authenticatedHeaderBrokerIds.has(broker.id.toLowerCase());
              const expanded = expandedHeaderBrokerId === broker.id;
              return <button type="button" role="listitem" key={broker.id}
                className={authenticated ? "is-authenticated" : "is-unauthenticated"}
                aria-label={broker.name + (authenticated ? ", connected" : ", connect account")}
                aria-expanded={expanded}
                onClick={() => {
                  if (authenticated) { setExpandedHeaderBrokerId(null); return; }
                  if (!qoinUser) { setAuthPromptReason("Sign in before connecting a broker account."); setAuthPromptOpen(true); return; }
                  setExpandedHeaderBrokerId(current => current === broker.id ? null : broker.id);
                }}
                title={authenticated ? broker.name + " · account connected" : broker.name + " · click to connect"}>
                {broker.name}
              </button>;
            })}
          </div>
          {expandedHeaderBrokerId ? <div className="qoin-header-broker-connect" style={{ position: "absolute", zIndex: 1200, top: "calc(100% + 12px)", left: 0, width: "min(390px, 90vw)", maxHeight: "min(75vh, 680px)", overflowY: "auto", padding: 14, background: "#181A20", border: "1px solid #2B3139", borderRadius: 12, boxShadow: "0 12px 36px rgba(0,0,0,.45)" }}>
            <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 12, marginBottom: 10 }}>
              <strong>{BROKER_DIRECTORY_PREVIEW.find(item => item.id === expandedHeaderBrokerId)?.name || expandedHeaderBrokerId} · Connect</strong>
              <button type="button" className="broker-select" onClick={() => setExpandedHeaderBrokerId(null)}>Close</button>
            </div>
            <BrokerCredentialConnect compact initialProviderId={expandedHeaderBrokerId} onConnected={() => {
              setExpandedHeaderBrokerId(null);
              void getQoinBrokerAccounts().then(result => setHeaderBrokerAccounts(result.items)).catch(() => undefined);
            }} />
          </div> : null}
        </nav>
          <div className="qoin-engine-controls" role="group" aria-label="Engine controls" style={{ display: "flex", alignItems: "center", gap: 6, flex: "0 0 auto" }}>
            <button
              type="button"
              className="qoin-engine-control"
              aria-label="Live"
              aria-pressed={liveIsActive}
              aria-disabled={!liveConnectedAccountCount && !liveIsActive}
              title={liveIsActive ? "Tap to stop Live; existing positions remain open" : liveConnectedAccountCount ? "Hold for 1.5 seconds to start Live" : "Connect a broker"}
              onPointerDown={handleLivePointerDown}
              onPointerUp={handleLivePointerUp}
              onPointerLeave={cancelLivePointerHold}
              onPointerCancel={cancelLivePointerHold}
              onContextMenu={event => event.preventDefault()}
              onClick={event => {
                if (event.detail !== 0) return;
                if (liveIsActive) void stopLiveFromHeader();
                else setHeaderControlMessage(liveConnectedAccountCount ? "Hold Live for 1.5 seconds to start." : "Connect a broker");
              }}
              style={{ position: "relative", display: "inline-flex", alignItems: "center", gap: 5, padding: "7px 9px", border: "1px solid #2B3139", borderRadius: 8, background: "#181A20", color: liveStatusColor, font: "inherit", fontSize: 12, fontWeight: 650, cursor: "pointer", touchAction: "none", whiteSpace: "nowrap" }}
            >
              {liveHoldProgress > 0 && !liveIsActive ? <svg aria-hidden="true" width="19" height="19" viewBox="0 0 20 20" style={{ position: "absolute", left: 5, top: "50%", transform: "translateY(-50%)", pointerEvents: "none" }}>
                <circle cx="10" cy="10" r="8" fill="none" stroke="#f0b90b" strokeWidth="2" strokeDasharray="50.27" strokeDashoffset={50.27 * (1 - liveHoldProgress)} transform="rotate(-90 10 10)" />
              </svg> : null}
              <span aria-hidden="true" style={{ width: 7, height: 7, borderRadius: "50%", background: liveStatusColor, display: "inline-block", flex: "0 0 auto", boxShadow: liveIsActive ? "0 0 7px " + liveStatusColor : "none" }} />
              <span>Live</span><small style={{ fontSize: 10, opacity: .8 }}>{liveConnectedAccountCount}</small>
            </button>
            <button type="button" className="qoin-engine-control" aria-label="Backtest" aria-pressed={activeHeaderBacktests.length > 0}
              title={activeHeaderBacktests.length ? "Tap to stop Backtest; hold to view simulated results" : "Tap to start Backtest for the selected instrument"}
              onPointerDown={handleBacktestPointerDown} onPointerUp={handleBacktestPointerUp}
              onPointerLeave={cancelBacktestPointerHold} onPointerCancel={cancelBacktestPointerHold}
              onContextMenu={event => event.preventDefault()}
              onClick={event => {
                if (event.detail !== 0 && backtestHoldTriggeredRef.current) {
                  backtestHoldTriggeredRef.current = false;
                  return;
                }
                void toggleBacktestFromHeader();
              }}
              style={{ display: "inline-flex", alignItems: "center", gap: 5, padding: "7px 9px", border: "1px solid #2B3139", borderRadius: 8, background: "#181A20", color: backtestStatusColor, font: "inherit", fontSize: 12, fontWeight: 650, cursor: "pointer", whiteSpace: "nowrap", touchAction: "pan-y" }}>
              <span aria-hidden="true" style={{ width: 7, height: 7, borderRadius: "50%", background: backtestStatusColor, display: "inline-block", flex: "0 0 auto" }} />
              <span>Backtest</span><small style={{ fontSize: 10, opacity: .8 }}>{backtestSessionCount}</small>
            </button>
            <button type="button" className="qoin-engine-control" aria-label="Scanner" aria-pressed={scannerSnapshot?.desired_state === "running"}
              title={scannerSnapshot?.desired_state === "running" ? "Tap to stop Scanner" : "Tap to start Scanner"}
              onClick={() => void toggleScannerFromHeader()}
              style={{ display: "inline-flex", alignItems: "center", gap: 5, padding: "7px 9px", border: "1px solid #2B3139", borderRadius: 8, background: "#181A20", color: scannerStatusColor, font: "inherit", fontSize: 12, fontWeight: 650, cursor: "pointer", whiteSpace: "nowrap" }}>
              <span aria-hidden="true" style={{ width: 7, height: 7, borderRadius: "50%", background: scannerStatusColor, display: "inline-block", flex: "0 0 auto" }} />
              <span>Scanner</span><small style={{ fontSize: 10, opacity: .8 }}>{scannerInstrumentCount}</small>
            </button>
            {headerControlMessage ? <span role="status" aria-live="polite" style={{ color: "#f59e0b", fontSize: 10, maxWidth: 190, whiteSpace: "normal" }}>{headerControlMessage}</span> : null}
            {backtestDetailsOpen ? <div role="dialog" aria-modal="true" aria-label="Simulated Backtest progress" style={{ position: "fixed", zIndex: 3000, top: "12vh", right: 18, width: "min(760px, calc(100vw - 36px))", maxHeight: "76vh", overflowY: "auto", padding: 18, background: "#181A20", border: "1px solid #2B3139", borderRadius: 14, boxShadow: "0 18px 60px rgba(0,0,0,.6)", color: "#EAECEF" }}>
              <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: 12 }}>
                <strong>SIMULATED · Autonomous Backtest</strong>
                <button type="button" className="broker-select" onClick={() => setBacktestDetailsOpen(false)}>Close</button>
              </div>
              {backtestDetailSession ? <>
                <p style={{ fontSize: 12, color: "#9AA4B2" }}>Session {String(backtestDetailSession.session_id ?? "—")} · {String(backtestDetailSession.status ?? "unknown")}</p>
                <div style={{ display: "grid", gridTemplateColumns: "repeat(3,minmax(0,1fr))", gap: 8, margin: "12px 0" }}>
                  <div><small>Current instrument</small><strong style={{ display: "block" }}>{backtestCurrentInstrument}</strong></div>
                  <div><small>Progress</small><strong style={{ display: "block" }}>{backtestCheckpointIndex}/{backtestCheckpointCount} checkpoints · {backtestProgress.toFixed(0)}%</strong></div>
                  <div><small>Elapsed</small><strong style={{ display: "block" }}>{Math.floor(backtestElapsed / 60_000)}m {Math.floor(backtestElapsed / 1_000) % 60}s</strong></div>
                  <div><small>Instruments tested</small><strong style={{ display: "block" }}>{backtestTestedCount}/{backtestSelectedSymbols.length || backtestDetailInstruments.length}</strong></div>
                  <div><small>Passed</small><strong style={{ display: "block" }}>{backtestPassedCount}</strong></div>
                  <div><small>Failed</small><strong style={{ display: "block" }}>{backtestFailedCount}</strong></div>
                </div>
                <div style={{ height: 5, background: "#2B3139", borderRadius: 5, overflow: "hidden" }}>
                  <div style={{ height: "100%", width: backtestProgress + "%", background: "#22c55e" }} />
                </div>
                {backtestDetailInstruments.length ? <div style={{ display: "grid", gap: 8, marginTop: 14 }}>
                  {backtestDetailInstruments.map((entry, index) => {
                    const symbol = String(entry.symbol ?? "Unknown instrument");
                    const result = entry.result && typeof entry.result === "object" ? entry.result as Record<string, unknown> : {};
                    const execution = result.execution && typeof result.execution === "object" ? result.execution as Record<string, unknown> : {};
                    const run = result.run && typeof result.run === "object" ? result.run as Record<string, unknown> : {};
                    const fills = Array.isArray(execution.fills) ? execution.fills as Array<Record<string, unknown>> : [];
                    const decisions = Array.isArray(result.decisions) ? result.decisions as Array<Record<string, unknown>> : [];
                    const latestDecision = decisions.at(-1);
                    const firstFill = fills[0];
                    const lastFill = fills.at(-1);
                    const side = String(latestDecision?.action ?? firstFill?.side ?? "—");
                    const status = String(entry.status ?? "unknown");
                    return <details key={symbol + ":" + index} style={{ border: "1px solid #2B3139", borderRadius: 9, padding: 10 }}>
                      <summary style={{ cursor: "pointer", display: "flex", justifyContent: "space-between", gap: 10 }}>
                        <strong>{symbol} · {side}</strong><span style={{ color: status === "failed" ? "#ef4444" : "#22c55e" }}>{status.toUpperCase()}</span>
                      </summary>
                      <div style={{ display: "grid", gridTemplateColumns: "repeat(2,minmax(0,1fr))", gap: 6, marginTop: 9, fontSize: 11 }}>
                        <span>Data period: {formatBacktestTime(run.from_ms)} – {formatBacktestTime(run.to_ms)}</span>
                        <span>Entry: {formatBacktestTime(firstFill?.ts_ms ?? firstFill?.timestamp_ms)}</span>
                        <span>Exit: {formatBacktestTime(lastFill?.ts_ms ?? lastFill?.timestamp_ms)}</span>
                        <span>Trades: {formatBacktestMetric(execution.trade_count)}</span>
                        <span>Win rate: {formatBacktestMetric(execution.win_rate, "%")}</span>
                        <span>Expectancy after costs: {formatBacktestMetric(execution.expectancy_after_costs)}</span>
                        <span>Probability: {formatBacktestMetric(execution.probability, "%")} · n={formatBacktestMetric(execution.sample_size)}</span>
                        <span>Max drawdown: {formatBacktestMetric(execution.max_drawdown_pct, "%")}</span>
                        <span>Net result: {formatBacktestMetric(execution.net_pnl)}</span>
                        <span>Fees / slippage: {formatBacktestMetric(execution.fees_paid)} / {formatBacktestMetric(execution.slippage_paid)}</span>
                      </div>
                      {entry.reason ? <p role="status" style={{ color: "#ef4444", fontSize: 11 }}>Reason: {String(entry.reason)}</p> : null}
                      <div style={{ marginTop: 8, fontSize: 11 }}>
                        <strong>SIMULATED trade list ({fills.length} retained fills)</strong>
                        {fills.length ? <ol>{fills.map((fill, fillIndex) => <li key={String(fill.fill_id ?? fill.execution_id ?? fillIndex)}>
                          {formatBacktestTime(fill.ts_ms ?? fill.timestamp_ms)} · {String(fill.side ?? fill.action ?? "fill")} · {String(fill.quantity ?? "—")} @ {String(fill.price ?? "—")}
                        </li>)}</ol> : <p>No simulated fills retained for this instrument.</p>}
                      </div>
                    </details>;
                  })}
                </div> : <p style={{ fontSize: 12, color: "#9AA4B2" }}>Waiting for the first instrument checkpoint. Selected universe: {backtestSelectedSymbols.join(", ") || "not reported"}.</p>}
              </> : <p>No Backtest session is available.</p>}
              <p style={{ fontSize: 11, color: "#9AA4B2" }}>Read-only: opening details never stops or changes the running session. Every result shown is simulated.</p>
            </div> : null}
          </div>
          <label className="qoin-navbar-search" aria-label="Search instruments"><span aria-hidden="true">⌕</span><input type="search" value={instrumentSearch} onChange={(event) => setInstrumentSearch(event.target.value)} placeholder="Search markets" aria-label="Search markets and instruments" /></label>
          <div className="topbar-right"><button type="button" className="header-notifications" aria-label="Notifications" onClick={() => openAccountPage("notifications")}>🔔</button><button className="avatar" aria-label="Account menu" aria-expanded={accountOpen} onClick={() => setAccountOpen((value) => !value)}><img src={qoinUser?.photoURL || "https://kajabi-storefronts-production.kajabi-cdn.com/kajabi-storefronts-production/file-uploads/themes/2163398284/settings_images/2a0a20-d6a2-cb17-5ca0-578a45a3f14c_Facebook_Profile_Picture_in_Auburn_Beige_Modern_Elegance_Style_-_2026-03-12T123821.058.png"} alt="" referrerPolicy="no-referrer" /></button>{isTauriDesktop && <div className="qoin-native-window-actions" role="group" aria-label="Window controls"><button type="button" aria-label="Minimize Qoin" title="Minimize" onClick={() => { void minimizeDesktopWindow(); }}>−</button><button type="button" aria-label="Maximize or restore Qoin" title="Maximize / restore" onClick={() => { void toggleDesktopWindowSize(); }}>□</button><button type="button" className="qoin-native-close" aria-label="Close Qoin" title="Close" onClick={() => { void closeDesktopWindow(); }}>×</button></div>}</div>
        </div>
        {accountOpen && <section className="account-menu" aria-label="Account menu">
          <div className="account-identity"><strong>{qoinUser?.displayName || qoinUser?.email || "Guest"}</strong><small>{qoinUser ? "Signed in with email" : "Not signed in"}</small></div>
          <button onClick={() => { setAccountOpen(false); setAccountPage(null); goToHomeSlide("Archive"); closeInstrument(); }}>Archive</button>
          <button onClick={() => { setAccountOpen(false); setAccountPage(null); goToHomeSlide("Explore"); closeInstrument(); }}>News</button>
          {qoinUser ? <>
            <button onClick={() => openAccountPage("profile")}>Profile</button>\n            <button onClick={() => openAccountPage("settings")}>Settings</button>
            <button onClick={() => openAccountPage("notifications")}>Notifications <span>{unreadNotifications ? unreadNotifications : ""}</span></button>
            <button onClick={() => openAccountPage("payments")}>Wallet</button>
            <button onClick={() => openAccountPage("payments", "deposit")}>Deposit with M-Pesa</button>
            <button onClick={() => openAccountPage("payments", "withdraw")}>Withdraw to M-Pesa</button>
            <button onClick={() => { void signOutQoinUser().then(() => { setAccountOpen(false); setProfileOpen(false); setNotificationsOpen(false); setAuthError(""); }).catch((error: unknown) => setAuthError(error instanceof Error ? error.message : "Sign out failed. Try again.")); }}>Sign out</button>
          </> : <>
            <button onClick={() => openAccountPage("profile")}>Profile</button>
            <button onClick={() => openAccountPage("payments", "deposit")}>Deposit with M-Pesa</button>
            <button onClick={() => openAccountPage("payments", "withdraw")}>Withdraw to M-Pesa</button>
            <button onClick={() => requireAuthentication("Sign in to access your Qoin account.")}>Sign in with Google</button>
          </>}
        </section>}
        {profileOpen && qoinUser && <section className="account-menu profile-menu"><div className="account-identity"><strong>{qoinUser.displayName || "Profile"}</strong><small>{qoinUser.email}</small><small>{qoinUser.uid}</small></div><button onClick={() => { setProfileOpen(false); setAccountOpen(false); }}>Close</button></section>}

      </header>
      )}
      {authPromptOpen && !qoinUser && <div className="auth-overlay" role="presentation" onMouseDown={(event) => { if (event.target === event.currentTarget) cancelAuthenticationPrompt(); }}>
        <section className="auth-dialog qoin-google-auth" role="dialog" aria-modal="true" aria-labelledby="qoin-auth-title" aria-describedby="qoin-auth-description">
          <button type="button" className="auth-dialog-close qoin-auth-dismiss" aria-label="Close sign in" disabled={authBusy} onClick={cancelAuthenticationPrompt}>×</button>
          <div className="qoin-auth-heading">
            <h2 id="qoin-auth-title">Welcome to Qoin</h2>
            <p id="qoin-auth-description" className="auth-gate-copy">{authPromptReason} Your Archive and market research remain available to explore without an account.</p>
          </div>
          <form className="qoin-auth-form" onSubmit={(event) => { event.preventDefault(); if (authCodeSent) void verifyEmailCode(); else void requestEmailVerificationCode(); }}>
            <label htmlFor="qoin-auth-email">Email address</label>
            <input id="qoin-auth-email" type="email" autoComplete="email" value={authEmail} onChange={(event) => setAuthEmail(event.target.value)} placeholder="you@example.com" disabled={authBusy} required />
            {authCodeSent ? <>
              <p className="auth-gate-copy">Enter the six-digit code sent to {authEmail}. It expires in 10 minutes.</p>
              <input className="qoin-auth-code" aria-label="Six-digit email verification code" inputMode="numeric" autoComplete="one-time-code" pattern="[0-9]{6}" maxLength={6} value={authCode} onChange={(event) => setAuthCode(event.target.value.replace(/[^0-9]/g,"").slice(0,6))} placeholder="000000" disabled={authBusy} required />
            </> : null}
            <button type="submit" className="qoin-email-auth-button" disabled={authBusy || (authCodeSent && authCode.length !== 6)}>
              {authBusy ? "Please wait…" : authCodeSent ? "Verify email and continue" : "Continue with email"}
            </button>
          </form>
          {authCodeSent ? <button type="button" className="qoin-auth-resend" onClick={() => void requestEmailVerificationCode()} disabled={authBusy}>Resend code</button> : null}
          <div className="qoin-auth-divider"><span />OR<span /></div>
          <button type="button" className="qoin-email-auth-button qoin-google-auth-button" onClick={() => void continueWithGoogle()} disabled={authBusy}>
            {authBusy ? "Connecting…" : "Continue with Google"}
          </button>
          <p className="auth-gate-footnote">Use an email verification code or your Google account. Your private research remains associated with your authenticated Qoin account.</p>
        </section>
      </div>}
      {authError && <div className="qoin-snackbar" role="alert" aria-live="assertive"><span>{authError}</span><button type="button" aria-label="Dismiss message" onClick={() => setAuthError("")}>×</button></div>}
      <div className={"workspace qoin-workspace " + (selected ? "research-route-active" : "")}>
        {accountPage ? (accountPage === "profile" ? <main className="qoin-account-page qoin-profile-page">
        <div className="account-page-heading"><div><p className="eyebrow">QOIN ACCOUNT</p><h1>Profile</h1><p>{qoinUser ? "Your identity and account overview." : "Guest preview · explore before creating an account."}</p></div><button className="secondary-button" onClick={() => setAccountPage(null)}>Back</button></div>
        <section className="account-page-card qoin-profile-hero">
          <div className="account-page-identity">
            <div className="account-page-avatar">{qoinUser?.photoURL ? <img src={qoinUser.photoURL} alt="" /> : (qoinUser?.displayName || (qoinUser ? qoinUser.email : "John Doe")).slice(0,1).toUpperCase()}</div>
            <div className="qoin-profile-name"><h2>{qoinUser?.displayName || (qoinUser ? "Qoin member" : "John Doe")}</h2><p>{qoinUser?.email || (qoinUser ? "Email unavailable" : "@guest_fan")}</p><span className={qoinUser ? "profile-status-member" : "profile-status-guest"}>{qoinUser ? "Verified account" : "GUEST ACCOUNT"}</span></div>
          </div>
          {!qoinUser && <button className="qoin-profile-join" onClick={() => requireAuthentication("Create or sign in to your Qoin account.")}>Sign in / Join</button>}
          {qoinUser && <div className="account-page-actions"><button className="secondary-button" onClick={() => { void signOutQoinUser().then(() => { setAccountPage(null); setAuthError(""); }).catch((error: unknown) => setAuthError(error instanceof Error ? error.message : "Sign out failed. Try again.")); }}>Sign out</button></div>}
        </section>
        <section className="qoin-profile-grid">
          <div className="account-page-card qoin-profile-card"><p className="eyebrow">PERSONAL DETAILS</p><div className="qoin-profile-detail"><span>Display name</span><strong>{qoinUser?.displayName || (qoinUser ? "Not set" : "John Doe")}</strong></div><div className="qoin-profile-detail"><span>Username</span><strong>{qoinUser ? "Not set" : "@guest_fan"}</strong></div><div className="qoin-profile-detail"><span>Location</span><strong>{qoinUser ? "Not set" : "Kenya"}</strong></div><div className="qoin-profile-detail"><span>Phone</span><strong>Not set</strong></div><div className="qoin-profile-detail"><span>Community</span><strong>{qoinUser ? "Qoin" : "Arsenal"}</strong></div>{!qoinUser && <><div className="qoin-profile-detail"><span>Occupation <small>Sample</small></span><strong>Independent market researcher</strong></div><div className="qoin-profile-detail"><span>Experience <small>Sample</small></span><strong>3 years</strong></div><div className="qoin-profile-detail"><span>Primary markets <small>Sample</small></span><strong>Forex · Equities · Indices</strong></div></>}</div>
          <div className="account-page-card qoin-profile-card"><p className="eyebrow">ACCOUNT ACCESS</p><div className="qoin-profile-detail"><span>Account type</span><strong>{qoinUser ? "Member" : "Guest"}</strong></div><div className="qoin-profile-detail"><span>Profile visibility</span><strong>Public preview</strong></div><div className="qoin-profile-detail"><span>Trading access</span><strong>{qoinUser ? "Subject to account permissions" : "Sign-in required"}</strong></div><div className="qoin-profile-detail"><span>Broker connections</span><strong>{qoinUser ? "Manage in settings" : "Not connected"}</strong></div></div>
        </section>
        <DemoProfileSummary />
        {!qoinUser ? <section className="account-page-card qoin-profile-guest-note"><div><strong>Browsing as a guest</strong><p>Your profile is a local preview. Private account information, wallet actions and broker connections stay locked until you sign in.</p></div><button className="secondary-button" onClick={() => { setAccountPage(null); goToHomeSlide("Archive"); }}>Explore Archive</button></section> : <>

          <section className="account-page-card"><p className="eyebrow">PAYMENTS</p><h2>M-Pesa wallet</h2><p>Your wallet balance and Safaricom deposit/withdrawal history are linked to this signed-in Qoin account.</p><button className="secondary-button" onClick={()=>openAccountPage("payments")}>Open wallet and M-Pesa</button></section>
          <BrokerCollectionPanel />
          <section className="account-page-card"><p className="eyebrow">PREFERENCES</p><h2>Research and notification preferences</h2><p>Choose which account alerts Qoin should send. These settings are saved to your account.</p>{notificationPreferences ? <div className="account-preference-list">{([["market_alerts","Market research updates","Changes affecting instruments in your Archive"],["security_alerts","Security alerts","Important account and access events"],["system_alerts","System updates","Service availability and platform notices"]] as Array<[keyof QoinNotificationPreferences,string,string]>).map(([key,label,description])=><label className="account-preference-row" key={key}><span><strong>{label}</strong><small>{description}</small></span><input type="checkbox" checked={notificationPreferences[key]} onChange={(event)=>void changeNotificationPreference(key,event.target.checked)} /></label>)}</div> : <p className="account-page-status">{notificationPreferencesStatus}</p>}{notificationPreferences ? <p className="account-page-status">{notificationPreferencesStatus}</p> : null}</section>
        </>}
      </main> : accountPage === "settings" ? <main className="qoin-account-page">
          <div className="account-page-heading"><div><p className="eyebrow">YOUR ACCOUNT</p><h1>Trading settings</h1><p>Choose the accounts, instruments and learning phases used by the trading engine and scanner.</p></div><button className="secondary-button" onClick={() => setAccountPage(null)}>Back to research</button></div>
          {tradingPreferences ? <section className="account-page-card">
            <div><h2>Authorized brokers</h2><p>Only active, verified and healthy live subaccounts with trading enabled can be selected for the live scanner.</p></div>
            <div className="account-preference-list">{Array.from(new Set(headerBrokerAccounts.filter(account => account.account_type === "live" && account.status === "active"
              && account.trading_enabled === true && account.account_verified === true && account.provider_account_healthy === true).map(account => account.broker_id))).sort().map(brokerId => {
              const brokerAccounts = headerBrokerAccounts.filter(account => account.broker_id === brokerId && account.account_type === "live"
                && account.status === "active" && account.trading_enabled === true
                && account.account_verified === true && account.provider_account_healthy === true);
              const selectedIds = tradingPreferences.selected_account_ids ?? [];
              const selectedForBroker = brokerAccounts.filter(account => selectedIds.includes(brokerId + ":" + account.account_id)).length;
              return <label className="account-preference-row" key={brokerId}><span><strong>{brokerId}</strong><small>{selectedForBroker} of {brokerAccounts.length} authorized subaccounts selected</small></span><input type="checkbox" checked={tradingPreferences.selected_broker_ids.includes(brokerId)} onChange={event => setTradingPreferences(current => {
                if (!current) return current;
                const accountIds = current.selected_account_ids ?? [];
                if (event.target.checked) return {
                  ...current,
                  selected_broker_ids: [...new Set([...current.selected_broker_ids, brokerId])],
                  selected_account_ids: [...new Set([...accountIds, ...brokerAccounts.map(account => brokerId + ":" + account.account_id)])],
                };
                return {
                  ...current,
                  selected_broker_ids: current.selected_broker_ids.filter(id => id !== brokerId),
                  selected_account_ids: accountIds.filter(id => !brokerAccounts.some(account => brokerId + ":" + account.account_id === id)),
                };
              })} /></label>;
            })}</div>
            {!headerBrokerAccounts.some(account => account.account_type === "live" && account.status === "active"
              && account.trading_enabled === true && account.account_verified === true && account.provider_account_healthy === true) ? <p className="account-page-status">Connect and authorize a broker before selecting it here.</p> : null}
          </section> : null}
          {tradingPreferences ? <section className="account-page-card">
            <h2>Exact broker subaccounts</h2>
            <p>Only checked accounts are scanned. Selecting a broker above selects all eligible accounts; narrow the selection to individual subaccounts here.</p>
            <div className="account-preference-list">{headerBrokerAccounts.filter(account => account.account_type === "live" && account.status === "active"
              && account.trading_enabled === true && account.account_verified === true
              && account.provider_account_healthy === true && tradingPreferences.selected_broker_ids.includes(account.broker_id)).map(account => {
              const accountKey = account.broker_id + ":" + account.account_id;
              return <label className="account-preference-row" key={accountKey}><span><strong>{account.account_name || account.account_id}</strong><small>{account.broker_id.toUpperCase()} · {account.account_type} · {account.account_id}</small></span><input type="checkbox" checked={(tradingPreferences.selected_account_ids ?? []).includes(accountKey)} onChange={event => setTradingPreferences(current => {
                if (!current) return current;
                const accountIds = current.selected_account_ids ?? [];
                const nextIds = event.target.checked ? [...new Set([...accountIds, accountKey])] : accountIds.filter(id => id !== accountKey);
                const hasBrokerAccount = headerBrokerAccounts.some(candidate => candidate.broker_id === account.broker_id && candidate.account_type === "live"
                  && candidate.status === "active" && candidate.trading_enabled === true
                  && candidate.account_verified === true && candidate.provider_account_healthy === true
                  && nextIds.includes(candidate.broker_id + ":" + candidate.account_id));
                return {
                  ...current,
                  selected_account_ids: nextIds,
                  selected_broker_ids: hasBrokerAccount ? current.selected_broker_ids : current.selected_broker_ids.filter(id => id !== account.broker_id),
                };
              })} /></label>;
            })}</div>
            <p className="account-page-status">{(tradingPreferences.selected_account_ids ?? []).length} exact subaccounts selected.</p>
          </section> : null}
          {(["market_data", "backtest_data", "funding", "withdrawal", "portfolio_reporting"] as const).map(purpose => {
            const labels: Record<typeof purpose, string> = {
              market_data: "Market data", backtest_data: "Backtest data", funding: "Funding",
              withdrawal: "Withdrawals", portfolio_reporting: "Portfolio reporting",
            };
            const livePurpose = purpose === "funding" || purpose === "withdrawal";
            const eligible = headerBrokerAccounts.filter(account =>
              account.status === "active" && account.account_verified === true && account.provider_account_healthy === true
              && (!livePurpose || account.account_type === "live"));
            const selected = purposeSelections[purpose] ?? [];
            return <section className="account-page-card" key={purpose}>
              <h2>{labels[purpose]} accounts</h2>
              <p>Independent account scope for {labels[purpose].toLowerCase()}. No other purpose is used as a fallback.</p>
              <div className="account-preference-list">
                {eligible.map(account => {
                  const key = account.broker_id + ":" + account.account_id;
                  return <label className="account-preference-row" key={key}>
                    <span><strong>{account.account_name || account.account_id}</strong><small>{account.broker_id.toUpperCase()} · {account.account_type} · {account.account_id}</small></span>
                    <input type="checkbox" checked={selected.includes(key)} onChange={event => setPurposeSelections(current => ({
                      ...current, [purpose]: event.target.checked ? [...new Set([...current[purpose], key])] : current[purpose].filter(value => value !== key),
                    }))} />
                  </label>;
                })}
                {!eligible.length ? <p className="account-page-status">No eligible linked accounts are available for this purpose.</p> : null}
              </div>
              <div className="account-page-actions">
                <button className="secondary-button" disabled={Boolean(purposeSelectionStatus[purpose]?.startsWith("Saving"))} onClick={() => {
                  setPurposeSelectionStatus(current => ({ ...current, [purpose]: "Saving…" }));
                  const accounts = selected.map(key => { const separator = key.indexOf(":"); return { broker_id: key.slice(0, separator), account_id: key.slice(separator + 1) }; });
                  void putQoinBrokerAccountPurposeSelection(purpose, accounts).then(() => {
                    setPurposeSelectionStatus(current => ({ ...current, [purpose]: "Selection saved. Other purposes are unchanged." }));
                  }).catch(error => {
                    setPurposeSelectionStatus(current => ({ ...current, [purpose]: error instanceof Error ? error.message : "Selection could not be saved." }));
                  });
                }}>Save {labels[purpose].toLowerCase()} selection</button>
              </div>
              <p className="account-page-status">{selected.length} selected · {purposeSelectionStatus[purpose] || "Changes are local until saved."}</p>
            </section>;
          })}
          {tradingPreferences ? <section className="account-page-card">
            <h2>Instruments</h2><p>Select the instruments the engine should use. Scanner discovery can optionally expand beyond this list.</p>
            <div className="account-preference-list">{instruments.filter(item=>!item.demo).map(item=><label className="account-preference-row" key={item.engineVenue+":"+item.engineSymbol}><span><strong>{item.symbol}</strong><small>{item.name} · {item.market}</small></span><input type="checkbox" checked={tradingPreferences.selected_instruments.includes(item.engineSymbol)} onChange={event=>setTradingPreferences(current=>current?{...current,selected_instruments:event.target.checked?[...new Set([...current.selected_instruments,item.engineSymbol])]:current.selected_instruments.filter(symbol=>symbol!==item.engineSymbol)}:current)}/></label>)}</div>
          </section> : null}
          {tradingPreferences ? <section className="account-page-card">
            <h2>Learning phases</h2><p>Each phase has its own duration. The total run duration is calculated from all phases.</p>
            <div className="account-preference-list">{tradingPreferences.phase_durations_minutes.map((minutes,index)=><label className="account-preference-row" key={index}><span><strong>Phase {index+1}</strong><small>Duration in minutes</small></span><input type="number" min="1" max="720" value={minutes} onChange={event=>setTradingPreferences(current=>current?{...current,phase_durations_minutes:current.phase_durations_minutes.map((value,i)=>i===index?Number(event.target.value):value)}:current)}/><button className="secondary-button" type="button" disabled={tradingPreferences.phase_durations_minutes.length<=1} onClick={()=>setTradingPreferences(current=>current?{...current,phase_durations_minutes:current.phase_durations_minutes.filter((_,i)=>i!==index)}:current)}>Remove</button></label>)}</div>
            <button className="secondary-button" type="button" disabled={tradingPreferences.phase_durations_minutes.length>=24} onClick={()=>setTradingPreferences(current=>current?{...current,phase_durations_minutes:[...current.phase_durations_minutes,10]}:current)}>Add phase</button>
            <p className="account-page-status">Total duration: {tradingPreferences.phase_durations_minutes.reduce((sum,value)=>sum+value,0)} minutes · {tradingPreferences.phase_durations_minutes.length} phases</p>
          </section> : null}
          {tradingPreferences ? <section className="account-page-card">
            <h2>Scanner</h2>
            <label className="account-preference-row"><span><strong>Use scanner</strong><small>When enabled, scanner uses the selected brokers, instruments and phase durations.</small></span><input type="checkbox" checked={tradingPreferences.scanner_enabled} onChange={event=>setTradingPreferences(current=>current?{...current,scanner_enabled:event.target.checked}:current)}/></label>
            <label className="account-preference-row"><span><strong>Instrument coverage</strong><small>Choose whether scanner can discover additional instruments.</small></span><select value={tradingPreferences.scanner_instrument_scope} onChange={event=>setTradingPreferences(current=>current?{...current,scanner_instrument_scope:event.target.value as "selected_only"|"discover_more"}:current)}><option value="selected_only">Only my selected instruments</option><option value="discover_more">Discover additional instruments</option></select></label>
          </section> : null}
          <section className="account-page-card"><div className="account-page-actions"><button className="primary-button" disabled={!tradingPreferences||tradingPreferencesSaving} onClick={()=>{if(!tradingPreferences)return;setTradingPreferencesSaving(true);setTradingPreferencesStatus("Saving settings to your account…");void (async()=>{try{
                const accounts=(tradingPreferences.selected_account_ids??[]).map(key=>{const separator=key.indexOf(":");return{broker_id:key.slice(0,separator),account_id:key.slice(separator+1)};});
                await putQoinBrokerAccountPurposeSelection("live_trading",accounts);
                const saved=await saveQoinTradingPreferences(tradingPreferences);
                setTradingPreferences(saved);
                setTradingPreferencesStatus("Live account selection and trading settings saved.");
              }catch(error){setTradingPreferencesStatus(error instanceof Error?error.message:"Could not save trading settings.");}
              finally{setTradingPreferencesSaving(false);}})();}}>{tradingPreferencesSaving?"Saving…":"Save trading settings"}</button></div><p className="account-page-status">{tradingPreferencesStatus}</p></section>
        </main> : accountPage === "notifications" ? <main className="qoin-account-page">
        <div className="account-page-heading"><div><p className="eyebrow">YOUR ACCOUNT</p><h1>Notifications</h1><p>Research updates and important system events.</p></div><div className="account-page-actions"><button className="secondary-button" onClick={() => setAccountPage(null)}>Back to research</button><button className="primary-button" onClick={() => { const unread = notifications.filter((item) => !item.read); const persisted = unread.every((item) => /^[a-f0-9]{24}$/i.test(item.id)); void markQoinNotificationsRead(persisted ? unread.map((item) => item.id) : undefined).catch(() => {}); setNotifications((current) => current.map((item) => ({ ...item, read: true }))); }}>Mark all read</button></div></div>
        <section className="account-page-card">
          <div className="row"><div><h2>Notification centre</h2><p>{unreadNotifications} unread · live engine events</p></div><button className="secondary-button" disabled>Push unavailable</button></div>
          
          <div className="account-notification-list">{notifications.length ? notifications.map((item) => <article className={"account-notification-item " + (item.read ? "is-read" : "")} key={item.id}>
            <div className="account-notification-meta"><span>{item.kind.toUpperCase()} · {item.symbol}</span><time>{new Date(item.createdAt).toLocaleString()}</time></div><h3>{item.title}</h3><p>{item.body}</p><details><summary>Inspect event details</summary><pre>{item.details}</pre></details>
          </article>) : <div className="empty-state"><strong>No notifications yet.</strong><p>Research updates and important events will appear here when available.</p></div>}</div>
        </section>
      </main> : <PaymentsPage key={paymentInitialMode} initialMode={paymentInitialMode} onBack={() => setAccountPage(null)} />) : <main className="qoin-home-lists" aria-label="Qoin Archive and News">
          <div className="qoin-home-carousel" ref={homeCarouselRef} onScroll={syncHomeSlide}>
            <section className="qoin-home-slide qoin-list-view" aria-label="Archive" onScroll={(event) => { if (event.target === event.currentTarget) reportHomeScroll(event.currentTarget); }}>
              {filteredArchived.length ? <div className="instrument-list">{filteredArchived.map((item) => { const id = "archive:" + item.engineVenue + ":" + item.symbol.toUpperCase(); return <InstrumentCard backtesting={isBacktesting(item)} backtestHistory={hasBacktestHistory(item)} onBacktestStatus={(status)=>updateBacktestStatus(item,status)} key={item.engineVenue + ":" + item.symbol} item={item} onOpen={() => openInstrument(item)} mode={cardModeBySymbol[item.symbol] || "live"} onSwitchMode={(mode) => switchInstrumentMode(item, mode)} live={{ ...liveBySymbol[item.engineSymbol.toUpperCase()], decision: algorithmDecisions[item.engineSymbol.toUpperCase()] || liveBySymbol[item.engineSymbol.toUpperCase()]?.decision }} algorithmId={algorithmBySymbol[item.engineSymbol] || "qoin-vector-baseline"} algorithmVersion={catalogue?.algorithms.find((algorithm) => algorithm.algorithm_id === (algorithmBySymbol[item.engineSymbol] || "qoin-vector-baseline"))?.version || "edge-map-v1"} algorithmName={catalogue?.algorithms.find((algorithm) => algorithm.algorithm_id === (algorithmBySymbol[item.engineSymbol] || "qoin-vector-baseline"))?.display_name || (algorithmBySymbol[item.engineSymbol] || "qoin-vector-baseline")} social={exploreSocial[id]} onLike={() => toggleExploreLike(id)} onDiscuss={() => openExploreComments(id,item.symbol,item.name)} archiveFeatures authenticated={Boolean(qoinUser)} onRequireAuth={() => requireAuthentication("Sign in to start private backtesting.")} onOpenMechanics={(backtestResult)=>{const frames=buildBacktestMechanicsFrames(backtestResult);if(frames.length){setHistoricalMechanicsFrames(frames);switchInstrumentMode(item,"backtest");}}} />; })}</div> : <div className="empty-state" role="status"><strong>{registryLoading ? "Loading live instruments…" : "No live instruments are currently available."}</strong><p>{registryLoading ? "Qoin is retrieving the public market catalogue." : registryError || "The public instrument catalogue is temporarily unavailable. No sample instruments are shown."}</p></div>}
              {researchExperiments.length > 0 && <section className="qoin-research-archive" aria-label="Saved backtest experiments">
                <div className="qoin-research-archive-heading"><strong>Backtest research</strong><span>{researchExperiments.length} saved experiments</span></div>
                {researchExperiments.map((item) => {
                  const result = item.result as {
                    backtest?: { net_return_pct?: number; max_drawdown_pct?: number; trade_count?: number };
                    walk_forward?: {
                      out_of_sample_summary?: { completed_test_folds?: number; mean_net_return_pct?: number | null; max_test_drawdown_pct?: number };
                      research_inference?: { bootstrap_mean_ci_95_pct?: [number, number] | null; bonferroni_adjusted_psr?: number | null };
                      folds?: Array<{ execution_stress_replays?: Array<{ name: string; net_return_pct?: number; fills_recomputed: boolean }> }>;
                    };
                  };
                  const manifest = item.manifest as { dataset?: { symbol?: string; venue?: string }; algorithm?: { id?: string; version?: string } };
                  const walk = result.walk_forward;
                  const interval = walk?.research_inference?.bootstrap_mean_ci_95_pct;
                  const lastFold = walk?.folds?.[walk.folds.length - 1];
                  const moderateStress = lastFold?.execution_stress_replays?.find((item) => item.name === "moderate_cost_stress");
                  const displayedReturn = walk?.out_of_sample_summary?.mean_net_return_pct ?? result.backtest?.net_return_pct;
                  const displayedDrawdown = walk?.out_of_sample_summary?.max_test_drawdown_pct ?? result.backtest?.max_drawdown_pct;
                  const displayedFolds = walk?.out_of_sample_summary?.completed_test_folds ?? (result.backtest ? "Replay" : "—");
                  return <article className="qoin-research-archive-item" key={item.experiment_id}>
                    <div className="qoin-research-archive-meta"><strong>{manifest.algorithm?.id || "Qoin algorithm"}</strong><span>{manifest.dataset?.symbol || "Dataset"} · {manifest.dataset?.venue || "Venue"}</span></div>
                    <div className="qoin-research-archive-metrics">
                      <span>{walk ? "OOS mean " : "Replay return "}{displayedReturn == null ? "—" : displayedReturn.toFixed(2) + "%"}</span>
                      <span>Drawdown {displayedDrawdown == null ? "—" : displayedDrawdown.toFixed(2) + "%"}</span>
                      <span>{walk ? "Folds " : "Type "}{displayedFolds}</span>
                    </div>
                    <div className="qoin-research-archive-footer">
                      <span>{interval ? "95% block-bootstrap CI " + interval[0].toFixed(2) + "% to " + interval[1].toFixed(2) + "%" : "Insufficient OOS folds for confidence interval"}</span>
                      <span>Bonferroni PSR {walk?.research_inference?.bonferroni_adjusted_psr == null ? "—" : walk.research_inference.bonferroni_adjusted_psr.toFixed(3)}</span>
                      <span>Last fold 1.5× stress {moderateStress?.net_return_pct == null ? "—" : moderateStress.net_return_pct.toFixed(2) + "%"}</span>
                      <span>{moderateStress?.fills_recomputed ? "Stress fills recalculated" : "Stress replay unavailable"}</span>
                    </div>
                  </article>;
                })}
              </section>}
            </section>
            <section className="qoin-home-slide qoin-explore-slide" aria-label={mobileMarketTab + " instruments"} onScroll={(event) => { if (event.target === event.currentTarget) reportHomeScroll(event.currentTarget); }}>
              <div className="instrument-list">
                {filteredMobileMarketInstruments.length ? filteredMobileMarketInstruments.map((item) => {
                  const id = "market:" + item.symbol.toUpperCase();
                  return <InstrumentCard backtesting={isBacktesting(item)} key={item.symbol} item={item} onOpen={() => openInstrument(item)} sector={mobileMarketTab === "Forex" ? "Foreign exchange" : mobileMarketTab === "Stocks" ? "Equities" : "Derivatives"} social={exploreSocial[id]} onLike={() => toggleExploreLike(id)} onDiscuss={() => openExploreComments(id,item.symbol,item.name)} mode={cardModeBySymbol[item.symbol] || "live"} onSwitchMode={(mode) => switchInstrumentMode(item,mode)} live={{ ...liveBySymbol[item.engineSymbol.toUpperCase()], decision: algorithmDecisions[item.engineSymbol.toUpperCase()] || liveBySymbol[item.engineSymbol.toUpperCase()]?.decision }} algorithmId={algorithmBySymbol[item.engineSymbol] || "qoin-vector-baseline"} algorithmVersion={catalogue?.algorithms.find((algorithm) => algorithm.algorithm_id === (algorithmBySymbol[item.engineSymbol] || "qoin-vector-baseline"))?.version || "edge-map-v1"} algorithmName={catalogue?.algorithms.find((algorithm) => algorithm.algorithm_id === (algorithmBySymbol[item.engineSymbol] || "qoin-vector-baseline"))?.display_name || (algorithmBySymbol[item.engineSymbol] || "qoin-vector-baseline")} authenticated={Boolean(qoinUser)} onRequireAuth={() => requireAuthentication("Sign in to start private backtesting.")} onOpenMechanics={(backtestResult)=>{const frames=buildBacktestMechanicsFrames(backtestResult);if(frames.length){setHistoricalMechanicsFrames(frames);switchInstrumentMode(item,"backtest");}}} />;
                }) : <p className="qoin-list-empty">{registryLoading ? "Loading " + mobileMarketTab.toLowerCase() + " registry…" : registryError ? registryError :  (instrumentSearch.trim() ? "No instruments match your search." : "No " + mobileMarketTab.toLowerCase() + " instruments are currently listed in the market registry.")}</p>}
              </div>
            </section>
          </div>
        </main>}
        <aside className="desktop-profile-column" aria-label="Profile">
          <div className="desktop-profile-identity">
            <div className="desktop-profile-avatar">{qoinUser?.photoURL ? <img src={qoinUser.photoURL} alt="" /> : (qoinUser?.displayName || (qoinUser ? qoinUser.email : "John Doe")).slice(0,1).toUpperCase()}</div>
            <div className="desktop-profile-copy">
              <strong>{qoinUser?.displayName || (qoinUser ? "Qoin member" : "John Doe")}</strong>
              <span>{qoinUser?.email || (qoinUser ? "Email unavailable" : "@guest_fan")}</span>
              <small>{qoinUser ? "Qoin account" : "Guest · Arsenal · Kenya"}</small>
            </div>
          </div>
          <div className="desktop-profile-details">
            <div><span>Display name</span><strong>{qoinUser?.displayName || (qoinUser ? "Not set" : "John Doe")}</strong></div>
            <div><span>Username</span><strong>{qoinUser ? "Not set" : "@guest_fan"}</strong></div>
            <div><span>Location</span><strong>{qoinUser ? "Not set" : "Kenya"}</strong></div>
            <div><span>Phone</span><strong>Not set</strong></div>
            <div><span>Community</span><strong>{qoinUser ? "Qoin" : "Arsenal"}</strong></div>
            <div><span>Account type</span><strong>{qoinUser ? "Member" : "Guest"}</strong></div>
            <div><span>Profile visibility</span><strong>Public preview</strong></div>
            <div><span>Trading access</span><strong>{qoinUser ? "Subject to account permissions" : "Sign-in required"}</strong></div>
            <div><span>Broker connections</span><strong>{qoinUser ? "Manage in settings" : "Not connected"}</strong></div>
          </div>
          {!qoinUser && <DemoProfileSummary />}
        </aside>
        <aside className="desktop-archive-column" aria-label="Archive">
          <div className="desktop-archive-list">
            {filteredArchived.length ? filteredArchived.map((item) => { const id = "archive:" + item.engineVenue + ":" + item.symbol.toUpperCase(); return <InstrumentCard backtesting={isBacktesting(item)} key={item.engineVenue + ":" + item.symbol} item={item} onOpen={() => openInstrument(item)} mode={cardModeBySymbol[item.symbol] || "live"} onSwitchMode={(mode) => switchInstrumentMode(item, mode)} live={{ ...liveBySymbol[item.engineSymbol.toUpperCase()], decision: algorithmDecisions[item.engineSymbol.toUpperCase()] || liveBySymbol[item.engineSymbol.toUpperCase()]?.decision }} algorithmId={algorithmBySymbol[item.engineSymbol] || "qoin-vector-baseline"} algorithmVersion={catalogue?.algorithms.find((algorithm) => algorithm.algorithm_id === (algorithmBySymbol[item.engineSymbol] || "qoin-vector-baseline"))?.version || "edge-map-v1"} algorithmName={catalogue?.algorithms.find((algorithm) => algorithm.algorithm_id === (algorithmBySymbol[item.engineSymbol] || "qoin-vector-baseline"))?.display_name || (algorithmBySymbol[item.engineSymbol] || "qoin-vector-baseline")} social={exploreSocial[id]} onLike={() => toggleExploreLike(id)} onDiscuss={() => openExploreComments(id,item.symbol,item.name)} onOpenMechanics={(backtestResult)=>{const frames=buildBacktestMechanicsFrames(backtestResult);if(frames.length){setHistoricalMechanicsFrames(frames);switchInstrumentMode(item,"backtest");}}} archiveFeatures showValidatedOpportunity />; }) : <p className="qoin-list-empty">{instrumentSearch.trim() ? "No instruments match your search." : "Your Archive is empty."}</p>}
          </div>
        </aside>
        <section className="desktop-mechanics-dock" aria-label="Mechanics">
          {selected && historicalMechanicsFrames ? (
            <MechanicsScreen backtesting={Boolean(selected && isBacktesting(selected))} decision={null} streamStatus="historical replay" symbol={selected.symbol} instrumentId={selected.engineSymbol} market={selected.market} name={selected.name} historicalReplay replayFrames={historicalMechanicsFrames} onBack={()=>setHistoricalMechanicsFrames(null)} onSwitchMode={(mode)=>{if(mode==="live"){setHistoricalMechanicsFrames(null);switchInstrumentMode(selected,"live");}else setHistoricalMechanicsFrames(null);}} onOpenBacktestMechanics={(backtestResult)=>{const frames=buildBacktestMechanicsFrames(backtestResult);if(frames.length)setHistoricalMechanicsFrames(frames);}} showBacktestsPane={false} />
          ) : selected && selectedMode === "live" ? (
            <MechanicsScreen backtesting={Boolean(selected && isBacktesting(selected))}
              decision={vector}
              marketState={marketState}
              streamStatus={streamStatus}
              symbol={selected.symbol}
              instrumentId={selected.engineSymbol}
              market={selected.market}
              name={selected.name}
              demo={selected.demo}
              demoPrice={selected.demoPrice}
              onBack={closeInstrument}
              onSwitchMode={(mode) => switchInstrumentMode(selected, mode)}
              showBacktestsPane
            />
          ) : selected ? (
            <div className="desktop-mechanics-backtest-state">
              
              <h2>{selected.name}</h2>
              <p>Backtesting is open for {selected.symbol}. Switch this card to Live research to inspect the live variable mechanics.</p>
              <button type="button" onClick={() => switchInstrumentMode(selected, "live")}>Open live mechanics</button>
            </div>
          ) : (
            <div className="desktop-mechanics-empty">
              
              <h2>Choose an instrument</h2>
              <p>Select a market card from your Archive to open its Mechanics workspace.</p>
            </div>
          )}
        </section>
      </div>


      {!isTauriDesktop && (
      <nav className={"floating-navigation " + (!homeChromeVisible ? "home-chrome-hidden" : "home-chrome-visible")} aria-label="Primary navigation">
        <button type="button" className={tab === "Archive" ? "floating-nav-item active" : "floating-nav-item"} aria-label="Archive" aria-current={tab === "Archive" ? "page" : undefined} onClick={() => { setAccountPage(null); goToHomeSlide("Archive"); closeInstrument(); }}><svg className="floating-nav-icon" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true"><rect x="3.5" y="4" width="17" height="4" rx="1.3"/><path d="M5 8.5v10.2A1.8 1.8 0 0 0 6.8 20.5h10.4A1.8 1.8 0 0 0 19 18.7V8.5M9 12h6"/></svg></button>
        <button type="button" className={tab === "Explore" && mobileMarketTab === "Forex" ? "floating-nav-item active" : "floating-nav-item"} aria-label="Forex" aria-current={tab === "Explore" && mobileMarketTab === "Forex" ? "page" : undefined} onClick={() => { setAccountPage(null); setMobileMarketTab("Forex"); goToHomeSlide("Explore"); closeInstrument(); }}><svg className="floating-nav-icon" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true"><circle cx="12" cy="12" r="8.5"/><path d="M4 12h16M12 3.5c2.2 2.3 3.2 5.1 3.2 8.5s-1 6.2-3.2 8.5c-2.2-2.3-3.2-5.1-3.2-8.5S9.8 5.8 12 3.5Z"/></svg></button>
        <button type="button" className={tab === "Explore" && mobileMarketTab === "Derivatives" ? "floating-nav-item active" : "floating-nav-item"} aria-label="Derivatives" aria-current={tab === "Explore" && mobileMarketTab === "Derivatives" ? "page" : undefined} onClick={() => { setAccountPage(null); setMobileMarketTab("Derivatives"); goToHomeSlide("Explore"); closeInstrument(); }}><svg className="floating-nav-icon" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true"><path d="M4 18.5 9 13l3 2.5 7-8M14 7.5h5v5M4 21h16"/></svg></button>
        <button type="button" className={tab === "Explore" && mobileMarketTab === "Stocks" ? "floating-nav-item active" : "floating-nav-item"} aria-label="Stocks" aria-current={tab === "Explore" && mobileMarketTab === "Stocks" ? "page" : undefined} onClick={() => { setAccountPage(null); setMobileMarketTab("Stocks"); goToHomeSlide("Explore"); closeInstrument(); }}><svg className="floating-nav-icon" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true"><path d="M4 19.5V13M10 19.5V8M16 19.5V4.5M22 19.5H2"/></svg></button>
      </nav>
      )}



      {selected && !window.matchMedia("(min-width: 1100px)").matches ? historicalMechanicsFrames ? <MechanicsScreen backtesting={Boolean(selected && isBacktesting(selected))} decision={null} streamStatus="historical replay" symbol={selected.symbol} instrumentId={selected.engineSymbol} market={selected.market} name={selected.name} historicalReplay replayFrames={historicalMechanicsFrames} onBack={()=>setHistoricalMechanicsFrames(null)} onSwitchMode={(mode)=>{if(mode==="live"){setHistoricalMechanicsFrames(null);switchInstrumentMode(selected,"live");}else setHistoricalMechanicsFrames(null);}} onOpenBacktestMechanics={(backtestResult)=>{const frames=buildBacktestMechanicsFrames(backtestResult);if(frames.length)setHistoricalMechanicsFrames(frames);}} /> : selectedMode === "live" ? <MechanicsScreen backtesting={Boolean(selected && isBacktesting(selected))} decision={vector} marketState={marketState} streamStatus={streamStatus} symbol={selected.symbol} instrumentId={selected.engineSymbol} market={selected.market} name={selected.name} demo={selected.demo} demoPrice={selected.demoPrice} onBack={closeInstrument} onSwitchMode={(mode) => switchInstrumentMode(selected, mode)} onOpenBacktestMechanics={(backtestResult)=>{const frames=buildBacktestMechanicsFrames(backtestResult);if(frames.length)setHistoricalMechanicsFrames(frames);}} /> : <main className="instrument-page-shell backtest-page-shell"><section className="vector-modal mechanics-modal instrument-page" aria-labelledby="vector-title">
        <header className="instrument-page-header"><div><button className="instrument-back-link" onClick={closeInstrument}>← Back to {tab === "Archive" ? "Archive" : "Explore"}</button><p className="eyebrow">{selectedMode === "backtest" ? "HISTORICAL RESEARCH" : "LIVE MARKET RESEARCH"}</p><h1 id="vector-title">{selected.name}</h1><p>{selected.symbol} <i>·</i> {selected.market} <i>·</i> {selected.venue}</p></div><div className="instrument-page-header-actions"><div className="instrument-mode-switch" role="group" aria-label="Research mode"><button type="button" aria-pressed={false} className="" onClick={()=>switchInstrumentMode(selected,"live")}>Live research</button><button type="button" aria-pressed={true} className="active" onClick={()=>switchInstrumentMode(selected,"backtest")}>Backtest</button></div><button type="button" className="instrument-save-button" onClick={() => document.getElementById("qoin-derivatives-research")?.scrollIntoView({ behavior: "smooth", block: "start" })}>Derivatives research</button></div></header>
        <div className="instrument-page-body">
          <TradingChart symbol={selected.engineSymbol} venue={selected.engineVenue} market={selected.market} name={selected.name} mode="backtest" />
          <section className="instrument-overview-summary" aria-label="Instrument overview">
            <div className="instrument-overview-copy">
              <p className="eyebrow">UNDERSTAND THIS INSTRUMENT</p>
              <p>{selected.description || "A plain-language instrument description has not been published in the registry yet."}</p>
              <small>Qoin separates provider observations from algorithm interpretation. A research assessment is not an order or a promise of performance.</small>
            </div>
            <div className="instrument-overview-facts">
              <div><span>Latest observed price</span><strong>{marketState?.last_price?.toLocaleString(undefined,{maximumFractionDigits:8}) ?? "—"}</strong></div>
              <div><span>Market / venue</span><strong>{selected.market} · {selected.venue}</strong></div>
              <div><span>Provider state</span><strong>{selected.providerStatus || "Not reported"}</strong></div>
              <div><span>Last source event</span><strong>{lastEvent?.ts_ms ? new Date(lastEvent.ts_ms).toLocaleString() : "Not available"}</strong></div>
            </div>
          </section>
          <section className="research-approaches" aria-label="Research approaches for this instrument">
            <div className="research-approaches-heading"><div><p className="eyebrow">COMPARE THE APPROACHES</p><h2>How should we examine this market?</h2><p>Each approach studies the same instrument from a different research perspective. A catalogue entry describes its method, not its proven performance.</p></div><span>{catalogue?.algorithms?.filter((algorithm)=>algorithm.status==="active").length ?? 0} ACTIVE APPROACHES</span></div>
            {catalogue?.algorithms?.filter((algorithm)=>algorithm.status==="active" && (algorithm.supported_asset_classes.length===0 || algorithm.supported_asset_classes.includes(selected.market))).length ? <div className="research-approach-grid">
              {catalogue.algorithms.filter((algorithm)=>algorithm.status==="active" && (algorithm.supported_asset_classes.length===0 || algorithm.supported_asset_classes.includes(selected.market))).map((algorithm)=> <article className={"research-approach-card "+(selectedAlgorithmId===algorithm.algorithm_id?"is-selected":"")} key={algorithm.algorithm_id+":"+algorithm.version}>
                <div className="research-approach-card-top"><span>RESEARCH METHOD</span><small>{algorithm.status}</small></div>
                <h3>{algorithm.display_name}</h3>
                <p>{algorithm.description || "A published explanation is not available for this approach."}</p>
                <dl><div><dt>Risk profile</dt><dd>{algorithm.risk_profile || "Not declared"}</dd></div><div><dt>Validation</dt><dd>{algorithm.evaluation_status.replaceAll("_"," ")}</dd></div><div><dt>Required inputs</dt><dd>{algorithm.required_features.length ? algorithm.required_features.map(explainQoinFeature).join(", ") : "Not declared"}</dd></div></dl>
                <div className="research-approach-card-actions"><button type="button" disabled={selectedAlgorithmId===algorithm.algorithm_id} onClick={()=>void selectCardAlgorithm(selected,algorithm.algorithm_id)}>{selectedAlgorithmId===algorithm.algorithm_id?"Current approach":"Select approach"}</button><span>{algorithm.version}</span></div>
              </article>)}
            </div> : <p className="disclaimer">{catalogueStatus==="loading"?"Loading published research approaches…":"No active research approach is currently published for this instrument’s market."}</p>}
            <p className="research-approaches-note">Selecting a personal default is an account action. You can inspect the currently active approach below without signing in.</p>
          </section>
          
          {selectedMode === "backtest" ? <section className="backtest-arena" style={{ display: "grid", gap: 16 }}>
            <div className="vector-intro"><div><strong>Backtest mechanics</strong><p>Run the same state-paced window engine used by live ingestion. This panel is decision-only and does not simulate broker fills or submit orders.</p></div><span className="preview-tag">RESEARCH ONLY</span></div>
            <section className="backtest-method-panel" aria-label="Historical replay mechanics">
              <div className="attention-heading"><strong>How the replay progresses</strong><span>Deterministic · event-time ordered</span></div>
              <ol>
                <li><strong>Build the historical tape.</strong> Read the selected historical source in timestamp order without copying raw events into MongoDB.</li>
                <li><strong>Reconstruct evidence.</strong> Build five-minute summaries and the bounded twelve-window memory ring from observations available up to each timestamp.</li>
                <li><strong>Evaluate decisions.</strong> Apply the state-paced learning period, validity gates and decision boundary; BUY, SELL and WAIT decisions are counted separately.</li>
                <li><strong>Simulate execution.</strong> No fills or broker execution are simulated. The result contains engine decisions only.</li>
                <li><strong>Account for costs.</strong> The engine stores compact run metadata only; the historical source remains read-only.</li>
                <li><strong>Audit the result.</strong> Inspect window decisions, validity counts, source gaps and the deterministic dataset fingerprint. No broker order is submitted.</li>
              </ol>
              <p className="disclaimer">Historical data is read-only. Live events remain in bounded memory and checkpoints; this replay never appends raw market events, market vectors or legacy state snapshots to MongoDB.</p>
            </section>
            <><VectorMap decision={vector} history={vectorHistory} /><FeatureSpace decision={vector} />{vector ? <><DecisionTracePanel decision={vector} /><DecisionInsightPanel decision={vector} /></> : <p className="disclaimer">{vectorError || "No decision is available for the selected algorithm yet."}</p>}<ResearchLedger decision={vector} history={vectorHistory} events={rawEvents} /></>
            
            <BacktestPanel symbol={selected.engineSymbol} venue={selected.engineVenue} provider={selected.provider} assetClass={selected.market} contractType={selected.contractType} quoteCurrency={selected.quoteCurrency||""} algorithmId={selectedAlgorithmId} algorithmVersion={selectedAlgorithm?.version||"edge-map-v1"} algorithmName={selectedAlgorithm?.display_name||selectedAlgorithmId} authenticated={Boolean(qoinUser)} onRequireAuth={() => requireAuthentication("Sign in to start private backtesting.")} onOpenMechanics={(backtestResult)=>{const frames=buildBacktestMechanicsFrames(backtestResult);if(frames.length)setHistoricalMechanicsFrames(frames);}} />
            <DerivativesResearchPanel key={selected.symbol} initialSpot={marketState?.last_price} authenticated={Boolean(qoinUser)} onRequireAuth={() => requireAuthentication("Sign in to use derivatives research.")} />
          </section> : mechanicsTab === "insight" ? <DecisionInsightPanel decision={vector} /> : mechanicsTab === "history" ? <div className="mechanics-set-view"><ResearchLedger decision={vector} history={vectorHistory} events={rawEvents} /></div> : mechanicsTab === "vector" ? <>
          <div className="vector-intro"><div><strong>Vector space</strong><p>Actual provider-discovered adaptive features, attention interactions and connected decision output.</p></div><span className="preview-tag">{streamStatus.toUpperCase()}</span></div>
          <div className="vector-intro"><div><strong>Resultant decision space</strong><p>Persisted bullish and bearish decision-vector trajectory.</p></div></div>
          <VectorMap decision={vector} history={vectorHistory} />
          <FeatureSpace decision={vector} />
          <section className="live-state-panel">
            <div className="live-state-heading"><strong>Live market state</strong><span>{lastEvent?.event_type || "awaiting event"}</span></div>
            <div className="live-state-grid">
              <div><span>Last price</span><strong>{marketState?.last_price?.toLocaleString(undefined,{maximumFractionDigits:8}) ?? "—"}</strong></div>
              <div><span>Spread (bps)</span><strong>{marketState?.spread_bps?.toFixed(3) ?? "—"}</strong></div>
              <div><span>Signed flow</span><strong>{marketState?.signed_flow?.toFixed(4) ?? "—"}</strong></div>
              <div><span>Order flow imbalance</span><strong>{marketState?.order_flow_imbalance?.toFixed(4) ?? "—"}</strong></div>
              <div><span>Funding rate</span><strong>{marketState?.funding_rate?.toFixed(6) ?? "—"}</strong></div>
              <div><span>Open interest</span><strong>{marketState?.open_interest?.toLocaleString() ?? "—"}</strong></div>
              <div><span>Liquidations</span><strong>{marketState?.liquidation_events ?? "—"}</strong></div>
              <div><span>Last liquidation side</span><strong>{marketState?.last_liquidation_side || "—"}</strong></div>
              <div><span>Event count</span><strong>{marketState?.event_count ?? "—"}</strong></div>
              <div><span>Total trade size</span><strong>{marketState?.total_trade_size?.toFixed(4) ?? "—"}</strong></div>
              <div><span>Event intensity</span><strong>{marketState?.event_intensity?.toFixed(3) ?? "—"}</strong></div>
              <div><span>EWMA abs return</span><strong>{marketState?.ewma_abs_return?.toFixed(6) ?? "—"}</strong></div>
              <div><span>Last event time</span><strong>{marketState?.last_event_ts_ms ? new Date(marketState.last_event_ts_ms).toLocaleTimeString() : "—"}</strong></div>
              <div><span>State quality</span><strong>{marketState?.state_quality?.toFixed(3) ?? "—"}</strong></div>
            </div>
            <p className="disclaimer">A dash means the provider has not supplied that field. Last raw event: {lastEvent ? JSON.stringify(lastEvent) : "none received"}.</p>
          </section>
          {vectorLoading ? <p className="disclaimer">Loading the latest persisted engine vector…</p> : vector ? (
            <>
              <div className="engine-metrics">
                <div><span>Decision</span><strong>{vector.action?.toUpperCase() || "WAIT"}</strong></div>
                <div><span>Magnitude</span><strong>{vector.magnitude?.toFixed(3) ?? "—"}</strong></div>
                <div><span>Angle</span><strong>{vector.angle_radians?.toFixed(3) ?? "—"} rad</strong></div>
                <div><span>Strategy</span><strong>{vector.strategy_version || "—"}</strong></div>
                <div><span>Bullish component</span><strong>{vector.decision_vector?.[0].toFixed(3) ?? "—"}</strong></div>
                <div><span>Bearish component</span><strong>{vector.decision_vector?.[1].toFixed(3) ?? "—"}</strong></div>
              </div>
              <div className="dimension-list">
                {featureNamesForDecision(vector).map((name, index) => {
                  const raw = vector.features?.[name];
                  const attended = vector.attended_features?.[index];
                  const weights = vector.attention?.[index] ?? [];
                  const strongest = weights.length ? weights.indexOf(Math.max(...weights)) : -1;
                  return <div className="engine-feature" key={name}>
                    <span>{name.replaceAll("_", " ")}</span>
                    <strong>{raw?.toFixed(3) ?? "—"} → {attended?.toFixed(3) ?? "—"}</strong>
                    {strongest >= 0 && <small>Strongest attention: {QOIN_FEATURE_NAMES[strongest]} ({weights[strongest].toFixed(2)})</small>}
                  </div>;
                })}
              </div>
              <section className="contribution-panel">
                <div className="attention-heading"><strong>Feature contribution ledger</strong><span>Coefficient × attended feature</span></div>
                {featureNamesForDecision(vector).map((name,index) => {
                  const attended = vector.attended_features?.[index];
                  const trace = vector.feature_trace?.find((item) => item.name === name);
                  const bullishWeight = trace?.bullish_weight;
                  const bearishWeight = trace?.bearish_weight;
                  return <div className="contribution-row" key={name}>
                    <strong>{name.replaceAll("_"," ")}</strong>
                    <span>{bullishWeight == null || attended == null ? "Bullish contribution unavailable" : <>Bull {bullishWeight.toFixed(3)} × {attended.toFixed(3)} = <b>{(bullishWeight*attended).toFixed(4)}</b></>}</span>
                    <span>{bearishWeight == null || attended == null ? "Bearish contribution unavailable" : <>Bear {bearishWeight.toFixed(3)} × {attended.toFixed(3)} = <b>{(bearishWeight*attended).toFixed(4)}</b></>}</span>
                  </div>;
                })}
                <p className="disclaimer">Directional feature terms and the OFI × absolute OI-change interaction are shown separately before score clipping. The actual decision vector above remains authoritative.</p>
              </section>
              <DecisionTracePanel decision={vector} />

              <section className="attention-panel" aria-label={featureNamesForDecision(vector).length + " by " + featureNamesForDecision(vector).length + " adaptive attention weight matrix"}>
                <div className="attention-heading"><strong>Attention matrix</strong><span>Each row shows how one feature attends to the others</span></div>
                <div className="attention-grid">
                  <span className="attention-corner" />
                  {featureNamesForDecision(vector).map((name) => <span className="attention-axis" key={`col-${name}`}>{shortFeatureName(name)}</span>)}
                  {featureNamesForDecision(vector).map((rowName, rowIndex) => (
                    <Fragment key={rowName}>
                      <span className="attention-axis attention-row-label">{shortFeatureName(rowName)}</span>
                      {featureNamesForDecision(vector).map((columnName, columnIndex) => {
                        const weight = vector.attention?.[rowIndex]?.[columnIndex];
                        return <span
                          className="attention-cell"
                          key={columnName}
                          title={weight == null ? `${rowName} → ${columnName}: not reported` : `${rowName} → ${columnName}: ${weight.toFixed(3)}`}
                          style={weight == null ? undefined : { background: `rgba(240, 185, 11, ${0.08 + weight * 0.82})`, color: "#EAECEF" }}
                        >{weight?.toFixed(2) ?? "—"}</span>;
                      })}
                    </Fragment>
                  ))}
                </div>
              </section>
              <section className="raw-tape">
            <button className="raw-tape-toggle" onClick={() => setShowRawEvents((value) => !value)}>Live in-memory event tape · {rawEvents.length} observations <span>{showRawEvents ? "Hide" : "Show"}</span></button>
            {showRawEvents && <div className="raw-event-list">{rawEvents.slice(0,1000).map((event) => <details key={event.event_id}><summary><span>{event.event_type.toUpperCase()}</span><b>{event.price ?? event.funding_rate ?? "—"}</b><small>{new Date(event.ts_ms).toLocaleTimeString()} · {event.venue}</small></summary><pre>{JSON.stringify(event,null,2)}</pre></details>)}</div>}
          </section>
          <p className="disclaimer">{vector.reason || "Engine research output. It is not an order or a profitability claim."}</p>
            </>
          ) : <p className="disclaimer">{vectorError || "No persisted engine vector is available for this symbol yet."}</p>}
          <p className="disclaimer">The plotted arrow is the persisted research decision vector. Feature inputs and attention links are shown above. This is not an order or a profitability claim.</p>
          </> : <div className="mechanics-set-view">
            
            <ResearchLedger decision={vector} history={vectorHistory} events={rawEvents} />
            <section className="raw-tape">
              <button className="raw-tape-toggle" onClick={() => setShowRawEvents((value) => !value)}>Live in-memory event tape · {rawEvents.length} observations <span>{showRawEvents ? "Hide" : "Show"}</span></button>
              {showRawEvents && <div className="raw-event-list">{rawEvents.slice(0,1000).map((event) => <details key={event.event_id}><summary><span>{event.event_type.toUpperCase()}</span><b>{event.price ?? event.funding_rate ?? "—"}</b><small>{new Date(event.ts_ms).toLocaleTimeString()} · {event.venue}</small></summary><pre>{JSON.stringify(event,null,2)}</pre></details>)}</div>}
            </section>
          </div>}
          <DemoMechanicsChats />
        </div>
        <footer className="instrument-page-footer"><p>Research is informational. Historical replay is not a forecast, and live market data is not a live order.</p><button className="instrument-back-link" onClick={closeInstrument}>Return to {tab === "Archive" ? "Archive" : "Explore"}</button></footer>
      </section></main> : null}

      {commentsTarget ? createPortal(<div className="qoin-comments-backdrop" data-modal-zone={commentsTarget.id.startsWith("archive:") ? "archive" : "market"} role="presentation" onMouseDown={e=>{if(e.target===e.currentTarget)setCommentsTarget(null)}}>
       <section className="qoin-comments-surface" role="dialog" aria-modal="true" aria-labelledby="qoin-comments-title">
        <header className="qoin-comments-header"><button type="button" className="qoin-comments-back" aria-label="Back to Explore" onClick={() => setCommentsTarget(null)}>←</button><div><p className="eyebrow">{commentsTarget.symbol}</p><h2 id="qoin-comments-title">Comments · {commentsTarget.name}</h2></div><button type="button" className="qoin-comments-close" aria-label="Close comments" onClick={()=>setCommentsTarget(null)}>×</button></header>
        <div className="qoin-comments-list">{(exploreSocial[commentsTarget.id]?.comments||[]).length?(exploreSocial[commentsTarget.id]?.comments||[]).map(c=><article className="qoin-comment" key={c.id}><div><strong>{c.author}</strong><time>{new Date(c.createdAt).toLocaleString()}</time></div><p>{c.body}</p></article>):<div className="qoin-comments-empty"><strong>No comments yet</strong><p>Be the first to join this discussion.</p></div>}</div>
        <form className="qoin-comment-composer" onSubmit={e=>{e.preventDefault();submitExploreComment()}}><textarea value={commentDraft} onChange={e=>setCommentDraft(e.target.value)} placeholder="Message…" rows={1} maxLength={1200} aria-label="Write a comment"/><button type="submit" className="qoin-comment-send" aria-label="Send comment" title="Send comment" disabled={!commentDraft.trim()}><span aria-hidden="true">➤</span></button></form>
       </section></div>, document.body) : null}
    </div>
  );
}
